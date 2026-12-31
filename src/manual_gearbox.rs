//! Gated manual transmission for GTA VI (build 1.0.2.1), ported from
//! 0xAuro/NativeTransmission (v0.2.1, GPL-3.0-or-later, with fixes taken from up to v0.9.1: marked
//! `NativeTransmission v0.9.1` where they are) building on
//! MonolithBI/Eq-Transmission-control and jackonick/Manual-6 (`b81bb19`),
//! adapted to Villain-FPV's cross-platform PengVIn (.so) and Windows (.dll) host.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pengvin_mod::{Install, RegsEx};

use crate::config::{Config, InputMode, SpeedoUnits};
use crate::drivecam::veh_controls;
use crate::drivetrain::{
    CruiseState, ExhaustPopMode, ExhaustPopState, JakeBrakeMode, JakeBrakeState, KbSoftThrottle,
    LaunchControlState, LaunchMode, PadSoftThrottle, PadSoftThrottleMode, SmartWearInput,
    SmartWearState,
};
use crate::wheel;

const UPDATE: usize = 0x0519_9c60;
/// `push r15; push r14; push r13; push r12`.
const UPDATE_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
const SPEED_RVA: usize = 0x9e2_a960;

const RATIOS: u64 = 0x28;
const DRIVE_STATE: u64 = 0x50;
const ENGAGED: u64 = 0xc4;
const WANTED: u64 = 0xcc;
const GEARS: u64 = 0xd4;
const HIGHEST: u64 = 0xd8;
const LOWEST: u64 = 0xdc;
const REVERSE: u64 = 0xe4;
const FIRST: u64 = 0xe8;
/// Shift timer the game clears when it sets `ENGAGED`/`WANTED` itself (+0x519b3d6).
const SHIFT_TIMER: u64 = 0xec;
/// Shift progress (f32, 0 = not shifting), reset with a rejected game-requested gear.
const SHIFT_PROGRESS: u64 = 0x70;
const DRIVE_NONE: i32 = 3;

const TAP_MS: u64 = 250;
const TOGETHER_MS: u64 = 150;
const PULSE_MS: u64 = 60;
const CRUISE_TAP_HOLD_MS: u64 = 220;
const CRUISE_DOUBLE_TAP_MS: u64 = 300;
const VIEW_OPEN_MS: u64 = 300;
const PARK_HOLD_MS: u64 = 1200;
const NEEDED: u32 = 20;
const PLAYER_FRESH_MS: u64 = 300;

const STOPPED_SPEED_MS: f32 = 0.5;
const REVERSE_LIGHT_LT: f32 = 2048.0 / 32767.0;
const REVERSE_LIGHT_BRAKE_LT: f32 = 1024.0 / 32767.0;
const CLUTCH_COAST_RT: f32 = 1500.0 / 32767.0;
const BRAKE_CANCEL_NORM: f32 = 200.0 / 32767.0;

const CREEP_FIRST_MS: f32 = 2.2;
const CREEP_SECOND_MS: f32 = 1.8;
const CREEP_REVERSE_MS: f32 = 1.8;
const CREEP_MAX_TRIGGER: f32 = 5200.0 / 32767.0;
const CREEP_ABS_MAX_TRIGGER: f32 = 8000.0 / 32767.0;
const STALL_HOLD_SEC: f32 = 0.6;

const ENGINE_DAMAGE_FLOOR: f32 = 0.10;
#[cfg(test)]
const REDLINE_DAMAGE_SHARE: f32 = 0.94;
#[cfg(test)]
const REDLINE_GRACE_SEC: f32 = 2.5;
#[cfg(test)]
const REDLINE_BASE_PER_SEC: f32 = 0.004;
const MONEY_SHIFT_BASE: f32 = 0.010;
const REFUSED_SHIFT_DMG: f32 = 0.002;
const REVERSE_SHIFT_DAMAGE_SPEED_MS: f32 = 2.2;
const REVERSE_SLAM_BASE: f32 = 0.006;

/// Driver gear sentinel for Park (`P`).
pub const GEAR_PARK: i8 = -2;
/// Driver gear sentinel for Reverse (`R`).
pub const GEAR_REVERSE: i8 = -1;

/// GameInput pad button bitmask (shared by PengVIn and LARP/VODKA).
pub mod pad {
    #[allow(dead_code)]
    pub const MENU: u32 = 0x1;
    pub const VIEW: u32 = 0x2;
    pub const A: u32 = 0x4;
    pub const B: u32 = 0x8;
    pub const X: u32 = 0x10;
    pub const Y: u32 = 0x20;
    pub const UP: u32 = 0x40;
    pub const DOWN: u32 = 0x80;
    pub const LEFT: u32 = 0x100;
    pub const RIGHT: u32 = 0x200;
    pub const LB: u32 = 0x400;
    pub const RB: u32 = 0x800;
    pub const LS: u32 = 0x1000;
    pub const RS: u32 = 0x2000;

    pub fn named(name: &str) -> Option<u32> {
        Some(match name.trim().to_ascii_uppercase().as_str() {
            "A" | "CROSS" => A,
            "B" | "CIRCLE" => B,
            "X" | "SQUARE" => X,
            "Y" | "TRIANGLE" => Y,
            "UP" => UP,
            "DOWN" => DOWN,
            "LEFT" => LEFT,
            "RIGHT" => RIGHT,
            "LB" | "L1" => LB,
            "RB" | "R1" => RB,
            "LS" | "L3" => LS,
            "RS" | "R3" => RS,
            "VIEW" | "CREATE" | "SHARE" | "TOUCHPAD" => VIEW,
            _ => return None,
        })
    }
}

/// Output of `filter_pad` (buttons + potentially routed triggers and sticks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PadOut {
    pub buttons: u32,
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub left_x: f32,
    pub left_y: f32,
    pub right_x: f32,
    pub right_y: f32,
}

/// Snapshot published to the speedometer overlay.
#[derive(Clone, Copy, Debug)]
pub struct GearboxShown {
    /// `-2` = Park (`P`), `-1` = Reverse (`R`), `0` = Neutral (`N`), `1..` = forward gear.
    pub gear: i8,
    pub manual: bool,
    pub rpm: u32,
    pub redline_rpm: u32,
    pub refused: bool,
    pub stalled: bool,
}

// Live configuration atomics
static ENABLED: AtomicBool = AtomicBool::new(true);
static MANUAL: AtomicBool = AtomicBool::new(false);
static INPUT_MODE: AtomicI8 = AtomicI8::new(0); // 0=Auto, 1=Gamepad, 2=Keyboard
static KEY_UP: AtomicU32 = AtomicU32::new(pad::B);
static KEY_DOWN: AtomicU32 = AtomicU32::new(pad::X);
static KEY_CLUTCH: AtomicU32 = AtomicU32::new(pad::LB);
static KEY_HANDS_OFF: AtomicU32 = AtomicU32::new(pad::DOWN);
static KEY_HUD_CYCLE: AtomicU32 = AtomicU32::new(pad::B);
static KEY_MENU_BTN: AtomicU32 = AtomicU32::new(pad::RB);
static KEY_REPAIR_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_CLEAR_WANTED_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_VISOR_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_HAZARDS_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_WINDOWS_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_FUEL_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_REGISTER_VEH_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_SIG_LEFT_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_SIG_RIGHT_BTN: AtomicU32 = AtomicU32::new(0);
static KEY_CRUISE_BTN: AtomicU32 = AtomicU32::new(0);

static KB_UP: AtomicU32 = AtomicU32::new(crate::config::key::LBRACKET as u32);
static KB_DOWN: AtomicU32 = AtomicU32::new(crate::config::key::RBRACKET as u32);
static KB_CLUTCH: AtomicU32 = AtomicU32::new(crate::config::key::MINUS as u32);
static KB_TOGGLE: AtomicU32 = AtomicU32::new(crate::config::key::EQUALS as u32);
static KB_HUD_CYCLE: AtomicU32 = AtomicU32::new(b'0' as u32);
static KB_PARK: AtomicU32 = AtomicU32::new(b'P' as u32);
static KB_REPAIR: AtomicU32 = AtomicU32::new(0);
static KB_CLEAR_WANTED: AtomicU32 = AtomicU32::new(0);
static KB_SIG_LEFT: AtomicU32 = AtomicU32::new(0xBC);
static KB_SIG_RIGHT: AtomicU32 = AtomicU32::new(0xBE);
static KB_CRUISE: AtomicU32 = AtomicU32::new(b'K' as u32);
static KB_CRUISE_UP: AtomicU32 = AtomicU32::new(0x6B);
static KB_CRUISE_DOWN: AtomicU32 = AtomicU32::new(0x6D);

static LAUNCH_MODE: AtomicI8 = AtomicI8::new(0);
static EXHAUST_POP_MODE: AtomicI8 = AtomicI8::new(0);
static JAKE_MODE: AtomicI8 = AtomicI8::new(0);
static JAKE_STRENGTH_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static KB_SOFT_THROTTLE_ON: AtomicBool = AtomicBool::new(false);
static KB_SOFT_CAP_CFG_BITS: AtomicU32 = AtomicU32::new(0.45f32.to_bits());
static PAD_SOFT_MODE: AtomicI8 = AtomicI8::new(0);
static PAD_SOFT_CAP_CFG_BITS: AtomicU32 = AtomicU32::new(0.45f32.to_bits());
static SPEEDO_METRIC: AtomicBool = AtomicBool::new(false);

static OVER_REV_BITS: AtomicU32 = AtomicU32::new(1.15f32.to_bits());
static IDLE_CREEP: AtomicBool = AtomicBool::new(true);
static CREEP_STRENGTH_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static SHIFT_THROTTLE_CUT: AtomicBool = AtomicBool::new(true);
static SHIFT_THROTTLE_CUT_MS: AtomicU32 = AtomicU32::new(120);
static AUTO_CLUTCH_WHEN_ARMED: AtomicBool = AtomicBool::new(true);
static ENGINE_DAMAGE: AtomicBool = AtomicBool::new(true);
static ENGINE_DAMAGE_SCALE_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static STALL_ENGINE: AtomicBool = AtomicBool::new(false);
static BRAKE_REVERSES: AtomicBool = AtomicBool::new(false);

// Cross-thread runtime state
static PENDING: AtomicI32 = AtomicI32::new(0);
/// H-shifter target gear override (`i8::MIN` = none, `-1` = R, `0` = N, `1..=6` = forward gear).
static H_GEAR_TARGET: AtomicI8 = AtomicI8::new(i8::MIN);
static WHEEL_CLUTCH_HELD: AtomicBool = AtomicBool::new(false);
static PARK_REQ: AtomicBool = AtomicBool::new(false);
static PARK_TOGGLE_REQ: AtomicBool = AtomicBool::new(false);
static PARKED: AtomicBool = AtomicBool::new(false);
static IN_REVERSE: AtomicBool = AtomicBool::new(false);
static IS_DRIVER: AtomicBool = AtomicBool::new(true);
static IS_MOTORCYCLE: AtomicBool = AtomicBool::new(false);
static SIG_LEFT_REQ: AtomicBool = AtomicBool::new(false);
static SIG_RIGHT_REQ: AtomicBool = AtomicBool::new(false);
static SIG_LEFT_ON: AtomicBool = AtomicBool::new(false);
static SIG_RIGHT_ON: AtomicBool = AtomicBool::new(false);
static CRUISE_TOGGLE_REQ: AtomicBool = AtomicBool::new(false);
static CRUISE_STEP_REQ: AtomicI32 = AtomicI32::new(0);
static CRUISE_TARGET_MPS_BITS: AtomicU32 = AtomicU32::new(0);
static LAUNCH_STAGED: AtomicBool = AtomicBool::new(false);
static LAUNCH_ACTIVE: AtomicBool = AtomicBool::new(false);
static LAUNCH_CAP_BITS: AtomicU32 = AtomicU32::new(f32::NAN.to_bits());
static JAKE_ACTIVE: AtomicBool = AtomicBool::new(false);
static KB_SOFT_CAP_BITS: AtomicU32 = AtomicU32::new(f32::NAN.to_bits());
static SOFT_THROTTLE_BADGE: AtomicBool = AtomicBool::new(false);
static CURRENT_TOP_GEAR: AtomicI32 = AtomicI32::new(6);
static LAST_THROTTLE_BITS: AtomicU32 = AtomicU32::new(0);
static HANDBRAKE_HELD: AtomicBool = AtomicBool::new(false);
/// The game selected reverse by itself under a held brake while our gear is a forward one. The
/// brake then stays a brake at any speed until it is released.
static FALSE_REVERSE: AtomicBool = AtomicBool::new(false);
static STALLED: AtomicBool = AtomicBool::new(false);
static TRIGGERS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
static ROAD_SPEED_BITS: AtomicU32 = AtomicU32::new(0);
static CREEP_TARGET_BITS: AtomicU32 = AtomicU32::new(0);
static CREEP_TORQUE_BITS: AtomicU32 = AtomicU32::new(0);
static THROTTLE_CUT_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

static PLAYER: AtomicU64 = AtomicU64::new(0);
static PLAYER_SEEN: AtomicU64 = AtomicU64::new(0);
/// Gearbox of the player's vehicle as read from its transmission component (`0` = none).
static ECS_GEARBOX: AtomicU64 = AtomicU64::new(0);
/// Last `ECS_GEARBOX` the gearbox update was really called with. Only then is it trusted.
static ECS_GEARBOX_SEEN: AtomicU64 = AtomicU64::new(0);
static PLAYER_CONFIRMED: AtomicBool = AtomicBool::new(false);
static CONFIRM_HITS: AtomicU32 = AtomicU32::new(0);
static PLAYER_RESET_SEQ: AtomicU32 = AtomicU32::new(0);
static SEEN_RESET_SEQ: AtomicU32 = AtomicU32::new(0);
static PROBE_SEEN_MS: AtomicU64 = AtomicU64::new(0);
static WAS_PAUSED: AtomicBool = AtomicBool::new(false);

static HELD: AtomicI32 = AtomicI32::new(-1);
static LAST_ENGAGED: AtomicI32 = AtomicI32::new(-1);
static NOTED: AtomicU64 = AtomicU64::new(0);
static REFUSED_AT: AtomicU64 = AtomicU64::new(0);
static CLUTCH: AtomicBool = AtomicBool::new(false);
static CLUTCH_HELD: AtomicBool = AtomicBool::new(false);
static KB_CLUTCH_HELD: AtomicBool = AtomicBool::new(false);
/// The in-game phone is out, so shift and clutch buttons belong to it.
static PHONE_OPEN: AtomicBool = AtomicBool::new(false);

pub fn phone_open() -> bool {
    PHONE_OPEN.load(Relaxed)
}

// Vehicle probe state written by main_thread_tick
/// `-1` = Unknown, `0` = No (on foot), `1` = Yes (any vehicle: car, bike, boat, heli, plane).
static IN_ANY_VEH: AtomicI8 = AtomicI8::new(-1);
/// `-1` = Unknown, `0` = No (on foot or non-land vehicle), `1` = Yes (land geared vehicle).
static IN_LAND_VEH: AtomicI8 = AtomicI8::new(-1);
static PED_ARMED: AtomicBool = AtomicBool::new(false);
static ENGINE_RUNNING: AtomicBool = AtomicBool::new(true);
static VEH_ENGINE_WAS_ON: AtomicBool = AtomicBool::new(false);
static CURRENT_GEAR: AtomicI32 = AtomicI32::new(0);
static CURRENT_RPM_BITS: AtomicU32 = AtomicU32::new(0);
static CURRENT_TOP_RPM_BITS: AtomicU32 = AtomicU32::new(0);
static PENDING_SHIFT_DAMAGE_MHP: AtomicU32 = AtomicU32::new(0);

static SHOWN: Mutex<Option<(GearboxShown, u64)>> = Mutex::new(None);
/// Per-gearbox saved original `DRIVE_STATE` values (before writing `DRIVE_NONE`).
/// Bounded so multiple vehicles (e.g. provisional Park or Finder switches) never clobber
/// each other's original drivetrain state and leave a vehicle stuck in neutral (`DRIVE_NONE`).
const MAX_DRIVE_SAVED: usize = 64;
static DRIVE_SAVED: Mutex<Vec<(u64, i32)>> = Mutex::new(Vec::new());

fn take_saved_drive_state(gb: u64) -> Option<i32> {
    let mut list = DRIVE_SAVED.lock().unwrap_or_else(PoisonError::into_inner);
    let pos = list.iter().position(|&(saved_gb, _)| saved_gb == gb)?;
    Some(list.swap_remove(pos).1)
}

fn save_drive_state(gb: u64, own: i32) -> bool {
    if !(0..=4).contains(&own) || own == DRIVE_NONE {
        return false;
    }
    let mut list = DRIVE_SAVED.lock().unwrap_or_else(PoisonError::into_inner);
    if list.iter().any(|&(saved_gb, _)| saved_gb == gb) {
        return true;
    }
    if list.len() >= MAX_DRIVE_SAVED {
        return false;
    }
    list.push((gb, own));
    true
}
static FINDER: Mutex<Finder> = Mutex::new(Finder {
    candidates: Vec::new(),
    player: 0,
});
static PAD: Mutex<PadSide> = Mutex::new(PadSide::new());
static KB_SIDE: Mutex<KeyboardSide> = Mutex::new(KeyboardSide::new());
static PROBE: Mutex<ProbeState> = Mutex::new(ProbeState::new());
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// What `before_update` changed on a gearbox, undone by `after_update`.
#[derive(Clone, Copy)]
struct Pinned {
    gb: u64,
    highest: i32,
    lowest: i32,
    pin: (i32, i32),
    engaged: i32,
    wanted: i32,
    in_rev: bool,
    is_parked: bool,
    stopped_brake_decouple: bool,
}

thread_local! {
    static UNDER_WAY: RefCell<Vec<Option<Pinned>>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn ms() -> u64 {
    START.elapsed().as_millis() as u64
}

fn f32_load(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Relaxed))
}

fn f32_store(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Relaxed);
}

/// Live driving assist status for the speedometer HUD.
#[derive(Clone, Copy, Debug, Default)]
pub struct AssistHud {
    pub signal_left: bool,
    pub signal_right: bool,
    pub cruise_mps: Option<f32>,
    pub launch_staged: bool,
    pub launch_active: bool,
    pub jake_active: bool,
    pub soft_throttle: bool,
}

pub fn assist_hud() -> AssistHud {
    let cm = f32_load(&CRUISE_TARGET_MPS_BITS);
    AssistHud {
        signal_left: SIG_LEFT_ON.load(Relaxed),
        signal_right: SIG_RIGHT_ON.load(Relaxed),
        cruise_mps: (cm.is_finite() && cm > 1.0).then_some(cm),
        launch_staged: LAUNCH_STAGED.load(Relaxed),
        launch_active: LAUNCH_ACTIVE.load(Relaxed),
        jake_active: JAKE_ACTIVE.load(Relaxed),
        soft_throttle: SOFT_THROTTLE_BADGE.load(Relaxed),
    }
}

pub fn apply_config(cfg: &Config, initial: bool) {
    ENABLED.store(cfg.manual_enabled, Relaxed);
    INPUT_MODE.store(
        match cfg.manual_input {
            InputMode::Auto => 0,
            InputMode::Gamepad => 1,
            InputMode::Keyboard => 2,
        },
        Relaxed,
    );
    KEY_UP.store(cfg.manual_up, Relaxed);
    KEY_DOWN.store(cfg.manual_down, Relaxed);
    KEY_CLUTCH.store(cfg.manual_clutch, Relaxed);
    KEY_HANDS_OFF.store(cfg.manual_hands_off, Relaxed);
    KEY_HUD_CYCLE.store(cfg.manual_hud_cycle, Relaxed);
    KEY_MENU_BTN.store(cfg.menu_button, Relaxed);
    KEY_REPAIR_BTN.store(cfg.repair_button, Relaxed);
    KEY_CLEAR_WANTED_BTN.store(cfg.clear_wanted_button, Relaxed);
    KEY_VISOR_BTN.store(cfg.visor_button, Relaxed);
    KEY_HAZARDS_BTN.store(cfg.hazards_button, Relaxed);
    KEY_WINDOWS_BTN.store(cfg.windows_button, Relaxed);
    KEY_FUEL_BTN.store(cfg.fuel_button, Relaxed);
    KEY_REGISTER_VEH_BTN.store(cfg.register_vehicle_button, Relaxed);
    KEY_SIG_LEFT_BTN.store(cfg.signal_left_button, Relaxed);
    KEY_SIG_RIGHT_BTN.store(cfg.signal_right_button, Relaxed);
    KEY_CRUISE_BTN.store(cfg.cruise_button, Relaxed);

    KB_UP.store(u32::from(cfg.manual_key_up), Relaxed);
    KB_DOWN.store(u32::from(cfg.manual_key_down), Relaxed);
    KB_CLUTCH.store(u32::from(cfg.manual_key_clutch), Relaxed);
    KB_TOGGLE.store(u32::from(cfg.manual_key_toggle), Relaxed);
    KB_HUD_CYCLE.store(u32::from(cfg.manual_key_hud_cycle), Relaxed);
    KB_PARK.store(u32::from(cfg.manual_key_park), Relaxed);
    KB_REPAIR.store(u32::from(cfg.repair_key), Relaxed);
    KB_CLEAR_WANTED.store(u32::from(cfg.clear_wanted_key), Relaxed);
    KB_SIG_LEFT.store(u32::from(cfg.signal_left_key), Relaxed);
    KB_SIG_RIGHT.store(u32::from(cfg.signal_right_key), Relaxed);
    KB_CRUISE.store(u32::from(cfg.cruise_key), Relaxed);
    KB_CRUISE_UP.store(u32::from(cfg.cruise_up_key), Relaxed);
    KB_CRUISE_DOWN.store(u32::from(cfg.cruise_down_key), Relaxed);

    LAUNCH_MODE.store(
        match cfg.launch_control {
            LaunchMode::Off => 0,
            LaunchMode::Comfort => 1,
            LaunchMode::Sport => 2,
            LaunchMode::Aggressive => 3,
        },
        Relaxed,
    );
    EXHAUST_POP_MODE.store(
        match cfg.exhaust_pops {
            ExhaustPopMode::Off => 0,
            ExhaustPopMode::Subtle => 1,
            ExhaustPopMode::Sport => 2,
            ExhaustPopMode::Loud => 3,
        },
        Relaxed,
    );
    JAKE_MODE.store(
        match cfg.jake_brake {
            JakeBrakeMode::Off => 0,
            JakeBrakeMode::Trucks => 1,
            JakeBrakeMode::All => 2,
        },
        Relaxed,
    );
    f32_store(&JAKE_STRENGTH_BITS, cfg.jake_brake_strength);
    KB_SOFT_THROTTLE_ON.store(cfg.kb_soft_throttle, Relaxed);
    f32_store(&KB_SOFT_CAP_CFG_BITS, cfg.kb_soft_throttle_cap);
    PAD_SOFT_MODE.store(
        match cfg.pad_soft_throttle {
            PadSoftThrottleMode::Off => 0,
            PadSoftThrottleMode::Curve => 1,
            PadSoftThrottleMode::Cap => 2,
        },
        Relaxed,
    );
    f32_store(&PAD_SOFT_CAP_CFG_BITS, cfg.pad_soft_throttle_cap);
    SPEEDO_METRIC.store(cfg.speedometer == SpeedoUnits::Kmh, Relaxed);

    f32_store(&OVER_REV_BITS, cfg.manual_over_rev_limit);
    IDLE_CREEP.store(cfg.manual_idle_creep, Relaxed);
    f32_store(&CREEP_STRENGTH_BITS, cfg.manual_creep_strength);
    SHIFT_THROTTLE_CUT.store(cfg.manual_shift_throttle_cut, Relaxed);
    SHIFT_THROTTLE_CUT_MS.store(cfg.manual_shift_throttle_cut_ms, Relaxed);
    AUTO_CLUTCH_WHEN_ARMED.store(cfg.manual_auto_clutch_when_armed, Relaxed);
    ENGINE_DAMAGE.store(cfg.manual_engine_damage, Relaxed);
    f32_store(&ENGINE_DAMAGE_SCALE_BITS, cfg.manual_engine_damage_scale);
    STALL_ENGINE.store(cfg.manual_stall_engine, Relaxed);
    BRAKE_REVERSES.store(cfg.manual_brake_reverses, Relaxed);

    if initial {
        MANUAL.store(cfg.manual_enabled && cfg.manual_start_on, Relaxed);
    } else if !cfg.manual_enabled {
        MANUAL.store(false, Relaxed);
        HELD.store(-1, Relaxed);
        LAST_ENGAGED.store(-1, Relaxed);
        PENDING.store(0, Relaxed);
        PARKED.store(false, Relaxed);
        PARK_REQ.store(false, Relaxed);
        IN_REVERSE.store(false, Relaxed);
        FALSE_REVERSE.store(false, Relaxed);
        STALLED.store(false, Relaxed);
        CLUTCH.store(false, Relaxed);
        CLUTCH_HELD.store(false, Relaxed);
        KB_CLUTCH_HELD.store(false, Relaxed);
    }
}

pub fn is_manual() -> bool {
    MANUAL.load(Relaxed)
}

pub fn set_manual(on: bool) {
    if !ENABLED.load(Relaxed) {
        return;
    }
    if MANUAL.load(Relaxed) != on {
        toggle_manual_mode();
    }
}

fn toggle_manual_mode() {
    let next = !MANUAL.load(Relaxed);
    let in_veh = IN_LAND_VEH.load(Relaxed) == 1;
    let park_off_engine = next
        && in_veh
        && !ENGINE_RUNNING.load(Relaxed)
        && !VEH_ENGINE_WAS_ON.load(Relaxed)
        && !STALLED.load(Relaxed);
    MANUAL.store(next, Relaxed);
    HELD.store(-1, Relaxed);
    LAST_ENGAGED.store(-1, Relaxed);
    CLUTCH.store(false, Relaxed);
    IN_REVERSE.store(false, Relaxed);
    FALSE_REVERSE.store(false, Relaxed);
    PARKED.store(park_off_engine, Relaxed);
    if park_off_engine {
        CURRENT_GEAR.store(i32::from(GEAR_PARK), Relaxed);
    }
    PARK_REQ.store(false, Relaxed);
    STALLED.store(false, Relaxed);
    PENDING_SHIFT_DAMAGE_MHP.store(0, Relaxed);
    PENDING.store(0, Relaxed);
    crate::log(&format!(
        "transmission: switched {}",
        if next { "MANUAL" } else { "AUTO" }
    ));
}

fn on_exit_vehicle() {
    let is_manual = MANUAL.load(Relaxed);
    PLAYER.store(0, Relaxed);
    PLAYER_SEEN.store(0, Relaxed);
    PLAYER_CONFIRMED.store(false, Relaxed);
    CONFIRM_HITS.store(0, Relaxed);
    PLAYER_RESET_SEQ.fetch_add(1, Relaxed);
    HELD.store(-1, Relaxed);
    LAST_ENGAGED.store(-1, Relaxed);
    IN_REVERSE.store(false, Relaxed);
    FALSE_REVERSE.store(false, Relaxed);
    PARKED.store(is_manual, Relaxed);
    CURRENT_GEAR.store(if is_manual { i32::from(GEAR_PARK) } else { 0 }, Relaxed);
    f32_store(&CURRENT_RPM_BITS, 0.0);
    PARK_REQ.store(false, Relaxed);
    PARK_TOGGLE_REQ.store(false, Relaxed);
    H_GEAR_TARGET.store(i8::MIN, Relaxed);
    CLUTCH.store(false, Relaxed);
    CLUTCH_HELD.store(false, Relaxed);
    KB_CLUTCH_HELD.store(false, Relaxed);
    WHEEL_CLUTCH_HELD.store(false, Relaxed);
    VEH_ENGINE_WAS_ON.store(false, Relaxed);
    STALLED.store(false, Relaxed);
    PENDING.store(0, Relaxed);
    PENDING_SHIFT_DAMAGE_MHP.store(0, Relaxed);
    IS_DRIVER.store(true, Relaxed);
    IS_MOTORCYCLE.store(false, Relaxed);
    SIG_LEFT_ON.store(false, Relaxed);
    SIG_RIGHT_ON.store(false, Relaxed);
    f32_store(&CRUISE_TARGET_MPS_BITS, 0.0);
    LAUNCH_STAGED.store(false, Relaxed);
    LAUNCH_ACTIVE.store(false, Relaxed);
    f32_store(&LAUNCH_CAP_BITS, f32::NAN);
    JAKE_ACTIVE.store(false, Relaxed);
    f32_store(&KB_SOFT_CAP_BITS, f32::NAN);
    SOFT_THROTTLE_BADGE.store(false, Relaxed);
    if let Ok(mut slot) = SHOWN.lock() {
        *slot = None;
    }
}

pub fn brake_held() -> bool {
    f32_load(&TRIGGERS[0]) > 0.1
}

/// True when the latest vehicle probe confirmed the player is NOT in a land geared vehicle
/// (e.g. on foot, boat, helicopter, or plane).
pub fn non_land_vehicle() -> bool {
    IN_LAND_VEH.load(Relaxed) == 0
}

pub fn gearbox_shown() -> Option<GearboxShown> {
    let now = ms();
    if IN_LAND_VEH.load(Relaxed) == 0 {
        return None;
    }
    let guard = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((shown, at)) = *guard
        && now.saturating_sub(at) <= 500
    {
        return Some(GearboxShown {
            refused: refused_lately(),
            stalled: STALLED.load(Relaxed),
            ..shown
        });
    }
    drop(guard);
    // Seated in a turned-off / auto-parked land vehicle in manual mode: still display P.
    if IN_LAND_VEH.load(Relaxed) == 1 && MANUAL.load(Relaxed) && PARKED.load(Relaxed) {
        return Some(GearboxShown {
            gear: GEAR_PARK,
            manual: true,
            rpm: 0,
            redline_rpm: f32_load(&CURRENT_TOP_RPM_BITS).max(0.0) as u32,
            refused: false,
            stalled: STALLED.load(Relaxed),
        });
    }
    None
}

fn refused_lately() -> bool {
    let at = REFUSED_AT.load(Relaxed);
    at != 0 && ms().saturating_sub(at) < 600
}

fn in_vehicle() -> Option<bool> {
    match IN_LAND_VEH.load(Relaxed) {
        1 => Some(true),
        0 => Some(false),
        _ => crate::drivecam::player_in_vehicle(),
    }
}

fn in_any_vehicle() -> bool {
    match IN_ANY_VEH.load(Relaxed) {
        1 => true,
        0 => false,
        _ => crate::drivecam::player_in_vehicle().unwrap_or_else(driving),
    }
}

fn probe_fresh(now: u64) -> bool {
    let seen = PROBE_SEEN_MS.load(Relaxed);
    seen != 0 && now.saturating_sub(seen) < 250
}

fn driving() -> bool {
    in_vehicle() != Some(false)
        && PLAYER.load(Relaxed) != 0
        && ms().saturating_sub(PLAYER_SEEN.load(Relaxed)) < PLAYER_FRESH_MS
}

fn pad_shifts_enabled() -> bool {
    ENABLED.load(Relaxed) && INPUT_MODE.load(Relaxed) != 2
}

fn kb_shifts_enabled() -> bool {
    ENABLED.load(Relaxed) && INPUT_MODE.load(Relaxed) != 1
}

// ---- Pure driving feel & trigger routing math (unit-tested) ------------------

#[allow(clippy::too_many_arguments)]
pub fn compute_creep_trigger(
    enabled: bool,
    clutch: bool,
    raw_lt: f32,
    road_speed_ms: f32,
    target_ms: f32,
    torque_scale: f32,
    parked: bool,
    strength: f32,
) -> f32 {
    if !enabled
        || parked
        || clutch
        || raw_lt > BRAKE_CANCEL_NORM
        || !target_ms.is_finite()
        || target_ms <= 0.0
        || road_speed_ms >= target_ms
    {
        return 0.0;
    }
    let deficit = (target_ms - road_speed_ms.max(0.0)) / target_ms;
    let scale = torque_scale.clamp(0.0, 1.0);
    let mult = strength.clamp(0.2, 2.0);
    (CREEP_MAX_TRIGGER * deficit * scale * mult).clamp(0.0, CREEP_ABS_MAX_TRIGGER)
}

/// `(brake, gas)` for the driver's current gear. LT brakes and RT is the gas, except in reverse
/// with `manual_brake_reverses`, where they swap.
fn pedals(lt: f32, rt: f32, in_reverse: bool, brake_reverses: bool) -> (f32, f32) {
    if in_reverse && brake_reverses {
        (rt, lt)
    } else {
        (lt, rt)
    }
}

/// `manual_brake_reverses`: whether the held brake asks to change direction at a standstill.
fn brake_changes_direction(brake: f32, gas: f32, road_speed_ms: f32, clutch: bool) -> bool {
    !clutch && road_speed_ms <= STOPPED_SPEED_MS && brake > 0.1 && gas < 0.05
}

#[allow(clippy::too_many_arguments)]
pub fn route_manual_triggers(
    raw_lt: f32,
    raw_rt: f32,
    in_reverse: bool,
    road_speed_ms: f32,
    creep_trigger: f32,
    parked: bool,
    clutch: bool,
    false_reverse: bool,
) -> (f32, f32) {
    let raw_lt = raw_lt.clamp(0.0, 1.0);
    let raw_rt = raw_rt.clamp(0.0, 1.0);
    let stopped = road_speed_ms <= STOPPED_SPEED_MS;
    let braking = raw_lt > BRAKE_CANCEL_NORM;
    if parked {
        // Suppress LT so the game never reverses; pass RT so engine revs freely.
        return (0.0, raw_rt);
    }
    if in_reverse {
        let light_floor = if braking {
            REVERSE_LIGHT_BRAKE_LT
        } else {
            REVERSE_LIGHT_LT
        };
        let idle_floor = if !braking && creep_trigger > light_floor {
            creep_trigger
        } else {
            light_floor
        };
        let rev_lt = raw_rt.max(idle_floor);
        if stopped {
            return (rev_lt, 0.0);
        }
        return (if raw_lt > 0.0 { 0.0 } else { rev_lt }, raw_lt);
    }
    let coast_floor = if clutch && !braking {
        CLUTCH_COAST_RT
    } else {
        0.0
    };
    let floor_rt = creep_trigger.max(coast_floor);
    let fwd_rt = if braking {
        raw_rt
    } else {
        raw_rt.max(floor_rt)
    };
    // The game treats LT as reverse gas once it has selected reverse, so keep it away then too.
    let game_lt = if stopped || (false_reverse && braking) {
        0.0
    } else {
        raw_lt
    };
    (game_lt, fwd_rt)
}

#[cfg(test)]
pub fn compute_redline_damage_hp(
    enabled: bool,
    scale: f32,
    rpm: f32,
    top_rpm: f32,
    dt_sec: f32,
    redline_timer_sec: &mut f32,
) -> f32 {
    if !enabled
        || !scale.is_finite()
        || scale <= 0.0
        || !top_rpm.is_finite()
        || top_rpm <= 0.0
        || !dt_sec.is_finite()
        || dt_sec <= 0.0
    {
        *redline_timer_sec = 0.0;
        return 0.0;
    }
    let share = rpm / top_rpm;
    if share < REDLINE_DAMAGE_SHARE {
        *redline_timer_sec = (*redline_timer_sec - dt_sec * 2.0).max(0.0);
        return 0.0;
    }
    *redline_timer_sec += dt_sec;
    if *redline_timer_sec <= REDLINE_GRACE_SEC {
        return 0.0;
    }
    let over_intensity = if share > 1.0 { 1.5 } else { 1.0 };
    REDLINE_BASE_PER_SEC * scale * over_intensity * dt_sec
}

pub fn compute_reverse_slam_damage_hp(enabled: bool, scale: f32, road_speed_ms: f32) -> f32 {
    if !enabled
        || !scale.is_finite()
        || scale <= 0.0
        || road_speed_ms <= REVERSE_SHIFT_DAMAGE_SPEED_MS
    {
        return 0.0;
    }
    let mult = ((road_speed_ms - REVERSE_SHIFT_DAMAGE_SPEED_MS) / 8.0 + 0.5).clamp(0.5, 3.0);
    REVERSE_SLAM_BASE * mult * scale
}

pub fn apply_engine_damage_floor(current_hp: f32, damage_hp: f32) -> f32 {
    if !damage_hp.is_finite() || damage_hp <= 0.0 || current_hp <= ENGINE_DAMAGE_FLOOR {
        return current_hp;
    }
    (current_hp - damage_hp).max(ENGINE_DAMAGE_FLOOR)
}

// ---- Pad input state machine -------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Key {
    Up,
    Deciding(Instant),
    Shift(Instant),
    Passed,
    Switch,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum CruiseTap {
    Idle,
    FirstDown(Instant),
    WaitSecond(Instant),
    SwallowSecond,
    Passed,
}

#[derive(Clone, Copy, Debug)]
struct DoubleTapState {
    mask: u32,
    state: CruiseTap,
    pulse_until: Option<Instant>,
}

impl DoubleTapState {
    const fn new() -> Self {
        Self {
            mask: 0,
            state: CruiseTap::Idle,
            pulse_until: None,
        }
    }

    fn reset(&mut self) {
        self.state = CruiseTap::Idle;
        self.pulse_until = None;
    }

    /// Tracks double-tap on `mask` (`pad::B` in Auto, `pad::LS` in Manual).
    /// Returns `(fired_toggle, suppress_live, pulse_now)`.
    fn step(&mut self, mask: u32, down: bool, active: bool, now: Instant) -> (bool, bool, bool) {
        if !active || mask == 0 {
            self.mask = mask;
            self.reset();
            return (false, false, false);
        }
        if self.mask != mask {
            self.mask = mask;
            self.reset();
        }
        let hold_lim = Duration::from_millis(CRUISE_TAP_HOLD_MS);
        let gap_lim = Duration::from_millis(CRUISE_DOUBLE_TAP_MS);
        let pulse_dur = Duration::from_millis(PULSE_MS);

        let mut fired = false;
        self.state = match (down, self.state) {
            (true, CruiseTap::Idle) => CruiseTap::FirstDown(now),
            (false, CruiseTap::Idle) => CruiseTap::Idle,
            (true, CruiseTap::FirstDown(t)) => {
                if now.duration_since(t) >= hold_lim {
                    CruiseTap::Passed
                } else {
                    CruiseTap::FirstDown(t)
                }
            }
            (false, CruiseTap::FirstDown(t)) => {
                if now.duration_since(t) < hold_lim {
                    CruiseTap::WaitSecond(now)
                } else {
                    CruiseTap::Idle
                }
            }
            (true, CruiseTap::WaitSecond(t)) => {
                if now.duration_since(t) <= gap_lim {
                    fired = true;
                    self.pulse_until = None;
                    CruiseTap::SwallowSecond
                } else {
                    CruiseTap::FirstDown(now)
                }
            }
            (false, CruiseTap::WaitSecond(t)) => {
                if now.duration_since(t) > gap_lim {
                    self.pulse_until = Some(now + pulse_dur);
                    CruiseTap::Idle
                } else {
                    CruiseTap::WaitSecond(t)
                }
            }
            (true, CruiseTap::SwallowSecond) => CruiseTap::SwallowSecond,
            (false, CruiseTap::SwallowSecond) => CruiseTap::Idle,
            (true, CruiseTap::Passed) => CruiseTap::Passed,
            (false, CruiseTap::Passed) => CruiseTap::Idle,
        };

        let suppress = matches!(
            self.state,
            CruiseTap::FirstDown(_) | CruiseTap::WaitSecond(_) | CruiseTap::SwallowSecond
        );
        let pulse_now = match self.pulse_until {
            Some(until) if now < until => true,
            Some(_) => {
                self.pulse_until = None;
                false
            }
            None => false,
        };
        (fired, suppress, pulse_now)
    }
}

struct PadSide {
    keys: [Key; 2],
    pulse: [Option<Instant>; 2],
    down_hold_since: Option<Instant>,
    down_park_fired: bool,
    hands_off_since: Option<Instant>,
    hud_was_down: bool,
    hud_ours: bool,
    menu_was_down: bool,
    menu_ours: bool,
    repair_was_down: bool,
    repair_ours: bool,
    clear_wanted_was_down: bool,
    clear_wanted_ours: bool,
    visor_was_down: bool,
    visor_ours: bool,
    /// Hazards, windows, fuel, left signal, right signal, cruise, register vehicle.
    extra_was_down: [bool; 7],
    extra_ours: [bool; 7],
    cruise_tap: DoubleTapState,
    pad_soft: PadSoftThrottle,
}

impl PadSide {
    const fn new() -> Self {
        Self {
            keys: [Key::Up, Key::Up],
            pulse: [None, None],
            down_hold_since: None,
            down_park_fired: false,
            hands_off_since: None,
            hud_was_down: false,
            hud_ours: false,
            menu_was_down: false,
            menu_ours: false,
            repair_was_down: false,
            repair_ours: false,
            clear_wanted_was_down: false,
            clear_wanted_ours: false,
            visor_was_down: false,
            visor_ours: false,
            extra_was_down: [false; 7],
            extra_ours: [false; 7],
            cruise_tap: DoubleTapState::new(),
            pad_soft: PadSoftThrottle::new(),
        }
    }
}

struct StepOut {
    buttons: u32,
    shift: i32,
    park: bool,
    toggled: bool,
    hud_cycled: bool,
    menu_toggled: bool,
    repair_triggered: bool,
    clear_wanted_triggered: bool,
    visor_toggled: bool,
    /// Hazards, windows, fuel, left signal, right signal, cruise, register vehicle.
    extra: [bool; 7],
}

#[allow(clippy::too_many_arguments)]
fn step(
    side: &mut PadSide,
    buttons: u32,
    now: Instant,
    active: bool,
    in_car: bool,
    manual: bool,
    shift_enabled: bool,
    clutch_bypass: bool,
    keys: (u32, u32),
    hands_off_mask: u32,
    hud_cycle_mask: u32,
    menu_btn_mask: u32,
    repair_btn_mask: u32,
    clear_wanted_btn_mask: u32,
    visor_btn_mask: u32,
    extra_masks: [u32; 7],
    can_open_menu: bool,
) -> StepOut {
    let masks = [keys.0, keys.1];
    let mut out = buttons;
    let mut shift = 0;
    let mut park = false;
    let mut toggled = false;
    let mut hud_cycled = false;
    let mut menu_toggled = false;
    let mut repair_triggered = false;
    let mut clear_wanted_triggered = false;
    let mut visor_toggled = false;
    let mut extra = [false; 7];

    let hands_off = hands_off_mask != 0 && (buttons & hands_off_mask != 0);
    if hands_off {
        side.hands_off_since.get_or_insert(now);
    } else {
        side.hands_off_since = None;
    }

    let tap = Duration::from_millis(TAP_MS);
    let together = Duration::from_millis(TOGETHER_MS);
    let pulse = Duration::from_millis(PULSE_MS);
    let park_hold = Duration::from_millis(PARK_HOLD_MS);
    let view_open = side
        .hands_off_since
        .is_some_and(|t| now.duration_since(t) >= Duration::from_millis(VIEW_OPEN_MS));

    // Hold hands_off (DOWN) + press menu_btn (RB) toggles live settings overlay anywhere in play.
    let menu_down = menu_btn_mask != 0 && (buttons & menu_btn_mask != 0);
    if side.menu_ours {
        side.menu_ours = menu_down;
    } else if menu_down && !side.menu_was_down && hands_off && can_open_menu {
        side.menu_ours = true;
        menu_toggled = true;
    }
    side.menu_was_down = menu_down;
    if side.menu_ours {
        out &= !menu_btn_mask;
    }

    // Hold hands_off (DOWN) >= 300ms in a vehicle + press hud_cycle (B) cycles speedometer layout.
    let hud_down = hud_cycle_mask != 0 && (buttons & hud_cycle_mask != 0);
    if side.hud_ours {
        side.hud_ours = hud_down;
    } else if hud_down && !side.hud_was_down && view_open && in_car && can_open_menu {
        side.hud_ours = true;
        hud_cycled = true;
    }
    side.hud_was_down = hud_down;
    if side.hud_ours {
        out &= !hud_cycle_mask;
    }

    // Hold hands_off (DOWN) in a vehicle + press repair_btn triggers vehicle repair (latched).
    let repair_down = repair_btn_mask != 0 && (buttons & repair_btn_mask != 0);
    if side.repair_ours {
        side.repair_ours = repair_down;
    } else if repair_down && !side.repair_was_down && hands_off && in_car && can_open_menu {
        side.repair_ours = true;
        repair_triggered = true;
    }
    side.repair_was_down = repair_down;
    if side.repair_ours {
        out &= !repair_btn_mask;
    }

    // Hold hands_off (DOWN) + press clear_wanted_btn triggers full wanted/heat wipe anywhere in play.
    let cw_down = clear_wanted_btn_mask != 0 && (buttons & clear_wanted_btn_mask != 0);
    if side.clear_wanted_ours {
        side.clear_wanted_ours = cw_down;
    } else if cw_down && !side.clear_wanted_was_down && hands_off && can_open_menu {
        side.clear_wanted_ours = true;
        clear_wanted_triggered = true;
    }
    side.clear_wanted_was_down = cw_down;
    if side.clear_wanted_ours {
        out &= !clear_wanted_btn_mask;
    }

    // Hold hands_off (DOWN) in a vehicle + press visor_btn flips the seat sunvisor (latched).
    let visor_down = visor_btn_mask != 0 && (buttons & visor_btn_mask != 0);
    if side.visor_ours {
        side.visor_ours = visor_down;
    } else if visor_down && !side.visor_was_down && hands_off && in_car && can_open_menu {
        side.visor_ours = true;
        visor_toggled = true;
    }
    side.visor_was_down = visor_down;
    if side.visor_ours {
        out &= !visor_btn_mask;
    }

    // Hold hands_off (DOWN) in a vehicle + press the hazards / windows button (latched).
    for (i, mask) in extra_masks.into_iter().enumerate() {
        let down = buttons & mask != 0;
        if side.extra_ours[i] {
            side.extra_ours[i] = down;
        } else if down && !side.extra_was_down[i] && hands_off && in_car && can_open_menu {
            side.extra_ours[i] = true;
            extra[i] = true;
        }
        side.extra_was_down[i] = down;
        if side.extra_ours[i] {
            out &= !mask;
        }
    }

    // Holding D-Pad Up in a vehicle opens passenger and NPC dialogue prompts: the game gets the
    // face buttons then, so X/B/A/Y answer the conversation instead of shifting (unless Up itself
    // is a shift or clutch button). NativeTransmission v0.9.1.
    let talk_hold =
        buttons & pad::UP != 0 && (masks[0] | masks[1] | KEY_CLUTCH.load(Relaxed)) & pad::UP == 0;

    if !shift_enabled || !active || hands_off || talk_hold {
        for i in 0..2 {
            side.keys[i] = if masks[i] != 0 && buttons & masks[i] != 0 {
                Key::Passed
            } else {
                Key::Up
            };
            side.pulse[i] = None;
        }
        side.down_hold_since = None;
        side.down_park_fired = false;
        // Double-tap B still toggles Cruise Control in Auto mode even if manual shifting is disabled.
        let dt_active = active && !hands_off && !side.hud_ours;
        let dt_mask = if manual { pad::LS } else { pad::B };
        let (dt_fired, dt_suppress, dt_pulse) =
            side.cruise_tap
                .step(dt_mask, (buttons & dt_mask) != 0, dt_active, now);
        if dt_fired {
            extra[5] = true;
        }
        if dt_suppress {
            out &= !dt_mask;
        } else if dt_pulse {
            out |= dt_mask;
        }
        return StepOut {
            buttons: out,
            shift: 0,
            park: false,
            toggled: false,
            hud_cycled,
            menu_toggled,
            repair_triggered,
            clear_wanted_triggered,
            visor_toggled,
            extra,
        };
    }

    for i in 0..2 {
        if masks[i] != 0 && buttons & masks[i] != 0 && side.keys[i] == Key::Up {
            side.keys[i] = Key::Deciding(now);
        }
    }
    if let (Key::Deciding(a), Key::Deciding(b)) = (side.keys[0], side.keys[1])
        && (a.max(b) - a.min(b)) <= together
    {
        side.keys = [Key::Switch, Key::Switch];
        toggled = true;
    }

    // In manual mode (unless bypassed while armed), shift buttons belong exclusively to the
    // gearbox so holds never leak to the game (door hit, headlight toggles, etc.).
    let suppress_shift = manual && !clutch_bypass;
    // Double-tap Cruise Control: B/Circle x2 in Auto, LS/L3 (left stick click) x2 in Manual.
    let dt_mask = if manual { pad::LS } else { pad::B };
    let dt_owns_b = !manual && dt_mask == pad::B;
    let dt_blocked = toggled
        || matches!(side.keys[0], Key::Switch)
        || matches!(side.keys[1], Key::Switch)
        || side.hud_ours
        || (!manual && masks[1] != 0 && (buttons & masks[1]) != 0);
    let (dt_fired, dt_suppress, dt_pulse) = side.cruise_tap.step(
        dt_mask,
        (buttons & dt_mask) != 0,
        active && !hands_off && !dt_blocked,
        now,
    );
    if dt_fired {
        extra[5] = true;
    }

    for (i, dir) in [(0, 1), (1, -1)] {
        let down = masks[i] != 0 && buttons & masks[i] != 0;
        side.keys[i] = match (down, side.keys[i]) {
            (true, Key::Deciding(t)) if now.duration_since(t) >= together => {
                if suppress_shift {
                    Key::Shift(t)
                } else {
                    Key::Passed
                }
            }
            (true, Key::Shift(_)) if !suppress_shift => Key::Passed,
            (true, k) => k,
            (false, Key::Deciding(_)) => {
                if suppress_shift {
                    shift += dir;
                } else if !(dt_owns_b && masks[i] == pad::B) {
                    side.pulse[i] = Some(now + pulse);
                }
                Key::Up
            }
            (false, Key::Shift(t)) => {
                if suppress_shift && now.duration_since(t) < tap {
                    shift += dir;
                }
                Key::Up
            }
            (false, _) => Key::Up,
        };
        if down && side.keys[i] != Key::Passed {
            out &= !masks[i];
        }
        match side.pulse[i] {
            Some(until) if now < until => out |= masks[i],
            Some(_) => side.pulse[i] = None,
            None => {}
        }
    }
    if dt_suppress {
        out &= !dt_mask;
    } else if dt_pulse {
        out |= dt_mask;
    }

    // Holding shift-down alone in manual mode for 1.2s engages Park (P).
    let down_only = masks[1] != 0
        && (buttons & masks[1] != 0)
        && (masks[0] == 0 || (buttons & masks[0] == 0))
        && !matches!(side.keys[1], Key::Switch | Key::Passed)
        && suppress_shift
        && !toggled;
    if down_only {
        let since = *side.down_hold_since.get_or_insert(now);
        if !side.down_park_fired && now.duration_since(since) >= park_hold {
            side.down_park_fired = true;
            park = true;
        }
    } else {
        side.down_hold_since = None;
        side.down_park_fired = false;
    }

    StepOut {
        buttons: out,
        shift,
        park,
        toggled,
        hud_cycled,
        menu_toggled,
        repair_triggered,
        clear_wanted_triggered,
        visor_toggled,
        extra,
    }
}

/// The pad as the title should see it: gearbox, camera and menu handling, then the on-foot aim assist.
#[allow(clippy::too_many_arguments)]
pub fn filter_pad(
    buttons: u32,
    left_trigger: f32,
    right_trigger: f32,
    left_x: f32,
    left_y: f32,
    right_x: f32,
    right_y: f32,
    now: Instant,
) -> PadOut {
    let mut out = filter_pad_gearbox(
        buttons,
        left_trigger,
        right_trigger,
        left_x,
        left_y,
        right_x,
        right_y,
        now,
    );
    crate::ads_assist::on_pad(&mut out, now);
    out
}

/// Whether the local player is known to be on foot (not in any vehicle).
pub fn on_foot() -> bool {
    in_vehicle() == Some(false)
}

#[allow(clippy::too_many_arguments)]
fn filter_pad_gearbox(
    buttons: u32,
    left_trigger: f32,
    right_trigger: f32,
    left_x: f32,
    left_y: f32,
    right_x: f32,
    right_y: f32,
    now: Instant,
) -> PadOut {
    let menu = crate::shop::open() || !crate::drivecam::unpaused();
    if menu {
        crate::overlay_menu::close_if_open();
    }

    // If the Register Vehicle "No Garage Space" dialog is open, intercept pad navigation cleanly.
    if crate::register_vehicle::filter_pad(buttons) {
        f32_store(&TRIGGERS[0], 0.0);
        f32_store(&TRIGGERS[1], 0.0);
        return PadOut {
            buttons: buttons & pad::MENU,
            left_trigger: 0.0,
            right_trigger: 0.0,
            left_x: 0.0,
            left_y: 0.0,
            right_x: 0.0,
            right_y: 0.0,
        };
    }

    // If our settings overlay is open, let it handle navigation buttons / mirror aim without
    // leaking triggers or sticks to the game (Right Stick stays free only in Mirror Aim Mode).
    if crate::overlay_menu::is_open() {
        f32_store(&TRIGGERS[0], 0.0);
        f32_store(&TRIGGERS[1], 0.0);
        let (filtered_buttons, out_lx, out_ly) = crate::overlay_menu::filter_pad(
            buttons,
            left_x,
            left_y,
            (left_trigger, right_trigger),
            now,
        );
        let (out_rx, out_ry) = if crate::overlay_menu::is_aiming() {
            (right_x, right_y)
        } else {
            (0.0, 0.0)
        };
        return PadOut {
            buttons: filtered_buttons,
            left_trigger: 0.0,
            right_trigger: 0.0,
            left_x: out_lx,
            left_y: out_ly,
            right_x: out_rx,
            right_y: out_ry,
        };
    }

    // Drivecam View long press still runs on every pad path.
    let buttons = crate::drivecam::filter_view(buttons, pad::VIEW, now);

    // Steering wheel & pedals takeover when seated as driver in a land vehicle.
    let pad_moved = left_x.abs() > 0.25 || left_trigger > 0.12 || right_trigger > 0.12;
    let wh = wheel::consume_drive_out(pad_moved, now);
    let in_car_opt = in_vehicle();
    let is_driver = IS_DRIVER.load(Relaxed);
    let wheel_driving = wh.active && is_driver && in_car_opt == Some(true) && !menu;

    let mut eff_lt = left_trigger;
    let mut eff_rt = right_trigger;
    let mut eff_lx = left_x;
    if wheel_driving {
        eff_lx = wh.steer;
        eff_lt = wh.brake;
        eff_rt = wh.gas;
        if wh.signal_left_edge {
            SIG_LEFT_REQ.store(true, Relaxed);
        }
        if wh.signal_right_edge {
            SIG_RIGHT_REQ.store(true, Relaxed);
        }
        if wh.hazards_edge {
            crate::mirrors::request_hazards();
        }
        if wh.cruise_edge {
            CRUISE_TOGGLE_REQ.store(true, Relaxed);
        }
        if wh.paddle_delta != 0 {
            if !MANUAL.load(Relaxed) && ENABLED.load(Relaxed) {
                toggle_manual_mode();
            }
            PENDING.fetch_add(wh.paddle_delta, Relaxed);
        }
        if let Some(h) = wh.h_gear {
            if !MANUAL.load(Relaxed) && ENABLED.load(Relaxed) {
                toggle_manual_mode();
            }
            H_GEAR_TARGET.store(h, Relaxed);
        } else {
            H_GEAR_TARGET.store(i8::MIN, Relaxed);
        }
        WHEEL_CLUTCH_HELD.store(wh.clutch_disengaged, Relaxed);
    } else {
        H_GEAR_TARGET.store(i8::MIN, Relaxed);
        WHEEL_CLUTCH_HELD.store(false, Relaxed);
    }

    // Xbox / Gamepad Soft Throttle (applies in both Automatic and Manual modes when driving on pad).
    let mut soft_badge = f32_load(&KB_SOFT_CAP_BITS).is_finite();
    if !wheel_driving && is_driver && in_car_opt == Some(true) && !menu {
        let pad_mode = match PAD_SOFT_MODE.load(Relaxed) {
            1 => PadSoftThrottleMode::Curve,
            2 => PadSoftThrottleMode::Cap,
            _ => PadSoftThrottleMode::Off,
        };
        if pad_mode != PadSoftThrottleMode::Off {
            let cap = f32_load(&PAD_SOFT_CAP_CFG_BITS);
            let mut side = PAD.lock().unwrap_or_else(PoisonError::into_inner);
            let shaped = side.pad_soft.shape(pad_mode, eff_rt, cap, now);
            drop(side);
            if eff_rt > 0.05 && (eff_rt - shaped).abs() > 0.01 {
                soft_badge = true;
            }
            eff_rt = shaped;
        }
    }
    SOFT_THROTTLE_BADGE.store(soft_badge, Relaxed);

    f32_store(&TRIGGERS[0], eff_lt.clamp(0.0, 1.0));
    f32_store(&TRIGGERS[1], eff_rt.clamp(0.0, 1.0));
    HANDBRAKE_HELD.store(
        (buttons & pad::A != 0) || (wheel_driving && wh.handbrake > 0.3),
        Relaxed,
    );

    let is_driving = driving();
    let now_u64 = ms();
    let live_in_car = in_car_opt == Some(true) && !menu && (probe_fresh(now_u64) || is_driving);
    let in_car = in_car_opt.unwrap_or(is_driving);
    let in_any_veh = in_any_vehicle();
    let clutch_bypass = AUTO_CLUTCH_WHEN_ARMED.load(Relaxed) && PED_ARMED.load(Relaxed);
    let phone = PHONE_OPEN.load(Relaxed);

    let keys = (KEY_UP.load(Relaxed), KEY_DOWN.load(Relaxed));
    let hands_off_mask = KEY_HANDS_OFF.load(Relaxed);
    let hud_cycle_mask = KEY_HUD_CYCLE.load(Relaxed);
    let menu_btn_mask = KEY_MENU_BTN.load(Relaxed);
    let repair_btn_mask = KEY_REPAIR_BTN.load(Relaxed);
    let clear_wanted_btn_mask = KEY_CLEAR_WANTED_BTN.load(Relaxed);
    let visor_btn_mask = KEY_VISOR_BTN.load(Relaxed);
    let shift_enabled = pad_shifts_enabled() && is_driver;

    let mut side = PAD.lock().unwrap_or_else(PoisonError::into_inner);
    let so = step(
        &mut side,
        buttons,
        now,
        (is_driving || live_in_car) && !menu && !phone && is_driver,
        in_any_veh,
        MANUAL.load(Relaxed),
        shift_enabled,
        clutch_bypass,
        keys,
        hands_off_mask,
        hud_cycle_mask,
        menu_btn_mask,
        repair_btn_mask,
        clear_wanted_btn_mask,
        visor_btn_mask,
        [
            KEY_HAZARDS_BTN.load(Relaxed),
            KEY_WINDOWS_BTN.load(Relaxed),
            KEY_FUEL_BTN.load(Relaxed),
            KEY_SIG_LEFT_BTN.load(Relaxed),
            KEY_SIG_RIGHT_BTN.load(Relaxed),
            KEY_CRUISE_BTN.load(Relaxed),
            KEY_REGISTER_VEH_BTN.load(Relaxed),
        ],
        !menu,
    );
    drop(side);

    if so.menu_toggled {
        crate::overlay_menu::toggle();
    }
    if so.hud_cycled {
        crate::speedometer::cycle_layout();
    }
    if so.repair_triggered {
        crate::fov::queue_repair_vehicle();
    }
    if so.clear_wanted_triggered {
        crate::fov::queue_clear_wanted();
    }
    if so.visor_toggled {
        crate::mirrors::toggle_seat_visor();
    }
    if so.extra[0] {
        crate::mirrors::request_hazards();
    }
    if so.extra[1] {
        crate::mirrors::request_windows();
    }
    if so.extra[2] {
        crate::fuel::request_fill();
    }
    if so.extra[3] && is_driver {
        SIG_LEFT_REQ.store(true, Relaxed);
    }
    if so.extra[4] && is_driver {
        SIG_RIGHT_REQ.store(true, Relaxed);
    }
    if so.extra[6] {
        crate::register_vehicle::queue_register();
    }
    if so.extra[5] && is_driver {
        CRUISE_TOGGLE_REQ.store(true, Relaxed);
    }

    let mut out_buttons = so.buttons;
    if wheel_driving {
        if wh.handbrake > 0.3 {
            out_buttons |= pad::A;
        }
        if wh.horn_held {
            out_buttons |= pad::LS;
        }
        if wh.look_back_held {
            out_buttons |= pad::RS;
        }
    }
    let hands_off = hands_off_mask != 0 && (buttons & hands_off_mask != 0);

    if shift_enabled {
        let clutch_key = KEY_CLUTCH.load(Relaxed);
        let down = clutch_key != 0 && (buttons & clutch_key != 0);
        let ours = clutch_key != 0
            && MANUAL.load(Relaxed)
            && in_car
            && !hands_off
            && !(buttons & pad::UP != 0 && clutch_key & pad::UP == 0)
            && !clutch_bypass
            && !phone
            && (!menu || (down && CLUTCH_HELD.load(Relaxed)));
        let pad_clutch = ours && down;
        CLUTCH_HELD.store(pad_clutch, Relaxed);
        CLUTCH.store(
            pad_clutch || KB_CLUTCH_HELD.load(Relaxed) || WHEEL_CLUTCH_HELD.load(Relaxed),
            Relaxed,
        );
        if ours {
            out_buttons &= !clutch_key;
        }
    } else {
        CLUTCH_HELD.store(false, Relaxed);
        CLUTCH.store(
            KB_CLUTCH_HELD.load(Relaxed) || WHEEL_CLUTCH_HELD.load(Relaxed),
            Relaxed,
        );
    }

    if so.toggled {
        toggle_manual_mode();
    }
    if so.park {
        PARK_REQ.store(true, Relaxed);
    }
    if so.shift != 0 {
        PENDING.fetch_add(so.shift, Relaxed);
    }

    // While parked in manual mode (unpaused, seated, hands-off not held), also hold the game's
    // native handbrake button (A / Cross) so revving never creeps forward.
    if ENABLED.load(Relaxed)
        && MANUAL.load(Relaxed)
        && PARKED.load(Relaxed)
        && is_driver
        && in_car
        && !menu
        && !phone
        && !hands_off
    {
        out_buttons |= pad::A;
    }

    // Route triggers in manual mode: dedicated RT gas (fwd + rev), LT brake (all gears),
    // ratio idle creep, clutch coast nudge, Park revving, and motorcycle native foot-reverse.
    let mut out_lt = eff_lt;
    let mut out_rt = eff_rt;
    let is_bike = IS_MOTORCYCLE.load(Relaxed);
    if ENABLED.load(Relaxed)
        && MANUAL.load(Relaxed)
        && is_driver
        && (is_driving || live_in_car)
        && in_car_opt != Some(false)
        && !menu
    {
        let in_rev = !is_bike && IN_REVERSE.load(Relaxed);
        let parked = PARKED.load(Relaxed);
        let stalled = STALLED.load(Relaxed);
        let clutch_held = CLUTCH.load(Relaxed);
        let speed = f32_load(&ROAD_SPEED_BITS);
        let (brake, gas) = pedals(eff_lt, eff_rt, in_rev, BRAKE_REVERSES.load(Relaxed));
        let creep = compute_creep_trigger(
            IDLE_CREEP.load(Relaxed) && !stalled && !is_bike,
            clutch_held,
            brake,
            speed,
            f32_load(&CREEP_TARGET_BITS),
            f32_load(&CREEP_TORQUE_BITS),
            parked,
            f32_load(&CREEP_STRENGTH_BITS),
        );
        let (mut lt, rt) = route_manual_triggers(
            brake,
            gas,
            in_rev,
            speed,
            creep,
            parked,
            clutch_held,
            FALSE_REVERSE.load(Relaxed),
        );
        // Motorcycles have no reverse gear: let LT pass through while stopped so GTA VI's
        // native foot-walk-backwards animation works smoothly.
        if is_bike && !parked {
            lt = brake;
        }
        out_lt = lt;
        out_rt = rt;
    }

    // Apply Launch Control throttle override on gamepad/wheel triggers too.
    let lc_cap = f32_load(&LAUNCH_CAP_BITS);
    if lc_cap.is_finite() && is_driver && !menu {
        out_rt = out_rt.min(lc_cap.clamp(0.0, 1.0));
    }

    PadOut {
        buttons: out_buttons,
        left_trigger: out_lt,
        right_trigger: out_rt,
        left_x: eff_lx,
        left_y,
        right_x,
        right_y,
    }
}

// ---- Keyboard shifting state machine (GameInput, cross-platform) -------------

struct KeyboardSide {
    last_up: bool,
    last_down: bool,
    last_toggle: bool,
    last_hud: bool,
    last_park: bool,
    last_repair: bool,
    last_clear_wanted: bool,
    last_sig_l: bool,
    last_sig_r: bool,
    last_cruise: bool,
    last_cruise_up: bool,
    last_cruise_down: bool,
    down_hold_since: Option<Instant>,
    down_park_fired: bool,
    kb_soft: KbSoftThrottle,
}

impl KeyboardSide {
    const fn new() -> Self {
        Self {
            last_up: false,
            last_down: false,
            last_toggle: false,
            last_hud: false,
            last_park: false,
            last_repair: false,
            last_clear_wanted: false,
            last_sig_l: false,
            last_sig_r: false,
            last_cruise: false,
            last_cruise_up: false,
            last_cruise_down: false,
            down_hold_since: None,
            down_park_fired: false,
            kb_soft: KbSoftThrottle::new(),
        }
    }
}

/// True when PengVIn's `on_captures` should consume `vk` for transmission or vehicle hotkeys.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn captures_key(vk: u8) -> bool {
    if vk == 0 {
        return false;
    }
    let menu = crate::shop::open() || !crate::drivecam::unpaused();
    if menu {
        return false;
    }
    if vk == KB_CLEAR_WANTED.load(Relaxed) as u8 {
        return true;
    }
    let in_any_veh = in_any_vehicle();
    if in_any_veh && (vk == KB_HUD_CYCLE.load(Relaxed) as u8 || vk == KB_REPAIR.load(Relaxed) as u8)
    {
        return true;
    }
    let is_driver = IS_DRIVER.load(Relaxed);
    let in_car = in_vehicle().unwrap_or_else(driving);
    if in_any_veh
        && is_driver
        && !PHONE_OPEN.load(Relaxed)
        && (vk == KB_SIG_LEFT.load(Relaxed) as u8
            || vk == KB_SIG_RIGHT.load(Relaxed) as u8
            || vk == KB_CRUISE.load(Relaxed) as u8
            || (f32_load(&CRUISE_TARGET_MPS_BITS) > 1.0
                && (vk == KB_CRUISE_UP.load(Relaxed) as u8
                    || vk == KB_CRUISE_DOWN.load(Relaxed) as u8)))
    {
        return true;
    }
    if !in_car || !is_driver || !kb_shifts_enabled() {
        return false;
    }
    if vk == KB_TOGGLE.load(Relaxed) as u8 {
        return true;
    }
    MANUAL.load(Relaxed)
        && (vk == KB_UP.load(Relaxed) as u8
            || vk == KB_DOWN.load(Relaxed) as u8
            || vk == KB_CLUTCH.load(Relaxed) as u8
            || vk == KB_PARK.load(Relaxed) as u8)
}

/// Processes transmission, turn signals, cruise control, soft throttle, and quick-repair keyboard
/// bindings. Returns the set of virtual keys to strip from the game on this reading.
pub fn filter_keyboard(held_vks: &[u8], modifier_held: bool, now: Instant) -> [u8; 12] {
    let mut strip = [0u8; 12];
    let mut strip_n = 0usize;
    let mut push_strip = |vk: u8| {
        if vk != 0 && strip_n < strip.len() {
            strip[strip_n] = vk;
            strip_n += 1;
        }
    };

    let menu = crate::shop::open() || !crate::drivecam::unpaused();
    let has = |vk: u8| !modifier_held && vk != 0 && held_vks.contains(&vk);

    let vk_up = KB_UP.load(Relaxed) as u8;
    let vk_down = KB_DOWN.load(Relaxed) as u8;
    let vk_clutch = KB_CLUTCH.load(Relaxed) as u8;
    let vk_toggle = KB_TOGGLE.load(Relaxed) as u8;
    let vk_hud = KB_HUD_CYCLE.load(Relaxed) as u8;
    let vk_park = KB_PARK.load(Relaxed) as u8;
    let vk_repair = KB_REPAIR.load(Relaxed) as u8;
    let vk_clear_wanted = KB_CLEAR_WANTED.load(Relaxed) as u8;
    let vk_sig_l = KB_SIG_LEFT.load(Relaxed) as u8;
    let vk_sig_r = KB_SIG_RIGHT.load(Relaxed) as u8;
    let vk_cruise = KB_CRUISE.load(Relaxed) as u8;
    let vk_cruise_up = KB_CRUISE_UP.load(Relaxed) as u8;
    let vk_cruise_down = KB_CRUISE_DOWN.load(Relaxed) as u8;

    let up_now = has(vk_up);
    let down_now = has(vk_down);
    let clutch_now = has(vk_clutch);
    let toggle_now = has(vk_toggle);
    let hud_now = has(vk_hud);
    let park_now = has(vk_park);
    let repair_now = has(vk_repair);
    let clear_wanted_now = has(vk_clear_wanted);
    let sig_l_now = has(vk_sig_l);
    let sig_r_now = has(vk_sig_r);
    let cruise_now = has(vk_cruise);
    let cruise_up_now = has(vk_cruise_up);
    let cruise_down_now = has(vk_cruise_down);
    let w_now = has(b'W');
    let s_now = has(b'S');
    let space_now = has(0x20);

    let in_car_opt = in_vehicle();
    let is_driver = IS_DRIVER.load(Relaxed);
    let is_driving = driving();
    let now_u64 = ms();
    let live_in_car = in_car_opt == Some(true) && !menu && (probe_fresh(now_u64) || is_driving);
    let in_car = in_car_opt.unwrap_or(is_driving) && !menu && is_driver;
    let in_any_veh = in_any_vehicle() && !menu;
    let phone = PHONE_OPEN.load(Relaxed);
    let active = (is_driving || live_in_car) && !menu && !phone && is_driver;
    let manual = MANUAL.load(Relaxed);

    if in_car && !phone {
        if space_now {
            HANDBRAKE_HELD.store(true, Relaxed);
        }
        if s_now {
            // Ensure keyboard brake cancels cruise control immediately.
            f32_store(&TRIGGERS[0], f32_load(&TRIGGERS[0]).max(0.5));
        }
    }

    let mut kb = KB_SIDE.lock().unwrap_or_else(PoisonError::into_inner);
    let up_edge = up_now && !kb.last_up;
    let down_edge = down_now && !kb.last_down;
    let toggle_edge = toggle_now && !kb.last_toggle;
    let hud_edge = hud_now && !kb.last_hud;
    let park_edge = park_now && !kb.last_park;
    let repair_edge = repair_now && !kb.last_repair;
    let clear_wanted_edge = clear_wanted_now && !kb.last_clear_wanted;
    let sig_l_edge = sig_l_now && !kb.last_sig_l;
    let sig_r_edge = sig_r_now && !kb.last_sig_r;
    let cruise_edge = cruise_now && !kb.last_cruise;
    let cruise_up_edge = cruise_up_now && !kb.last_cruise_up;
    let cruise_down_edge = cruise_down_now && !kb.last_cruise_down;
    kb.last_up = up_now;
    kb.last_down = down_now;
    kb.last_toggle = toggle_now;
    kb.last_hud = hud_now;
    kb.last_park = park_now;
    kb.last_repair = repair_now;
    kb.last_clear_wanted = clear_wanted_now;
    kb.last_sig_l = sig_l_now;
    kb.last_sig_r = sig_r_now;
    kb.last_cruise = cruise_now;
    kb.last_cruise_up = cruise_up_now;
    kb.last_cruise_down = cruise_down_now;

    // Keyboard Soft Throttle: single W hold caps throttle; double-tap W unlocks 100%.
    let kb_soft_cap = if in_car && !phone {
        kb.kb_soft.step(
            KB_SOFT_THROTTLE_ON.load(Relaxed),
            w_now,
            f32_load(&KB_SOFT_CAP_CFG_BITS),
            now,
        )
    } else {
        kb.kb_soft.reset();
        None
    };
    f32_store(&KB_SOFT_CAP_BITS, kb_soft_cap.unwrap_or(f32::NAN));
    if kb_soft_cap.is_some() {
        SOFT_THROTTLE_BADGE.store(true, Relaxed);
    }

    if clear_wanted_edge && !menu {
        crate::fov::queue_clear_wanted();
    }
    if clear_wanted_now && !menu {
        push_strip(vk_clear_wanted);
    }

    if repair_edge && in_any_veh {
        crate::fov::queue_repair_vehicle();
    }
    if repair_now && in_any_veh {
        push_strip(vk_repair);
    }

    if hud_edge && in_any_veh {
        crate::speedometer::cycle_layout();
    }
    if hud_now && in_any_veh {
        push_strip(vk_hud);
    }

    // Turn signals & Cruise Control (work in both Auto and Manual modes for the driver).
    if in_any_veh && is_driver && !phone {
        if sig_l_edge {
            SIG_LEFT_REQ.store(true, Relaxed);
        }
        if sig_l_now {
            push_strip(vk_sig_l);
        }
        if sig_r_edge {
            SIG_RIGHT_REQ.store(true, Relaxed);
        }
        if sig_r_now {
            push_strip(vk_sig_r);
        }
        if cruise_edge {
            CRUISE_TOGGLE_REQ.store(true, Relaxed);
        }
        if cruise_now {
            push_strip(vk_cruise);
        }
        if f32_load(&CRUISE_TARGET_MPS_BITS) > 1.0 {
            if cruise_up_edge {
                CRUISE_STEP_REQ.fetch_add(1, Relaxed);
            }
            if cruise_down_edge {
                CRUISE_STEP_REQ.fetch_sub(1, Relaxed);
            }
            if cruise_up_now {
                push_strip(vk_cruise_up);
            }
            if cruise_down_now {
                push_strip(vk_cruise_down);
            }
        }
    }

    if !kb_shifts_enabled() {
        kb.down_hold_since = None;
        kb.down_park_fired = false;
        KB_CLUTCH_HELD.store(false, Relaxed);
        return strip;
    }

    if active && toggle_edge {
        toggle_manual_mode();
    }
    if active && toggle_now {
        push_strip(vk_toggle);
    }

    if active && manual {
        if up_edge {
            PENDING.fetch_add(1, Relaxed);
        }
        if down_edge {
            PENDING.fetch_sub(1, Relaxed);
        }
        if park_edge {
            PARK_TOGGLE_REQ.store(true, Relaxed);
        }
        if up_now {
            push_strip(vk_up);
        }
        if down_now {
            push_strip(vk_down);
        }
        if park_now {
            push_strip(vk_park);
        }
        if down_now && !up_now {
            let since = *kb.down_hold_since.get_or_insert(now);
            if !kb.down_park_fired
                && now.duration_since(since) >= Duration::from_millis(PARK_HOLD_MS)
            {
                kb.down_park_fired = true;
                PARK_REQ.store(true, Relaxed);
            }
        } else {
            kb.down_hold_since = None;
            kb.down_park_fired = false;
        }
    } else {
        kb.down_hold_since = None;
        kb.down_park_fired = false;
    }

    let kb_clutch = clutch_now && manual && in_car && !phone;
    KB_CLUTCH_HELD.store(kb_clutch, Relaxed);
    CLUTCH.store(
        CLUTCH_HELD.load(Relaxed) || kb_clutch || WHEEL_CLUTCH_HELD.load(Relaxed),
        Relaxed,
    );
    if kb_clutch {
        push_strip(vk_clutch);
    }

    strip
}

// ---- Player vehicle gearbox finder -------------------------------------------

/// Whether `gb` is the player's gearbox according to the vehicle's transmission component, or
/// `None` while the component address has not been seen in the gearbox update. `Finder` compares
/// throttles with the pad trigger, which stays at zero on keyboard and then matches idle NPC cars.
fn ecs_player(gb: u64, ecs: u64, seen: u64) -> Option<bool> {
    if ecs == 0 {
        None
    } else if gb == ecs {
        Some(true)
    } else {
        (seen == ecs).then_some(false)
    }
}

/// No gas from pad or keyboard. The pad trigger alone reads zero on keyboard, so the game's own
/// throttle must be low too (the reverse-light and clutch-coast trigger floors stay below 0.15).
fn off_gas(rt: f32, throttle: f32) -> bool {
    rt < 0.05 && throttle < 0.15
}

struct Finder {
    candidates: Vec<(u64, u32, u64)>,
    player: u64,
}

impl Finder {
    fn reset(&mut self) {
        self.candidates.clear();
        self.player = 0;
    }

    fn refresh_all(&mut self, now: u64) {
        for c in &mut self.candidates {
            c.2 = now;
        }
    }

    fn keep_alive(&mut self, gearbox: u64, now: u64) {
        if gearbox == 0 || self.player != gearbox {
            return;
        }
        if let Some(c) = self.candidates.iter_mut().find(|c| c.0 == gearbox) {
            c.2 = now;
            c.1 = c.1.max(NEEDED * 2);
        }
    }

    fn see(&mut self, gearbox: u64, throttle: f32, rt: f32, cut: bool, now: u64) -> bool {
        self.candidates.retain(|c| now.saturating_sub(c.2) < 2000);
        if !self.candidates.iter().any(|c| c.0 == self.player) {
            self.player = 0;
        }
        let gain = if rt > 0.05 && rt < 0.95 {
            if (throttle - rt).abs() < 0.1 { 3 } else { -1 }
        } else if rt <= 0.05 {
            if throttle < 0.05 {
                1
            } else if throttle > 0.3 {
                -1
            } else {
                0
            }
        } else if throttle > 0.9 {
            1
        } else {
            -1
        };
        let at = match self.candidates.iter().position(|c| c.0 == gearbox) {
            Some(at) => at,
            None => {
                self.candidates.push((gearbox, 0, now));
                self.candidates.len() - 1
            }
        };
        let gain = if gain < 0 && cut && throttle < 0.05 {
            0
        } else {
            gain
        };
        let cost = if self.player == gearbox { 4 } else { NEEDED };
        let c = &mut self.candidates[at];
        c.2 = now;
        c.1 = match gain {
            g if g > 0 => (c.1 + g as u32).min(NEEDED * 4),
            g if g < 0 => c.1.saturating_sub(cost),
            _ => c.1,
        };
        let score = c.1;
        if self.player == gearbox && score < NEEDED / 2 {
            self.player = 0;
        }
        if self.player == 0 && score >= NEEDED {
            let best = self.candidates.iter().map(|c| c.1).max().unwrap_or(0);
            if score >= best {
                self.player = gearbox;
                crate::log(&format!(
                    "transmission: locked onto player vehicle gearbox ({gearbox:#x})"
                ));
            }
        }
        self.player == gearbox
    }
}

// ---- Gearbox logic -----------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Box_ {
    engaged: i32,
    wanted: i32,
    gears: i32,
    highest: i32,
    lowest: i32,
    reverse: i32,
    first: i32,
}

impl Box_ {
    fn sane(&self) -> bool {
        self.gears >= 2
            && self.gears <= 16
            && self.first >= 0
            && self.first < self.gears
            && self.engaged >= 0
            && self.engaged < self.gears
            && self.highest < self.gears
            && self.lowest >= 0
            && self.lowest <= self.highest
    }
    fn top(&self) -> i32 {
        self.gears - 1
    }
    fn driver_gear(&self) -> i8 {
        if self.reverse >= 0 && self.engaged == self.reverse {
            GEAR_REVERSE
        } else if self.engaged < self.first {
            0
        } else {
            (self.engaged - self.first + 1).clamp(1, i32::from(i8::MAX)) as i8
        }
    }
}

fn decide(
    b: &Box_,
    held: i32,
    mut pending: i32,
    over_rev_limit: f32,
    revs: impl Fn(i32) -> Option<f32>,
) -> (i32, i32) {
    let has_rev = b.reverse >= 0 && b.reverse < b.first;
    let valid_gear = |g: i32| (has_rev && g == b.reverse) || (g >= b.first && g <= b.top());
    let mut gear = if valid_gear(held) {
        held
    } else if valid_gear(b.engaged) {
        b.engaged
    } else {
        b.first
    };
    let mut refused = 0;
    while pending > 0 {
        if has_rev && gear == b.reverse {
            gear = b.first;
        } else if gear < b.top() {
            gear += 1;
        }
        pending -= 1;
    }
    while pending < 0 {
        if has_rev && gear == b.reverse {
            pending += 1;
            continue;
        }
        if gear <= b.first {
            if has_rev {
                gear = b.reverse;
            }
            pending += 1;
            continue;
        }
        if over_rev_limit > 0.0 && revs(gear - 1).is_some_and(|r| r > over_rev_limit) {
            refused += 1;
        } else {
            gear -= 1;
        }
        pending += 1;
    }
    (gear, refused)
}

/// True when the engaged gear moved somewhere our held gear cannot explain (e.g. trainer repair).
fn outside_change(b: &Box_, last: i32, held: i32) -> bool {
    if last < b.first || held < b.first || b.engaged < b.first || b.engaged == last {
        return false;
    }
    let (lo, hi) = (last.min(held), last.max(held));
    !(lo..=hi).contains(&b.engaged)
}

/// True when the update moved the box from `before` to `after` away from or past the pinned range.
fn escaped_pin(pin: (i32, i32), before: i32, after: i32) -> bool {
    after != before && !(before.min(pin.0)..=before.max(pin.1)).contains(&after)
}

fn note(msg: &str) {
    let now = ms();
    let last = NOTED.load(Relaxed);
    if (last == 0 || now.saturating_sub(last) > 5000)
        && NOTED
            .compare_exchange(last, now.max(1), Relaxed, Relaxed)
            .is_ok()
    {
        crate::log(msg);
    }
}

/// Pins forward gears to `{gear, gear}` (locking out reverse so braking never reverses),
/// and pins reverse to `{b.reverse, min(b.lowest, b.reverse)}`.
fn limits(b: &Box_, gear: i32) -> (i32, i32) {
    if b.reverse >= 0 && b.reverse < b.first && gear == b.reverse {
        return (b.reverse, b.lowest.min(b.reverse));
    }
    let lo = b.lowest.max(b.first);
    let hi = b.highest.max(b.first);
    let clamped = gear.clamp(lo, lo.max(hi));
    (clamped, clamped)
}

fn pointer_ok(at: u64) -> bool {
    at >= 0x1_0000 && at >> 47 == 0 && at & 7 == 0
}

unsafe fn rd<T: Copy>(at: u64, off: u64) -> T {
    unsafe { ((at + off) as *const T).read_unaligned() }
}

unsafe fn wr<T: Copy>(at: u64, off: u64, v: T) {
    unsafe { ((at + off) as *mut T).write_unaligned(v) }
}

fn xmm_f32(regs: &RegsEx, idx: usize) -> f32 {
    f32::from_le_bytes([
        regs.xmm[idx][0],
        regs.xmm[idx][1],
        regs.xmm[idx][2],
        regs.xmm[idx][3],
    ])
}

fn set_xmm_f32(regs: &mut RegsEx, idx: usize, v: f32) {
    let b = v.to_le_bytes();
    regs.xmm[idx][0..4].copy_from_slice(&b);
}

/// `(brake, gas)` the driver is holding on the pad, before any routing.
fn driver_pedals() -> (f32, f32) {
    pedals(
        f32_load(&TRIGGERS[0]),
        f32_load(&TRIGGERS[1]),
        MANUAL.load(Relaxed) && IN_REVERSE.load(Relaxed),
        BRAKE_REVERSES.load(Relaxed),
    )
}

unsafe extern "win64" fn before_update(regs_ptr: *mut RegsEx) {
    let regs = unsafe { &mut *regs_ptr };
    let gb = regs.rcx;
    let mut saved: Option<Pinned> = None;

    if pointer_ok(gb) {
        if let Some(state) = take_saved_drive_state(gb) {
            unsafe { wr(gb, DRIVE_STATE, state) };
        }
        let throttle = xmm_f32(regs, 1);
        let idle = xmm_f32(regs, 2);
        let redline = xmm_f32(regs, 3);
        let revs_now = crate::read_mem::<f32>((regs.rsp + 0x28) as usize).unwrap_or(0.0);

        let b = unsafe {
            Box_ {
                engaged: rd(gb, ENGAGED),
                wanted: rd(gb, WANTED),
                gears: rd(gb, GEARS),
                highest: rd(gb, HIGHEST),
                lowest: rd(gb, LOWEST),
                reverse: rd(gb, REVERSE),
                first: rd(gb, FIRST),
            }
        };
        let now = ms();

        // Reset Finder on vehicle exit/switch.
        let reset_seq = PLAYER_RESET_SEQ.load(Relaxed);
        if reset_seq != SEEN_RESET_SEQ.load(Relaxed) {
            if let Ok(mut f) = FINDER.try_lock() {
                f.reset();
                PLAYER_CONFIRMED.store(false, Relaxed);
                CONFIRM_HITS.store(0, Relaxed);
                SEEN_RESET_SEQ.store(reset_seq, Relaxed);
            }
            PLAYER.store(0, Relaxed);
            PLAYER_SEEN.store(0, Relaxed);
        }

        // Pause guard: don't expire PlayerDetect while paused; refresh timestamps on resume.
        let probe_seen = PROBE_SEEN_MS.load(Relaxed);
        if probe_seen != 0 && !probe_fresh(now) {
            WAS_PAUSED.store(true, Relaxed);
            UNDER_WAY.with(|u| u.borrow_mut().push(None));
            return;
        }
        if WAS_PAUSED.load(Relaxed) {
            if let Ok(mut f) = FINDER.try_lock() {
                f.refresh_all(now);
                WAS_PAUSED.store(false, Relaxed);
            }
            if PLAYER.load(Relaxed) != 0 {
                PLAYER_SEEN.store(now, Relaxed);
            }
        }

        let in_veh = IN_LAND_VEH.load(Relaxed);
        if in_veh == 0 {
            if PLAYER.load(Relaxed) != 0 {
                if let Ok(mut f) = FINDER.try_lock() {
                    f.reset();
                }
                PLAYER_CONFIRMED.store(false, Relaxed);
                CONFIRM_HITS.store(0, Relaxed);
                PLAYER.store(0, Relaxed);
                PLAYER_SEEN.store(0, Relaxed);
            }
            UNDER_WAY.with(|u| u.borrow_mut().push(None));
            return;
        }

        let is_current_player = PLAYER.load(Relaxed) == gb;
        let confirmed = in_veh == 1 && PLAYER_CONFIRMED.load(Relaxed);
        // Never match an idle NPC car while sitting in a turned-off unconfirmed car.
        if in_veh == 1 && !ENGINE_RUNNING.load(Relaxed) && !(is_current_player && confirmed) {
            UNDER_WAY.with(|u| u.borrow_mut().push(None));
            return;
        }

        let (lt, rt) = driver_pedals();
        let speed = f32_load(&ROAD_SPEED_BITS);
        let manual_active = ENABLED.load(Relaxed) && MANUAL.load(Relaxed) && in_veh != 0;
        let raw_brake_only = lt > BRAKE_CANCEL_NORM && rt < 0.05;
        let creep_active = manual_active
            && IDLE_CREEP.load(Relaxed)
            && !CLUTCH.load(Relaxed)
            && !PARKED.load(Relaxed)
            && lt <= BRAKE_CANCEL_NORM
            && rt < 0.05
            && f32_load(&CREEP_TARGET_BITS) > 0.0
            && speed < f32_load(&CREEP_TARGET_BITS);

        let overlay_open = crate::overlay_menu::is_open();
        let hold_player = is_current_player
            && in_veh != 0
            && (confirmed
                || overlay_open
                || (ENGINE_RUNNING.load(Relaxed)
                    && (raw_brake_only
                        || creep_active
                        || (manual_active && IN_REVERSE.load(Relaxed)))));

        let cut = b.engaged != b.wanted || (redline > 0.0 && revs_now >= 0.95 * redline);
        let ecs = ECS_GEARBOX.load(Relaxed);
        let by_ecs = ecs_player(gb, ecs, ECS_GEARBOX_SEEN.load(Relaxed));
        if by_ecs == Some(true) && ECS_GEARBOX_SEEN.swap(gb, Relaxed) != gb {
            crate::log(&format!(
                "transmission: player gearbox from vehicle component ({gb:#x})"
            ));
        }
        let player = if let Some(mine) = by_ecs {
            mine
        } else if hold_player {
            if let Ok(mut f) = FINDER.try_lock() {
                f.keep_alive(gb, now);
            }
            true
        } else if overlay_open {
            // Triggers are zeroed while our overlay is open; do not let idle NPC cars
            // accumulate Finder score or steal the player gearbox lock.
            false
        } else {
            FINDER
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .see(gb, throttle, rt, cut, now)
        };

        if player {
            if PLAYER.swap(gb, Relaxed) != gb {
                HELD.store(-1, Relaxed);
                PENDING.store(0, Relaxed);
                LAST_ENGAGED.store(-1, Relaxed);
                IN_REVERSE.store(false, Relaxed);
                FALSE_REVERSE.store(false, Relaxed);
                if !MANUAL.load(Relaxed) {
                    PARKED.store(false, Relaxed);
                }
                PARK_REQ.store(false, Relaxed);
                STALLED.store(false, Relaxed);
                PLAYER_CONFIRMED.store(false, Relaxed);
                CONFIRM_HITS.store(0, Relaxed);
            }
            if by_ecs == Some(true) {
                PLAYER_CONFIRMED.store(true, Relaxed);
            } else if in_veh == 1 && !PLAYER_CONFIRMED.load(Relaxed) && rt > 0.1 {
                if throttle > 0.1 && (throttle - rt).abs() < 0.15 {
                    let add = if rt < 0.95 { 3 } else { 1 };
                    if CONFIRM_HITS.fetch_add(add, Relaxed) + add >= 6 {
                        PLAYER_CONFIRMED.store(true, Relaxed);
                    }
                } else if (throttle - rt).abs() >= 0.25 {
                    CONFIRM_HITS.store(0, Relaxed);
                }
            }
            PLAYER_SEEN.store(now, Relaxed);
        }

        let rpm_f = (revs_now * 9.549_297).max(0.0);
        let top_rpm_f = (redline * 9.549_297).max(0.0);
        if player && b.sane() {
            let dg = if MANUAL.load(Relaxed) && PARKED.load(Relaxed) {
                GEAR_PARK
            } else {
                b.driver_gear()
            };
            CURRENT_GEAR.store(i32::from(dg), Relaxed);
            CURRENT_TOP_GEAR.store((b.top() - b.first + 1).max(1), Relaxed);
            f32_store(&CURRENT_RPM_BITS, rpm_f);
            f32_store(&CURRENT_TOP_RPM_BITS, top_rpm_f);
            f32_store(&LAST_THROTTLE_BITS, throttle.clamp(0.0, 1.0));
            let shown = GearboxShown {
                gear: dg,
                manual: MANUAL.load(Relaxed),
                rpm: rpm_f as u32,
                redline_rpm: top_rpm_f as u32,
                refused: refused_lately(),
                stalled: STALLED.load(Relaxed),
            };
            if let Ok(mut slot) = SHOWN.lock() {
                *slot = Some((shown, now));
            }
            // Apply keyboard soft throttle & launch control throttle caps even in Automatic mode!
            let kb_cap = f32_load(&KB_SOFT_CAP_BITS);
            let lc_cap = f32_load(&LAUNCH_CAP_BITS);
            let mut capped_thr = throttle;
            if kb_cap.is_finite() {
                capped_thr = capped_thr.min(kb_cap);
            }
            if lc_cap.is_finite() {
                capped_thr = capped_thr.min(lc_cap);
            }
            if capped_thr < throttle {
                set_xmm_f32(regs, 1, capped_thr.max(0.0));
            }
        }

        let shop = crate::shop::open();
        if shop && player && HELD.swap(-1, Relaxed) != -1 {
            LAST_ENGAGED.store(-1, Relaxed);
            PENDING.store(0, Relaxed);
        }

        let act = ENABLED.load(Relaxed)
            && player
            && PLAYER.load(Relaxed) == gb
            && MANUAL.load(Relaxed)
            && b.sane()
            && !shop
            && in_vehicle() != Some(false);

        if !act {
            if player && !MANUAL.load(Relaxed) {
                IN_REVERSE.store(false, Relaxed);
                FALSE_REVERSE.store(false, Relaxed);
                PARKED.store(false, Relaxed);
                PARK_REQ.store(false, Relaxed);
            }
            // Provisional Park decouple before player gearbox is confirmed (so revving in P
            // right after entering a turned-off car never lunges forward).
            if ENABLED.load(Relaxed)
                && MANUAL.load(Relaxed)
                && !player
                && !PLAYER_CONFIRMED.load(Relaxed)
                && in_veh == 1
                && PARKED.load(Relaxed)
                && rt > 0.05
                && throttle > 0.05
                && (throttle - rt).abs() < 0.2
            {
                saved = Some(Pinned {
                    gb,
                    highest: b.highest,
                    lowest: b.lowest,
                    pin: (b.lowest, b.highest),
                    engaged: b.engaged,
                    wanted: b.wanted,
                    in_rev: false,
                    is_parked: true,
                    stopped_brake_decouple: false,
                });
            }
            UNDER_WAY.with(|u| u.borrow_mut().push(saved));
            return;
        }

        let table: u64 = unsafe { rd(gb, RATIOS) };
        if pointer_ok(table & !7) {
            let ratios: Vec<f32> = (0..b.gears as u64)
                .map(|g| unsafe { ((table + 4 * g) as *const f32).read_unaligned() })
                .collect();
            let now_ratio = ratios.get(b.engaged as usize).copied().unwrap_or(0.0);
            let trusted = now_ratio > 0.0
                && redline > idle
                && idle > 0.0
                && revs_now >= 0.0
                && revs_now <= 1.5 * redline;
            let revs = |g: i32| {
                if !trusted {
                    return None;
                }
                let r = ratios.get(g as usize).copied()?;
                let share = revs_now * r / now_ratio / redline;
                (share.is_finite() && r > 0.0).then_some(share)
            };

            let req_park = PARK_REQ.swap(false, Relaxed);
            let req_park_toggle = PARK_TOGGLE_REQ.swap(false, Relaxed);
            let h_override = H_GEAR_TARGET.load(Relaxed);
            let is_bike = IS_MOTORCYCLE.load(Relaxed);
            let mut pending = PENDING.swap(0, Relaxed);
            let mut is_parked = PARKED.load(Relaxed);
            let mut held = HELD.load(Relaxed);
            let last = LAST_ENGAGED.swap(b.engaged, Relaxed);

            if !is_parked && !IN_REVERSE.load(Relaxed) && outside_change(&b, last, held) {
                held = b.engaged;
                note(&format!(
                    "transmission: gear changed outside gearbox ({last} -> {}), keeping it",
                    b.engaged
                ));
            }

            if req_park_toggle && speed <= STOPPED_SPEED_MS {
                is_parked = !is_parked;
                if !is_parked {
                    held = b.first;
                }
                pending = 0;
            } else if req_park && speed <= STOPPED_SPEED_MS {
                is_parked = true;
                pending = 0;
            } else if is_parked && (pending != 0 || (h_override != i8::MIN && h_override != 0)) {
                is_parked = false;
                held = if pending > 0 || h_override > 0 {
                    b.first
                } else if !is_bike && b.reverse >= 0 && b.reverse < b.first {
                    b.reverse
                } else {
                    b.first
                };
                pending = 0;
            }
            PARKED.store(is_parked, Relaxed);

            if BRAKE_REVERSES.load(Relaxed)
                && !is_bike
                && !is_parked
                && pending == 0
                && h_override == i8::MIN
                && b.reverse >= 0
                && b.reverse < b.first
                && !STALLED.load(Relaxed)
                && brake_changes_direction(lt, rt, speed, CLUTCH.load(Relaxed))
            {
                held = if IN_REVERSE.load(Relaxed) {
                    b.first
                } else {
                    b.reverse
                };
            }

            let over_rev = f32_load(&OVER_REV_BITS);
            let mut h_neutral = false;
            let (mut gear, refused) = if is_parked {
                (b.first, 0)
            } else if h_override != i8::MIN {
                if h_override == 0 {
                    h_neutral = true;
                    (b.first, 0)
                } else if h_override < 0 && !is_bike && b.reverse >= 0 && b.reverse < b.first {
                    (b.reverse, 0)
                } else {
                    let target =
                        (b.first + i32::from(h_override.max(1)) - 1).clamp(b.first, b.top());
                    (target, 0)
                }
            } else {
                decide(&b, held, pending, over_rev, revs)
            };
            // Motorcycles have no reverse gear: keep in 1st so holding LT uses native foot-reverse.
            if is_bike && b.reverse >= 0 && gear == b.reverse {
                gear = b.first;
            }

            if !is_parked && pending > 0 && gear > b.engaged && SHIFT_THROTTLE_CUT.load(Relaxed) {
                let cut_ms = u64::from(SHIFT_THROTTLE_CUT_MS.load(Relaxed));
                THROTTLE_CUT_UNTIL_MS.store(now + cut_ms, Relaxed);
            }
            if refused > 0 {
                REFUSED_AT.store(now.max(1), Relaxed);
            }

            // Accumulate bad-downshift / refused-shift / moving forward->reverse slam wear.
            let dmg_on = ENGINE_DAMAGE.load(Relaxed);
            let dmg_scale = f32_load(&ENGINE_DAMAGE_SCALE_BITS);
            if !is_parked && dmg_on && dmg_scale > 0.0 && pending < 0 {
                let moving_rev_slam = gear != b.engaged
                    && b.reverse >= 0
                    && b.engaged >= b.first
                    && gear == b.reverse
                    && speed > REVERSE_SHIFT_DAMAGE_SPEED_MS;
                let mut dmg_norm = 0.0f32;
                if refused > 0 {
                    dmg_norm += REFUSED_SHIFT_DMG * dmg_scale * refused as f32;
                }
                if gear != b.engaged {
                    if moving_rev_slam {
                        dmg_norm += compute_reverse_slam_damage_hp(true, dmg_scale, speed);
                    } else if let Some(proj) = revs(gear)
                        && proj > 1.0
                    {
                        let sev = ((proj - 1.0) / 0.15).clamp(0.25, 1.5);
                        dmg_norm += MONEY_SHIFT_BASE * sev * dmg_scale;
                    }
                }
                if dmg_norm > 0.0 {
                    let u = (dmg_norm * 1_000_000.0 + 0.5) as u32;
                    PENDING_SHIFT_DAMAGE_MHP.fetch_add(u, Relaxed);
                }
            }

            HELD.store(gear, Relaxed);
            let in_rev = !is_parked && b.reverse >= 0 && b.reverse < b.first && gear == b.reverse;
            IN_REVERSE.store(in_rev, Relaxed);
            // The gear may just have changed, and with it which trigger is the brake.
            let (lt, rt) = driver_pedals();
            let raw_brake_only = lt > BRAKE_CANCEL_NORM && rt < 0.05;

            // The game selects reverse by itself when LT is still held as the car stops. Put our
            // gear back; left alone it revs in a declutched reverse the driver never chose.
            let game_reversed = !in_rev
                && !is_parked
                && b.reverse >= 0
                && b.reverse < b.first
                && b.engaged == b.reverse;
            let undo_reverse = game_reversed && raw_brake_only;
            if undo_reverse && !FALSE_REVERSE.load(Relaxed) {
                note(&format!(
                    "transmission: game selected reverse under braking at {speed:.2} m/s, keeping gear {}",
                    gear - b.first + 1
                ));
            }
            let false_reverse = raw_brake_only
                && !in_rev
                && !is_parked
                && (undo_reverse || FALSE_REVERSE.load(Relaxed));
            FALSE_REVERSE.store(false_reverse, Relaxed);
            let (engaged, wanted) = if undo_reverse {
                (gear, gear)
            } else {
                (b.engaged, b.wanted)
            };
            if undo_reverse {
                let shown = (gear - b.first + 1).clamp(1, i32::from(i8::MAX));
                CURRENT_GEAR.store(shown, Relaxed);
                if let Ok(mut slot) = SHOWN.lock()
                    && let Some((s, _)) = slot.as_mut()
                {
                    s.gear = shown as i8;
                }
            }

            // Ratio-based idle creep targets.
            let (mut target_ms, mut torque_scale) = if is_parked {
                (0.0, 0.0)
            } else if in_rev {
                (CREEP_REVERSE_MS, 0.75)
            } else if gear == b.first {
                (CREEP_FIRST_MS, 1.0)
            } else if gear == b.first + 1 && gear < b.gears {
                (CREEP_SECOND_MS, 0.72)
            } else {
                (0.0, 0.0)
            };
            // The handbrake cancels creep too (NativeTransmission v0.9.1): the car stays put.
            if is_parked
                || STALLED.load(Relaxed)
                || HANDBRAKE_HELD.load(Relaxed)
                || lt > BRAKE_CANCEL_NORM
                || CLUTCH.load(Relaxed)
            {
                target_ms = 0.0;
                torque_scale = 0.0;
            }
            f32_store(&CREEP_TARGET_BITS, target_ms);
            f32_store(&CREEP_TORQUE_BITS, torque_scale);

            // Zero engine throttle during brake-only, upshift throttle cut, clutch-coast nudge,
            // or idle in reverse when not creeping.
            let shift_cut = now < THROTTLE_CUT_UNTIL_MS.load(Relaxed);
            let clutch_coast_nudge = CLUTCH.load(Relaxed) && off_gas(rt, throttle);
            let rev_creep_now = in_rev
                && IDLE_CREEP.load(Relaxed)
                && !STALLED.load(Relaxed)
                && !CLUTCH.load(Relaxed)
                && !HANDBRAKE_HELD.load(Relaxed)
                && lt <= BRAKE_CANCEL_NORM
                && speed < CREEP_REVERSE_MS;
            if raw_brake_only
                || shift_cut
                || clutch_coast_nudge
                || (in_rev && off_gas(rt, throttle) && !rev_creep_now)
            {
                set_xmm_f32(regs, 1, 0.0);
            }

            let (highest, lowest) = limits(&b, gear);
            let stopped_brake_decouple = h_neutral
                || (!is_bike && raw_brake_only && (speed <= STOPPED_SPEED_MS || false_reverse));
            saved = Some(Pinned {
                gb,
                highest: b.highest,
                lowest: b.lowest,
                pin: (lowest, highest),
                engaged,
                wanted,
                in_rev,
                is_parked,
                stopped_brake_decouple,
            });
            unsafe {
                wr(gb, HIGHEST, highest);
                wr(gb, LOWEST, lowest);
                if in_rev {
                    wr(gb, ENGAGED, b.reverse);
                    wr(gb, WANTED, b.reverse);
                } else if undo_reverse {
                    wr(gb, ENGAGED, gear);
                    wr(gb, WANTED, gear);
                    wr(gb, SHIFT_TIMER, 0i32);
                } else if !is_parked && !h_neutral && gear == engaged && wanted != gear {
                    // The game asked for another gear while ours is engaged (emergency braking):
                    // drop the request before the step so no phantom downshift plays or starts
                    // (NativeTransmission v0.9.1).
                    wr(gb, WANTED, gear);
                    wr(gb, SHIFT_PROGRESS, 0.0f32);
                }
            }
        }
    }

    UNDER_WAY.with(|u| u.borrow_mut().push(saved));
}

unsafe extern "win64" fn after_update(_regs: *mut RegsEx) {
    let saved = UNDER_WAY.with(|u| u.borrow_mut().pop()).flatten();
    if let Some(Pinned {
        gb,
        highest,
        lowest,
        pin,
        engaged,
        wanted,
        in_rev,
        is_parked,
        stopped_brake_decouple,
    }) = saved
    {
        unsafe {
            if in_rev {
                wr(gb, ENGAGED, pin.0);
                wr(gb, WANTED, pin.0);
                CURRENT_GEAR.store(i32::from(GEAR_REVERSE), Relaxed);
                if let Ok(mut slot) = SHOWN.lock()
                    && let Some((s, _)) = slot.as_mut()
                {
                    s.gear = GEAR_REVERSE;
                }
            } else if is_parked {
                CURRENT_GEAR.store(i32::from(GEAR_PARK), Relaxed);
                if let Ok(mut slot) = SHOWN.lock()
                    && let Some((s, _)) = slot.as_mut()
                {
                    s.gear = GEAR_PARK;
                }
            } else {
                // Undo the game's quick upshift (+0x519b080) if it escaped the pinned range.
                let now: i32 = rd(gb, ENGAGED);
                if escaped_pin(pin, engaged, now) {
                    wr(gb, ENGAGED, engaged);
                    wr(gb, WANTED, wanted);
                    wr(gb, SHIFT_TIMER, 0i32);
                    note(&format!(
                        "transmission: game shifted {engaged} -> {now} past manual gear, put back"
                    ));
                }
            }
            wr(gb, HIGHEST, highest);
            wr(gb, LOWEST, lowest);

            let disengage = CLUTCH.load(Relaxed) || is_parked || stopped_brake_decouple;
            let owner_ok =
                PLAYER.load(Relaxed) == gb || (is_parked && !PLAYER_CONFIRMED.load(Relaxed));
            if disengage && owner_ok {
                let own: i32 = rd(gb, DRIVE_STATE);
                if save_drive_state(gb, own) {
                    wr(gb, DRIVE_STATE, DRIVE_NONE);
                }
            }
        }
    }
}

// ---- Main-thread per-frame vehicle probe & ECS controls ----------------------

struct ProbeState {
    last_game_ms: Option<u32>,
    last_veh_ptr: u64,
    last_in_land: bool,
    brake_hold_active: bool,
    handbrake_active: bool,
    brake_veh_ptr: u64,
    brake_veh_handle: u32,
    /// Vehicle (`ptr`, `handle`) this mod locked to its highest detail level.
    detail_veh: Option<(u64, u32)>,
    odometer_veh: Option<((u64, u32), u32, [u8; 8])>,
    wear: SmartWearState,
    accum_damage_hp: f32,
    stall_sec: f32,
    launch: LaunchControlState,
    exhaust_pops: ExhaustPopState,
    jake: JakeBrakeState,
    cruise: CruiseState,
}

impl ProbeState {
    const fn new() -> Self {
        Self {
            last_game_ms: None,
            last_veh_ptr: 0,
            last_in_land: false,
            brake_hold_active: false,
            handbrake_active: false,
            brake_veh_ptr: 0,
            brake_veh_handle: 0,
            detail_veh: None,
            odometer_veh: None,
            wear: SmartWearState::new(),
            accum_damage_hp: 0.0,
            stall_sec: 0.0,
            launch: LaunchControlState::new(),
            exhaust_pops: ExhaustPopState::new(),
            jake: JakeBrakeState::new(),
            cruise: CruiseState::new(),
        }
    }

    fn reset_assists(&mut self) {
        self.wear.reset();
        self.accum_damage_hp = 0.0;
        self.stall_sec = 0.0;
        self.launch.reset();
        self.exhaust_pops.reset();
        self.jake.reset();
        self.cruise.cancel();
        f32_store(&CRUISE_TARGET_MPS_BITS, 0.0);
        LAUNCH_STAGED.store(false, Relaxed);
        LAUNCH_ACTIVE.store(false, Relaxed);
        f32_store(&LAUNCH_CAP_BITS, f32::NAN);
        JAKE_ACTIVE.store(false, Relaxed);
    }

    /// Keeps the vehicle the player is in at its highest detail level and releases the last one.
    fn hold_detail(&mut self, base: usize, veh: Option<(u64, u32)>) {
        if self.detail_veh != veh
            && let Some((ptr, handle)) = self.detail_veh.take()
        {
            unsafe { veh_controls::release_detail(base, ptr, handle) };
        }
        let Some((ptr, handle)) = veh else {
            return;
        };
        if let Some(was) = unsafe { veh_controls::lock_highest_detail(base, ptr, handle) } {
            if self.detail_veh.is_none() {
                crate::log(&format!(
                    "detail: vehicle {ptr:#x} locked to the highest level (was {was})"
                ));
            }
            self.detail_veh = veh;
        }
    }

    /// Tells the odometer which vehicle the player is in, when that or its plate changes.
    fn track_odometer(&mut self, base: usize, veh: Option<(u64, u32)>) {
        let seen = veh.map(|(ptr, handle)| {
            let model = unsafe { crate::drivecam::vehicle_model_hash(ptr) }.unwrap_or(0);
            let plate = unsafe { veh_controls::plate_text(base, ptr, handle) }.unwrap_or_default();
            ((ptr, handle), model, plate)
        });
        if let Some((id, model, plate)) = seen
            && self.odometer_veh != seen
        {
            let same = self.odometer_veh.is_some_and(|(old, ..)| old == id);
            crate::odometer::enter(crate::odometer::Vehicle::new(model, plate), same);
        }
        self.odometer_veh = seen;
    }

    fn release_brake_hold(&mut self, base: usize) {
        if !self.brake_hold_active && !self.handbrake_active {
            return;
        }
        if self.brake_veh_ptr != 0 {
            unsafe {
                if self.brake_hold_active {
                    veh_controls::set_brake(base, self.brake_veh_handle, 0.0);
                }
                if veh_controls::is_live_vehicle(base, self.brake_veh_ptr, self.brake_veh_handle) {
                    veh_controls::set_brake_lights(base, self.brake_veh_ptr, false);
                }
                if self.handbrake_active {
                    veh_controls::set_handbrake(base, self.brake_veh_handle, false);
                }
            }
        }
        self.brake_hold_active = false;
        self.handbrake_active = false;
        self.brake_veh_ptr = 0;
        self.brake_veh_handle = 0;
    }
}

/// Clears stall and pending engine wear after a manual vehicle repair.
pub fn clear_stall_after_repair() {
    STALLED.store(false, Relaxed);
    PENDING_SHIFT_DAMAGE_MHP.store(0, Relaxed);
    if let Ok(mut st) = PROBE.try_lock() {
        st.wear.reset();
        st.accum_damage_hp = 0.0;
        st.stall_sec = 0.0;
    }
}

/// Called once per frame on the main game thread (from `fov.rs` camera finalize) in both
/// 1st and 3rd person. Reads ECS vehicle info and applies native brake hold, Park handbrake,
/// engine wear, and opt-in engine stalling.
pub fn main_thread_tick(base: usize) {
    if base == 0 {
        return;
    }
    let Ok(mut st) = PROBE.try_lock() else {
        return;
    };

    let speed = crate::read_mem::<f32>(base + SPEED_RVA)
        .map(f32::abs)
        .filter(|v| v.is_finite() && *v < 1000.0)
        .unwrap_or(0.0);
    f32_store(&ROAD_SPEED_BITS, speed);

    let unpaused = crate::drivecam::unpaused();
    let mut shop = crate::shop::open();
    if unpaused {
        let gameplay = crate::drivecam::gameplay_view(base);
        if shop && speed > 2.5 && gameplay {
            crate::shop::clear_driving();
            shop = false;
        } else if !shop && speed <= 2.5 && !gameplay {
            shop = crate::shop::resume_after_drive_in();
        }
    }
    if !unpaused || shop {
        crate::overlay_menu::close_if_open();
        st.release_brake_hold(base);
        st.cruise.cancel();
        f32_store(&CRUISE_TARGET_MPS_BITS, 0.0);
        unsafe {
            wheel::publish_telemetry(
                base, None, 0.0, speed, 0.0, 0.0, 0, 6, 0.0, 0.0, false, false, false, true,
            );
        }
        wheel::physics::publish_launch_throttle_cap(None);
        wheel::physics::publish_engine_brake(0.0);
        wheel::physics::publish_shift_throttle(None);
        return;
    }

    PHONE_OPEN.store(crate::drivecam::phone_open(base), Relaxed);
    let (game_ms, time_step) = crate::drivecam::game_time(base);
    let dt = match st.last_game_ms {
        Some(prev) if prev == game_ms => return, // already ran on this frame
        Some(prev) => {
            st.last_game_ms = Some(game_ms);
            let dms = game_ms.wrapping_sub(prev);
            if dms > 500 {
                0.0
            } else if time_step.is_finite() && (0.0005..=0.25).contains(&time_step) {
                time_step
            } else {
                dms as f32 * 0.001
            }
        }
        None => {
            st.last_game_ms = Some(game_ms);
            0.0
        }
    };

    let now = ms();
    PROBE_SEEN_MS.store(now, Relaxed);

    let veh_opt = crate::drivecam::player_veh_info(base);
    IN_ANY_VEH.store(i8::from(veh_opt.is_some()), Relaxed);
    st.hold_detail(base, veh_opt.as_ref().map(|v| (v.ptr, v.handle)));
    st.track_odometer(base, veh_opt.as_ref().map(|v| (v.ptr, v.handle)));
    if veh_opt.is_some() {
        crate::odometer::add(speed, dt);
    }
    if let Some(ref any_veh) = veh_opt {
        if let Some(mh) = unsafe { crate::drivecam::vehicle_model_hash(any_veh.ptr) } {
            unsafe { crate::mirrors::tick_vehicle(base, any_veh.ptr, mh, any_veh.engine_running) };
        }
    } else {
        crate::mirrors::clear_vehicle();
    }
    unsafe {
        crate::mirrors::tick_controls(base, veh_opt.as_ref().map(|v| (v.ptr, v.handle)));
        crate::fuel::tick(base, veh_opt.as_ref().map(|v| (v.ptr, v.handle)));
    }
    // Turn signals (driver of any vehicle with indicators, preserving native corner auto-cancel).
    if let Some(ref any_veh) = veh_opt
        && any_veh.is_driver
    {
        let req_l = SIG_LEFT_REQ.swap(false, Relaxed);
        let req_r = SIG_RIGHT_REQ.swap(false, Relaxed);
        unsafe {
            if req_l {
                let was = veh_controls::indicator_on(base, any_veh.handle, false).unwrap_or(false);
                if !was {
                    veh_controls::set_hazards(base, any_veh.handle, false);
                    veh_controls::set_indicator(base, any_veh.handle, true, false);
                }
                veh_controls::set_indicator(base, any_veh.handle, false, !was);
            } else if req_r {
                let was = veh_controls::indicator_on(base, any_veh.handle, true).unwrap_or(false);
                if !was {
                    veh_controls::set_hazards(base, any_veh.handle, false);
                    veh_controls::set_indicator(base, any_veh.handle, false, false);
                }
                veh_controls::set_indicator(base, any_veh.handle, true, !was);
            }
            let l_on = veh_controls::indicator_on(base, any_veh.handle, false).unwrap_or(false);
            let r_on = veh_controls::indicator_on(base, any_veh.handle, true).unwrap_or(false);
            SIG_LEFT_ON.store(l_on, Relaxed);
            SIG_RIGHT_ON.store(r_on, Relaxed);
        }
    } else {
        SIG_LEFT_REQ.store(false, Relaxed);
        SIG_RIGHT_REQ.store(false, Relaxed);
        SIG_LEFT_ON.store(false, Relaxed);
        SIG_RIGHT_ON.store(false, Relaxed);
    }

    // Passenger yield (NativeTransmission #67): yield all gearbox/assist/wheel control when not driver.
    let is_driver = veh_opt.as_ref().is_none_or(|v| v.is_driver);
    IS_DRIVER.store(is_driver, Relaxed);
    let land_veh = veh_opt.filter(|v| v.is_land_geared && v.is_driver);
    let in_land = land_veh.is_some();
    IS_MOTORCYCLE.store(land_veh.is_some_and(|v| v.is_motorcycle), Relaxed);
    ECS_GEARBOX.store(land_veh.map_or(0, |v| v.gearbox), Relaxed);
    IN_LAND_VEH.store(i8::from(in_land), Relaxed);

    if st.last_in_land && !in_land {
        st.release_brake_hold(base);
        on_exit_vehicle();
        st.last_veh_ptr = 0;
        st.reset_assists();
    }
    st.last_in_land = in_land;

    let Some(veh) = land_veh else {
        PED_ARMED.store(false, Relaxed);
        ENGINE_RUNNING.store(false, Relaxed);
        VEH_ENGINE_WAS_ON.store(false, Relaxed);
        st.release_brake_hold(base);
        st.reset_assists();
        wheel::physics::publish_launch_throttle_cap(None);
        wheel::physics::publish_engine_brake(0.0);
        wheel::physics::publish_shift_throttle(None);
        // Pass watercraft to wheel telemetry so Boat Water FFB works when piloting a boat.
        let boat_veh = veh_opt.filter(|v| v.is_driver && matches!(v.veh_type, 13 | 14));
        unsafe {
            wheel::publish_telemetry(
                base,
                boat_veh.as_ref(),
                dt,
                speed,
                0.0,
                0.0,
                0,
                1,
                0.0,
                0.0,
                false,
                false,
                false,
                false,
            );
        }
        return;
    };

    // Detect vehicle switch without going on foot.
    if st.last_veh_ptr != 0 && st.last_veh_ptr != veh.ptr {
        st.release_brake_hold(base);
        PLAYER.store(0, Relaxed);
        PLAYER_SEEN.store(0, Relaxed);
        PLAYER_CONFIRMED.store(false, Relaxed);
        CONFIRM_HITS.store(0, Relaxed);
        VEH_ENGINE_WAS_ON.store(false, Relaxed);
        PLAYER_RESET_SEQ.fetch_add(1, Relaxed);
        st.reset_assists();
    }
    st.last_veh_ptr = veh.ptr;

    PED_ARMED.store(veh.armed, Relaxed);
    ENGINE_RUNNING.store(veh.engine_running, Relaxed);
    if veh.engine_running {
        VEH_ENGINE_WAS_ON.store(true, Relaxed);
    } else if !VEH_ENGINE_WAS_ON.load(Relaxed)
        && ENABLED.load(Relaxed)
        && MANUAL.load(Relaxed)
        && !STALLED.load(Relaxed)
    {
        // Auto-park when entering a turned-off car before the engine has run.
        PARKED.store(true, Relaxed);
        CURRENT_GEAR.store(i32::from(GEAR_PARK), Relaxed);
        f32_store(&CURRENT_RPM_BITS, 0.0);
    }

    let manual_in_car = ENABLED.load(Relaxed) && MANUAL.load(Relaxed);
    let manual_driving = manual_in_car && driving();
    let parked = manual_in_car && PARKED.load(Relaxed);
    let (lt, rt) = driver_pedals();
    let lt_held = lt > BRAKE_CANCEL_NORM;
    let brake_only = lt_held && rt < 0.05;
    let stop_thresh = if st.brake_hold_active {
        1.5
    } else {
        STOPPED_SPEED_MS + 0.1
    };
    let want_stopped_brake = !veh.is_motorcycle
        && manual_driving
        && brake_only
        && (speed <= stop_thresh || FALSE_REVERSE.load(Relaxed));

    // Native stopped brake hold + brake lights + Park handbrake.
    if parked || want_stopped_brake {
        if (st.brake_hold_active || st.handbrake_active) && st.brake_veh_ptr != veh.ptr {
            st.release_brake_hold(base);
        }
        st.brake_veh_ptr = veh.ptr;
        st.brake_veh_handle = veh.handle;
        unsafe {
            if want_stopped_brake && !parked {
                st.brake_hold_active = true;
                veh_controls::set_brake(base, veh.handle, 1.0);
            } else if st.brake_hold_active {
                st.brake_hold_active = false;
                veh_controls::set_brake(base, veh.handle, 0.0);
            }
            veh_controls::set_brake_lights(base, veh.ptr, lt_held);
            if parked {
                st.handbrake_active = true;
                veh_controls::set_handbrake(base, veh.handle, true);
            } else if st.handbrake_active {
                st.handbrake_active = false;
                veh_controls::set_handbrake(base, veh.handle, false);
            }
        }
    } else {
        st.release_brake_hold(base);
    }

    let rpm_now = f32_load(&CURRENT_RPM_BITS);
    let top_rpm_now = f32_load(&CURRENT_TOP_RPM_BITS);
    let gear_now = CURRENT_GEAR.load(Relaxed);
    let top_gear_now = CURRENT_TOP_GEAR.load(Relaxed);
    let gas_now = rt.max(f32_load(&LAST_THROTTLE_BITS));
    let clutch_now = CLUTCH.load(Relaxed);
    let in_rev_now = !veh.is_motorcycle && IN_REVERSE.load(Relaxed);
    let stalled_now = STALLED.load(Relaxed);

    // Publish live telemetry for steering wheel FFB, 1:1 steering, physics assists, and SimHub UDP.
    let hb_for_tel = HANDBRAKE_HELD.load(Relaxed);
    unsafe {
        wheel::publish_telemetry(
            base,
            Some(&veh),
            dt,
            speed,
            rpm_now,
            top_rpm_now,
            gear_now,
            top_gear_now,
            gas_now,
            lt,
            clutch_now,
            hb_for_tel,
            stalled_now,
            false,
        );
    }

    // Keyboard soft throttle ECS pedal write (works in both Auto and Manual modes).
    let kb_soft_cap = f32_load(&KB_SOFT_CAP_BITS);
    if kb_soft_cap.is_finite() && !parked {
        unsafe {
            veh_controls::write_pedal(base, veh.handle, false, kb_soft_cap, 60);
        }
    }

    // Launch Control (2-step staging + traction launch ramp).
    let lc_mode = match LAUNCH_MODE.load(Relaxed) {
        1 => LaunchMode::Comfort,
        2 => LaunchMode::Sport,
        3 => LaunchMode::Aggressive,
        _ => LaunchMode::Off,
    };
    let lc_out = st.launch.tick(
        lc_mode,
        dt,
        speed,
        rpm_now,
        top_rpm_now,
        gas_now,
        lt,
        clutch_now,
        gear_now,
        parked,
        veh.is_electric,
    );
    LAUNCH_STAGED.store(lc_out.staged, Relaxed);
    LAUNCH_ACTIVE.store(lc_out.launching, Relaxed);
    f32_store(
        &LAUNCH_CAP_BITS,
        lc_out.throttle_override.unwrap_or(f32::NAN),
    );
    wheel::physics::publish_launch_throttle_cap(lc_out.throttle_override);
    if let Some(cap) = lc_out.throttle_override {
        unsafe {
            veh_controls::write_pedal(base, veh.handle, false, cap, 50);
        }
    }

    // Exhaust Pops (overrun lift-off, upshift, and 2-step bursts on ICE vehicles).
    let pop_mode = match EXHAUST_POP_MODE.load(Relaxed) {
        1 => ExhaustPopMode::Subtle,
        2 => ExhaustPopMode::Sport,
        3 => ExhaustPopMode::Loud,
        _ => ExhaustPopMode::Off,
    };
    if let Some((hash, intensity)) = st.exhaust_pops.tick(
        pop_mode,
        dt,
        rpm_now,
        top_rpm_now,
        gas_now,
        gear_now,
        lc_out.cut_pulse,
        veh.is_electric,
        veh.engine_running && !stalled_now,
    ) {
        unsafe {
            veh_controls::trigger_exhaust_event(base, veh.handle, hash, intensity);
        }
    }

    // Jake Brake (off-throttle diesel/ICE engine braking + pulsed exhaust lift rumble).
    let jake_mode = match JAKE_MODE.load(Relaxed) {
        1 => JakeBrakeMode::Trucks,
        2 => JakeBrakeMode::All,
        _ => JakeBrakeMode::Off,
    };
    let jake_out = st.jake.tick(
        jake_mode,
        f32_load(&JAKE_STRENGTH_BITS),
        dt,
        veh.is_heavy_truck,
        veh.is_electric,
        veh.engine_running && !stalled_now,
        speed,
        rpm_now,
        top_rpm_now,
        gas_now,
        clutch_now,
        parked,
        in_rev_now,
    );
    JAKE_ACTIVE.store(jake_out.active, Relaxed);
    if jake_out.active {
        wheel::physics::publish_engine_brake((jake_out.brake_force * 0.45).clamp(0.0, 0.45));
        unsafe {
            if !want_stopped_brake && !parked {
                veh_controls::write_pedal(base, veh.handle, true, jake_out.brake_force, 60);
            }
            if let Some((hash, intensity)) = jake_out.sound_pulse {
                veh_controls::trigger_exhaust_event(base, veh.handle, hash, intensity);
            }
        }
    } else {
        wheel::physics::publish_engine_brake(0.0);
    }

    // Cruise Control (toggle, +/- 5 mph/kmh step, brake/handbrake/clutch/P/R cancel).
    if CRUISE_TOGGLE_REQ.swap(false, Relaxed) {
        if !parked && !in_rev_now && !clutch_now && !lt_held {
            st.cruise.toggle(speed);
        } else {
            st.cruise.cancel();
        }
    }
    let c_step = CRUISE_STEP_REQ.swap(0, Relaxed);
    if c_step != 0 {
        let unit_step = if SPEEDO_METRIC.load(Relaxed) {
            5.0 / 3.6
        } else {
            5.0 / 2.236_936
        };
        st.cruise.step_target(c_step as f32 * unit_step);
    }
    let hb_now = HANDBRAKE_HELD.load(Relaxed);
    if hb_now {
        st.cruise.cancel();
    }
    if let Some(cc_thr) = st.cruise.tick(
        dt,
        speed,
        lt,
        clutch_now,
        parked,
        in_rev_now,
        stalled_now,
        veh.engine_running,
    ) {
        f32_store(
            &CRUISE_TARGET_MPS_BITS,
            st.cruise.target_mps().unwrap_or(0.0),
        );
        if gas_now < cc_thr {
            unsafe {
                veh_controls::write_pedal(base, veh.handle, false, cc_thr, 80);
            }
        }
    } else {
        f32_store(&CRUISE_TARGET_MPS_BITS, 0.0);
    }

    // Smarter engine wear (NativeTransmission #70: per-car redline threshold, EV/top-gear/coast
    // exemptions, mechanical over-rev detection, floored at 10% engine health).
    let shift_u = PENDING_SHIFT_DAMAGE_MHP.swap(0, Relaxed);
    if manual_driving && ENGINE_DAMAGE.load(Relaxed) {
        st.accum_damage_hp += st.wear.tick(SmartWearInput {
            enabled: true,
            scale: f32_load(&ENGINE_DAMAGE_SCALE_BITS),
            rpm: rpm_now,
            top_rpm: top_rpm_now,
            dt_sec: dt,
            gas: gas_now,
            gear: gear_now,
            top_gear: top_gear_now,
            clutch: clutch_now,
            parked,
            is_electric: veh.is_electric,
        });
        st.accum_damage_hp += shift_u as f32 * 1e-6;
        if st.accum_damage_hp >= 0.001 {
            if let Some(hp) = unsafe { veh_controls::get_engine_health(base, veh.ptr, veh.handle) }
            {
                let next_hp = apply_engine_damage_floor(hp, st.accum_damage_hp);
                if next_hp < hp {
                    unsafe {
                        veh_controls::set_engine_health(base, veh.ptr, veh.handle, next_hp);
                    }
                }
            }
            st.accum_damage_hp = 0.0;
        }
    } else {
        st.wear.reset();
        st.accum_damage_hp = 0.0;
    }

    // Opt-in engine stall & restart in manual mode.
    let stall_active =
        manual_in_car && STALL_ENGINE.load(Relaxed) && (manual_driving || STALLED.load(Relaxed));
    if stall_active {
        let clutch = CLUTCH.load(Relaxed);
        let gear = CURRENT_GEAR.load(Relaxed);
        if STALLED.load(Relaxed) {
            let want_restart = rt > 0.15 && (clutch || parked || gear <= 1);
            if want_restart {
                STALLED.store(false, Relaxed);
                st.stall_sec = 0.0;
                unsafe { veh_controls::set_engine_on(base, veh.ptr, true, false, false) };
                crate::log("transmission: engine restarted after stall");
            } else {
                unsafe { veh_controls::set_engine_on(base, veh.ptr, false, true, true) };
            }
        } else if veh.engine_running && manual_driving {
            let lugging = !parked
                && !clutch
                && speed <= STOPPED_SPEED_MS
                && ((gear >= 2 && rt < 0.15) || (gear >= 3 && rt > 0.25));
            if lugging {
                st.stall_sec += dt;
                if st.stall_sec >= STALL_HOLD_SEC {
                    STALLED.store(true, Relaxed);
                    st.stall_sec = 0.0;
                    unsafe { veh_controls::set_engine_on(base, veh.ptr, false, true, true) };
                    crate::log(&format!("transmission: engine stalled in gear {gear}"));
                }
            } else {
                st.stall_sec = 0.0;
            }
        } else {
            st.stall_sec = 0.0;
        }
    } else {
        st.stall_sec = 0.0;
        if STALLED.swap(false, Relaxed) {
            unsafe { veh_controls::set_engine_on(base, veh.ptr, true, false, false) };
        }
    }
}

pub fn install(base: usize, inst: &mut Install) -> bool {
    let ok = unsafe {
        inst.entry_ex(
            base + UPDATE,
            &UPDATE_PROLOGUE,
            Some(before_update),
            Some(after_update),
            None,
        )
    };
    if ok {
        crate::log(
            "transmission: hooked gearbox update +0x5199c60 (NativeTransmission v0.2.1 core)",
        );
    } else {
        crate::log("transmission: prologue mismatch or stage_ex unavailable at +0x5199c60");
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gb(engaged: i32) -> Box_ {
        Box_ {
            engaged,
            wanted: engaged,
            gears: 7,
            highest: 6,
            lowest: 0,
            reverse: 0,
            first: 1,
        }
    }

    #[test]
    fn own_shifts_are_not_outside_changes() {
        assert!(!outside_change(&gb(3), 2, 4));
        assert!(!outside_change(&gb(4), 3, 4));
        assert!(!outside_change(&gb(2), 3, 1));
        assert!(!outside_change(&gb(4), 4, 4));
        assert!(!outside_change(&gb(0), 1, 1));
        assert!(!outside_change(&gb(1), -1, 4));
    }

    #[test]
    fn quick_upshift_past_the_pin_is_caught() {
        assert!(escaped_pin((3, 3), 3, 4));
        assert!(escaped_pin((1, 1), 1, 2));
        assert!(!escaped_pin((0, 1), 1, 0));
        assert!(!escaped_pin((2, 4), 3, 4));
        assert!(!escaped_pin((3, 3), 5, 5));
        assert!(!escaped_pin((4, 4), 2, 3));
        assert!(!escaped_pin((1, 1), 3, 2));
        assert!(escaped_pin((4, 4), 2, 1));
        assert!(escaped_pin((2, 2), 4, 5));
    }

    #[test]
    fn repair_reset_is_an_outside_change() {
        assert!(outside_change(&gb(1), 4, 4));
        assert!(outside_change(&gb(5), 3, 3));
        assert!(outside_change(&gb(1), 3, 5));
    }

    #[test]
    fn decide_shifts_between_first_and_reverse_and_respects_over_rev() {
        let b = gb(1);
        assert_eq!(decide(&b, 1, -1, 1.15, |_| None), (0, 0)); // 1st -> R
        assert_eq!(decide(&b, 0, 1, 1.15, |_| None), (1, 0)); // R -> 1st
        assert_eq!(decide(&b, 3, -1, 1.15, |_| Some(1.25)), (3, 1)); // refused
        assert_eq!(decide(&b, 3, -1, 0.0, |_| Some(1.40)), (2, 0)); // guard off
    }

    #[test]
    fn limits_locks_out_reverse_in_forward_gears() {
        let b = gb(1);
        assert_eq!(limits(&b, 1), (1, 1));
        assert_eq!(limits(&b, 3), (3, 3));
        assert_eq!(limits(&b, 0), (0, 0));
    }

    #[test]
    fn trigger_routing_handles_forward_reverse_park_and_creep() {
        // Forward stopped + brake suppresses LT so game doesn't reverse.
        assert_eq!(
            route_manual_triggers(0.8, 0.0, false, 0.0, 0.0, false, false, false),
            (0.0, 0.0)
        );
        // Forward moving + brake passes LT through.
        assert_eq!(
            route_manual_triggers(0.8, 0.0, false, 10.0, 0.0, false, false, false),
            (0.8, 0.0)
        );
        // Forward off brakes with creep applies creep to RT.
        let (lt, rt) = route_manual_triggers(0.0, 0.0, false, 0.0, 0.12, false, false, false);
        assert_eq!(lt, 0.0);
        assert!((rt - 0.12).abs() < 1e-5);
        // Reverse: RT accelerates (routed to LT), LT brakes while moving (routed to RT).
        let (lt, rt) = route_manual_triggers(0.0, 0.7, true, 2.0, 0.0, false, false, false);
        assert!((lt - 0.7).abs() < 1e-5);
        assert_eq!(rt, 0.0);
        let (lt, rt) = route_manual_triggers(0.6, 0.0, true, 2.0, 0.0, false, false, false);
        assert_eq!(lt, 0.0);
        assert!((rt - 0.6).abs() < 1e-5);
        // Park: LT suppressed, RT passes freely.
        assert_eq!(
            route_manual_triggers(0.9, 0.5, false, 0.0, 0.1, true, false, false),
            (0.0, 0.5)
        );
    }

    #[test]
    fn brake_stays_a_brake_after_the_game_selects_reverse() {
        assert_eq!(
            route_manual_triggers(0.8, 0.0, false, 1.2, 0.0, false, false, true),
            (0.0, 0.0)
        );
        // Gas is never held back by it.
        assert_eq!(
            route_manual_triggers(0.0, 0.7, false, 1.2, 0.0, false, false, true),
            (0.0, 0.7)
        );
    }

    #[test]
    fn brake_reverses_swaps_pedals_only_in_reverse() {
        assert_eq!(pedals(0.8, 0.1, false, true), (0.8, 0.1));
        assert_eq!(pedals(0.8, 0.1, true, false), (0.8, 0.1));
        assert_eq!(pedals(0.8, 0.1, true, true), (0.1, 0.8));
        // LT drives backwards and RT brakes, using the triggers the game expects in reverse.
        let (brake, gas) = pedals(0.8, 0.0, true, true);
        assert_eq!(
            route_manual_triggers(brake, gas, true, 2.0, 0.0, false, false, false),
            (0.8, 0.0)
        );
        let (brake, gas) = pedals(0.0, 0.6, true, true);
        assert_eq!(
            route_manual_triggers(brake, gas, true, 2.0, 0.0, false, false, false),
            (0.0, 0.6)
        );
    }

    #[test]
    fn brake_changes_direction_only_at_a_standstill() {
        assert!(brake_changes_direction(0.8, 0.0, 0.2, false));
        assert!(!brake_changes_direction(0.8, 0.0, 3.0, false));
        assert!(!brake_changes_direction(0.8, 0.0, 0.2, true));
        assert!(!brake_changes_direction(0.8, 0.4, 0.2, false));
        assert!(!brake_changes_direction(0.0, 0.0, 0.0, false));
    }

    #[test]
    fn engine_wear_respects_grace_and_floor() {
        let mut t = 0.0;
        assert_eq!(
            compute_redline_damage_hp(true, 1.0, 6800.0, 7000.0, 2.0, &mut t),
            0.0
        );
        let dmg = compute_redline_damage_hp(true, 1.0, 6800.0, 7000.0, 1.0, &mut t);
        assert!(dmg > 0.0);
        assert_eq!(apply_engine_damage_floor(0.11, 0.05), ENGINE_DAMAGE_FLOOR);
        assert_eq!(apply_engine_damage_floor(0.08, 0.05), 0.08);
        assert!(compute_reverse_slam_damage_hp(true, 1.0, 10.0) > 0.0);
        assert_eq!(compute_reverse_slam_damage_hp(true, 1.0, 1.0), 0.0);
    }

    #[test]
    fn holding_dpad_up_gives_the_face_buttons_to_the_game_instead_of_shifting() {
        let t = Instant::now();
        let call = |side: &mut PadSide, btns: u32, dt_ms: u64, keys: (u32, u32)| {
            step(
                side,
                btns,
                t + Duration::from_millis(dt_ms),
                true,
                true,
                true,
                true,
                false,
                keys,
                pad::DOWN,
                pad::B,
                pad::RB,
                pad::Y,
                pad::X,
                pad::LB,
                [0; 7],
                true,
            )
        };
        let mut side = PadSide::new();
        let r = call(&mut side, pad::UP | pad::X, 0, (pad::B, pad::X));
        assert_eq!(r.shift, 0);
        assert_ne!(r.buttons & pad::X, 0, "X reaches the game while Up is held");
        let _ = call(&mut side, pad::UP, 40, (pad::B, pad::X));
        let r = call(&mut side, pad::UP | pad::X, 400, (pad::B, pad::X));
        assert_eq!(r.shift, 0, "a long press does not shift either");

        // With Up itself bound as a shift button it still shifts.
        let mut side = PadSide::new();
        let _ = call(&mut side, pad::UP, 0, (pad::UP, pad::X));
        let r = call(&mut side, 0, 60, (pad::UP, pad::X));
        assert_eq!(r.shift, 1, "Up as a shift button still shifts");
    }

    #[test]
    fn repair_and_visor_pad_combos_latch_and_ignore_reverse_order() {
        let mut side = PadSide::new();
        let t = Instant::now();
        let call = |side: &mut PadSide, btns: u32, dt_ms: u64| {
            step(
                side,
                btns,
                t + Duration::from_millis(dt_ms),
                true,
                true,
                true,
                true,
                false,
                (pad::B, pad::X),
                pad::DOWN,
                pad::B,
                pad::RB,
                pad::Y,
                pad::X,
                pad::LB,
                [pad::RS, pad::LS, pad::UP, 0, 0, 0, 0],
                true,
            )
        };

        // Reverse press order: hold Y first, then DOWN -> must NOT fire repair.
        let r1 = call(&mut side, pad::Y, 0);
        assert!(!r1.repair_triggered);
        assert_ne!(r1.buttons & pad::Y, 0);
        let r2 = call(&mut side, pad::Y | pad::DOWN, 20);
        assert!(!r2.repair_triggered);
        let _ = call(&mut side, 0, 40);

        // Normal press order: hold DOWN, then press Y -> fires once and strips Y.
        let _ = call(&mut side, pad::DOWN, 60);
        let r3 = call(&mut side, pad::DOWN | pad::Y, 80);
        assert!(r3.repair_triggered);
        assert_eq!(r3.buttons & pad::Y, 0);

        // Early release of DOWN while Y is still held -> Y stays swallowed (never leaks).
        let r4 = call(&mut side, pad::Y, 100);
        assert!(!r4.repair_triggered);
        assert_eq!(r4.buttons & pad::Y, 0);

        // Release Y -> latch clears.
        let _ = call(&mut side, 0, 120);

        // Same latch for visor combo (DOWN + LB).
        let _ = call(&mut side, pad::DOWN, 140);
        let v1 = call(&mut side, pad::DOWN | pad::LB, 160);
        assert!(v1.visor_toggled);
        assert_eq!(v1.buttons & pad::LB, 0);
        let v2 = call(&mut side, pad::LB, 180);
        assert!(!v2.visor_toggled);
        assert_eq!(v2.buttons & pad::LB, 0);
        let _ = call(&mut side, 0, 200);

        // Same latch for hazards (DOWN + RS), windows (DOWN + LS) and fuel (DOWN + UP).
        for (i, btn) in [pad::RS, pad::LS, pad::UP].into_iter().enumerate() {
            let at = 220 + 100 * i as u64;
            let _ = call(&mut side, pad::DOWN, at);
            let e1 = call(&mut side, pad::DOWN | btn, at + 20);
            assert_eq!(&e1.extra[..3], &[i == 0, i == 1, i == 2]);
            assert_eq!(e1.buttons & btn, 0);
            let e2 = call(&mut side, pad::DOWN | btn, at + 40);
            assert_eq!(&e2.extra[..3], &[false; 3]);
            let e3 = call(&mut side, btn, at + 60);
            assert_eq!((&e3.extra[..3], e3.buttons & btn), (&[false; 3][..], 0));
            let _ = call(&mut side, 0, at + 80);
        }
    }

    #[test]
    fn filter_pad_zeros_triggers_and_sticks_while_overlay_open() {
        let _guard = crate::overlay_menu::TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        // Prime TRIGGERS[0] as if braking before opening menu.
        f32_store(&TRIGGERS[0], 0.9);
        f32_store(&TRIGGERS[1], 0.5);

        crate::overlay_menu::toggle();
        assert!(crate::overlay_menu::is_open());

        let out = filter_pad(pad::A | pad::MENU, 0.8, 0.7, 0.6, -0.5, 0.4, -0.3, now);
        assert_eq!(out.buttons, pad::MENU);
        assert_eq!(out.left_trigger, 0.0);
        assert_eq!(out.right_trigger, 0.0);
        assert_eq!(out.left_x, 0.0);
        assert_eq!(out.left_y, 0.0);
        assert_eq!(out.right_x, 0.0);
        assert_eq!(out.right_y, 0.0);
        assert!(
            !brake_held(),
            "TRIGGERS[0] must be cleared while overlay open"
        );

        crate::overlay_menu::close_if_open();
    }

    #[test]
    fn keyboard_driver_keeps_own_gearbox_among_idle_npcs() {
        const MINE: u64 = 0x1000;
        const NPC: u64 = 0x2000;
        // Pad trigger at zero while the player floors it on keyboard: matching picks the NPC.
        let mut finder = Finder {
            candidates: Vec::new(),
            player: 0,
        };
        for now in 0..100 {
            finder.see(MINE, 1.0, 0.0, false, now);
            finder.see(NPC, 0.0, 0.0, false, now);
        }
        assert_eq!(finder.player, NPC);
        // The transmission component decides once the update has been seen with its address.
        assert_eq!(ecs_player(NPC, MINE, 0), None);
        assert_eq!(ecs_player(MINE, MINE, 0), Some(true));
        assert_eq!(ecs_player(NPC, MINE, MINE), Some(false));
        assert_eq!(ecs_player(MINE, 0, MINE), None);
    }

    #[test]
    fn keyboard_gas_is_not_treated_as_off_gas() {
        assert!(!off_gas(0.0, 1.0));
        assert!(!off_gas(1.0, 0.0));
        assert!(off_gas(0.0, REVERSE_LIGHT_LT));
        assert!(off_gas(0.0, CLUTCH_COAST_RT));
    }

    #[test]
    fn drive_saved_tracks_multiple_gearboxes_and_never_saves_drive_none() {
        {
            let mut list = DRIVE_SAVED.lock().unwrap_or_else(PoisonError::into_inner);
            list.clear();
        }
        // Two different gearboxes decoupled in the same frame (e.g. provisional Park + NPC).
        assert!(save_drive_state(0x1000, 1));
        assert!(save_drive_state(0x2000, 2));
        // Re-saving DRIVE_NONE (3) must be rejected and must not clobber existing state.
        assert!(!save_drive_state(0x1000, DRIVE_NONE));
        assert!(!save_drive_state(0x3000, DRIVE_NONE));
        // Re-saving another valid state for an already-saved gearbox keeps original state.
        assert!(save_drive_state(0x1000, 4));

        assert_eq!(take_saved_drive_state(0x1000), Some(1));
        assert_eq!(take_saved_drive_state(0x1000), None);
        assert_eq!(take_saved_drive_state(0x2000), Some(2));
        assert_eq!(take_saved_drive_state(0x2000), None);
    }

    #[test]
    fn gamepad_cruise_double_taps_b_in_auto_and_ls_in_manual() {
        let t = Instant::now();
        let mut side = PadSide::new();
        let run = |side: &mut PadSide, btns: u32, dt_ms: u64, manual: bool| {
            step(
                side,
                btns,
                t + Duration::from_millis(dt_ms),
                true,
                true,
                manual,
                true,
                false,
                (pad::B, pad::X),
                pad::DOWN,
                pad::B,
                pad::RB,
                0,
                0,
                0,
                [0; 7],
                true,
            )
        };

        // Auto mode: double-tap B toggles cruise without leaking B to the game.
        let r1 = run(&mut side, pad::B, 0, false);
        assert!(!r1.extra[5] && (r1.buttons & pad::B) == 0);
        let r2 = run(&mut side, 0, 60, false);
        assert!(!r2.extra[5] && (r2.buttons & pad::B) == 0);
        let r3 = run(&mut side, pad::B, 140, false);
        assert!(r3.extra[5], "second B tap in Auto should toggle cruise");
        assert_eq!(r3.buttons & pad::B, 0, "second B tap must be swallowed");
        let _ = run(&mut side, 0, 200, false);

        // Auto mode: single tap B replays a pulse to the game after the double-tap window.
        let _ = run(&mut side, pad::B, 600, false);
        let _ = run(&mut side, 0, 660, false);
        let r4 = run(&mut side, 0, 1000, false);
        assert!(!r4.extra[5]);
        assert_ne!(r4.buttons & pad::B, 0, "single tap B must replay to game");

        // Manual mode: double-tap B shifts up twice and NEVER triggers cruise.
        let _ = run(&mut side, pad::B, 1500, true);
        let s1 = run(&mut side, 0, 1560, true);
        let _ = run(&mut side, pad::B, 1620, true);
        let s2 = run(&mut side, 0, 1680, true);
        assert_eq!((s1.shift, s2.shift), (1, 1));
        assert!(!s1.extra[5] && !s2.extra[5]);

        // Manual mode: double-click LS (left stick) toggles cruise without honking.
        let m1 = run(&mut side, pad::LS, 2000, true);
        assert!(!m1.extra[5] && (m1.buttons & pad::LS) == 0);
        let _ = run(&mut side, 0, 2060, true);
        let m2 = run(&mut side, pad::LS, 2140, true);
        assert!(
            m2.extra[5],
            "second LS click in Manual should toggle cruise"
        );
        assert_eq!(m2.buttons & pad::LS, 0, "second LS click must be swallowed");
        let _ = run(&mut side, 0, 2200, true);

        // Manual mode: holding LS > 220ms passes through so horn still works.
        let _ = run(&mut side, pad::LS, 2600, true);
        let hold = run(&mut side, pad::LS, 2900, true);
        assert!(!hold.extra[5]);
        assert_ne!(
            hold.buttons & pad::LS,
            0,
            "held LS must pass through for horn"
        );
    }

    #[test]
    fn boat_and_aircraft_allow_repair_and_hud_cycle_hotkeys() {
        // Cycling the layout saves, so this must not run alongside the ini watcher test.
        let _guard = crate::overlay_menu::TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let prev_any = IN_ANY_VEH.swap(1, Relaxed);
        let prev_land = IN_LAND_VEH.swap(0, Relaxed);
        let prev_rep = KB_REPAIR.swap(b'R' as u32, Relaxed);
        let prev_hud = KB_HUD_CYCLE.swap(b'0' as u32, Relaxed);

        let now = Instant::now();
        let stripped = filter_keyboard(b"R", false, now);
        assert!(stripped.contains(&b'R'));
        let stripped_hud = filter_keyboard(b"0", false, now + Duration::from_millis(20));
        assert!(stripped_hud.contains(&b'0'));
        // Reset keyboard edge latches.
        let _ = filter_keyboard(&[], false, now + Duration::from_millis(40));

        IN_ANY_VEH.store(prev_any, Relaxed);
        IN_LAND_VEH.store(prev_land, Relaxed);
        KB_REPAIR.store(prev_rep, Relaxed);
        KB_HUD_CYCLE.store(prev_hud, Relaxed);
    }

    #[test]
    fn clear_wanted_hotkey_works_on_foot_and_in_vehicle() {
        let t = Instant::now();
        let mut side = PadSide::new();
        let run = |side: &mut PadSide, btns: u32, dt_ms: u64, in_car: bool, in_any_veh: bool| {
            step(
                side,
                btns,
                t + Duration::from_millis(dt_ms),
                in_car,
                in_any_veh,
                false,
                true,
                false,
                (pad::B, pad::X),
                pad::DOWN,
                pad::B,
                pad::RB,
                0,
                pad::Y,
                0,
                [0; 7],
                true,
            )
        };

        // On foot: DOWN + Y fires once and swallows Y until released.
        let _ = run(&mut side, pad::DOWN, 0, false, false);
        let c1 = run(&mut side, pad::DOWN | pad::Y, 20, false, false);
        assert!(c1.clear_wanted_triggered);
        assert_eq!(c1.buttons & pad::Y, 0);
        let c2 = run(&mut side, pad::DOWN | pad::Y, 40, false, false);
        assert!(!c2.clear_wanted_triggered);
        assert_eq!(c2.buttons & pad::Y, 0);
        let c3 = run(&mut side, pad::Y, 60, false, false);
        assert!(!c3.clear_wanted_triggered);
        assert_eq!(c3.buttons & pad::Y, 0);
        let _ = run(&mut side, 0, 80, false, false);

        // In vehicle: DOWN + Y also fires once.
        let _ = run(&mut side, pad::DOWN, 120, true, true);
        let c4 = run(&mut side, pad::DOWN | pad::Y, 140, true, true);
        assert!(c4.clear_wanted_triggered);
        assert_eq!(c4.buttons & pad::Y, 0);
        let _ = run(&mut side, 0, 160, true, true);

        // Keyboard hotkey works on foot (IN_ANY_VEH == 0).
        let _guard = crate::overlay_menu::TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let prev_any = IN_ANY_VEH.swap(0, Relaxed);
        let prev_cw = KB_CLEAR_WANTED.swap(b'C' as u32, Relaxed);
        let stripped = filter_keyboard(b"C", false, t + Duration::from_millis(200));
        assert!(stripped.contains(&b'C'));
        let _ = filter_keyboard(&[], false, t + Duration::from_millis(220));
        IN_ANY_VEH.store(prev_any, Relaxed);
        KB_CLEAR_WANTED.store(prev_cw, Relaxed);
    }
}
