//! Pure, testable drivetrain assists and driving feel controllers for Villain-FPV:
//! - Smarter per-car redline & mechanical over-rev engine wear (NativeTransmission #70, limits from v0.9.1)
//! - Launch Control (2-step staging + traction ramp)
//! - Exhaust Pops (off-throttle overrun, upshift, and 2-step bursts)
//! - Jake Brake (off-throttle diesel/truck engine braking + pulsed exhaust lift rumble)
//! - Cruise Control (PI speed hold, +/- step, brake/clutch/gear cancel)
//! - Keyboard & Gamepad Soft Throttle (double-tap W full-gas unlock + progressive pad curve)

use std::time::{Duration, Instant};

use crate::drivecam::veh_controls::{EXHAUST_CRACKLE_HASH, EXHAUST_LIFT_HASH, EXHAUST_POP_HASH};

// ---- Modes -------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMode {
    Off,
    Comfort,
    Sport,
    Aggressive,
}

impl LaunchMode {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Comfort => "comfort",
            Self::Sport => "sport",
            Self::Aggressive => "aggressive",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Comfort => "Comfort",
            Self::Sport => "Sport",
            Self::Aggressive => "Aggressive",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "none" => Self::Off,
            "comfort" | "low" | "soft" => Self::Comfort,
            "sport" | "med" | "medium" | "1" | "on" | "true" => Self::Sport,
            "aggressive" | "high" | "race" => Self::Aggressive,
            _ => return None,
        })
    }

    pub fn next_cycle(self) -> Self {
        match self {
            Self::Off => Self::Comfort,
            Self::Comfort => Self::Sport,
            Self::Sport => Self::Aggressive,
            Self::Aggressive => Self::Off,
        }
    }

    pub fn prev_cycle(self) -> Self {
        match self {
            Self::Off => Self::Aggressive,
            Self::Comfort => Self::Off,
            Self::Sport => Self::Comfort,
            Self::Aggressive => Self::Sport,
        }
    }

    fn target_rpm_frac(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Comfort => 0.48,
            Self::Sport => 0.62,
            Self::Aggressive => 0.78,
        }
    }

    fn ramp_secs(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Comfort => 0.55,
            Self::Sport => 0.40,
            Self::Aggressive => 0.28,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExhaustPopMode {
    Off,
    Subtle,
    Sport,
    Loud,
}

impl ExhaustPopMode {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Subtle => "subtle",
            Self::Sport => "sport",
            Self::Loud => "loud",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Subtle => "Subtle",
            Self::Sport => "Sport",
            Self::Loud => "Loud",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "none" => Self::Off,
            "subtle" | "low" => Self::Subtle,
            "sport" | "med" | "medium" | "1" | "on" | "true" => Self::Sport,
            "loud" | "high" | "aggressive" => Self::Loud,
            _ => return None,
        })
    }

    pub fn next_cycle(self) -> Self {
        match self {
            Self::Off => Self::Subtle,
            Self::Subtle => Self::Sport,
            Self::Sport => Self::Loud,
            Self::Loud => Self::Off,
        }
    }

    pub fn prev_cycle(self) -> Self {
        match self {
            Self::Off => Self::Loud,
            Self::Subtle => Self::Off,
            Self::Sport => Self::Subtle,
            Self::Loud => Self::Sport,
        }
    }

    fn intensity(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Subtle => 0.45,
            Self::Sport => 0.75,
            Self::Loud => 1.0,
        }
    }

    fn burst_count(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Subtle => 2,
            Self::Sport => 3,
            Self::Loud => 5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JakeBrakeMode {
    Off,
    Trucks,
    All,
}

impl JakeBrakeMode {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Trucks => "trucks",
            Self::All => "all",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Trucks => "Trucks Only",
            Self::All => "All ICE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "none" => Self::Off,
            "trucks" | "truck" | "heavy" | "diesel" | "1" | "on" | "true" => Self::Trucks,
            "all" | "any" => Self::All,
            _ => return None,
        })
    }

    pub fn next_cycle(self) -> Self {
        match self {
            Self::Off => Self::Trucks,
            Self::Trucks => Self::All,
            Self::All => Self::Off,
        }
    }

    pub fn prev_cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::Trucks => Self::Off,
            Self::All => Self::Trucks,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadSoftThrottleMode {
    Off,
    Curve,
    Cap,
}

impl PadSoftThrottleMode {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Curve => "curve",
            Self::Cap => "cap",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Curve => "Smooth Curve",
            Self::Cap => "Soft Cap",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "none" => Self::Off,
            "curve" | "progressive" | "smooth" | "1" | "on" | "true" => Self::Curve,
            "cap" | "doubletap" | "softcap" => Self::Cap,
            _ => return None,
        })
    }

    pub fn next_cycle(self) -> Self {
        match self {
            Self::Off => Self::Curve,
            Self::Curve => Self::Cap,
            Self::Cap => Self::Off,
        }
    }

    pub fn prev_cycle(self) -> Self {
        match self {
            Self::Off => Self::Cap,
            Self::Curve => Self::Off,
            Self::Cap => Self::Curve,
        }
    }
}

// ---- Smarter Engine Wear (NativeTransmission #70) ----------------------------

const REDLINE_BASE_PER_SEC: f32 = 0.004;
const UNLOADED_GRACE_SEC: f32 = 3.0;
const LOADED_GRACE_SEC: f32 = 4.0;
const OVERREV_GRACE_SEC: f32 = 0.35;
/// Smooth Curve: the part of the trigger that stays linear, the rest follows `rt^2`.
const CURVE_LINEAR_SHARE: f32 = 0.4;
/// Soft Cap: trigger travel at which the cap starts easing up to full throttle.
const CAP_FULL_START: f32 = 0.8;
/// Over 122% of the nominal top RPM is true mechanical overspin; stock pulls reach about 120%
/// (NativeTransmission v0.9.1, `kMechanicalOverRevShare`).
const OVERREV_SHARE: f32 = 1.22;
/// Throttle needed before sustained redline time counts (coasting and engine braking are safe).
const REDLINE_MIN_THROTTLE: f32 = 0.35;

#[derive(Clone, Copy, Debug, Default)]
pub struct SmartWearInput {
    pub enabled: bool,
    pub scale: f32,
    pub rpm: f32,
    pub top_rpm: f32,
    pub dt_sec: f32,
    pub gas: f32,
    pub gear: i32,
    pub top_gear: i32,
    pub clutch: bool,
    pub parked: bool,
    pub is_electric: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SmartWearState {
    pub loaded_sec: f32,
    pub unloaded_sec: f32,
    pub overrev_sec: f32,
}

impl SmartWearState {
    pub const fn new() -> Self {
        Self {
            loaded_sec: 0.0,
            unloaded_sec: 0.0,
            overrev_sec: 0.0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Per-car redline wear threshold: 97.0% for low-revving engines (<=5500 RPM) up to
    /// 98.5% for high-revving engines (>=8500 RPM).
    pub fn redline_threshold(top_rpm: f32) -> f32 {
        let t = ((top_rpm - 5500.0) / 3000.0).clamp(0.0, 1.0);
        0.970 + 0.015 * t
    }

    /// Computes engine health wear delta for this frame while exempting EVs, off-throttle
    /// coasting, and normal top-gear highway cruising.
    pub fn tick(&mut self, i: SmartWearInput) -> f32 {
        if !i.enabled
            || i.is_electric
            || !i.scale.is_finite()
            || i.scale <= 0.0
            || !i.top_rpm.is_finite()
            || i.top_rpm <= 500.0
            || !i.rpm.is_finite()
            || !i.dt_sec.is_finite()
            || i.dt_sec <= 0.0
        {
            self.reset();
            return 0.0;
        }
        let share = i.rpm / i.top_rpm;
        let decay = |t: &mut f32| *t = (*t - i.dt_sec * 2.0).max(0.0);

        // Mechanical over-rev (> 122% of redline) always counts regardless of gear or gas.
        if share > OVERREV_SHARE {
            self.overrev_sec += i.dt_sec;
            decay(&mut self.loaded_sec);
            decay(&mut self.unloaded_sec);
            if self.overrev_sec > OVERREV_GRACE_SEC {
                let mult = (1.5 + (share - OVERREV_SHARE) * 5.0).clamp(1.5, 3.0);
                return REDLINE_BASE_PER_SEC * i.scale * mult * i.dt_sec;
            }
            return 0.0;
        }
        decay(&mut self.overrev_sec);

        let thresh = Self::redline_threshold(i.top_rpm);
        let on_gas = i.gas >= REDLINE_MIN_THROTTLE;
        let unloaded = i.parked || i.clutch || i.gear == 0;
        let in_top_gear = i.top_gear > 0 && i.gear >= i.top_gear;

        if !on_gas || share < thresh || (!unloaded && in_top_gear) {
            decay(&mut self.loaded_sec);
            decay(&mut self.unloaded_sec);
            return 0.0;
        }

        if unloaded {
            self.unloaded_sec += i.dt_sec;
            decay(&mut self.loaded_sec);
            if self.unloaded_sec > UNLOADED_GRACE_SEC {
                return REDLINE_BASE_PER_SEC * i.scale * 0.85 * i.dt_sec;
            }
        } else {
            self.loaded_sec += i.dt_sec;
            decay(&mut self.unloaded_sec);
            if self.loaded_sec > LOADED_GRACE_SEC {
                return REDLINE_BASE_PER_SEC * i.scale * i.dt_sec;
            }
        }
        0.0
    }
}

// ---- Launch Control (2-Step) -------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaunchOutput {
    /// True while staged on the 2-step limiter.
    pub staged: bool,
    /// True during the post-release traction ramp.
    pub launching: bool,
    /// Optional throttle cap (`0.0..=1.0`) to apply on this frame.
    pub throttle_override: Option<f32>,
    /// True on the exact tick a 2-step ignition cut bounces (can trigger an exhaust pop).
    pub cut_pulse: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LaunchControlState {
    staged: bool,
    ramp_elapsed: f32,
    ramping: bool,
    cut_active: bool,
    bounce_timer: f32,
}

impl LaunchControlState {
    pub const fn new() -> Self {
        Self {
            staged: false,
            ramp_elapsed: 0.0,
            ramping: false,
            cut_active: false,
            bounce_timer: 0.0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        mode: LaunchMode,
        dt: f32,
        speed_ms: f32,
        rpm: f32,
        top_rpm: f32,
        gas: f32,
        brake: f32,
        clutch: bool,
        gear: i32,
        parked: bool,
        is_electric: bool,
    ) -> LaunchOutput {
        let idle_out = LaunchOutput {
            staged: false,
            launching: false,
            throttle_override: None,
            cut_pulse: false,
        };
        if mode == LaunchMode::Off
            || is_electric
            || parked
            || gear < 0
            || !top_rpm.is_finite()
            || top_rpm < 1000.0
            || !dt.is_finite()
            || dt < 0.0
        {
            self.reset();
            return idle_out;
        }

        let holding = brake > 0.25 || clutch;
        let stopped = speed_ms <= 1.2;
        let gear_ok = gear == 1 || gear == 0;
        let want_stage = stopped && gear_ok && holding && gas >= 0.35;

        if want_stage {
            self.staged = true;
            self.ramping = false;
            self.ramp_elapsed = 0.0;
            let target_rpm = top_rpm * mode.target_rpm_frac();
            let hi = target_rpm + top_rpm * 0.018;
            let lo = target_rpm - top_rpm * 0.025;
            self.bounce_timer += dt;
            let mut cut_pulse = false;
            if rpm >= hi {
                if !self.cut_active {
                    self.cut_active = true;
                    if self.bounce_timer >= 0.085 {
                        self.bounce_timer = 0.0;
                        cut_pulse = true;
                    }
                }
            } else if rpm <= lo {
                self.cut_active = false;
            }
            let throttle_override = Some(if self.cut_active { 0.0 } else { gas.min(0.85) });
            return LaunchOutput {
                staged: true,
                launching: false,
                throttle_override,
                cut_pulse,
            };
        }

        if self.staged {
            // Released brake/clutch while on gas -> enter traction launch ramp!
            self.staged = false;
            self.cut_active = false;
            if gas >= 0.35 && !holding && speed_ms < 15.0 {
                self.ramping = true;
                self.ramp_elapsed = 0.0;
            }
        }

        if self.ramping {
            let dur = mode.ramp_secs();
            self.ramp_elapsed += dt;
            if self.ramp_elapsed >= dur || gas < 0.20 || brake > 0.15 {
                self.ramping = false;
                return idle_out;
            }
            let t = (self.ramp_elapsed / dur).clamp(0.0, 1.0);
            let floor = match mode {
                LaunchMode::Comfort => 0.45,
                LaunchMode::Sport => 0.60,
                LaunchMode::Aggressive => 0.72,
                LaunchMode::Off => 1.0,
            };
            let cap = floor + (1.0 - floor) * t;
            return LaunchOutput {
                staged: false,
                launching: true,
                throttle_override: Some(gas.min(cap)),
                cut_pulse: false,
            };
        }

        idle_out
    }
}

// ---- Exhaust Pops ------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub struct ExhaustPopState {
    prev_gas: f32,
    prev_gear: i32,
    burst_remaining: u8,
    cooldown_sec: f32,
    seed: u32,
}

impl ExhaustPopState {
    pub const fn new() -> Self {
        Self {
            prev_gas: 0.0,
            prev_gear: 0,
            burst_remaining: 0,
            cooldown_sec: 0.0,
            seed: 0x1337_cafe,
        }
    }

    pub fn reset(&mut self) {
        self.prev_gas = 0.0;
        self.prev_gear = 0;
        self.burst_remaining = 0;
        self.cooldown_sec = 0.0;
    }

    fn next_unit(&mut self) -> f32 {
        // Simple xorshift32 for deterministic, non-robotic pop spacing.
        let mut x = if self.seed == 0 {
            0x9e37_79b9
        } else {
            self.seed
        };
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x & 0xffff) as f32 / 65535.0
    }

    /// Returns `Some((event_hash, intensity))` when an exhaust pop should fire this frame.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        mode: ExhaustPopMode,
        dt: f32,
        rpm: f32,
        top_rpm: f32,
        gas: f32,
        gear: i32,
        launch_cut_pulse: bool,
        is_electric: bool,
        engine_running: bool,
    ) -> Option<(u32, f32)> {
        if mode == ExhaustPopMode::Off
            || is_electric
            || !engine_running
            || !top_rpm.is_finite()
            || top_rpm < 1000.0
            || !dt.is_finite()
            || dt < 0.0
        {
            self.reset();
            return None;
        }
        let share = (rpm / top_rpm).clamp(0.0, 1.5);
        self.cooldown_sec = (self.cooldown_sec - dt).max(0.0);

        let lift_off = self.prev_gas >= 0.42 && gas < 0.08 && share >= 0.46;
        let upshift =
            self.prev_gear >= 1 && gear > self.prev_gear && self.prev_gas >= 0.45 && share >= 0.52;
        self.prev_gas = gas;
        self.prev_gear = gear;

        if launch_cut_pulse {
            self.cooldown_sec = 0.075;
            return Some((EXHAUST_POP_HASH, mode.intensity()));
        }

        if upshift && self.cooldown_sec <= 0.0 {
            self.cooldown_sec = 0.14;
            return Some((EXHAUST_CRACKLE_HASH, (mode.intensity() * 0.90).min(1.0)));
        }

        if lift_off {
            self.burst_remaining = self.burst_remaining.max(mode.burst_count());
        }

        // Cancel overrun burst if driver gets back on throttle or RPM falls near idle.
        if gas >= 0.18 || share < 0.30 {
            self.burst_remaining = 0;
        }

        if self.burst_remaining > 0 && self.cooldown_sec <= 0.0 {
            self.burst_remaining -= 1;
            let r = self.next_unit();
            self.cooldown_sec = 0.075 + r * 0.095;
            let hash = if r > 0.55 {
                EXHAUST_CRACKLE_HASH
            } else {
                EXHAUST_LIFT_HASH
            };
            let intensity = (mode.intensity() * (0.72 + 0.28 * r)).clamp(0.25, 1.0);
            return Some((hash, intensity));
        }

        None
    }
}

// ---- Jake Brake (Engine Compression Brake) -----------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JakeBrakeOutput {
    pub active: bool,
    /// Deceleration pedal value (`0.0..=0.45`) to feed into vehicle braking.
    pub brake_force: f32,
    /// Optional exhaust rumble pulse `(event_hash, intensity)`.
    pub sound_pulse: Option<(u32, f32)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct JakeBrakeState {
    pulse_timer: f32,
}

impl JakeBrakeState {
    pub const fn new() -> Self {
        Self { pulse_timer: 0.0 }
    }

    pub fn reset(&mut self) {
        self.pulse_timer = 0.0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        mode: JakeBrakeMode,
        strength: f32,
        dt: f32,
        is_heavy_truck: bool,
        is_electric: bool,
        engine_running: bool,
        speed_ms: f32,
        rpm: f32,
        top_rpm: f32,
        gas: f32,
        clutch: bool,
        parked: bool,
        in_reverse: bool,
    ) -> JakeBrakeOutput {
        let off = JakeBrakeOutput {
            active: false,
            brake_force: 0.0,
            sound_pulse: None,
        };
        let allowed = match mode {
            JakeBrakeMode::Off => false,
            JakeBrakeMode::Trucks => is_heavy_truck,
            JakeBrakeMode::All => true,
        };
        if !allowed
            || is_electric
            || !engine_running
            || parked
            || in_reverse
            || clutch
            || gas >= 0.05
            || speed_ms < 3.0
            || !top_rpm.is_finite()
            || top_rpm < 1000.0
            || !dt.is_finite()
            || dt < 0.0
        {
            self.pulse_timer = 0.0;
            return off;
        }
        let share = (rpm / top_rpm).clamp(0.0, 1.2);
        if share < 0.28 {
            self.pulse_timer = 0.0;
            return off;
        }
        let str_mult = strength.clamp(0.2, 2.0);
        let brake_force = (0.10 + 0.22 * share) * str_mult;
        let brake_force = brake_force.clamp(0.05, 0.48);

        // Pulse frequency scales with RPM: faster staccato chatter at higher revs.
        let period = (0.125 - 0.055 * share.min(1.0)).clamp(0.068, 0.13);
        self.pulse_timer += dt;
        let sound_pulse = if self.pulse_timer >= period {
            self.pulse_timer = 0.0;
            Some((EXHAUST_LIFT_HASH, (0.50 + 0.45 * share).clamp(0.35, 1.0)))
        } else {
            None
        };
        JakeBrakeOutput {
            active: true,
            brake_force,
            sound_pulse,
        }
    }
}

// ---- Cruise Control ----------------------------------------------------------

pub const CRUISE_MIN_MPS: f32 = 5.0; // ~11 mph / 18 km/h
pub const CRUISE_MAX_MPS: f32 = 90.0; // ~201 mph / 324 km/h

#[derive(Clone, Copy, Debug, Default)]
pub struct CruiseState {
    target_mps: Option<f32>,
    integral: f32,
}

impl CruiseState {
    pub const fn new() -> Self {
        Self {
            target_mps: None,
            integral: 0.0,
        }
    }

    pub fn target_mps(&self) -> Option<f32> {
        self.target_mps
    }

    pub fn cancel(&mut self) {
        self.target_mps = None;
        self.integral = 0.0;
    }

    /// Toggles cruise control. Engaging requires `speed_ms >= CRUISE_MIN_MPS`.
    /// Returns true if cruise is now active.
    pub fn toggle(&mut self, speed_ms: f32) -> bool {
        if self.target_mps.is_some() {
            self.cancel();
            false
        } else if speed_ms.is_finite() && speed_ms >= CRUISE_MIN_MPS {
            self.target_mps = Some(speed_ms.clamp(CRUISE_MIN_MPS, CRUISE_MAX_MPS));
            self.integral = 0.18;
            true
        } else {
            false
        }
    }

    pub fn step_target(&mut self, delta_mps: f32) {
        if let Some(t) = self.target_mps {
            self.target_mps = Some((t + delta_mps).clamp(CRUISE_MIN_MPS, CRUISE_MAX_MPS));
        }
    }

    /// Computes cruise throttle (`0.0..=0.85`). Returns `None` when inactive or cancelled.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        dt: f32,
        speed_ms: f32,
        brake: f32,
        clutch: bool,
        parked: bool,
        in_reverse: bool,
        stalled: bool,
        engine_running: bool,
    ) -> Option<f32> {
        let target = self.target_mps?;
        if brake > 0.05
            || clutch
            || parked
            || in_reverse
            || stalled
            || !engine_running
            || !speed_ms.is_finite()
            || speed_ms < 2.0
        {
            self.cancel();
            return None;
        }
        let err = target - speed_ms;
        if dt.is_finite() && dt > 0.0 && dt <= 0.25 {
            self.integral = (self.integral + err * 0.06 * dt).clamp(0.0, 0.65);
        }
        let throttle = (self.integral + err * 0.18).clamp(0.0, 0.85);
        Some(throttle)
    }
}

// ---- Soft Throttle (Keyboard & Xbox/Gamepad) ---------------------------------

const DOUBLE_TAP_MS: u64 = 320;

#[derive(Clone, Copy, Debug)]
pub struct KbSoftThrottle {
    was_down: bool,
    last_release: Option<Instant>,
    full_unlocked: bool,
}

impl KbSoftThrottle {
    pub const fn new() -> Self {
        Self {
            was_down: false,
            last_release: None,
            full_unlocked: false,
        }
    }

    pub fn reset(&mut self) {
        self.was_down = false;
        self.last_release = None;
        self.full_unlocked = false;
    }

    /// Steps keyboard `W` soft throttle. Returns `Some(cap)` when `W` should be capped below 100%,
    /// or `None` when full throttle is allowed (disabled, not pressing `W`, or double-tapped `W`).
    pub fn step(&mut self, enabled: bool, w_down: bool, cap: f32, now: Instant) -> Option<f32> {
        if !enabled {
            self.reset();
            return None;
        }
        if w_down && !self.was_down {
            let quick_repress = self.last_release.is_some_and(|t| {
                now.saturating_duration_since(t) <= Duration::from_millis(DOUBLE_TAP_MS)
            });
            self.full_unlocked = quick_repress;
        } else if !w_down && self.was_down {
            self.last_release = Some(now);
            self.full_unlocked = false;
        }
        self.was_down = w_down;
        if w_down && !self.full_unlocked {
            Some(cap.clamp(0.15, 0.90))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PadSoftThrottle {
    was_pressed: bool,
    last_release: Option<Instant>,
    full_unlocked: bool,
}

impl PadSoftThrottle {
    pub const fn new() -> Self {
        Self {
            was_pressed: false,
            last_release: None,
            full_unlocked: false,
        }
    }

    pub fn reset(&mut self) {
        self.was_pressed = false;
        self.last_release = None;
        self.full_unlocked = false;
    }

    /// Shapes raw gamepad gas (`0..=1`) according to `mode`:
    /// - `Off`: pass through unchanged.
    /// - `Curve`: gentle low-end curve, `rt * (0.4 + 0.6 * rt)`: finer than linear near the top of
    ///   the idle zone, never flat, and full pull gives `1.0`.
    /// - `Cap`: a partial pull is scaled to `cap`; the last fifth of the trigger travel eases up to
    ///   full throttle, so one firm pull gives `1.0`. A double-pull within 320 ms still gives the
    ///   unscaled trigger straight away.
    pub fn shape(&mut self, mode: PadSoftThrottleMode, raw_rt: f32, cap: f32, now: Instant) -> f32 {
        let rt = raw_rt.clamp(0.0, 1.0);
        match mode {
            PadSoftThrottleMode::Off => {
                self.reset();
                rt
            }
            PadSoftThrottleMode::Curve => {
                self.reset();
                rt * (CURVE_LINEAR_SHARE + (1.0 - CURVE_LINEAR_SHARE) * rt)
            }
            PadSoftThrottleMode::Cap => {
                let pressed = rt > 0.12;
                if pressed && !self.was_pressed {
                    let quick = self.last_release.is_some_and(|t| {
                        now.saturating_duration_since(t) <= Duration::from_millis(DOUBLE_TAP_MS)
                    });
                    self.full_unlocked = quick;
                } else if !pressed && self.was_pressed {
                    self.last_release = Some(now);
                    self.full_unlocked = false;
                }
                self.was_pressed = pressed;
                if self.full_unlocked {
                    rt
                } else {
                    let capped = rt * cap.clamp(0.15, 0.90);
                    let t = ((rt - CAP_FULL_START) / (1.0 - CAP_FULL_START)).clamp(0.0, 1.0);
                    capped + (rt - capped) * t * t * (3.0 - 2.0 * t)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_wear_exempts_ev_top_gear_and_coasting_but_catches_overrev() {
        let mut st = SmartWearState::new();
        let base = SmartWearInput {
            enabled: true,
            scale: 1.0,
            rpm: 6900.0,
            top_rpm: 7000.0,
            dt_sec: 1.0,
            gas: 0.9,
            gear: 3,
            top_gear: 6,
            clutch: false,
            parked: false,
            is_electric: false,
        };
        // EV is always exempt.
        assert_eq!(
            st.tick(SmartWearInput {
                is_electric: true,
                ..base
            }),
            0.0
        );
        // Top gear highway cruising at redline is exempt.
        for _ in 0..10 {
            assert_eq!(st.tick(SmartWearInput { gear: 6, ..base }), 0.0);
        }
        // Off-throttle coasting is exempt.
        for _ in 0..10 {
            assert_eq!(st.tick(SmartWearInput { gas: 0.0, ..base }), 0.0);
        }
        // Lower-gear sustained redline waits 4s grace, then wears.
        for _ in 0..4 {
            assert_eq!(st.tick(base), 0.0);
        }
        assert!(st.tick(base) > 0.0);

        // A stock pull past the redline (104%, off-throttle, top gear) is not mechanical overspin.
        st.reset();
        let pulled = SmartWearInput {
            rpm: 7300.0,
            gas: 0.0,
            gear: 6,
            dt_sec: 0.2,
            ..base
        };
        for _ in 0..10 {
            assert_eq!(st.tick(pulled), 0.0);
        }

        // Mechanical over-rev (> 122%) wears after 0.35s even off-throttle in top gear.
        st.reset();
        let over = SmartWearInput {
            rpm: 8700.0,
            gas: 0.0,
            gear: 6,
            dt_sec: 0.2,
            ..base
        };
        assert_eq!(st.tick(over), 0.0);
        assert!(st.tick(over) > 0.0);
    }

    #[test]
    fn launch_control_stages_bounces_and_ramps_on_release() {
        let mut lc = LaunchControlState::new();
        let o1 = lc.tick(
            LaunchMode::Sport,
            0.05,
            0.0,
            4500.0,
            7000.0,
            0.9,
            0.8,
            false,
            1,
            false,
            false,
        );
        assert!(o1.staged);
        assert_eq!(o1.throttle_override, Some(0.0)); // above 0.62*7000 + margin -> cut

        // Release brake with gas held -> launches with ramp.
        let o2 = lc.tick(
            LaunchMode::Sport,
            0.05,
            0.5,
            4300.0,
            7000.0,
            1.0,
            0.0,
            false,
            1,
            false,
            false,
        );
        assert!(!o2.staged);
        assert!(o2.launching);
        assert!(o2.throttle_override.unwrap() < 0.8);

        // After ramp completes -> yields back to driver.
        let o3 = lc.tick(
            LaunchMode::Sport,
            0.50,
            12.0,
            6000.0,
            7000.0,
            1.0,
            0.0,
            false,
            1,
            false,
            false,
        );
        assert!(!o3.launching);
        assert_eq!(o3.throttle_override, None);
    }

    #[test]
    fn exhaust_pops_fire_on_lift_off_and_respect_ev() {
        let mut ep = ExhaustPopState::new();
        // Prime high gas
        assert!(
            ep.tick(
                ExhaustPopMode::Sport,
                0.05,
                5000.0,
                7000.0,
                0.9,
                2,
                false,
                false,
                true
            )
            .is_none()
        );
        // Lift off -> pop fires
        let pop = ep.tick(
            ExhaustPopMode::Sport,
            0.05,
            4800.0,
            7000.0,
            0.0,
            2,
            false,
            false,
            true,
        );
        assert!(pop.is_some());
        // EV never pops
        assert!(
            ep.tick(
                ExhaustPopMode::Loud,
                0.2,
                5000.0,
                7000.0,
                0.0,
                2,
                true,
                true,
                true
            )
            .is_none()
        );
    }

    #[test]
    fn jake_brake_engages_off_throttle_on_trucks_and_pulses_audio() {
        let mut jb = JakeBrakeState::new();
        // Car in Trucks mode: off
        let car = jb.tick(
            JakeBrakeMode::Trucks,
            1.0,
            0.1,
            false,
            false,
            true,
            20.0,
            2400.0,
            3200.0,
            0.0,
            false,
            false,
            false,
        );
        assert!(!car.active);
        // Heavy truck off gas: active + sound pulse
        let truck = jb.tick(
            JakeBrakeMode::Trucks,
            1.0,
            0.1,
            true,
            false,
            true,
            20.0,
            2400.0,
            3200.0,
            0.0,
            false,
            false,
            false,
        );
        assert!(truck.active);
        assert!(truck.brake_force > 0.15);
        assert!(truck.sound_pulse.is_some());
    }

    #[test]
    fn cruise_control_locks_holds_steps_and_cancels_on_brake() {
        let mut cc = CruiseState::new();
        assert!(!cc.toggle(3.0)); // too slow
        assert!(cc.toggle(25.0));
        assert_eq!(cc.target_mps(), Some(25.0));
        cc.step_target(2.0);
        assert_eq!(cc.target_mps(), Some(27.0));
        let thr = cc
            .tick(0.05, 25.0, 0.0, false, false, false, false, true)
            .unwrap();
        assert!(thr > 0.1 && thr <= 0.85);
        // Braking cancels immediately.
        assert_eq!(
            cc.tick(0.05, 25.0, 0.2, false, false, false, false, true),
            None
        );
        assert_eq!(cc.target_mps(), None);
    }

    #[test]
    fn soft_throttle_caps_single_hold_and_unlocks_on_double_tap() {
        let mut kb = KbSoftThrottle::new();
        let t0 = Instant::now();
        assert_eq!(kb.step(true, true, 0.45, t0), Some(0.45));
        assert_eq!(
            kb.step(true, false, 0.45, t0 + Duration::from_millis(100)),
            None
        );
        // Quick re-press -> full 100% unlocked (None cap).
        assert_eq!(
            kb.step(true, true, 0.45, t0 + Duration::from_millis(200)),
            None
        );
        // Slow re-press after release -> capped again.
        assert_eq!(
            kb.step(true, false, 0.45, t0 + Duration::from_millis(300)),
            None
        );
        assert_eq!(
            kb.step(true, true, 0.45, t0 + Duration::from_millis(900)),
            Some(0.45)
        );

        let mut pad = PadSoftThrottle::new();
        let curved = pad.shape(PadSoftThrottleMode::Curve, 0.5, 0.45, t0);
        assert!(
            curved > 0.25 && curved < 0.36,
            "half pull is finer than linear: {curved}"
        );
        assert!((pad.shape(PadSoftThrottleMode::Curve, 1.0, 0.45, t0) - 1.0).abs() < 1e-5);
        assert_eq!(pad.shape(PadSoftThrottleMode::Curve, 0.0, 0.45, t0), 0.0);
        let mut last = 0.0;
        for i in 1..=100 {
            let out = pad.shape(PadSoftThrottleMode::Curve, i as f32 / 100.0, 0.45, t0);
            assert!(
                out > last && out - last < 0.03,
                "curve is steady at {i}%: {out}"
            );
            last = out;
        }

        // Soft Cap: a light or medium pull is capped, one firm pull to the stop is full gas
        // with no double-tap, and the climb to it has no jump.
        let mut cap = PadSoftThrottle::new();
        assert!((cap.shape(PadSoftThrottleMode::Cap, 0.5, 0.45, t0) - 0.225).abs() < 1e-5);
        assert!((cap.shape(PadSoftThrottleMode::Cap, 0.8, 0.45, t0) - 0.36).abs() < 1e-5);
        assert!((cap.shape(PadSoftThrottleMode::Cap, 1.0, 0.45, t0) - 1.0).abs() < 1e-5);
        let mut last = 0.0;
        for i in 13..=100 {
            let out = cap.shape(PadSoftThrottleMode::Cap, i as f32 / 100.0, 0.45, t0);
            assert!(
                out >= last && out - last < 0.1,
                "cap climb is steady at {i}%: {out}"
            );
            last = out;
        }
    }
}
