//! GTA VI build `1.0.2.1` physics-rate hooks for real tyre force, driving assists, and throttle:
//!
//! - **Tyre Force (`0x4ea9610`, read-only)**: captures per-wheel live lateral & longitudinal tyre
//!   forces (`N`) every physics substep for true pneumatic-trail FFB (`ffb.rs`).
//! - **Brake Pass (`0x5192470`)**: runs opt-in physics-rate **ABS**, **TCS** (throttle-cut or
//!   brake), **ESP** (oversteer/understeer stability control), **Viscous LSD**, **Adaptive AWD**,
//!   and driven-wheel engine braking on per-wheel drive/brake torque records (`rec+0x2c`, `+0x38`).
//! - **Throttle Shaping (`0x519da80`)**: applies physics-substep TCS/launch throttle cuts and
//!   crisp manual upshift cut / downshift rev-match blip directly on the drivetrain's `*throttle`.
//!
//! Offsets & assist math verified against GTA VI build `1.0.2.1` and adapted from
//! `Relys/GTAMOZA-VI` (MIT) to Villain-FPV's cross-platform `pengvin_mod::Install::entry_ex`.

use std::cell::RefCell;
use std::sync::atomic::{
    AtomicBool, AtomicI8, AtomicU8, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

use pengvin_mod::{Install, RegsEx};

// ---- Verified GTA VI 1.0.2.1 RVAs & exact whole-instruction prologues --------

const RVA_TYRE_FORCE: usize = 0x04ea_9610;
const PROLOGUE_TYRE_FORCE: [u8; 7] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53];

const RVA_BRAKE_PASS: usize = 0x0519_2470;
const PROLOGUE_BRAKE_PASS: [u8; 12] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53,
];

const RVA_THROTTLE: usize = 0x0519_da80;
const PROLOGUE_THROTTLE: [u8; 10] = [0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x50];

// ---- Verified wheel & drivetrain sim offsets (1.0.2.1) -----------------------

pub const W_SPIN: u64 = 0x14;
pub const W_COMPRESSION: u64 = 0x80;
pub const W_CONTACT: u64 = 0xa0;
pub const W_TYRE_DATA: u64 = 0xae0;
pub const W_TYRE_PERF: u64 = 0xae8;
pub const W_LAT_SLIP: u64 = 0xb60;
pub const W_SLIP_RATIO: u64 = 0xb64;
pub const W_PEAK_LAT: u64 = 0xb70;
pub const W_VLONG: u64 = 0xb94;
pub const W_LOAD: u64 = 0xbbc;
pub const W_TEMP: u64 = 0xbd8;
pub const W_GRIP_MULT: u64 = 0xbe0;
pub const W_RUNFLAGS: u64 = 0x1190;
pub const W_FLAGS: u64 = 0x1198;
pub const W_BONE: u64 = 0x11a0;
pub const W_STEER: u64 = 0x11d4;
pub const W_RADIUS: u64 = 0x1290;

pub const WF_LEFT: u64 = 0x2;
pub const WF_STEERED: u64 = 0x8;
pub const WF_DRIVEN: u64 = 0x10;
pub const WF_NATIVE_ABS: u64 = 0x10_0000;

const SIM_NREC_OFF: u64 = 0x6c4;
const SIM_RECS_OFF: u64 = 0x6d0;
const SIM_REC_STRIDE: u64 = 0x70;
const SIM_WHEEL_MAP_OFF: u64 = 0x1320;
const REC_DRIVE_OFF: u64 = 0x2c;
const REC_BRAKE_OFF: u64 = 0x38;

const G_CLUTCH: u64 = 0x58;
const G_ENGAGED: u64 = 0xc4;
const G_REVERSE: u64 = 0xe4;
const E_THROTTLE: u64 = 0x30;

const MAX_WHEELS: usize = 6;
const FRESH_MS: u64 = 160;
const LAMP_HOLD_MS: u64 = 250;

// ---- Config & status structs -------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum TcsMode {
    #[default]
    Off = 0,
    ThrottleCut = 1,
    Brake = 2,
}

impl TcsMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ThrottleCut,
            2 => Self::Brake,
            _ => Self::Off,
        }
    }

    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::ThrottleCut => "cut",
            Self::Brake => "brake",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::ThrottleCut => "Throttle Cut",
            Self::Brake => "Brake",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "none" => Self::Off,
            "cut" | "throttle" | "1" | "on" | "true" => Self::ThrottleCut,
            "brake" | "brakes" | "2" => Self::Brake,
            _ => return None,
        })
    }

    pub fn next_cycle(self) -> Self {
        match self {
            Self::Off => Self::ThrottleCut,
            Self::ThrottleCut => Self::Brake,
            Self::Brake => Self::Off,
        }
    }

    pub fn prev_cycle(self) -> Self {
        match self {
            Self::Off => Self::Brake,
            Self::ThrottleCut => Self::Off,
            Self::Brake => Self::ThrottleCut,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicsAssistConfig {
    pub abs: bool,
    pub abs_filter_native: bool,
    pub tcs: TcsMode,
    pub esp: bool,
    pub lsd: bool,
    pub awd: bool,
    pub physics_throttle: bool,
}

impl Default for PhysicsAssistConfig {
    fn default() -> Self {
        Self {
            abs: false,
            abs_filter_native: true,
            tcs: TcsMode::Off,
            esp: false,
            lsd: false,
            awd: false,
            physics_throttle: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AssistLamps {
    pub abs: bool,
    pub tcs: bool,
    pub esp: bool,
    pub lsd: bool,
    pub awd: bool,
}

/// Live game-tyre snapshot read from one wheel object.
#[derive(Clone, Copy, Debug, Default)]
pub struct WheelTyreSample {
    pub valid: bool,
    pub corner: u8,
    pub down: bool,
    pub steered: bool,
    pub driven: bool,
    /// Game's lateral slip angle in radians (`atan(W+0xb60)`).
    pub game_slip: f32,
    /// Tyre's peak lateral slip angle in radians (`atan(W+0xb70)`).
    pub peak_slip: f32,
    /// Active performance block friction * grip mult / road peak (`~1.0` road, `<1` offroad).
    pub grip: f32,
    /// Normal load in Newtons (`W+0xbbc`).
    pub load: f32,
    /// Suspension compression in metres (`W+0x80`).
    pub compression: f32,
    /// Longitudinal slip ratio (`W+0xb64`).
    pub slip_ratio: f32,
    /// Tyre temperature in degrees C (`W+0xbd8`).
    pub temp_c: f32,
    /// Road wheel steer angle in radians (`W+0x11d4`, + left).
    pub steer_angle: f32,
    /// Wheel tyre surface speed (`spin * radius`, m/s).
    pub tyre_speed: f32,
    /// Contact longitudinal velocity (`W+0xb94`, m/s).
    pub contact_vlong: f32,
    /// Live lateral tyre force in Newtons from `0x4ea9610` hook.
    pub force_lat: f32,
    /// Live longitudinal tyre force in Newtons from `0x4ea9610` hook.
    pub force_long: f32,
}

// ---- Shared atomic state between game thread & physics hooks -----------------

static CFG_ABS: AtomicBool = AtomicBool::new(false);
static CFG_ABS_FILTER: AtomicBool = AtomicBool::new(true);
static CFG_TCS: AtomicU8 = AtomicU8::new(0);
static CFG_ESP: AtomicBool = AtomicBool::new(false);
static CFG_LSD: AtomicBool = AtomicBool::new(false);
static CFG_AWD: AtomicBool = AtomicBool::new(false);
static CFG_PHYS_THROTTLE: AtomicBool = AtomicBool::new(true);

static PLAYER_DRIVING: AtomicBool = AtomicBool::new(false);
static PLAYER_GEARBOX: AtomicU64 = AtomicU64::new(0);
static PLAYER_ENGINE: AtomicU64 = AtomicU64::new(0);
static PLAYER_WHEELS: [AtomicU64; MAX_WHEELS] = [const { AtomicU64::new(0) }; MAX_WHEELS];
static PLAYER_NW: AtomicU8 = AtomicU8::new(0);
static HANDBRAKE_HELD: AtomicBool = AtomicBool::new(false);

// Captured tyre force per wheel index from `0x4ea9610`.
static TYRE_FLAT: [AtomicU32; MAX_WHEELS] = [const { AtomicU32::new(0) }; MAX_WHEELS];
static TYRE_FLONG: [AtomicU32; MAX_WHEELS] = [const { AtomicU32::new(0) }; MAX_WHEELS];

// Frame-computed ESP / AWD verdicts (published by main thread at frame rate, consumed by brake pass).
static ESP_AT_MS: AtomicU64 = AtomicU64::new(0);
static ESP_FRONT_SIDE: AtomicI8 = AtomicI8::new(0);
static ESP_UNDER_SIDE: AtomicI8 = AtomicI8::new(0);
static ESP_FRONT_ADD: AtomicU32 = AtomicU32::new(0);
static ESP_REAR_ADD: AtomicU32 = AtomicU32::new(0);
static ESP_UNDER_ADD: AtomicU32 = AtomicU32::new(0);

static AWD_ANG_AT_MS: AtomicU64 = AtomicU64::new(0);
static AWD_OVER_DEG: AtomicU32 = AtomicU32::new(0);
static AWD_UNDER_DEG: AtomicU32 = AtomicU32::new(0);

// Driven-wheel engine brake / jake torque command (`0..1` fraction of lock torque).
static ENG_BRAKE_AT_MS: AtomicU64 = AtomicU64::new(0);
static ENG_BRAKE_NORM: AtomicU32 = AtomicU32::new(0);

// Throttle hook inputs (from brake-pass TCS cut + manual_gearbox launch/shift).
static TCS_CUT_AT_MS: AtomicU64 = AtomicU64::new(0);
static TCS_CUT_MULT: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0f32
static LAUNCH_THR_AT_MS: AtomicU64 = AtomicU64::new(0);
static LAUNCH_THR_CAP: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0f32
static SHIFT_THR_AT_MS: AtomicU64 = AtomicU64::new(0);
static SHIFT_THR_OVERRIDE: AtomicU32 = AtomicU32::new(0); // NaN = inactive
static SHIFT_THR_IS_BLIP: AtomicBool = AtomicBool::new(false);

// Assist lamp activity timestamps (ms).
static ABS_LAMP_MS: AtomicU64 = AtomicU64::new(0);
static TCS_LAMP_MS: AtomicU64 = AtomicU64::new(0);
static ESP_LAMP_MS: AtomicU64 = AtomicU64::new(0);
static LSD_LAMP_MS: AtomicU64 = AtomicU64::new(0);
static AWD_LAMP_MS: AtomicU64 = AtomicU64::new(0);

static HOOK_TYRE_OK: AtomicBool = AtomicBool::new(false);
static HOOK_BRAKE_OK: AtomicBool = AtomicBool::new(false);
static HOOK_THROTTLE_OK: AtomicBool = AtomicBool::new(false);

thread_local! {
    static TYRE_STACK: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
    static BRAKE_STACK: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    static THR_STACK: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
}

fn ptr_ok(p: u64) -> bool {
    p >= 0x1_0000 && (p >> 47) == 0
}

fn f32_load(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Relaxed))
}

fn f32_store(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Relaxed);
}

#[inline]
fn mapf(x: f32, x1: f32, x2: f32, y1: f32, y2: f32) -> f32 {
    if (x2 - x1).abs() < 1e-6 {
        return y1;
    }
    ((x - x1) * (y2 - y1)) / (x2 - x1) + y1
}

/// Applies runtime physics assist settings.
pub fn apply_config(cfg: PhysicsAssistConfig) {
    CFG_ABS.store(cfg.abs, Relaxed);
    CFG_ABS_FILTER.store(cfg.abs_filter_native, Relaxed);
    CFG_TCS.store(cfg.tcs as u8, Relaxed);
    CFG_ESP.store(cfg.esp, Relaxed);
    CFG_LSD.store(cfg.lsd, Relaxed);
    CFG_AWD.store(cfg.awd, Relaxed);
    CFG_PHYS_THROTTLE.store(cfg.physics_throttle, Relaxed);
}

/// Returns which assists have actively intervened within the last `250 ms`.
pub fn active_lamps() -> AssistLamps {
    let now = crate::manual_gearbox::ms();
    let live = |a: &AtomicU64| {
        let t = a.load(Relaxed);
        t != 0 && now.saturating_sub(t) <= LAMP_HOLD_MS
    };
    AssistLamps {
        abs: live(&ABS_LAMP_MS),
        tcs: live(&TCS_LAMP_MS),
        esp: live(&ESP_LAMP_MS),
        lsd: live(&LSD_LAMP_MS),
        awd: live(&AWD_LAMP_MS),
    }
}

/// Publishes the active player vehicle's wheel pointers, gearbox, and engine pointers.
pub fn publish_player_vehicle(
    driving: bool,
    gearbox: u64,
    sim: u64,
    wheels: &[u64],
    handbrake_held: bool,
) {
    if !driving || wheels.is_empty() {
        PLAYER_DRIVING.store(false, Release);
        PLAYER_NW.store(0, Relaxed);
        PLAYER_GEARBOX.store(0, Relaxed);
        PLAYER_ENGINE.store(0, Relaxed);
        for w in &PLAYER_WHEELS {
            w.store(0, Relaxed);
        }
        return;
    }
    let nw = wheels.len().min(MAX_WHEELS);
    let prev_w0 = PLAYER_WHEELS[0].load(Relaxed);
    if prev_w0 != wheels[0] {
        for i in 0..MAX_WHEELS {
            TYRE_FLAT[i].store(0, Relaxed);
            TYRE_FLONG[i].store(0, Relaxed);
        }
    }
    for i in 0..MAX_WHEELS {
        PLAYER_WHEELS[i].store(if i < nw { wheels[i] } else { 0 }, Relaxed);
    }
    PLAYER_NW.store(nw as u8, Relaxed);
    PLAYER_GEARBOX.store(gearbox, Relaxed);
    // Engine object sits at sim + 0x2a0 (verified in 1.0.2.1).
    let eng = if ptr_ok(sim) {
        crate::read_mem::<u64>((sim + 0x2a0) as usize).unwrap_or(0)
    } else {
        0
    };
    PLAYER_ENGINE.store(if ptr_ok(eng) { eng } else { 0 }, Relaxed);
    HANDBRAKE_HELD.store(handbrake_held, Relaxed);
    PLAYER_DRIVING.store(true, Release);
}

/// Publishes launch control throttle cap for physics-substep enforcement.
pub fn publish_launch_throttle_cap(cap: Option<f32>) {
    match cap {
        Some(c) if c.is_finite() => {
            f32_store(&LAUNCH_THR_CAP, c.clamp(0.0, 1.0));
            LAUNCH_THR_AT_MS.store(crate::manual_gearbox::ms().max(1), Release);
        }
        _ => {
            LAUNCH_THR_AT_MS.store(0, Release);
        }
    }
}

/// Publishes a manual-shift throttle cut (`is_blip = false`) or rev-match blip (`is_blip = true`).
pub fn publish_shift_throttle(override_val: Option<(f32, bool)>) {
    match override_val {
        Some((v, is_blip)) if v.is_finite() => {
            f32_store(&SHIFT_THR_OVERRIDE, v.clamp(0.0, 1.0));
            SHIFT_THR_IS_BLIP.store(is_blip, Relaxed);
            SHIFT_THR_AT_MS.store(crate::manual_gearbox::ms().max(1), Release);
        }
        _ => {
            SHIFT_THR_AT_MS.store(0, Release);
        }
    }
}

/// Publishes driven-wheel engine brake / jake brake torque fraction (`0..=0.5`).
pub fn publish_engine_brake(norm: f32) {
    if norm > 0.005 && norm.is_finite() {
        f32_store(&ENG_BRAKE_NORM, norm.clamp(0.0, 0.5));
        ENG_BRAKE_AT_MS.store(crate::manual_gearbox::ms().max(1), Release);
    } else {
        ENG_BRAKE_AT_MS.store(0, Release);
    }
}

/// Computes the wheel corner (`0=FL, 1=FR, 2=RL, 3=RR`) from `W_FLAGS` and `W_BONE`.
pub fn wheel_corner(flags: u64, bone: i16) -> u8 {
    let front = match bone {
        0x1e | 0x1f => true,
        0x20 | 0x21 => false,
        _ => (flags & WF_STEERED) != 0,
    };
    let right = (flags & WF_LEFT) == 0;
    (if front { 0 } else { 2 }) + u8::from(right)
}

/// Reads the live game tyre model fields for wheel index `idx` (`0..6`).
pub fn read_wheel_tyre(wheel_ptr: u64, idx: usize) -> WheelTyreSample {
    let mut s = WheelTyreSample::default();
    if !ptr_ok(wheel_ptr) {
        return s;
    }
    let flags = crate::read_mem::<u64>((wheel_ptr + W_FLAGS) as usize).unwrap_or(0);
    let bone = crate::read_mem::<i16>((wheel_ptr + W_BONE) as usize).unwrap_or(0);
    s.corner = wheel_corner(flags, bone);
    s.down = crate::read_mem::<u32>((wheel_ptr + W_CONTACT) as usize).unwrap_or(0) != 0;
    s.steered = (flags & WF_STEERED) != 0;
    s.driven = (flags & WF_DRIVEN) != 0;

    let comp = crate::read_mem::<f32>((wheel_ptr + W_COMPRESSION) as usize).unwrap_or(0.0);
    let load = crate::read_mem::<f32>((wheel_ptr + W_LOAD) as usize).unwrap_or(0.0);
    let slip_ratio = crate::read_mem::<f32>((wheel_ptr + W_SLIP_RATIO) as usize).unwrap_or(0.0);
    let temp = crate::read_mem::<f32>((wheel_ptr + W_TEMP) as usize).unwrap_or(0.0);
    let steer = crate::read_mem::<f32>((wheel_ptr + W_STEER) as usize).unwrap_or(0.0);
    let spin = crate::read_mem::<f32>((wheel_ptr + W_SPIN) as usize).unwrap_or(0.0);
    let radius = crate::read_mem::<f32>((wheel_ptr + W_RADIUS) as usize)
        .filter(|r| r.is_finite() && *r > 0.05 && *r < 2.0)
        .unwrap_or(0.35);
    let vlong = crate::read_mem::<f32>((wheel_ptr + W_VLONG) as usize).unwrap_or(0.0);

    s.compression = if comp.is_finite() { comp.max(0.0) } else { 0.0 };
    s.load = if load.is_finite() { load.max(0.0) } else { 0.0 };
    s.slip_ratio = if slip_ratio.is_finite() {
        slip_ratio.clamp(-10.0, 10.0)
    } else {
        0.0
    };
    s.temp_c = if temp.is_finite() {
        temp.clamp(0.0, 500.0)
    } else {
        0.0
    };
    s.steer_angle = if steer.is_finite() {
        steer.clamp(-1.6, 1.6)
    } else {
        0.0
    };
    s.tyre_speed = if spin.is_finite() { spin * radius } else { 0.0 };
    s.contact_vlong = if vlong.is_finite() { vlong } else { 0.0 };

    if idx < MAX_WHEELS {
        let fl = f32_load(&TYRE_FLAT[idx]);
        let flo = f32_load(&TYRE_FLONG[idx]);
        s.force_lat = if fl.is_finite() { fl } else { 0.0 };
        s.force_long = if flo.is_finite() { flo } else { 0.0 };
    }

    let t_peak = crate::read_mem::<f32>((wheel_ptr + W_PEAK_LAT) as usize).unwrap_or(0.0);
    let t_slip = crate::read_mem::<f32>((wheel_ptr + W_LAT_SLIP) as usize).unwrap_or(0.0);
    let perf = crate::read_mem::<u64>((wheel_ptr + W_TYRE_PERF) as usize).unwrap_or(0);
    let data = crate::read_mem::<u64>((wheel_ptr + W_TYRE_DATA) as usize).unwrap_or(0);
    if t_peak > 0.005 && t_peak < 3.0 && t_slip.is_finite() && ptr_ok(perf) && ptr_ok(data) {
        let mu = crate::read_mem::<f32>((perf + 0x10) as usize).unwrap_or(0.0);
        let road_mu = crate::read_mem::<f32>((data + 0x10) as usize).unwrap_or(0.0);
        let mult = crate::read_mem::<f32>((wheel_ptr + W_GRIP_MULT) as usize).unwrap_or(1.0);
        if mu > 0.05 && mu < 5.0 && road_mu > 0.05 && road_mu < 5.0 && (0.0..5.0).contains(&mult) {
            s.valid = true;
            s.game_slip = t_slip.atan();
            s.peak_slip = t_peak.atan();
            s.grip = ((mu * mult) / road_mu).clamp(0.0, 2.0);
        }
    }
    s
}

/// Computes ESP & AWD oversteer/understeer verdicts on the main thread from chassis velocity,
/// yaw rate, and front tyre slip angles, publishing them for the brake-pass hook.
pub fn update_stability_verdict(
    active: bool,
    nw: usize,
    wheels: &[WheelTyreSample],
    vel_right: f32,
    vel_fwd: f32,
    speed: f32,
    yaw_rate: f32,
) {
    let esp_on = CFG_ESP.load(Relaxed);
    let awd_on = CFG_AWD.load(Relaxed);
    if !active || !(esp_on || awd_on) || nw != 4 || speed < 1.0 {
        ESP_AT_MS.store(0, Relaxed);
        AWD_ANG_AT_MS.store(0, Relaxed);
        return;
    }

    let rad_to_deg = 180.0 / std::f32::consts::PI;
    let mut avg_steer = 0.0f32;
    let mut n_steer = 0usize;
    let mut under_excess = 0.0f32;

    for w in wheels.iter().take(4) {
        if !w.steered {
            continue;
        }
        avg_steer += w.steer_angle;
        n_steer += 1;
        let opt = if w.valid && w.peak_slip > 0.02 {
            w.peak_slip
        } else {
            22.5f32.to_radians()
        };
        // Approximate wheel velocity at nominal front axle (+1.3 m forward, +/-0.8 m lateral).
        let pos_x = if (w.corner & 1) == 0 { -0.8 } else { 0.8 };
        let pos_y = 1.3;
        let vx = vel_right - yaw_rate * pos_y;
        let vy = vel_fwd + yaw_rate * pos_x;
        let mut a = (-vx).atan2(vy) - w.steer_angle;
        while a > std::f32::consts::PI {
            a -= std::f32::consts::TAU;
        }
        while a < -std::f32::consts::PI {
            a += std::f32::consts::TAU;
        }
        if a.is_finite() && a.abs() > opt {
            under_excess += a - a.signum() * opt;
        }
    }
    if n_steer > 0 {
        avg_steer /= n_steer as f32;
    }
    let under_deg = if n_steer > 0 {
        (under_excess / n_steer as f32).abs() * rad_to_deg
    } else {
        0.0
    };
    let under = vel_fwd > 5.0 && under_deg > 5.0;

    let over_deg = slide_angle_deg(vel_right, vel_fwd);
    let now = crate::manual_gearbox::ms().max(1);

    if awd_on {
        f32_store(&AWD_OVER_DEG, over_deg);
        f32_store(&AWD_UNDER_DEG, if under { under_deg } else { 0.0 });
        AWD_ANG_AT_MS.store(now, Release);
    } else {
        AWD_ANG_AT_MS.store(0, Relaxed);
    }

    if !esp_on {
        ESP_AT_MS.store(0, Relaxed);
        return;
    }

    const OVER_MIN: f32 = 5.0;
    const OVER_MAX: f32 = 15.0;
    const UNDER_MIN: f32 = 5.0;
    const UNDER_MAX: f32 = 10.0;
    const OVER_MIN_COMP: f32 = 0.0;
    const OVER_MAX_COMP: f32 = 0.75;
    const UNDER_MIN_COMP: f32 = 0.0;
    const UNDER_MAX_COMP: f32 = 0.60;

    let over = over_deg > OVER_MIN && vel_fwd > 10.0;
    let opposite_lock = vel_right.signum() == avg_steer.signum();
    let side_angle = if opposite_lock { avg_steer } else { -avg_steer };

    let front_add =
        mapf(over_deg, OVER_MIN, OVER_MAX, OVER_MIN_COMP, OVER_MAX_COMP).clamp(0.0, OVER_MAX_COMP);
    let rear_add = mapf(
        over_deg,
        OVER_MAX,
        2.0 * OVER_MAX,
        OVER_MIN_COMP,
        OVER_MAX_COMP,
    )
    .clamp(0.0, OVER_MAX_COMP);
    let under_add = mapf(
        under_deg,
        UNDER_MIN,
        UNDER_MAX,
        UNDER_MIN_COMP,
        UNDER_MAX_COMP,
    )
    .clamp(0.0, UNDER_MAX_COMP);

    let front_side: i8 = if over {
        if side_angle < 0.0 {
            -1
        } else if side_angle > 0.0 {
            1
        } else {
            0
        }
    } else {
        0
    };
    let under_side: i8 = if under {
        if avg_steer > 0.0 {
            -1
        } else if avg_steer < 0.0 {
            1
        } else {
            0
        }
    } else {
        0
    };

    f32_store(&ESP_FRONT_ADD, front_add);
    f32_store(&ESP_REAR_ADD, rear_add);
    f32_store(&ESP_UNDER_ADD, under_add);
    ESP_FRONT_SIDE.store(front_side, Relaxed);
    ESP_UNDER_SIDE.store(under_side, Relaxed);
    ESP_AT_MS.store(now, Release);
}

// ---- Pure, unit-tested physics assist algorithms -----------------------------

/// Angle in degrees between the car's heading and where it is really going, from the chassis
/// velocity. It was `acos(vel_fwd / speed)` with `speed` from another source, which reads a fake
/// 5 to 13 degree slide at highway speed when the two differ by 0.5 to 2.5%, and the stability
/// control then braked a car going straight.
pub fn slide_angle_deg(vel_right: f32, vel_fwd: f32) -> f32 {
    let deg = vel_right.abs().atan2(vel_fwd.max(0.0)).to_degrees();
    if deg.is_finite() { deg } else { 0.0 }
}

/// Pure viscous LSD calculation for one driven axle: returns `(delta_fast, delta_slow)`
/// torque transfer amount (`>= 0`) to move from the faster-spinning wheel to the slower one.
pub fn compute_lsd_transfer(
    spin_l: f32,
    spin_r: f32,
    drive_fast: f32,
    slow_lock_torque: f32,
    axle_bias: f32,
    throttle: f32,
    clutch: f32,
) -> Option<(bool, f32)> {
    if spin_l <= 0.0 || spin_r <= 0.0 || (spin_l + spin_r) <= 0.0 {
        return None;
    }
    const LSD_VISCOSITY: f32 = 10.0;
    const LSD_SCALE: f32 = 0.5;
    let diff = (spin_l - spin_r) / (spin_l + spin_r);
    let amount = (diff.abs() * 0.5) * axle_bias * LSD_VISCOSITY * throttle * clutch;
    if amount <= 0.05 || drive_fast == 0.0 {
        return None;
    }
    let slow_is_right = diff > 0.0;
    let transfer = (amount * LSD_SCALE * 1.2 * slow_lock_torque.max(0.0)).min(drive_fast.abs());
    (transfer > 0.0).then_some((slow_is_right, transfer))
}

/// Pure Adaptive AWD target front drive bias (`0.0..=1.0`) given current game bias, wheel tyre
/// speeds `[FL, FR, RL, RR]`, throttle, and oversteer/understeer angles.
pub fn compute_awd_front_bias(
    game_front_bias: f32,
    tyre_speeds: [f32; 4],
    throttle: f32,
    oversteer_deg: f32,
    understeer_deg: f32,
) -> f32 {
    if !(game_front_bias > 0.01 && game_front_bias < 0.99) || throttle <= 0.05 {
        return game_front_bias;
    }
    const BIAS_AT_MAX: f32 = 0.50;
    const TL_MIN: f32 = 1.05;
    const TL_MAX: f32 = 1.25;
    const OS_MIN: f32 = 5.0;
    const OS_MAX: f32 = 18.0;
    const US_MIN: f32 = 5.0;
    const US_MAX: f32 = 15.0;

    let mut ratio = 0.0f32;
    let mut target = game_front_bias;

    let avg_f = 0.5 * (tyre_speeds[0] + tyre_speeds[1]);
    let avg_r = 0.5 * (tyre_speeds[2] + tyre_speeds[3]);
    let max_f = tyre_speeds[0].max(tyre_speeds[1]);
    let max_r = tyre_speeds[2].max(tyre_speeds[3]);

    if game_front_bias < 0.5 && avg_f > 1.0 && max_r > avg_f * TL_MIN {
        let r = (mapf(max_r, avg_f * TL_MIN, avg_f * TL_MAX, 0.0, 1.0) * throttle).clamp(0.0, 1.0);
        if r > ratio {
            ratio = r;
            target = mapf(r, 0.0, 1.0, game_front_bias, BIAS_AT_MAX).clamp(0.0, BIAS_AT_MAX);
        }
    } else if game_front_bias > 0.5 && avg_r > 1.0 && max_f > avg_r * TL_MIN {
        let r = (mapf(max_f, avg_r * TL_MIN, avg_r * TL_MAX, 0.0, 1.0) * throttle).clamp(0.0, 1.0);
        if r > ratio {
            ratio = r;
            target = mapf(r, 0.0, 1.0, game_front_bias, BIAS_AT_MAX).clamp(BIAS_AT_MAX, 1.0);
        }
    }

    let mean_all = 0.25 * (tyre_speeds[0] + tyre_speeds[1] + tyre_speeds[2] + tyre_speeds[3]);
    if oversteer_deg > OS_MIN && mean_all > 1.0 {
        let r = (mapf(oversteer_deg, OS_MIN, OS_MAX, 0.0, 1.0) * throttle).clamp(0.0, 1.0);
        if r > ratio {
            ratio = r;
            target = mapf(r, 0.0, 1.0, game_front_bias, BIAS_AT_MAX).clamp(0.0, 1.0);
        }
    }

    if understeer_deg > US_MIN {
        let r = (mapf(understeer_deg, US_MIN, US_MAX, 0.0, 1.0) * throttle).clamp(0.0, 1.0);
        if r > ratio {
            target = mapf(r, 0.0, 1.0, game_front_bias, BIAS_AT_MAX).clamp(0.0, 1.0);
        }
    }

    target
}

// ---- Hook callbacks ----------------------------------------------------------

unsafe extern "win64" fn before_tyre_force(regs_ptr: *mut RegsEx) {
    let regs = unsafe { &*regs_ptr };
    let pair = if PLAYER_DRIVING.load(Acquire) {
        (regs.rcx, regs.rdx)
    } else {
        (0, 0)
    };
    TYRE_STACK.with(|s| s.borrow_mut().push(pair));
}

unsafe extern "win64" fn after_tyre_force(_regs_ptr: *mut RegsEx) {
    let (t, out) = TYRE_STACK.with(|s| s.borrow_mut().pop()).unwrap_or((0, 0));
    if !ptr_ok(t) || !ptr_ok(out) || !PLAYER_DRIVING.load(Acquire) {
        return;
    }
    let nw = (PLAYER_NW.load(Relaxed) as usize).min(MAX_WHEELS);
    for i in 0..nw {
        let w = PLAYER_WHEELS[i].load(Relaxed);
        if w != 0 && t == w + W_TYRE_DATA {
            if let Some(pair) = crate::read_mem::<[f32; 2]>(out as usize) {
                if pair[0].is_finite() {
                    f32_store(&TYRE_FLAT[i], pair[0]);
                }
                if pair[1].is_finite() {
                    f32_store(&TYRE_FLONG[i], pair[1]);
                }
            }
            break;
        }
    }
}

unsafe extern "win64" fn before_brake_pass(regs_ptr: *mut RegsEx) {
    let regs = unsafe { &*regs_ptr };
    let ctx = if PLAYER_DRIVING.load(Acquire) {
        regs.rcx
    } else {
        0
    };
    BRAKE_STACK.with(|s| s.borrow_mut().push(ctx));
}

#[inline]
unsafe fn read_f32_raw(addr: u64) -> f32 {
    unsafe { *(addr as *const f32) }
}

#[inline]
unsafe fn write_f32_raw(addr: u64, val: f32) {
    unsafe { *(addr as *mut f32) = val };
}

fn wheel_lock_torque(w: u64) -> f32 {
    let load = crate::read_mem::<f32>((w + W_LOAD) as usize)
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .max(0.0);
    let r = crate::read_mem::<f32>((w + W_RADIUS) as usize)
        .filter(|v| v.is_finite() && *v > 0.05 && *v < 2.0)
        .unwrap_or(0.35);
    load * r
}

unsafe extern "win64" fn after_brake_pass(_regs_ptr: *mut RegsEx) {
    let ctx = BRAKE_STACK.with(|s| s.borrow_mut().pop()).unwrap_or(0);
    if !ptr_ok(ctx) || !PLAYER_DRIVING.load(Acquire) {
        return;
    }

    let abs_cfg = CFG_ABS.load(Relaxed);
    let tcs_mode = TcsMode::from_u8(CFG_TCS.load(Relaxed));
    let esp_cfg = CFG_ESP.load(Relaxed);
    let lsd_cfg = CFG_LSD.load(Relaxed);
    let awd_cfg = CFG_AWD.load(Relaxed);
    let now = crate::manual_gearbox::ms();
    let eb_at = ENG_BRAKE_AT_MS.load(Acquire);
    let eng_brake_norm = if eb_at != 0 && now.saturating_sub(eb_at) <= FRESH_MS {
        f32_load(&ENG_BRAKE_NORM)
    } else {
        0.0
    };

    if !(abs_cfg
        || tcs_mode != TcsMode::Off
        || esp_cfg
        || lsd_cfg
        || awd_cfg
        || eng_brake_norm > 0.005)
    {
        TCS_CUT_AT_MS.store(0, Relaxed);
        return;
    }

    let w0 = PLAYER_WHEELS[0].load(Relaxed);
    if !ptr_ok(w0) {
        return;
    }
    let Some(wset) = crate::read_mem::<u64>((ctx + 0x8) as usize).filter(|&p| ptr_ok(p)) else {
        return;
    };
    if crate::read_mem::<u64>((wset + 0x2e8) as usize) != Some(w0) {
        return;
    }

    let Some(sim) = crate::read_mem::<u64>((ctx + 0x10) as usize).filter(|&p| ptr_ok(p)) else {
        return;
    };
    let nrec = crate::read_mem::<i32>((sim + SIM_NREC_OFF) as usize).unwrap_or(0);
    if !(1..=10).contains(&nrec) {
        return;
    }

    let nw = (PLAYER_NW.load(Relaxed) as usize).min(MAX_WHEELS);
    if nw == 0 {
        return;
    }
    let mut wheels = [0u64; MAX_WHEELS];
    let mut native_abs = false;
    let mut burnout = false;
    for (i, slot) in wheels.iter_mut().enumerate().take(nw) {
        let w = PLAYER_WHEELS[i].load(Relaxed);
        if !ptr_ok(w) {
            return;
        }
        *slot = w;
        let wf = crate::read_mem::<u64>((w + W_FLAGS) as usize).unwrap_or(0);
        let rf = crate::read_mem::<u32>((w + W_RUNFLAGS) as usize).unwrap_or(0);
        native_abs |= (wf & WF_NATIVE_ABS) != 0;
        burnout |= (rf & 0xC) != 0;
    }

    let handbrake = HANDBRAKE_HELD.load(Relaxed);
    let rec_addr = |idx: i32| sim + SIM_RECS_OFF + SIM_REC_STRIDE * (idx as u64);

    // 1. Driven-wheel engine / jake braking (ABS ignores engine-braked groups).
    let mut held_mask = 0u32;
    if eng_brake_norm > 0.005 {
        for (i, &w) in wheels.iter().enumerate().take(nw) {
            let idx = crate::read_mem::<i32>((sim + SIM_WHEEL_MAP_OFF + 4 * i as u64) as usize)
                .unwrap_or(-1);
            if !(0..nrec).contains(&idx) {
                continue;
            }
            let wf = crate::read_mem::<u64>((w + W_FLAGS) as usize).unwrap_or(0);
            let comp = crate::read_mem::<f32>((w + W_COMPRESSION) as usize).unwrap_or(0.0);
            if (wf & WF_DRIVEN) != 0 && comp > 0.0 {
                let b_addr = rec_addr(idx) + REC_BRAKE_OFF;
                let cur = unsafe { read_f32_raw(b_addr) };
                if cur.is_finite() {
                    let t = eng_brake_norm * wheel_lock_torque(w);
                    if t > 0.0 {
                        unsafe { write_f32_raw(b_addr, -(cur.abs().max(t))) };
                        held_mask |= 1u32 << idx;
                    }
                }
            }
        }
    }

    // 2. Adaptive AWD (4-wheel AWD cars only, before ESP/TCS/ABS).
    if awd_cfg && nw == 4 && !burnout {
        let mut idx_of = [-1i32; 4];
        let mut w_of = [0u64; 4];
        let mut ok = true;
        for (i, &w) in wheels.iter().enumerate().take(4) {
            let wf = crate::read_mem::<u64>((w + W_FLAGS) as usize).unwrap_or(0);
            let bone = crate::read_mem::<i16>((w + W_BONE) as usize).unwrap_or(0);
            let k = wheel_corner(wf, bone) as usize;
            let idx = crate::read_mem::<i32>((sim + SIM_WHEEL_MAP_OFF + 4 * i as u64) as usize)
                .unwrap_or(-1);
            if k >= 4 || idx_of[k] >= 0 || !(0..nrec).contains(&idx) || (wf & WF_DRIVEN) == 0 {
                ok = false;
                break;
            }
            idx_of[k] = idx;
            w_of[k] = w;
        }
        if ok
            && idx_of[0] != idx_of[2]
            && idx_of[0] != idx_of[3]
            && idx_of[1] != idx_of[2]
            && idx_of[1] != idx_of[3]
        {
            let d_of = |k: usize| unsafe { read_f32_raw(rec_addr(idx_of[k]) + REC_DRIVE_OFF) };
            let df = if idx_of[0] == idx_of[1] {
                d_of(0)
            } else {
                d_of(0) + d_of(1)
            };
            let dr = if idx_of[2] == idx_of[3] {
                d_of(2)
            } else {
                d_of(2) + d_of(3)
            };
            let total = df + dr;
            if total.is_finite() && total.abs() > 0.1 && df * dr > 0.0 {
                let game_bias = df / total;
                let eng = PLAYER_ENGINE.load(Relaxed);
                let thr = if ptr_ok(eng) {
                    crate::read_mem::<f32>((eng + E_THROTTLE) as usize)
                        .unwrap_or(0.0)
                        .abs()
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let mut ts = [0.0f32; 4];
                for k in 0..4 {
                    let spin = crate::read_mem::<f32>((w_of[k] + W_SPIN) as usize).unwrap_or(0.0);
                    let r = crate::read_mem::<f32>((w_of[k] + W_RADIUS) as usize)
                        .filter(|v| v.is_finite() && *v > 0.05 && *v < 2.0)
                        .unwrap_or(0.35);
                    ts[k] = if spin.is_finite() { spin * r } else { 0.0 };
                }
                let ang_at = AWD_ANG_AT_MS.load(Acquire);
                let fresh = ang_at != 0 && now.saturating_sub(ang_at) <= FRESH_MS;
                let os_deg = if fresh { f32_load(&AWD_OVER_DEG) } else { 0.0 };
                let us_deg = if fresh { f32_load(&AWD_UNDER_DEG) } else { 0.0 };
                let target = compute_awd_front_bias(game_bias, ts, thr, os_deg, us_deg);
                if (target - game_bias).abs() > 0.01 {
                    let want = [total * target, total * (1.0 - target)];
                    for (a, &w_axle) in want.iter().enumerate() {
                        let l = 2 * a;
                        let r = l + 1;
                        if idx_of[l] == idx_of[r] {
                            unsafe { write_f32_raw(rec_addr(idx_of[l]) + REC_DRIVE_OFF, w_axle) };
                        } else {
                            let dl = d_of(l);
                            let dr_v = d_of(r);
                            let sum = dl + dr_v;
                            let share_l = if dl * dr_v >= 0.0 && sum.abs() > 1e-6 {
                                dl / sum
                            } else {
                                0.5
                            };
                            unsafe {
                                write_f32_raw(
                                    rec_addr(idx_of[l]) + REC_DRIVE_OFF,
                                    w_axle * share_l,
                                );
                                write_f32_raw(
                                    rec_addr(idx_of[r]) + REC_DRIVE_OFF,
                                    w_axle * (1.0 - share_l),
                                );
                            }
                        }
                    }
                    AWD_LAMP_MS.store(now, Relaxed);
                }
            }
        }
    }

    // 3. ESP -> ABS -> TCS
    let abs_on = abs_cfg && !(CFG_ABS_FILTER.load(Relaxed) && native_abs) && !burnout && !handbrake;
    let tcs_on = tcs_mode != TcsMode::Off && !burnout && !handbrake;
    let esp_at = ESP_AT_MS.load(Acquire);
    let esp_on = esp_cfg && nw == 4 && esp_at != 0 && now.saturating_sub(esp_at) <= FRESH_MS;
    let esp_front = if esp_on {
        ESP_FRONT_SIDE.load(Relaxed)
    } else {
        0
    };
    let esp_under = if esp_on {
        ESP_UNDER_SIDE.load(Relaxed)
    } else {
        0
    };
    let esp_front_add = f32_load(&ESP_FRONT_ADD);
    let esp_rear_add = f32_load(&ESP_REAR_ADD);
    let esp_under_add = f32_load(&ESP_UNDER_ADD);

    let use_thr_hook = tcs_on
        && tcs_mode == TcsMode::ThrottleCut
        && CFG_PHYS_THROTTLE.load(Relaxed)
        && HOOK_THROTTLE_OK.load(Relaxed);
    if !use_thr_hook {
        TCS_CUT_AT_MS.store(0, Relaxed);
    }

    const TCS_SLIP_MIN: f32 = 1.15;
    const TCS_SLIP_MAX: f32 = 1.65;
    const TCS_LOW_SPEED: f32 = 1.5;

    let mut esp_acted = false;
    let mut abs_acted = false;
    let mut tcs_acted = false;
    let mut esp_done = 0u32;
    let mut slip_sum = 0.0f32;
    let mut slip_n = 0u32;

    for (i, &w) in wheels.iter().enumerate().take(nw) {
        let idx =
            crate::read_mem::<i32>((sim + SIM_WHEEL_MAP_OFF + 4 * i as u64) as usize).unwrap_or(-1);
        if !(0..nrec).contains(&idx) {
            continue;
        }
        let d_addr = rec_addr(idx) + REC_DRIVE_OFF;
        let b_addr = rec_addr(idx) + REC_BRAKE_OFF;
        let drive = unsafe { read_f32_raw(d_addr) };
        let mut brake = unsafe { read_f32_raw(b_addr) };
        if !drive.is_finite() || !brake.is_finite() {
            continue;
        }
        let wf = crate::read_mem::<u64>((w + W_FLAGS) as usize).unwrap_or(0);
        let bone = crate::read_mem::<i16>((w + W_BONE) as usize).unwrap_or(0);
        let loaded = crate::read_mem::<f32>((w + W_COMPRESSION) as usize).unwrap_or(0.0) > 0.0;
        let v_long = crate::read_mem::<f32>((w + W_VLONG) as usize).unwrap_or(0.0);
        let spin = crate::read_mem::<f32>((w + W_SPIN) as usize).unwrap_or(0.0);
        let slip = crate::read_mem::<f32>((w + W_SLIP_RATIO) as usize).unwrap_or(0.0);
        if !v_long.is_finite() || !spin.is_finite() || !slip.is_finite() {
            continue;
        }

        let slip_roll = if v_long < 0.0 { -slip } else { slip };
        let slip_drive = if drive.abs() > 0.1 {
            if drive < 0.0 { -slip } else { slip }
        } else {
            slip_roll
        };

        // ESP corner counter-braking (fades past 10% braking slip so wheels never lock solid).
        if esp_on && (esp_done & (1u32 << idx)) == 0 {
            let k = wheel_corner(wf, bone);
            let side: i8 = if (k & 1) != 0 { 1 } else { -1 };
            let mut add = 0.0f32;
            if k < 2 && esp_front == side {
                add += esp_front_add;
            }
            if k >= 2 && esp_front == side {
                add += esp_rear_add;
            }
            if k >= 2 && esp_under == side {
                add += esp_under_add;
            }
            if add > 0.0 {
                if loaded && v_long.abs() > 1.0 && slip_roll < -0.10 {
                    add *= mapf(slip_roll, -0.10, -0.25, 1.0, 0.0).clamp(0.0, 1.0);
                }
                let locking = loaded
                    && v_long.abs() > 1.0
                    && (spin.abs() < 1e-3 || slip_roll < -0.95 || add <= 0.0);
                if !locking {
                    let full = 1.15 * wheel_lock_torque(w);
                    brake = -(brake.abs() + add * full);
                    unsafe { write_f32_raw(b_addr, brake) };
                    esp_acted = true;
                    ESP_LAMP_MS.store(now, Relaxed);
                }
                esp_done |= 1u32 << idx;
            }
        }

        // ABS: release brake torque on locked/near-locked loaded wheels above 1 m/s.
        if abs_on
            && brake < 0.0
            && loaded
            && v_long.abs() > 1.0
            && (held_mask & (1u32 << idx)) == 0
            && (spin.abs() < 1e-3 || slip_roll < -0.95)
        {
            unsafe { write_f32_raw(b_addr, 0.0) };
            abs_acted = true;
            ABS_LAMP_MS.store(now, Relaxed);
            continue;
        }

        // TCS: measure or brake spinning driven wheels.
        let driven = (wf & WF_DRIVEN) != 0 && drive.abs() > 0.1;
        if tcs_on && loaded && driven && slip_drive > 0.0 {
            let vl = v_long.abs();
            let slip_tcs = slip_drive * vl.max(0.3) / vl.max(TCS_LOW_SPEED);
            match tcs_mode {
                TcsMode::ThrottleCut => {
                    slip_sum += slip_tcs;
                    slip_n += 1;
                }
                TcsMode::Brake => {
                    if 1.0 + slip_tcs > TCS_SLIP_MIN {
                        let tmax = wheel_lock_torque(w) * 1.2;
                        let t = mapf(1.0 + slip_tcs, TCS_SLIP_MIN, TCS_SLIP_MAX, 0.0, tmax)
                            .clamp(0.0, tmax);
                        unsafe { write_f32_raw(b_addr, -(brake.abs().max(t))) };
                        tcs_acted = true;
                        TCS_LAMP_MS.store(now, Relaxed);
                    }
                }
                TcsMode::Off => {}
            }
        }
    }

    // TCS ThrottleCut pass (either via throttle hook or directly scaling driven wheel records).
    if tcs_on && tcs_mode == TcsMode::ThrottleCut && slip_n > 0 {
        let avg = 1.0 + slip_sum / slip_n as f32;
        if avg > TCS_SLIP_MIN {
            let cut = mapf(avg, TCS_SLIP_MIN, TCS_SLIP_MAX, 1.0, 0.0).clamp(0.0, 1.0);
            tcs_acted = true;
            TCS_LAMP_MS.store(now, Relaxed);
            if use_thr_hook {
                f32_store(&TCS_CUT_MULT, cut);
                TCS_CUT_AT_MS.store(now.max(1), Release);
            } else {
                let mut scaled = 0u32;
                for (i, &w) in wheels.iter().enumerate().take(nw) {
                    let idx =
                        crate::read_mem::<i32>((sim + SIM_WHEEL_MAP_OFF + 4 * i as u64) as usize)
                            .unwrap_or(-1);
                    if !(0..nrec).contains(&idx) || (scaled & (1u32 << idx)) != 0 {
                        continue;
                    }
                    let wf = crate::read_mem::<u64>((w + W_FLAGS) as usize).unwrap_or(0);
                    let loaded =
                        crate::read_mem::<f32>((w + W_COMPRESSION) as usize).unwrap_or(0.0) > 0.0;
                    if (wf & WF_DRIVEN) != 0 && loaded {
                        let d_addr = rec_addr(idx) + REC_DRIVE_OFF;
                        let d = unsafe { read_f32_raw(d_addr) };
                        if d.is_finite() && d.abs() > 0.1 {
                            unsafe { write_f32_raw(d_addr, d * cut) };
                            scaled |= 1u32 << idx;
                        }
                    }
                }
            }
        } else if use_thr_hook {
            f32_store(&TCS_CUT_MULT, 1.0);
            TCS_CUT_AT_MS.store(now.max(1), Release);
        }
    }

    // 4. Viscous LSD (4-wheel car, forward gear, no higher-priority assist intervened).
    if lsd_cfg && nw == 4 && !handbrake && !burnout && !(esp_acted || abs_acted || tcs_acted) {
        let gb = PLAYER_GEARBOX.load(Relaxed);
        let eng = PLAYER_ENGINE.load(Relaxed);
        if ptr_ok(gb) && ptr_ok(eng) {
            let engaged = crate::read_mem::<i32>((gb + G_ENGAGED) as usize).unwrap_or(0);
            let rev = crate::read_mem::<i32>((gb + G_REVERSE) as usize).unwrap_or(-1);
            if engaged != rev {
                let thr = crate::read_mem::<f32>((eng + E_THROTTLE) as usize)
                    .unwrap_or(0.0)
                    .abs()
                    .clamp(0.0, 1.0);
                let clutch = crate::read_mem::<f32>((gb + G_CLUTCH) as usize)
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                let mut idx_of = [-1i32; 4];
                let mut w_of = [0u64; 4];
                let mut ok = true;
                for (i, &w) in wheels.iter().enumerate().take(4) {
                    let wf = crate::read_mem::<u64>((w + W_FLAGS) as usize).unwrap_or(0);
                    let bone = crate::read_mem::<i16>((w + W_BONE) as usize).unwrap_or(0);
                    let k = wheel_corner(wf, bone) as usize;
                    let idx =
                        crate::read_mem::<i32>((sim + SIM_WHEEL_MAP_OFF + 4 * i as u64) as usize)
                            .unwrap_or(-1);
                    if k >= 4 || idx_of[k] >= 0 || !(0..nrec).contains(&idx) {
                        ok = false;
                        break;
                    }
                    idx_of[k] = idx;
                    w_of[k] = w;
                }
                if ok {
                    let mut axle_ok = [false; 2];
                    let mut axle_drive = [0.0f32; 2];
                    let mut total = 0.0f32;
                    for a in 0..2 {
                        let (l, r) = (2 * a, 2 * a + 1);
                        let fl = crate::read_mem::<u64>((w_of[l] + W_FLAGS) as usize).unwrap_or(0);
                        let fr = crate::read_mem::<u64>((w_of[r] + W_FLAGS) as usize).unwrap_or(0);
                        axle_ok[a] = idx_of[l] != idx_of[r]
                            && (fl & WF_DRIVEN) != 0
                            && (fr & WF_DRIVEN) != 0;
                        if axle_ok[a] {
                            let dl =
                                unsafe { read_f32_raw(rec_addr(idx_of[l]) + REC_DRIVE_OFF) }.abs();
                            let dr =
                                unsafe { read_f32_raw(rec_addr(idx_of[r]) + REC_DRIVE_OFF) }.abs();
                            axle_drive[a] = dl + dr;
                            total += axle_drive[a];
                        }
                    }
                    let mut moved = false;
                    for a in 0..2 {
                        if !axle_ok[a] || total <= 0.0 {
                            continue;
                        }
                        let (l, r) = (2 * a, 2 * a + 1);
                        let sl = crate::read_mem::<f32>((w_of[l] + W_SPIN) as usize).unwrap_or(0.0);
                        let sr = crate::read_mem::<f32>((w_of[r] + W_SPIN) as usize).unwrap_or(0.0);
                        let bias = if axle_ok[0] && axle_ok[1] {
                            2.0 * axle_drive[a] / total
                        } else {
                            1.0
                        };
                        let fast_k = if sl > sr { l } else { r };
                        let slow_k = fast_k ^ 1;
                        let df_addr = rec_addr(idx_of[fast_k]) + REC_DRIVE_OFF;
                        let ds_addr = rec_addr(idx_of[slow_k]) + REC_DRIVE_OFF;
                        let d_fast = unsafe { read_f32_raw(df_addr) };
                        let d_slow = unsafe { read_f32_raw(ds_addr) };
                        if !d_fast.is_finite() || !d_slow.is_finite() {
                            continue;
                        }
                        if let Some((_slow_r, t)) = compute_lsd_transfer(
                            sl,
                            sr,
                            d_fast,
                            wheel_lock_torque(w_of[slow_k]),
                            bias,
                            thr,
                            clutch,
                        ) {
                            let sgn = d_fast.signum();
                            unsafe {
                                write_f32_raw(df_addr, d_fast - sgn * t);
                                write_f32_raw(ds_addr, d_slow + sgn * t);
                            }
                            moved = true;
                        }
                    }
                    if moved {
                        LSD_LAMP_MS.store(now, Relaxed);
                    }
                }
            }
        }
    }
}

unsafe extern "win64" fn before_throttle(regs_ptr: *mut RegsEx) {
    let regs = unsafe { &*regs_ptr };
    let pair = if PLAYER_DRIVING.load(Acquire) && CFG_PHYS_THROTTLE.load(Relaxed) {
        (regs.rcx, regs.rdx)
    } else {
        (0, 0)
    };
    THR_STACK.with(|s| s.borrow_mut().push(pair));
}

unsafe extern "win64" fn after_throttle(_regs_ptr: *mut RegsEx) {
    let (gb, thr_ptr) = THR_STACK.with(|s| s.borrow_mut().pop()).unwrap_or((0, 0));
    if !ptr_ok(gb) || !ptr_ok(thr_ptr) || !PLAYER_DRIVING.load(Acquire) {
        return;
    }
    if gb != PLAYER_GEARBOX.load(Relaxed) || !CFG_PHYS_THROTTLE.load(Relaxed) {
        return;
    }
    let Some(mut t) = crate::read_mem::<f32>(thr_ptr as usize).filter(|v| v.is_finite()) else {
        return;
    };
    let mut changed = false;
    let now = crate::manual_gearbox::ms();

    // 1. Physics-rate TCS throttle cut from brake pass.
    let tcs_at = TCS_CUT_AT_MS.load(Acquire);
    if tcs_at != 0 && now.saturating_sub(tcs_at) <= 100 {
        let cut = f32_load(&TCS_CUT_MULT).clamp(0.0, 1.0);
        if cut < 0.999 {
            t *= cut;
            changed = true;
        }
    }

    // 2. Launch Control 2-step & traction ramp throttle ceiling.
    let lc_at = LAUNCH_THR_AT_MS.load(Acquire);
    if lc_at != 0 && now.saturating_sub(lc_at) <= FRESH_MS {
        let cap = f32_load(&LAUNCH_THR_CAP).clamp(0.0, 1.0);
        if t.abs() > cap {
            t = t.signum() * cap;
            changed = true;
        }
    }

    // 3. Manual shift upshift torque cut / downshift rev-match blip.
    let sh_at = SHIFT_THR_AT_MS.load(Acquire);
    if sh_at != 0 && now.saturating_sub(sh_at) <= FRESH_MS {
        let ov = f32_load(&SHIFT_THR_OVERRIDE);
        if ov.is_finite() {
            if SHIFT_THR_IS_BLIP.load(Relaxed) {
                if ov > t {
                    t = ov;
                    changed = true;
                }
            } else if t > ov {
                t = ov;
                changed = true;
            }
        }
    }

    if changed {
        unsafe { write_f32_raw(thr_ptr, t.clamp(-1.0, 1.0)) };
    }
}

/// Installs the read-only tyre force, brake-pass assist, and physics-throttle hooks.
pub fn install(base: usize, inst: &mut Install) -> (bool, bool, bool) {
    let tyre_ok = unsafe {
        inst.entry_ex(
            base + RVA_TYRE_FORCE,
            &PROLOGUE_TYRE_FORCE,
            Some(before_tyre_force),
            Some(after_tyre_force),
            None,
        )
    };
    let brake_ok = unsafe {
        inst.entry_ex(
            base + RVA_BRAKE_PASS,
            &PROLOGUE_BRAKE_PASS,
            Some(before_brake_pass),
            Some(after_brake_pass),
            None,
        )
    };
    let thr_ok = unsafe {
        inst.entry_ex(
            base + RVA_THROTTLE,
            &PROLOGUE_THROTTLE,
            Some(before_throttle),
            Some(after_throttle),
            None,
        )
    };
    HOOK_TYRE_OK.store(tyre_ok, Relaxed);
    HOOK_BRAKE_OK.store(brake_ok, Relaxed);
    HOOK_THROTTLE_OK.store(thr_ok, Relaxed);
    (tyre_ok, brake_ok, thr_ok)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_slide_angle_comes_from_sideways_speed_not_a_second_speed_reading() {
        assert_eq!(slide_angle_deg(0.0, 40.0), 0.0, "straight down the highway");
        assert!(
            slide_angle_deg(0.2, 40.0) < 0.5,
            "a little drift is not a slide"
        );
        let real = slide_angle_deg(3.5, 40.0);
        assert!((real - 5.0).abs() < 0.2, "a real slide: {real}");
        assert!(
            (slide_angle_deg(-3.5, 40.0) - real).abs() < 1e-5,
            "either side"
        );
        assert!(
            slide_angle_deg(5.0, -3.0) > 80.0,
            "reversing sideways is a big angle"
        );
        assert_eq!(slide_angle_deg(f32::NAN, 10.0), 0.0);
    }

    use super::*;

    #[test]
    fn wheel_corner_resolves_bones_and_flags() {
        assert_eq!(wheel_corner(WF_LEFT | WF_STEERED, 0x1e), 0); // FL
        assert_eq!(wheel_corner(WF_STEERED, 0x1f), 1); // FR
        assert_eq!(wheel_corner(WF_LEFT | WF_DRIVEN, 0x20), 2); // RL
        assert_eq!(wheel_corner(WF_DRIVEN, 0x21), 3); // RR
    }

    #[test]
    fn lsd_moves_torque_from_spinning_wheel_to_slower_wheel() {
        // Left wheel spinning twice as fast as right -> slow wheel is right (`true`).
        let res = compute_lsd_transfer(40.0, 20.0, 1000.0, 1200.0, 1.0, 1.0, 1.0);
        let (slow_is_right, t) = res.expect("should engage LSD");
        assert!(slow_is_right);
        assert!(t > 100.0 && t <= 1000.0);
        // Equal speeds -> no transfer.
        assert!(compute_lsd_transfer(30.0, 30.0, 1000.0, 1200.0, 1.0, 1.0, 1.0).is_none());
    }

    #[test]
    fn awd_shifts_torque_toward_front_on_rear_spin_or_oversteer() {
        // Rear-biased AWD (0.30 front) with rear wheelspin -> shifts toward 0.50.
        let b = compute_awd_front_bias(0.30, [20.0, 20.0, 26.0, 22.0], 1.0, 0.0, 0.0);
        assert!(b > 0.35 && b <= 0.50, "got {b}");
        // Oversteer 12 deg -> shifts toward 0.50.
        let b_os = compute_awd_front_bias(0.25, [20.0, 20.0, 20.0, 20.0], 0.8, 12.0, 0.0);
        assert!(b_os > 0.30 && b_os <= 0.50, "got {b_os}");
        // Pure RWD (0.0) stays untouched.
        assert_eq!(
            compute_awd_front_bias(0.0, [20.0, 20.0, 30.0, 30.0], 1.0, 15.0, 0.0),
            0.0
        );
    }
}
