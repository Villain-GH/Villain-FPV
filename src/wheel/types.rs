//! Platform-independent types and configuration for steering wheel, pedals, H-shifter, and FFB.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelGearMode {
    Automatic,
    Sequential,
    HPattern,
}

impl WheelGearMode {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Automatic => "auto",
            Self::Sequential => "sequential",
            Self::HPattern => "hpattern",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Sequential => "Paddles (Seq)",
            Self::HPattern => "H-Shifter",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Self::Automatic,
            "seq" | "sequential" | "paddles" => Self::Sequential,
            "h" | "hpattern" | "h_pattern" | "h-pattern" | "shifter" => Self::HPattern,
            _ => return None,
        })
    }

    pub fn next_cycle(self) -> Self {
        match self {
            Self::Automatic => Self::Sequential,
            Self::Sequential => Self::HPattern,
            Self::HPattern => Self::Automatic,
        }
    }

    pub fn prev_cycle(self) -> Self {
        match self {
            Self::Automatic => Self::HPattern,
            Self::Sequential => Self::Automatic,
            Self::HPattern => Self::Sequential,
        }
    }
}

/// Wheel axis names matching standard DirectInput / Linux evdev order.
pub const AXIS_NAMES: [&str; 8] = ["X", "Y", "Z", "Rx", "Ry", "Rz", "Slider0", "Slider1"];

pub fn axis_name(idx: i8) -> &'static str {
    if idx < 0 {
        "OFF"
    } else {
        AXIS_NAMES.get(idx as usize).copied().unwrap_or("OFF")
    }
}

pub fn parse_axis(s: &str) -> Option<i8> {
    let lo = s.trim().to_ascii_lowercase();
    if matches!(lo.as_str(), "off" | "none" | "-1" | "false") {
        return Some(-1);
    }
    if let Ok(n) = lo.parse::<i8>()
        && (0..=7).contains(&n)
    {
        return Some(n);
    }
    Some(match lo.as_str() {
        "x" => 0,
        "y" => 1,
        "z" => 2,
        "rx" => 3,
        "ry" => 4,
        "rz" => 5,
        "slider0" | "s0" | "u" => 6,
        "slider1" | "s1" | "v" => 7,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WheelFfbModel {
    #[default]
    TyreIkt,
    ClassicRoad,
}

impl WheelFfbModel {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::TyreIkt => "tyre",
            Self::ClassicRoad => "classic",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::TyreIkt => "Real Tyre (ikt)",
            Self::ClassicRoad => "Classic Road",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "tyre" | "tire" | "ikt" | "physics" | "real" => Self::TyreIkt,
            "classic" | "road" | "legacy" => Self::ClassicRoad,
            _ => return None,
        })
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::TyreIkt => Self::ClassicRoad,
            Self::ClassicRoad => Self::TyreIkt,
        }
    }
}

/// Complete wheel, pedal, shifter, and FFB settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelConfig {
    pub enabled: bool,
    pub steer_direct: bool,
    pub cabin_wheel_anim: bool,
    pub wheel_range_deg: f32,
    pub soft_lock_car_deg: f32,
    pub soft_lock_bike_deg: f32,
    pub steer_deadzone: f32,
    pub steer_linearity: f32,
    pub pedal_deadzone: f32,
    pub invert_steer: bool,
    pub invert_gas: bool,
    pub invert_brake: bool,
    pub invert_clutch: bool,
    pub invert_handbrake: bool,
    pub axis_steer: i8,
    pub axis_gas: i8,
    pub axis_brake: i8,
    pub axis_clutch: i8,
    pub axis_handbrake: i8,
    pub gear_mode: WheelGearMode,
    pub require_clutch: bool,
    pub clutch_threshold: f32,
    /// 1-based button numbers (`0` = unassigned).
    pub btn_paddle_up: u8,
    pub btn_paddle_down: u8,
    pub btn_handbrake: u8,
    pub btn_signal_left: u8,
    pub btn_signal_right: u8,
    pub btn_hazards: u8,
    pub btn_cruise: u8,
    pub btn_horn: u8,
    pub btn_look_back: u8,
    /// `[R, 1, 2, 3, 4, 5, 6]` 1-based button numbers (`0` = unassigned).
    pub shifter_btns: [u8; 7],
    pub ffb_enabled: bool,
    pub ffb_model: WheelFfbModel,
    pub ffb_invert: bool,
    pub ffb_gain: f32,
    pub ffb_spring: f32,
    pub ffb_damper: f32,
    pub ffb_wobble_damper: f32,
    pub ffb_road: f32,
    pub ffb_engine: f32,
    pub ffb_impact: f32,
    pub simhub_udp: bool,
    pub simhub_port: u16,
}

impl Default for WheelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            steer_direct: true,
            cabin_wheel_anim: true,
            wheel_range_deg: 900.0,
            soft_lock_car_deg: 0.0,
            soft_lock_bike_deg: 180.0,
            steer_deadzone: 0.01,
            steer_linearity: 1.0,
            pedal_deadzone: 0.02,
            invert_steer: false,
            invert_gas: true,
            invert_brake: true,
            invert_clutch: true,
            invert_handbrake: false,
            axis_steer: 0,      // X
            axis_gas: 1,        // Y
            axis_brake: 5,      // Rz
            axis_clutch: 6,     // Slider0
            axis_handbrake: -1, // Off
            gear_mode: WheelGearMode::Sequential,
            require_clutch: false,
            clutch_threshold: 0.55,
            btn_paddle_up: 5,
            btn_paddle_down: 6,
            btn_handbrake: 2,
            btn_signal_left: 0,
            btn_signal_right: 0,
            btn_hazards: 0,
            btn_cruise: 0,
            btn_horn: 0,
            btn_look_back: 0,
            shifter_btns: [0; 7],
            ffb_enabled: true,
            ffb_model: WheelFfbModel::TyreIkt,
            ffb_invert: false,
            ffb_gain: 0.75,
            ffb_spring: 0.60,
            ffb_damper: 0.45,
            ffb_wobble_damper: 0.35,
            ffb_road: 0.55,
            ffb_engine: 0.35,
            ffb_impact: 0.70,
            simhub_udp: false,
            simhub_port: super::telemetry_udp::DEFAULT_PORT,
        }
    }
}

/// Raw normalized device reading from Linux evdev or Windows DirectInput8.
/// Axes are normalized to `0.0..=1.0` (`0.5` = center for steering axes).
#[derive(Clone, Debug)]
pub struct RawDeviceState {
    pub connected: bool,
    pub ffb_capable: bool,
    pub name: String,
    pub aux_names: Vec<String>,
    /// Primary wheel axes (normalized `0.0..=1.0`), plus any auxiliary device axes overlaid when present.
    pub axes: [f32; 8],
    pub axis_present: [bool; 8],
    /// Primary wheel buttons (bits 0..127 -> buttons 1..128).
    pub buttons: u128,
    /// Auxiliary device buttons (separate USB H-shifter / button box).
    pub aux_buttons: u128,
    pub has_aux_buttons: bool,
}

impl Default for RawDeviceState {
    fn default() -> Self {
        Self {
            connected: false,
            ffb_capable: false,
            name: String::new(),
            aux_names: Vec::new(),
            axes: [0.5; 8],
            axis_present: [false; 8],
            buttons: 0,
            aux_buttons: 0,
            has_aux_buttons: false,
        }
    }
}

/// Per-frame vehicle telemetry published by the main game thread for FFB synthesis.
#[derive(Clone, Copy, Debug, Default)]
pub struct WheelTelemetry {
    pub active: bool,
    pub paused: bool,
    pub speed_ms: f32,
    pub signed_speed_ms: f32,
    pub rpm: f32,
    pub top_rpm: f32,
    pub gear: i32,
    pub stalled: bool,
    pub engine_running: bool,
    pub is_electric: bool,
    pub is_motorcycle: bool,
    pub is_boat: bool,
    /// Vehicle chassis dynamics (derived from entity pose + velocity delta).
    pub vel_right: f32,
    pub lateral_g: f32,
    pub long_g: f32,
    pub vert_g: f32,
    pub yaw_rate: f32,
    /// Wheel contact & surface telemetry (from drivetrain sim `S` when available).
    pub airborne: bool,
    pub offroad: bool,
    pub surface: super::surface::SurfaceKind,
    pub road_bump: f32,
    pub flat_front_bias: f32,
    pub flat_tyre_level: f32,
    /// Real GTA VI tyre model data (from `W+0xb60..+0xbe0` and `0x4ea9610` hook).
    pub tyre_valid: bool,
    /// Mean signed front lateral slip angle (rad).
    pub front_slip_rad: f32,
    /// Mean front tyre peak lateral slip angle (rad).
    pub front_peak_slip_rad: f32,
    /// Mean front lateral tyre force (`N`) from `0x4ea9610` hook.
    pub front_force_lat: f32,
    /// Maximum front normal load (`N`, `W+0xbbc`).
    pub front_load_max: f32,
    /// Learnt steered-wheel rest load (`N`) for weight transfer scaling.
    pub steered_rest_load: f32,
    /// Mean steered-tyre grip ratio (`~1.0` on road, `<1.0` offroad).
    pub tyre_grip: f32,
    /// Front-right minus front-left suspension compression speed (`m/s`) for kerb kicks.
    pub front_comp_speed_diff: f32,
    /// True while brake-pass ABS is actively releasing a locked wheel.
    pub abs_active: bool,
    /// Peak tyre temperature across wheels (°C).
    pub max_tyre_temp_c: f32,
    /// Instantaneous crash velocity change and lateral side sign (`-1..=1`).
    pub impact_delta: f32,
    pub impact_side: f32,
}

/// Normalized wheel/pedal/shifter outputs consumed by `manual_gearbox`.
#[derive(Clone, Copy, Debug, Default)]
pub struct WheelDriveOut {
    pub active: bool,
    /// `-1.0` (full left) .. `+1.0` (full right).
    pub steer: f32,
    /// Physical wheel angle in degrees from center (right positive), for cabin animation.
    pub angle_deg: f32,
    pub gas: f32,
    pub brake: f32,
    pub clutch: f32,
    pub handbrake: f32,
    /// In H-Pattern mode: `Some(-1)` = R, `Some(0)` = N, `Some(1..=6)` = forward gear.
    pub h_gear: Option<i8>,
    pub clutch_disengaged: bool,
    pub paddle_delta: i32,
    pub signal_left_edge: bool,
    pub signal_right_edge: bool,
    pub hazards_edge: bool,
    pub cruise_edge: bool,
    pub horn_held: bool,
    pub look_back_held: bool,
}

/// Normalized FFB motor command sent to the platform backend.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FfbCommand {
    /// Constant force in `-1.0..=1.0` (positive = push right).
    pub constant: f32,
    /// Hardware spring coefficient in `0.0..=1.0` (optional auxiliary channel).
    pub spring: f32,
    /// Hardware damper coefficient in `0.0..=1.0` (optional auxiliary channel).
    pub damper: f32,
}

/// Wheel target for live press/move-to-bind in the overlay menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelBindTarget {
    AxisSteer,
    AxisGas,
    AxisBrake,
    AxisClutch,
    AxisHandbrake,
    BtnPaddleUp,
    BtnPaddleDown,
    BtnHandbrake,
    BtnSignalLeft,
    BtnSignalRight,
    BtnHazards,
    BtnCruise,
    BtnHorn,
    BtnLookBack,
    ShifterR,
    Shifter1,
    Shifter2,
    Shifter3,
    Shifter4,
    Shifter5,
    Shifter6,
}

impl WheelBindTarget {
    pub fn is_axis(self) -> bool {
        matches!(
            self,
            Self::AxisSteer
                | Self::AxisGas
                | Self::AxisBrake
                | Self::AxisClutch
                | Self::AxisHandbrake
        )
    }

    pub fn is_shifter(self) -> bool {
        matches!(
            self,
            Self::ShifterR
                | Self::Shifter1
                | Self::Shifter2
                | Self::Shifter3
                | Self::Shifter4
                | Self::Shifter5
                | Self::Shifter6
        )
    }
}
