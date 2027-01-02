//! Cross-platform live in-game settings & color selector overlay for Villain-FPV v1.5.1.
//!
//! Draws through `pengvin_mod::hud::Overlay`, so it renders identically on Linux (PengVIn)
//! and Windows (DX12 `d3d12_overlay` HDR-aware compositor) with zero extra swapchains,
//! zero ImGui/Win32 window hooks, and zero framegen/HDR conflicts.
//!
//! Opens/closes with `F6` (keyboard) or `Hold D-Pad Down + RB` (gamepad) during gameplay.
//! Supports full mouse cursor interaction (click tabs/toggles/color swatches, drag sliders,
//! scroll wheel), `WASD` + `Q`/`E` (+ arrows/Tab/Space/Enter/Esc), and gamepad D-Pad/LB/RB/A/B.
//! Automatically closes if Pause Menu, Map, Mod Shop, Cutscene, or Photo Studio opens.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use pengvin_mod::hud::{Overlay, Utf8};

use crate::config::{self, Config, InputMode, SpeedoLayout};
use crate::dial::Colors as DialColors;
use crate::drivecam::{self, DriveCamConfig, EyeOffset, VehicleClass};
use crate::manual_gearbox::{self, pad};
use crate::wheel::{self, CapturedBind, WheelBindTarget, WheelConfig};

const VK_BACK: u8 = 0x08;
const VK_TAB: u8 = 0x09;
const VK_RETURN: u8 = 0x0D;
const VK_ESCAPE: u8 = 0x1B;
const VK_SPACE: u8 = 0x20;
const VK_DELETE: u8 = 0x2E;
const VK_LEFT: u8 = 0x25;
const VK_UP: u8 = 0x26;
const VK_RIGHT: u8 = 0x27;
const VK_DOWN: u8 = 0x28;

const PAD_CHOICES: [u32; 14] = [
    0,
    pad::RB,
    pad::LB,
    pad::Y,
    pad::X,
    pad::A,
    pad::B,
    pad::LS,
    pad::RS,
    pad::UP,
    pad::DOWN,
    pad::LEFT,
    pad::RIGHT,
    pad::VIEW,
];

/// A key or button on the CONTROLS tab, in row order: keyboard first, then gamepad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BindTarget {
    MenuKey,
    ShiftUpKey,
    ShiftDownKey,
    ClutchKey,
    ManualKey,
    ParkKey,
    HudKey,
    SignalLeftKey,
    SignalRightKey,
    CruiseKey,
    CruiseUpKey,
    CruiseDownKey,
    RepairKey,
    ClearWantedKey,
    FuelKey,
    RegisterVehicleKey,
    VisorKey,
    HazardsKey,
    WindowsKey,
    HoldPad,
    MenuPad,
    ShiftUpPad,
    ShiftDownPad,
    ClutchPad,
    HudPad,
    SignalLeftPad,
    SignalRightPad,
    CruisePad,
    RepairPad,
    ClearWantedPad,
    FuelPad,
    RegisterVehiclePad,
    VisorPad,
    HazardsPad,
    WindowsPad,
}

/// Where a bind lives in the settings.
enum Slot<'a> {
    Key(&'a mut u8),
    Pad(&'a mut u32),
}

impl BindTarget {
    const ALL: [Self; 35] = [
        Self::MenuKey,
        Self::ShiftUpKey,
        Self::ShiftDownKey,
        Self::ClutchKey,
        Self::ManualKey,
        Self::ParkKey,
        Self::HudKey,
        Self::SignalLeftKey,
        Self::SignalRightKey,
        Self::CruiseKey,
        Self::CruiseUpKey,
        Self::CruiseDownKey,
        Self::RepairKey,
        Self::ClearWantedKey,
        Self::FuelKey,
        Self::RegisterVehicleKey,
        Self::VisorKey,
        Self::HazardsKey,
        Self::WindowsKey,
        Self::HoldPad,
        Self::MenuPad,
        Self::ShiftUpPad,
        Self::ShiftDownPad,
        Self::ClutchPad,
        Self::HudPad,
        Self::SignalLeftPad,
        Self::SignalRightPad,
        Self::CruisePad,
        Self::RepairPad,
        Self::ClearWantedPad,
        Self::FuelPad,
        Self::RegisterVehiclePad,
        Self::VisorPad,
        Self::HazardsPad,
        Self::WindowsPad,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::MenuKey | Self::MenuPad => "Overlay Menu",
            Self::ShiftUpKey | Self::ShiftUpPad => "Shift Up",
            Self::ShiftDownKey | Self::ShiftDownPad => "Shift Down",
            Self::ClutchKey | Self::ClutchPad => "Clutch",
            Self::ManualKey => "Manual / Auto",
            Self::ParkKey => "Park (Stopped)",
            Self::HudKey | Self::HudPad => "Cycle Speedo",
            Self::SignalLeftKey | Self::SignalLeftPad => "Left Turn Signal",
            Self::SignalRightKey | Self::SignalRightPad => "Right Turn Signal",
            Self::CruiseKey | Self::CruisePad => "Cruise Control",
            Self::CruiseUpKey => "Cruise Speed +",
            Self::CruiseDownKey => "Cruise Speed -",
            Self::RepairKey | Self::RepairPad => "Repair Vehicle",
            Self::ClearWantedKey | Self::ClearWantedPad => "Clear Wanted & Heat",
            Self::FuelKey | Self::FuelPad => "Fill Fuel",
            Self::RegisterVehicleKey | Self::RegisterVehiclePad => "Register Vehicle",
            Self::VisorKey | Self::VisorPad => "Sunvisor",
            Self::HazardsKey | Self::HazardsPad => "Hazard Lights",
            Self::WindowsKey | Self::WindowsPad => "All Windows",
            Self::HoldPad => "Combo Hold",
        }
    }

    fn slot(self, c: &mut Config) -> Slot<'_> {
        match self {
            Self::MenuKey => Slot::Key(&mut c.menu_key),
            Self::ShiftUpKey => Slot::Key(&mut c.manual_key_up),
            Self::ShiftDownKey => Slot::Key(&mut c.manual_key_down),
            Self::ClutchKey => Slot::Key(&mut c.manual_key_clutch),
            Self::ManualKey => Slot::Key(&mut c.manual_key_toggle),
            Self::ParkKey => Slot::Key(&mut c.manual_key_park),
            Self::HudKey => Slot::Key(&mut c.manual_key_hud_cycle),
            Self::SignalLeftKey => Slot::Key(&mut c.signal_left_key),
            Self::SignalRightKey => Slot::Key(&mut c.signal_right_key),
            Self::CruiseKey => Slot::Key(&mut c.cruise_key),
            Self::CruiseUpKey => Slot::Key(&mut c.cruise_up_key),
            Self::CruiseDownKey => Slot::Key(&mut c.cruise_down_key),
            Self::RepairKey => Slot::Key(&mut c.repair_key),
            Self::ClearWantedKey => Slot::Key(&mut c.clear_wanted_key),
            Self::FuelKey => Slot::Key(&mut c.fuel_key),
            Self::RegisterVehicleKey => Slot::Key(&mut c.register_vehicle_key),
            Self::VisorKey => Slot::Key(&mut c.visor_key),
            Self::HazardsKey => Slot::Key(&mut c.hazards_key),
            Self::WindowsKey => Slot::Key(&mut c.windows_key),
            Self::HoldPad => Slot::Pad(&mut c.manual_hands_off),
            Self::MenuPad => Slot::Pad(&mut c.menu_button),
            Self::ShiftUpPad => Slot::Pad(&mut c.manual_up),
            Self::ShiftDownPad => Slot::Pad(&mut c.manual_down),
            Self::ClutchPad => Slot::Pad(&mut c.manual_clutch),
            Self::HudPad => Slot::Pad(&mut c.manual_hud_cycle),
            Self::SignalLeftPad => Slot::Pad(&mut c.signal_left_button),
            Self::SignalRightPad => Slot::Pad(&mut c.signal_right_button),
            Self::CruisePad => Slot::Pad(&mut c.cruise_button),
            Self::RepairPad => Slot::Pad(&mut c.repair_button),
            Self::ClearWantedPad => Slot::Pad(&mut c.clear_wanted_button),
            Self::FuelPad => Slot::Pad(&mut c.fuel_button),
            Self::RegisterVehiclePad => Slot::Pad(&mut c.register_vehicle_button),
            Self::VisorPad => Slot::Pad(&mut c.visor_button),
            Self::HazardsPad => Slot::Pad(&mut c.hazards_button),
            Self::WindowsPad => Slot::Pad(&mut c.windows_button),
        }
    }

    fn is_pad(self) -> bool {
        self as usize >= Self::HoldPad as usize
    }

    /// Pressed on its own, without the combo hold button.
    fn is_single_pad(self) -> bool {
        matches!(
            self,
            Self::ShiftUpPad | Self::ShiftDownPad | Self::ClutchPad
        )
    }

    /// The key code or button mask, 0 when off.
    fn get(self, c: &Config) -> u32 {
        let mut c = *c;
        match self.slot(&mut c) {
            Slot::Key(k) => u32::from(*k),
            Slot::Pad(b) => *b,
        }
    }

    fn set(self, c: &mut Config, v: u32) {
        match self.slot(c) {
            Slot::Key(k) => *k = v as u8,
            Slot::Pad(b) => *b = v,
        }
    }

    /// Whether both would react to the same press. A combo may share its button with a single one.
    fn clashes(self, other: Self) -> bool {
        self != other
            && self.is_pad() == other.is_pad()
            && (!self.is_pad()
                || self == Self::HoldPad
                || other == Self::HoldPad
                || self.is_single_pad() == other.is_single_pad())
    }

    fn taken(self, c: &Config, v: u32) -> bool {
        Self::ALL
            .iter()
            .any(|&other| self.clashes(other) && other.get(c) == v)
    }

    /// Sets a new key or button. Whatever used it before gets the old one, so none is used twice.
    fn assign(self, c: &mut Config, v: u32) {
        let old = self.get(c);
        for other in Self::ALL {
            if v != 0 && self.clashes(other) && other.get(c) == v {
                other.set(c, old);
            }
        }
        self.set(c, v);
    }

    /// Steps to the next button that nothing else uses.
    fn cycle(self, c: &mut Config, dir: i32) {
        let n = PAD_CHOICES.len() as isize;
        let cur = self.get(c);
        let mut i = PAD_CHOICES.iter().position(|&b| b == cur).unwrap_or(0) as isize;
        loop {
            i = (i + dir as isize).rem_euclid(n);
            let v = PAD_CHOICES[i as usize];
            if v == 0 || v == cur || !self.taken(c, v) {
                self.set(c, v);
                return;
            }
        }
    }

    fn value(self, c: &Config, binding: Option<Self>) -> String {
        let v = self.get(c);
        if binding == Some(self) {
            return if self.is_pad() {
                "Press button (Esc: OFF)".into()
            } else {
                "Press key (Esc: OFF)".into()
            };
        }
        if !self.is_pad() {
            return config::key::name(v as u8).to_ascii_uppercase();
        }
        let name = config::button_name(v);
        if v == 0 {
            "< OFF >".into()
        } else if self == Self::HoldPad || self.is_single_pad() {
            format!("< {name} >")
        } else if c.manual_hands_off == 0 {
            "< NEEDS COMBO HOLD >".into()
        } else {
            format!("< {}+{name} >", config::button_name(c.manual_hands_off))
        }
    }
}

/// Returns true if `vk` is allowed as a keyboard hotkey (rejects LMB/mouse buttons, modifiers,
/// Enter/Space/Esc/Backspace/Del, and unknown keys).
fn is_bindable_vk(vk: u8) -> bool {
    if vk == 0
        || (0x01..=0x06).contains(&vk) // LMB, RMB, Cancel, MMB, X1, X2 — never allowed
        || matches!(
            vk,
            VK_BACK
                | VK_RETURN
                | VK_ESCAPE
                | VK_SPACE
                | VK_DELETE
                | 0x10..=0x12 // Shift, Ctrl, Alt
                | 0x14 // CapsLock
                | 0x5B..=0x5D // Win / Apps
                | 0xA0..=0xA5 // L/R Shift/Ctrl/Alt
        )
    {
        return false;
    }
    let name = config::key::name(vk);
    !name.starts_with("0x") && config::key::parse(&name) == Some(vk)
}

const REPEAT_DELAY: Duration = Duration::from_millis(320);
const REPEAT_RATE: Duration = Duration::from_millis(65);
/// Logical heights (at 1080p, `s = 1.0`) for section headers, selectable rows, and the list viewport.
const HEADER_ROW_H_U: f32 = 26.0;
const ITEM_ROW_H_U: f32 = 34.0;
const MAX_LIST_H_U: f32 = 492.0;

/// What the live adjust mode is moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AimTarget {
    Mirror(AimMirror),
    Camera,
}

/// Camera travel at full stick or trigger, and with a key held, in m/s.
const CAMERA_STICK_M_PER_SEC: f32 = 0.12;
const CAMERA_KEY_M_PER_SEC: f32 = 0.08;
/// Camera travel per D-Pad press, in metres.
const CAMERA_DPAD_STEP_M: f32 = 0.005;

/// Stick and trigger response in `-1.0..=1.0`: axial deadzone (0.18 per axis) so pure horizontal or
/// vertical pushes don't drift on the other axis, plus cubic fine curve.
fn stick_curve(v: f32) -> f32 {
    let av = v.abs();
    if av <= 0.18 {
        0.0
    } else {
        let n = ((av - 0.18) / 0.82).clamp(0.0, 1.0);
        v.signum() * (0.12 * n + 0.88 * n * n * n)
    }
}

fn axis(neg: bool, pos: bool) -> f32 {
    f32::from(i8::from(pos) - i8::from(neg))
}

/// Camera travel for one pad poll: Left Stick left/right and up/down, LT/RT back/forward.
fn camera_pad_delta(left_x: f32, left_y: f32, (lt, rt): (f32, f32), dt: f32) -> EyeOffset {
    EyeOffset {
        side: stick_curve(left_x) * CAMERA_STICK_M_PER_SEC * dt,
        up: stick_curve(left_y) * CAMERA_STICK_M_PER_SEC * dt,
        fwd: (stick_curve(rt) - stick_curve(lt)) * CAMERA_STICK_M_PER_SEC * dt,
    }
}

/// Camera travel for one keyboard poll: WASD/arrows left/right and up/down, Q/E back/forward.
fn camera_key_delta(has: impl Fn(u8) -> bool, dt: f32) -> EyeOffset {
    let step = CAMERA_KEY_M_PER_SEC * dt;
    EyeOffset {
        side: axis(has(b'A') || has(VK_LEFT), has(b'D') || has(VK_RIGHT)) * step,
        up: axis(has(b'S') || has(VK_DOWN), has(b'W') || has(VK_UP)) * step,
        fwd: axis(has(b'Q'), has(b'E')) * step,
    }
}

fn nudge_camera(delta: EyeOffset) {
    if delta != EyeOffset::default() {
        drivecam::nudge_vehicle_eye(delta);
    }
}

/// Puts the current vehicle back on its class seat default.
fn reset_camera() {
    if let Some((_, hash)) = drivecam::current_vehicle_seat() {
        drivecam::set_vehicle_eye_override(hash, None);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AimMirror {
    Left,
    Right,
    Rear,
}

impl AimMirror {
    fn bone_kind(self) -> crate::mirrors::BoneKind {
        match self {
            Self::Left => crate::mirrors::BoneKind::MirrorL,
            Self::Right => crate::mirrors::BoneKind::MirrorR,
            Self::Rear => crate::mirrors::BoneKind::MirrorC,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Left => "LEFT MIRROR",
            Self::Right => "RIGHT MIRROR",
            Self::Rear => "REARVIEW MIRROR",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Rear,
            Self::Rear => Self::Left,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Left => Self::Rear,
            Self::Right => Self::Left,
            Self::Rear => Self::Right,
        }
    }

    fn flip_side(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Rear => Self::Left,
        }
    }

    fn angles(self, adj: crate::mirrors::MirrorAdjust) -> (f32, f32) {
        match self {
            Self::Left => (adj.left_yaw_deg, adj.left_pitch_deg),
            Self::Right => (adj.right_yaw_deg, adj.right_pitch_deg),
            Self::Rear => (adj.rear_yaw_deg, adj.rear_pitch_deg),
        }
    }
}

pub(crate) fn is_aim_vk(vk: u8) -> bool {
    matches!(
        vk,
        b'W' | b'A'
            | b'S'
            | b'D'
            | b'Q'
            | b'E'
            | b'R'
            | VK_UP
            | VK_DOWN
            | VK_LEFT
            | VK_RIGHT
            | VK_RETURN
            | VK_SPACE
            | VK_TAB
            | VK_BACK
            | VK_DELETE
            | VK_ESCAPE
    )
}

static OPEN: AtomicBool = AtomicBool::new(false);
/// Live adjust mode in progress: `AIM_NONE`, `AIM_MIRROR` or `AIM_CAMERA`.
static AIM_MODE: AtomicU32 = AtomicU32::new(AIM_NONE);
const AIM_NONE: u32 = 0;
const AIM_MIRROR: u32 = 1;
const AIM_CAMERA: u32 = 2;
static MENU_VK: AtomicU32 = AtomicU32::new(crate::config::key::F6 as u32);
static VISOR_VK: AtomicU32 = AtomicU32::new(0);
static HAZARDS_VK: AtomicU32 = AtomicU32::new(0);
static WINDOWS_VK: AtomicU32 = AtomicU32::new(0);
static FUEL_VK: AtomicU32 = AtomicU32::new(0);
static REGISTER_VEH_VK: AtomicU32 = AtomicU32::new(0);
static STATE: Mutex<MenuState> = Mutex::new(MenuState::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    CamFov = 0,
    Seats = 1,
    Mirrors = 2,
    Shifting = 3,
    Wheel = 4,
    Hud = 5,
    Styles = 6,
    Gps = 7,
    Colors = 8,
    Controls = 9,
}

const TABS: [Tab; 10] = [
    Tab::CamFov,
    Tab::Seats,
    Tab::Mirrors,
    Tab::Shifting,
    Tab::Wheel,
    Tab::Hud,
    Tab::Styles,
    Tab::Gps,
    Tab::Colors,
    Tab::Controls,
];

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Self::CamFov => "CAMERA",
            Self::Seats => "VEHICLE",
            Self::Mirrors => "MIRRORS",
            Self::Shifting => "SHIFTING",
            Self::Wheel => "WHEEL",
            Self::Hud => "HUD",
            Self::Styles => "STYLES",
            Self::Gps => "GPS",
            Self::Colors => "COLORS",
            Self::Controls => "CONTROLS",
        }
    }

    fn next(self) -> Self {
        TABS[(self as usize + 1) % TABS.len()]
    }

    fn prev(self) -> Self {
        TABS[(self as usize + TABS.len() - 1) % TABS.len()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeatGroup {
    Car = 0,
    Bike = 1,
    Quad = 2,
    Boat = 3,
    Aircraft = 4,
}

const SEAT_GROUPS: [SeatGroup; 5] = [
    SeatGroup::Car,
    SeatGroup::Bike,
    SeatGroup::Quad,
    SeatGroup::Boat,
    SeatGroup::Aircraft,
];

impl SeatGroup {
    fn from_vehicle_class(c: VehicleClass) -> Self {
        match c {
            VehicleClass::Car => Self::Car,
            VehicleClass::Motorbike | VehicleClass::Bicycle => Self::Bike,
            VehicleClass::Quad => Self::Quad,
            VehicleClass::Watercraft => Self::Boat,
            VehicleClass::Plane | VehicleClass::Helicopter => Self::Aircraft,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Car => "Car",
            Self::Bike => "Bike",
            Self::Quad => "Quad",
            Self::Boat => "Boat",
            Self::Aircraft => "Aircraft",
        }
    }

    fn step(self, dir: i32) -> Self {
        let n = SEAT_GROUPS.len() as isize;
        let idx = (self as isize + dir as isize).rem_euclid(n) as usize;
        SEAT_GROUPS[idx]
    }

    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Car => ("car_eye_up_m", "car_eye_fwd_m"),
            Self::Bike => ("bike_eye_up_m", "bike_eye_fwd_m"),
            Self::Quad => ("quad_eye_up_m", "quad_eye_fwd_m"),
            Self::Boat => ("boat_eye_up_m", "boat_eye_fwd_m"),
            Self::Aircraft => ("aircraft_eye_up_m", "aircraft_eye_fwd_m"),
        }
    }

    fn get(self, d: &DriveCamConfig) -> (f32, f32) {
        match self {
            Self::Car => (d.car_eye_up_m, d.car_eye_fwd_m),
            Self::Bike => (d.bike_eye_up_m, d.bike_eye_fwd_m),
            Self::Quad => (d.quad_eye_up_m, d.quad_eye_fwd_m),
            Self::Boat => (d.boat_eye_up_m, d.boat_eye_fwd_m),
            Self::Aircraft => (d.aircraft_eye_up_m, d.aircraft_eye_fwd_m),
        }
    }

    fn set_up(self, d: &mut DriveCamConfig, v: f32) {
        match self {
            Self::Car => d.car_eye_up_m = v,
            Self::Bike => d.bike_eye_up_m = v,
            Self::Quad => d.quad_eye_up_m = v,
            Self::Boat => d.boat_eye_up_m = v,
            Self::Aircraft => d.aircraft_eye_up_m = v,
        }
    }

    fn set_fwd(self, d: &mut DriveCamConfig, v: f32) {
        match self {
            Self::Car => d.car_eye_fwd_m = v,
            Self::Bike => d.bike_eye_fwd_m = v,
            Self::Quad => d.quad_eye_fwd_m = v,
            Self::Boat => d.boat_eye_fwd_m = v,
            Self::Aircraft => d.aircraft_eye_fwd_m = v,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Header(&'static str),
    Item(ItemId),
}

impl RowKind {
    fn height_u(self) -> f32 {
        match self {
            Self::Header(_) => HEADER_ROW_H_U,
            Self::Item(_) => ITEM_ROW_H_U,
        }
    }

    fn item(self) -> Option<ItemId> {
        match self {
            Self::Item(id) => Some(id),
            Self::Header(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemId {
    // CAMERA
    FirstPerson,
    FirstPersonDrivingOnly,
    VehicleEntryForward,
    OnFootAds,
    PhoneFocus,
    PerfectFocus,
    BaseExposure,
    SpeedExposure,
    DriveCamEnabled,
    DriveCamActive,
    CameraMotion,
    VerticalLook,
    ShiftJolt,
    ShiftJoltScale,
    SpeedFovBoost,
    SpeedFovMax,
    BrakeFovScale,
    FovEnabled,
    FovLodFix,
    Fov3pFoot,
    Fov3pVehicle,
    Fov1pFoot,
    Fov1pVehicle,
    // VEHICLE
    RepairVehicle,
    ClearWanted,
    FillFuel,
    HazardLights,
    AllWindows,
    RegisterVehicle,
    RemoveTrackers,
    AdjustVehicleCamera,
    CameraPositionSource,
    SeatClassSelect,
    SeatClassHeight,
    SeatClassForward,
    ResetAllSeats,
    TrafficDensity,
    ParkedDensity,
    FairRaces,
    // MIRRORS
    AimMirrorLeft,
    AimMirrorRight,
    AimMirrorRear,
    DriverVisor,
    PassengerVisor,
    VisorAngle,
    ResetMirrors,
    // SHIFTING
    GatedShifting,
    ActiveShiftMode,
    StartInManual,
    ShiftInputMode,
    BrakeToReverse,
    IdleCreep,
    CreepStrength,
    UpshiftThrottleCut,
    ThrottleCutTime,
    ArmedAutoClutch,
    OverRevGuard,
    EngineWear,
    EngineWearScale,
    EngineStall,
    LaunchControl,
    ExhaustPops,
    JakeBrake,
    JakeBrakeStrength,
    AssistAbs,
    AssistTcs,
    AssistEsp,
    AssistLsd,
    AssistAwd,
    PhysicsThrottleHook,
    KbSoftThrottle,
    KbSoftThrottleCap,
    PadSoftThrottle,
    PadSoftThrottleCap,
    // WHEEL
    WheelStatusRow,
    WheelEnabled,
    WheelSteerDirect,
    WheelCabinAnim,
    WheelRangeDeg,
    WheelSoftLockCar,
    WheelSoftLockBike,
    WheelSteerLinearity,
    WheelSteerDeadzone,
    WheelPedalDeadzone,
    WheelGearModeRow,
    WheelRequireClutch,
    WheelClutchThreshold,
    WheelFfbEnabled,
    WheelFfbModelRow,
    WheelFfbInvert,
    WheelFfbGain,
    WheelFfbSpring,
    WheelFfbDamper,
    WheelFfbWobbleDamper,
    WheelFfbRoad,
    WheelFfbEngine,
    WheelFfbImpact,
    SimHubUdpRow,
    WheelInvertSteer,
    WheelInvertGas,
    WheelInvertBrake,
    WheelInvertClutch,
    WheelInvertHandbrake,
    WheelBind(WheelBindTarget),
    ResetWheel,
    // HUD
    SpeedoLayout,
    EditScope,
    ResetCarSettings,
    SpeedoLayoutBike,
    SpeedoLayoutBoat,
    SpeedoLayoutAir,
    SpeedoLayoutVehicle,
    ResetVehicleLayouts,
    SpeedoUnits,
    SpeedoBoatKnots,
    SpeedoLamps,
    SpeedoStrip,
    SpeedoBoost,
    SpeedoBoostAll,
    SpeedoPopupAvoid,
    SpeedoScale,
    SpeedoOpacity,
    SpeedoPosX,
    SpeedoPosY,
    SpeedoDemo,
    Odometer,
    OdometerCounts,
    OdometerRealism,
    MinimapZoomDriving,
    MinimapZoomOnFoot,
    HdrPaperWhite,
    ResetHud,
    // GPS
    GpsRouteHud,
    GpsRouteWorld,
    GpsPreset,
    GpsBestSide,
    GpsIgnoreOneWay,
    GpsShortestDistance,
    GpsAvoidHighways,
    ResetGps,
    // COLORS
    ColorTheme,
    ColorZone(ColorZone),
    ColorRgb(ColorZone, u8),
    ResetColors,
    // CONTROLS
    Bind(BindTarget),
    ResetControls,
}

fn tab_entries(tab: Tab, rgb_open: Option<ColorZone>) -> Vec<RowKind> {
    use ItemId::*;
    use RowKind::{Header, Item};
    match tab {
        Tab::CamFov => vec![
            Header("SETTINGS FOR"),
            Item(EditScope),
            Item(ResetCarSettings),
            Header("FIRST PERSON"),
            Item(FirstPerson),
            Item(FirstPersonDrivingOnly),
            Item(VehicleEntryForward),
            Item(OnFootAds),
            Item(PhoneFocus),
            Item(PerfectFocus),
            Header("EXPOSURE (1P VEHICLE)"),
            Item(BaseExposure),
            Item(SpeedExposure),
            Header("DRIVING CAMERA (DRIVECAM)"),
            Item(DriveCamEnabled),
            Item(DriveCamActive),
            Item(CameraMotion),
            Item(VerticalLook),
            Item(ShiftJolt),
            Item(ShiftJoltScale),
            Item(SpeedFovBoost),
            Item(SpeedFovMax),
            Item(BrakeFovScale),
            Header("GAMEPLAY FOV"),
            Item(FovEnabled),
            Item(FovLodFix),
            Item(Fov3pFoot),
            Item(Fov3pVehicle),
            Item(Fov1pFoot),
            Item(Fov1pVehicle),
        ],
        Tab::Seats => vec![
            Header("QUICK ACTIONS"),
            Item(RepairVehicle),
            Item(ClearWanted),
            Item(FillFuel),
            Item(HazardLights),
            Item(AllWindows),
            Item(RegisterVehicle),
            Item(RemoveTrackers),
            Header("SEAT & CAMERA POSITION"),
            Item(AdjustVehicleCamera),
            Item(CameraPositionSource),
            Item(SeatClassSelect),
            Item(SeatClassHeight),
            Item(SeatClassForward),
            Item(ResetAllSeats),
            Header("WORLD & TRAFFIC"),
            Item(TrafficDensity),
            Item(ParkedDensity),
            Item(FairRaces),
        ],
        Tab::Mirrors => vec![
            Header("MIRROR AIM"),
            Item(AimMirrorLeft),
            Item(AimMirrorRight),
            Item(AimMirrorRear),
            Header("SUNVISORS"),
            Item(DriverVisor),
            Item(PassengerVisor),
            Item(VisorAngle),
            Header("RESET"),
            Item(ResetMirrors),
        ],
        Tab::Shifting => vec![
            Header("SETTINGS FOR"),
            Item(EditScope),
            Item(ResetCarSettings),
            Header("TRANSMISSION"),
            Item(GatedShifting),
            Item(ActiveShiftMode),
            Item(StartInManual),
            Item(ShiftInputMode),
            Item(BrakeToReverse),
            Header("DRIVING ASSISTS & EXHAUST"),
            Item(LaunchControl),
            Item(ExhaustPops),
            Item(JakeBrake),
            Item(JakeBrakeStrength),
            Item(AssistAbs),
            Item(AssistTcs),
            Item(AssistEsp),
            Item(AssistLsd),
            Item(AssistAwd),
            Item(PhysicsThrottleHook),
            Header("SOFT THROTTLE"),
            Item(KbSoftThrottle),
            Item(KbSoftThrottleCap),
            Item(PadSoftThrottle),
            Item(PadSoftThrottleCap),
            Header("CLUTCH & SHIFT FEEL"),
            Item(IdleCreep),
            Item(CreepStrength),
            Item(UpshiftThrottleCut),
            Item(ThrottleCutTime),
            Item(ArmedAutoClutch),
            Header("ENGINE PROTECTION"),
            Item(OverRevGuard),
            Item(EngineWear),
            Item(EngineWearScale),
            Item(EngineStall),
        ],
        Tab::Wheel => vec![
            Header("WHEEL & PEDALS"),
            Item(WheelStatusRow),
            Item(WheelEnabled),
            Item(WheelSteerDirect),
            Item(WheelCabinAnim),
            Item(WheelRangeDeg),
            Item(WheelSoftLockCar),
            Item(WheelSoftLockBike),
            Item(WheelSteerLinearity),
            Item(WheelSteerDeadzone),
            Item(WheelPedalDeadzone),
            Item(WheelGearModeRow),
            Item(WheelRequireClutch),
            Item(WheelClutchThreshold),
            Header("FORCE FEEDBACK (FFB)"),
            Item(WheelFfbEnabled),
            Item(WheelFfbModelRow),
            Item(WheelFfbInvert),
            Item(WheelFfbGain),
            Item(WheelFfbSpring),
            Item(WheelFfbDamper),
            Item(WheelFfbWobbleDamper),
            Item(WheelFfbRoad),
            Item(WheelFfbEngine),
            Item(WheelFfbImpact),
            Header("EXTERNAL TELEMETRY"),
            Item(SimHubUdpRow),
            Header("AXIS BINDINGS & INVERT"),
            Item(WheelBind(WheelBindTarget::AxisSteer)),
            Item(WheelInvertSteer),
            Item(WheelBind(WheelBindTarget::AxisGas)),
            Item(WheelInvertGas),
            Item(WheelBind(WheelBindTarget::AxisBrake)),
            Item(WheelInvertBrake),
            Item(WheelBind(WheelBindTarget::AxisClutch)),
            Item(WheelInvertClutch),
            Item(WheelBind(WheelBindTarget::AxisHandbrake)),
            Item(WheelInvertHandbrake),
            Header("WHEEL BUTTONS"),
            Item(WheelBind(WheelBindTarget::BtnPaddleUp)),
            Item(WheelBind(WheelBindTarget::BtnPaddleDown)),
            Item(WheelBind(WheelBindTarget::BtnHandbrake)),
            Item(WheelBind(WheelBindTarget::BtnSignalLeft)),
            Item(WheelBind(WheelBindTarget::BtnSignalRight)),
            Item(WheelBind(WheelBindTarget::BtnHazards)),
            Item(WheelBind(WheelBindTarget::BtnCruise)),
            Item(WheelBind(WheelBindTarget::BtnHorn)),
            Item(WheelBind(WheelBindTarget::BtnLookBack)),
            Header("H-SHIFTER GATES"),
            Item(WheelBind(WheelBindTarget::ShifterR)),
            Item(WheelBind(WheelBindTarget::Shifter1)),
            Item(WheelBind(WheelBindTarget::Shifter2)),
            Item(WheelBind(WheelBindTarget::Shifter3)),
            Item(WheelBind(WheelBindTarget::Shifter4)),
            Item(WheelBind(WheelBindTarget::Shifter5)),
            Item(WheelBind(WheelBindTarget::Shifter6)),
            Header("RESET"),
            Item(ResetWheel),
        ],
        Tab::Hud => vec![
            Header("SETTINGS FOR"),
            Item(EditScope),
            Item(ResetCarSettings),
            Header("SPEEDOMETER"),
            Item(SpeedoLayout),
            Item(SpeedoUnits),
            Item(SpeedoBoatKnots),
            Item(SpeedoStrip),
            Item(SpeedoLamps),
            Item(SpeedoBoost),
            Item(SpeedoBoostAll),
            Item(SpeedoPopupAvoid),
            Item(SpeedoScale),
            Item(SpeedoOpacity),
            Item(SpeedoPosX),
            Item(SpeedoPosY),
            Item(SpeedoDemo),
            Header("ODOMETER"),
            Item(Odometer),
            Item(OdometerCounts),
            Item(OdometerRealism),
            Header("MINIMAP & DISPLAY"),
            Item(MinimapZoomDriving),
            Item(MinimapZoomOnFoot),
            Item(HdrPaperWhite),
            Header("RESET"),
            Item(ResetHud),
        ],
        Tab::Styles => vec![
            Header("DEFAULT STYLE"),
            Item(SpeedoLayout),
            Header("BY VEHICLE TYPE"),
            Item(SpeedoLayoutBike),
            Item(SpeedoLayoutBoat),
            Item(SpeedoLayoutAir),
            Header("THIS VEHICLE"),
            Item(SpeedoLayoutVehicle),
            Item(ResetVehicleLayouts),
        ],
        Tab::Gps => vec![
            Header("NAVIGATION DISPLAY"),
            Item(GpsRouteHud),
            Item(GpsRouteWorld),
            Header("WAYPOINT ROUTING (X3GPS)"),
            Item(GpsPreset),
            Item(GpsBestSide),
            Item(GpsIgnoreOneWay),
            Item(GpsShortestDistance),
            Item(GpsAvoidHighways),
            Header("RESET"),
            Item(ResetGps),
        ],
        Tab::Colors => {
            let mut out = Vec::with_capacity(18);
            out.push(Header("THEME"));
            out.push(Item(ColorTheme));
            for (n, &zone) in COLOR_ZONES.iter().enumerate() {
                if n == 0 {
                    out.push(Header("GAUGE COLORS"));
                } else if n == 7 {
                    out.push(Header("PANEL & TEXT"));
                }
                out.push(Item(ColorZone(zone)));
                if rgb_open == Some(zone) {
                    out.push(Item(ColorRgb(zone, 0)));
                    out.push(Item(ColorRgb(zone, 1)));
                    out.push(Item(ColorRgb(zone, 2)));
                }
            }
            out.push(Header("RESET"));
            out.push(Item(ResetColors));
            out
        }
        Tab::Controls => {
            let mut out = Vec::with_capacity(BindTarget::ALL.len() + 4);
            out.push(Header("KEYBOARD"));
            for target in BindTarget::ALL.into_iter().filter(|t| !t.is_pad()) {
                out.push(Item(Bind(target)));
            }
            out.push(Header("GAMEPAD"));
            for target in BindTarget::ALL.into_iter().filter(|t| t.is_pad()) {
                out.push(Item(Bind(target)));
            }
            out.push(Header("RESET"));
            out.push(Item(ResetControls));
            out
        }
    }
}

fn total_height_u(entries: &[RowKind]) -> f32 {
    entries.iter().map(|e| e.height_u()).sum()
}

fn visible_end_from(entries: &[RowKind], start: usize, max_h_u: f32) -> usize {
    let mut used = 0.0;
    let mut end = start;
    while end < entries.len() {
        let h = entries[end].height_u();
        if end > start && used + h > max_h_u + 0.5 {
            break;
        }
        used += h;
        end += 1;
    }
    end
}

fn max_scroll_for(entries: &[RowKind], max_h_u: f32) -> usize {
    if entries.is_empty() || total_height_u(entries) <= max_h_u + 0.5 {
        return 0;
    }
    let mut acc = 0.0;
    let mut start = entries.len();
    while start > 0 {
        let h = entries[start - 1].height_u();
        if acc + h > max_h_u + 0.5 {
            break;
        }
        acc += h;
        start -= 1;
    }
    start.min(entries.len().saturating_sub(1))
}

#[derive(Clone, Copy)]
struct Preset {
    name: &'static str,
    rgb: Option<[u8; 3]>,
}

const COLOR_PRESETS: [Preset; 20] = [
    Preset {
        name: "Default",
        rgb: None,
    },
    Preset {
        name: "White",
        rgb: Some([0xF5, 0xF7, 0xFA]),
    },
    Preset {
        name: "Ice",
        rgb: Some([0xB8, 0xEC, 0xFF]),
    },
    Preset {
        name: "Cyan",
        rgb: Some([0x00, 0xE5, 0xFF]),
    },
    Preset {
        name: "Sky",
        rgb: Some([0x38, 0xB6, 0xFF]),
    },
    Preset {
        name: "Electric",
        rgb: Some([0x2B, 0x7A, 0xFF]),
    },
    Preset {
        name: "Cobalt",
        rgb: Some([0x3D, 0x5A, 0xFE]),
    },
    Preset {
        name: "Indigo",
        rgb: Some([0x7C, 0x4D, 0xFF]),
    },
    Preset {
        name: "Purple",
        rgb: Some([0xB3, 0x47, 0xFF]),
    },
    Preset {
        name: "Magenta",
        rgb: Some([0xFF, 0x2E, 0xD1]),
    },
    Preset {
        name: "Hot Pink",
        rgb: Some([0xFF, 0x4D, 0x94]),
    },
    Preset {
        name: "Crimson",
        rgb: Some([0xFF, 0x17, 0x44]),
    },
    Preset {
        name: "Red",
        rgb: Some([0xF4, 0x3F, 0x3A]),
    },
    Preset {
        name: "Orange",
        rgb: Some([0xFF, 0x6D, 0x00]),
    },
    Preset {
        name: "Amber",
        rgb: Some([0xFF, 0x9E, 0x1B]),
    },
    Preset {
        name: "Gold",
        rgb: Some([0xFF, 0xC4, 0x00]),
    },
    Preset {
        name: "Yellow",
        rgb: Some([0xFF, 0xEE, 0x32]),
    },
    Preset {
        name: "Lime",
        rgb: Some([0xA6, 0xF7, 0x24]),
    },
    Preset {
        name: "Neon Green",
        rgb: Some([0x2E, 0xE8, 0x6C]),
    },
    Preset {
        name: "Mint",
        rgb: Some([0x2D, 0xF5, 0xB8]),
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorZone {
    Low = 0,
    Mid = 1,
    Redline = 2,
    Needle = 3,
    Gear = 4,
    Nos = 5,
    Fuel = 6,
    Panel = 7,
    Trim = 8,
    Text = 9,
}

const COLOR_ZONES: [ColorZone; 10] = [
    ColorZone::Low,
    ColorZone::Mid,
    ColorZone::Redline,
    ColorZone::Needle,
    ColorZone::Gear,
    ColorZone::Nos,
    ColorZone::Fuel,
    ColorZone::Panel,
    ColorZone::Trim,
    ColorZone::Text,
];

impl ColorZone {
    fn label(self) -> &'static str {
        match self {
            Self::Low => "Low RPM",
            Self::Mid => "Mid RPM",
            Self::Redline => "Redline",
            Self::Needle => "Needle",
            Self::Gear => "Gear Text",
            Self::Nos => "NOS Bar",
            Self::Fuel => "Fuel / Charge",
            Self::Panel => "Panel / Face",
            Self::Trim => "Trim / Bezel",
            Self::Text => "Text / Numbers",
        }
    }

    fn get(self, c: &DialColors) -> Option<[u8; 3]> {
        match self {
            Self::Low => c.low,
            Self::Mid => c.mid,
            Self::Redline => c.redline,
            Self::Needle => c.needle,
            Self::Gear => c.gear,
            Self::Nos => c.nos,
            Self::Fuel => c.fuel,
            Self::Panel => c.panel,
            Self::Trim => c.trim,
            Self::Text => c.text,
        }
    }

    fn set(self, c: &mut DialColors, v: Option<[u8; 3]>) {
        match self {
            Self::Low => c.low = v,
            Self::Mid => c.mid = v,
            Self::Redline => c.redline = v,
            Self::Needle => c.needle = v,
            Self::Gear => c.gear = v,
            Self::Nos => c.nos = v,
            Self::Fuel => c.fuel = v,
            Self::Panel => c.panel = v,
            Self::Trim => c.trim = v,
            Self::Text => c.text = v,
        }
    }

    fn fallback_rgb(self) -> [u8; 3] {
        match self {
            Self::Low => [0x5C, 0xDF, 0x82],
            Self::Mid => [0xFF, 0xC4, 0x5C],
            Self::Redline => [0xEB, 0x54, 0x47],
            Self::Needle => [0xF5, 0x47, 0x3D],
            Self::Gear => [0xF5, 0xFA, 0xFF],
            Self::Nos => [0x78, 0xBF, 0xFF],
            Self::Fuel => [0xFF, 0xC4, 0x5C],
            Self::Panel => [0x08, 0x0A, 0x0F],
            Self::Trim => [0x9A, 0x9C, 0xA4],
            Self::Text => [0xB0, 0xB8, 0xC6],
        }
    }
}

#[derive(Clone, Copy)]
struct RepeatKey {
    held: bool,
    since: Option<Instant>,
    last_fire: Option<Instant>,
}

impl RepeatKey {
    const fn new() -> Self {
        Self {
            held: false,
            since: None,
            last_fire: None,
        }
    }

    fn step(&mut self, down: bool, now: Instant, repeatable: bool) -> bool {
        if !down {
            self.held = false;
            self.since = None;
            self.last_fire = None;
            return false;
        }
        if !self.held {
            self.held = true;
            self.since = Some(now);
            self.last_fire = Some(now);
            return true;
        }
        if !repeatable {
            return false;
        }
        if let (Some(since), Some(last)) = (self.since, self.last_fire)
            && now.duration_since(since) >= REPEAT_DELAY
            && now.duration_since(last) >= REPEAT_RATE
        {
            self.last_fire = Some(now);
            return true;
        }
        false
    }

    fn reset(&mut self) {
        self.held = false;
        self.since = None;
        self.last_fire = None;
    }
}

struct MenuState {
    tab: Tab,
    selected: usize,
    scroll: usize,
    rgb_open: Option<ColorZone>,
    seat_group: SeatGroup,
    seat_group_pinned: bool,
    dirty: bool,
    last_edit: Option<Instant>,
    // Input edge/repeat trackers: [up, down, left, right, confirm, back, prev_tab, next_tab]
    pad_keys: [RepeatKey; 8],
    kb_keys: [RepeatKey; 8],
    kb_toggle_held: bool,
    /// Sunvisor, hazards, windows, fuel, register vehicle.
    kb_car_held: [bool; 5],
    kb_esc_swallow: bool,
    binding: Option<BindTarget>,
    bind_wait_kb_release: bool,
    bind_wait_pad_release: bool,
    bind_swallow_vk: u8,
    // Interactive live mirror / camera adjust mode (Left Stick / WASD)
    aim: Option<AimTarget>,
    aim_wait_kb_release: bool,
    aim_wait_pad_release: bool,
    aim_swallow_vk: u8,
    aim_last_pad: Option<Instant>,
    aim_last_kb: Option<Instant>,
    aim_dirty: bool,
    aim_pad_x_held: bool,
    aim_pad_y_held: bool,
    aim_kb_r_held: bool,
    aim_kb_reset_held: bool,
    // Mouse tracking
    mouse_lmb_was_down: bool,
    dragging_row: Option<(Tab, usize)>,
}

impl MenuState {
    const fn new() -> Self {
        Self {
            tab: Tab::CamFov,
            selected: 1,
            scroll: 0,
            rgb_open: None,
            seat_group: SeatGroup::Car,
            seat_group_pinned: false,
            dirty: false,
            last_edit: None,
            pad_keys: [RepeatKey::new(); 8],
            kb_keys: [RepeatKey::new(); 8],
            kb_toggle_held: false,
            kb_car_held: [false; 5],
            kb_esc_swallow: false,
            binding: None,
            bind_wait_kb_release: false,
            bind_wait_pad_release: false,
            bind_swallow_vk: 0,
            aim: None,
            aim_wait_kb_release: false,
            aim_wait_pad_release: false,
            aim_swallow_vk: 0,
            aim_last_pad: None,
            aim_last_kb: None,
            aim_dirty: false,
            aim_pad_x_held: false,
            aim_pad_y_held: false,
            aim_kb_r_held: false,
            aim_kb_reset_held: false,
            mouse_lmb_was_down: false,
            dragging_row: None,
        }
    }

    fn reset_inputs(&mut self) {
        for k in &mut self.pad_keys {
            k.reset();
        }
        for k in &mut self.kb_keys {
            k.reset();
        }
        self.binding = None;
        self.bind_wait_kb_release = false;
        self.bind_wait_pad_release = false;
        self.bind_swallow_vk = 0;
        self.aim = None;
        self.aim_wait_kb_release = false;
        self.aim_wait_pad_release = false;
        self.aim_swallow_vk = 0;
        self.aim_last_pad = None;
        self.aim_last_kb = None;
        self.aim_dirty = false;
        self.aim_pad_x_held = false;
        self.aim_pad_y_held = false;
        self.aim_kb_r_held = false;
        self.aim_kb_reset_held = false;
        self.mouse_lmb_was_down = false;
        self.dragging_row = None;
    }

    fn effective_seat_group(&self, cur_seat: Option<(VehicleClass, u32)>) -> SeatGroup {
        if !self.seat_group_pinned
            && let Some((cls, _)) = cur_seat
        {
            SeatGroup::from_vehicle_class(cls)
        } else {
            self.seat_group
        }
    }

    fn entries(&self) -> Vec<RowKind> {
        tab_entries(self.tab, self.rgb_open)
    }

    fn selected_item(&self) -> Option<ItemId> {
        let entries = self.entries();
        entries.get(self.selected).and_then(|e| e.item())
    }

    fn select_tab(&mut self, tab: Tab) {
        wheel::cancel_bind_capture();
        self.tab = tab;
        self.rgb_open = None;
        self.dragging_row = None;
        self.seat_group_pinned = false;
        self.scroll = 0;
        self.selected = self
            .entries()
            .iter()
            .position(|e| e.item().is_some())
            .unwrap_or(0);
    }

    fn move_selection(&mut self, dir: i32) {
        let entries = self.entries();
        let n = entries.len();
        if n == 0 {
            return;
        }
        let mut idx = self.selected.min(n - 1);
        for _ in 0..n {
            idx = (idx as isize + dir as isize).rem_euclid(n as isize) as usize;
            if entries[idx].item().is_some() {
                self.selected = idx;
                self.ensure_selected_visible();
                return;
            }
        }
    }

    fn begin_aim(&mut self, target: AimTarget, now: Instant) {
        self.aim = Some(target);
        self.aim_wait_kb_release = true;
        self.aim_wait_pad_release = true;
        self.aim_last_pad = Some(now);
        self.aim_last_kb = Some(now);
        self.aim_dirty = false;
        self.aim_pad_x_held = false;
        self.aim_pad_y_held = false;
        self.aim_kb_r_held = false;
        self.aim_kb_reset_held = false;
        let mode = match target {
            AimTarget::Mirror(_) => AIM_MIRROR,
            AimTarget::Camera => AIM_CAMERA,
        };
        AIM_MODE.store(mode, Relaxed);
        crate::log(&format!("overlay: live adjust started ({target:?})"));
    }

    fn begin_bind(&mut self, target: BindTarget) {
        self.binding = Some(target);
        self.bind_wait_kb_release = !target.is_pad();
        self.bind_wait_pad_release = target.is_pad();
    }

    fn end_bind(&mut self) {
        self.binding = None;
        self.bind_wait_kb_release = false;
        self.bind_wait_pad_release = false;
    }

    /// Ignores the buttons held now until they are released, so a bind press does not also
    /// navigate the menu.
    fn swallow_pad_press(&mut self) {
        for k in &mut self.pad_keys {
            k.reset();
            k.held = true;
        }
    }

    fn clamp_cursor(&mut self) {
        let entries = self.entries();
        if entries.is_empty() {
            self.selected = 0;
            self.scroll = 0;
            return;
        }
        if self.selected >= entries.len() {
            self.selected = entries.len() - 1;
        }
        if entries[self.selected].item().is_none() {
            // Snap to nearest selectable item (preferring forward, then backward).
            if let Some(next) =
                (self.selected..entries.len()).find(|&i| entries[i].item().is_some())
            {
                self.selected = next;
            } else if let Some(prev) = (0..self.selected)
                .rev()
                .find(|&i| entries[i].item().is_some())
            {
                self.selected = prev;
            }
        }
        let max_scroll = max_scroll_for(&entries, MAX_LIST_H_U);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
    }

    fn ensure_selected_visible(&mut self) {
        self.clamp_cursor();
        let entries = self.entries();
        if entries.is_empty() {
            return;
        }
        // Keep the section header immediately above the first item of a section in view.
        let want_top = if self.selected > 0 && entries[self.selected - 1].item().is_none() {
            self.selected - 1
        } else {
            self.selected
        };
        if want_top < self.scroll {
            self.scroll = want_top;
        }
        let max_scroll = max_scroll_for(&entries, MAX_LIST_H_U);
        while self.selected >= visible_end_from(&entries, self.scroll, MAX_LIST_H_U)
            && self.scroll < max_scroll
        {
            self.scroll += 1;
        }
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
    }
}

pub fn apply_config(cfg: &Config) {
    MENU_VK.store(u32::from(cfg.menu_key), Relaxed);
    VISOR_VK.store(u32::from(cfg.visor_key), Relaxed);
    HAZARDS_VK.store(u32::from(cfg.hazards_key), Relaxed);
    WINDOWS_VK.store(u32::from(cfg.windows_key), Relaxed);
    FUEL_VK.store(u32::from(cfg.fuel_key), Relaxed);
    REGISTER_VEH_VK.store(u32::from(cfg.register_vehicle_key), Relaxed);
}

pub fn is_open() -> bool {
    OPEN.load(Relaxed)
}

/// True while a mirror or the camera is being adjusted live (menu collapsed, look input free).
pub fn is_aiming() -> bool {
    OPEN.load(Relaxed) && AIM_MODE.load(Relaxed) != AIM_NONE
}

#[cfg(test)]
fn is_aiming_mirror() -> bool {
    OPEN.load(Relaxed) && AIM_MODE.load(Relaxed) == AIM_MIRROR
}

/// True when PengVIn's `on_captures` should consume `vk` so it never reaches the game.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn captures_key(vk: u8) -> bool {
    if vk == 0 {
        return false;
    }
    if vk == MENU_VK.load(Relaxed) as u8 {
        return true;
    }
    if crate::register_vehicle::is_dialog_open() {
        return true;
    }
    if [
        &VISOR_VK,
        &HAZARDS_VK,
        &WINDOWS_VK,
        &FUEL_VK,
        &REGISTER_VEH_VK,
    ]
    .iter()
    .any(|k| vk == k.load(Relaxed) as u8)
        && crate::drivecam::unpaused()
        && !crate::shop::open()
        && crate::mirrors::in_vehicle()
    {
        return true;
    }
    if is_aiming() {
        return is_aim_vk(vk);
    }
    if is_open() {
        return true;
    }
    let swallow = STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .kb_esc_swallow;
    swallow && vk == VK_ESCAPE
}

pub fn toggle() {
    if OPEN.load(Relaxed) {
        close_if_open();
    } else if !crate::shop::open() && crate::drivecam::unpaused() {
        {
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            st.reset_inputs();
            st.seat_group_pinned = false;
            st.ensure_selected_visible();
        }
        OPEN.store(true, Relaxed);
        crate::platform_input::set_overlay_focus(true);
        crate::log("overlay: opened Villain-FPV settings menu");
    }
}

pub fn close_if_open() {
    if OPEN.swap(false, Relaxed) {
        wheel::cancel_bind_capture();
        AIM_MODE.store(AIM_NONE, Relaxed);
        crate::platform_input::set_overlay_focus(false);
        let (should_save, should_save_mirrors) = {
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            let m = st.aim_dirty;
            st.reset_inputs();
            let d = st.dirty;
            st.dirty = false;
            st.last_edit = None;
            (d, m)
        };
        if should_save {
            config::save_now();
        }
        drivecam::flush_pending_save(true);
        if should_save_mirrors {
            crate::mirrors::save_now();
        }
        crate::log("overlay: closed Villain-FPV settings menu");
    }
}

#[allow(clippy::too_many_arguments)]
fn step_nav(
    st: &mut MenuState,
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    confirm: bool,
    back: bool,
    prev_tab: bool,
    next_tab: bool,
    now: Instant,
) -> bool {
    if back {
        if wheel::active_bind_target().is_some() {
            wheel::cancel_bind_capture();
            return false;
        }
        if st.rgb_open.is_some() {
            st.rgb_open = None;
            st.ensure_selected_visible();
            return false;
        }
        return true;
    }
    if prev_tab {
        st.select_tab(st.tab.prev());
        return false;
    }
    if next_tab {
        st.select_tab(st.tab.next());
        return false;
    }
    if up {
        st.move_selection(-1);
    }
    if down {
        st.move_selection(1);
    }
    if left {
        adjust_selected(st, -1, false, now);
    }
    if right {
        adjust_selected(st, 1, false, now);
    }
    if confirm {
        adjust_selected(st, 0, true, now);
    }
    false
}

fn pick_active_mirror(start: AimMirror, dir: i32) -> Option<AimMirror> {
    let live = crate::mirrors::live_status()?;
    let mut cur = start;
    for _ in 0..3 {
        if live.bones[cur.bone_kind() as usize] == crate::mirrors::BoneStatus::Active {
            return Some(cur);
        }
        cur = if dir >= 0 { cur.next() } else { cur.prev() };
    }
    None
}

/// Filters gamepad buttons & left stick while the settings overlay is open. Navigation buttons
/// are consumed; `MENU` (Start) passes through so pausing immediately opens the game Pause Menu.
/// In Mirror Aim Mode, Left Stick smoothly aims the selected mirror (zeroed to the game) while
/// Right Stick passes straight through so you can look at the mirror.
/// `triggers` (left, right) move the camera back/forward while its position is being adjusted.
pub fn filter_pad(
    buttons: u32,
    left_x: f32,
    left_y: f32,
    triggers: (f32, f32),
    now: Instant,
) -> (u32, f32, f32) {
    if !is_open() {
        return (buttons, left_x, left_y);
    }
    const CAPTURED: u32 = pad::UP
        | pad::DOWN
        | pad::LEFT
        | pad::RIGHT
        | pad::A
        | pad::B
        | pad::X
        | pad::Y
        | pad::LB
        | pad::RB
        | pad::LS
        | pad::RS
        | pad::VIEW;

    let mut aim_mode_change: Option<bool> = None;
    let mut save_mirrors = false;

    let close = {
        let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(target) = st.aim {
            if st.aim_wait_pad_release {
                if buttons & (pad::A | pad::B | pad::X) == 0 {
                    st.aim_wait_pad_release = false;
                }
                st.aim_last_pad = Some(now);
                return (buttons & !CAPTURED, 0.0, 0.0);
            }
            let dt = st
                .aim_last_pad
                .map(|p| {
                    now.saturating_duration_since(p)
                        .as_secs_f32()
                        .clamp(0.0, 0.05)
                })
                .unwrap_or(0.016);
            st.aim_last_pad = Some(now);

            // Exit Aim Mode on A or B.
            let exit_a = st.pad_keys[4].step(buttons & pad::A != 0, now, false);
            let exit_b = st.pad_keys[5].step(buttons & pad::B != 0, now, false);
            if exit_a || exit_b {
                st.aim = None;
                st.aim_last_pad = None;
                st.aim_last_kb = None;
                save_mirrors = st.aim_dirty;
                st.aim_dirty = false;
                AIM_MODE.store(AIM_NONE, Relaxed);
                aim_mode_change = Some(false);
                false
            } else if let AimTarget::Mirror(target) = target {
                // Switch active mirror on LB / RB (cycle all 3) or Y (quick Left <-> Right swap).
                let prev_m = st.pad_keys[6].step(buttons & pad::LB != 0, now, false);
                let next_m = st.pad_keys[7].step(buttons & pad::RB != 0, now, false);
                let y_down = buttons & pad::Y != 0;
                let flip_side = y_down && !st.aim_pad_y_held;
                st.aim_pad_y_held = y_down;
                let mut cur = target;
                if flip_side && let Some(m) = pick_active_mirror(cur.flip_side(), 1) {
                    cur = m;
                    st.aim = Some(AimTarget::Mirror(cur));
                } else if prev_m && let Some(m) = pick_active_mirror(cur.prev(), -1) {
                    cur = m;
                    st.aim = Some(AimTarget::Mirror(cur));
                } else if next_m && let Some(m) = pick_active_mirror(cur.next(), 1) {
                    cur = m;
                    st.aim = Some(AimTarget::Mirror(cur));
                }

                // Reset single mirror on X.
                let x_down = buttons & pad::X != 0;
                if x_down && !st.aim_pad_x_held {
                    crate::mirrors::reset_single_mirror(cur.bone_kind());
                    st.aim_dirty = false;
                }
                st.aim_pad_x_held = x_down;

                // Left Stick analog aiming, 18 deg/s at full deflection.
                let dyaw = stick_curve(left_x) * 18.0 * dt;
                let dpitch = -stick_curve(left_y) * 18.0 * dt;
                if dyaw != 0.0 || dpitch != 0.0 {
                    crate::mirrors::nudge_mirror(cur.bone_kind(), dyaw, dpitch);
                    st.aim_dirty = true;
                }

                // D-Pad 0.5-degree precision nudges (vertical inverted to match stick).
                let up = st.pad_keys[0].step(buttons & pad::UP != 0, now, true);
                let down = st.pad_keys[1].step(buttons & pad::DOWN != 0, now, true);
                let left = st.pad_keys[2].step(buttons & pad::LEFT != 0, now, true);
                let right = st.pad_keys[3].step(buttons & pad::RIGHT != 0, now, true);
                let dyaw = 0.5 * f32::from(i8::from(right) - i8::from(left));
                let dpitch = 0.5 * f32::from(i8::from(down) - i8::from(up));
                if dyaw != 0.0 || dpitch != 0.0 {
                    crate::mirrors::nudge_mirror(cur.bone_kind(), dyaw, dpitch);
                    st.aim_dirty = true;
                }
                false
            } else {
                let x_down = buttons & pad::X != 0;
                if x_down && !st.aim_pad_x_held {
                    reset_camera();
                }
                st.aim_pad_x_held = x_down;

                nudge_camera(camera_pad_delta(left_x, left_y, triggers, dt));

                // D-Pad 5 mm precision nudges.
                let up = st.pad_keys[0].step(buttons & pad::UP != 0, now, true);
                let down = st.pad_keys[1].step(buttons & pad::DOWN != 0, now, true);
                let left = st.pad_keys[2].step(buttons & pad::LEFT != 0, now, true);
                let right = st.pad_keys[3].step(buttons & pad::RIGHT != 0, now, true);
                nudge_camera(EyeOffset {
                    side: axis(left, right) * CAMERA_DPAD_STEP_M,
                    up: axis(down, up) * CAMERA_DPAD_STEP_M,
                    fwd: 0.0,
                });
                false
            }
        } else if let Some(target) = st.binding {
            // The combo hold button belongs to the combos, so no other row can take it. Pressing
            // the whole combo binds its other button.
            let ignored = if target == BindTarget::HoldPad {
                0
            } else {
                config::snapshot().manual_hands_off
            };
            if buttons & pad::VIEW != 0 {
                st.end_bind();
                st.swallow_pad_press();
            } else if !target.is_pad() {
                // Keyboard bind in progress: B on gamepad cancels cleanly.
                if st.pad_keys[5].step(buttons & pad::B != 0, now, false) {
                    st.end_bind();
                }
            } else if st.bind_wait_pad_release {
                st.bind_wait_pad_release = buttons & CAPTURED != 0;
            } else if let Some(&btn) = PAD_CHOICES.iter().find(|&&b| buttons & !ignored & b != 0) {
                config::update_live(|c| target.assign(c, btn), true);
                st.end_bind();
                st.swallow_pad_press();
            }
            return (buttons & !CAPTURED, 0.0, 0.0);
        } else {
            let was_aiming = st.aim.is_some();
            let up = st.pad_keys[0].step(buttons & pad::UP != 0, now, true);
            let down = st.pad_keys[1].step(buttons & pad::DOWN != 0, now, true);
            let left = st.pad_keys[2].step(buttons & pad::LEFT != 0, now, true);
            let right = st.pad_keys[3].step(buttons & pad::RIGHT != 0, now, true);
            let confirm = st.pad_keys[4].step(buttons & pad::A != 0, now, false);
            let back = st.pad_keys[5].step(buttons & pad::B != 0, now, false);
            let prev_tab = st.pad_keys[6].step(buttons & pad::LB != 0, now, false);
            let next_tab = st.pad_keys[7].step(buttons & pad::RB != 0, now, false);
            let should_close = step_nav(
                &mut st, up, down, left, right, confirm, back, prev_tab, next_tab, now,
            );
            if !was_aiming && st.aim.is_some() {
                aim_mode_change = Some(true);
            }
            should_close
        }
    };
    if save_mirrors {
        crate::mirrors::save_now();
    }
    if let Some(aiming) = aim_mode_change {
        crate::platform_input::set_aim_mode(aiming);
    }
    if close {
        close_if_open();
    }
    (buttons & !CAPTURED, 0.0, 0.0)
}

/// Filters keyboard state for overlay toggle (`menu_key`), interactive hotkey binding, and
/// navigation (`WASD`, `Q`/`E`, arrows, `Tab`, `Space`/`Enter`, `Backspace`/`Esc`).
/// Returns `(overlay_open, vks_to_strip)`.
pub fn filter_keyboard(held_vks: &[u8], modifier_held: bool, now: Instant) -> (bool, [u8; 16]) {
    let mut strip = [0u8; 16];
    let mut sn = 0usize;
    let mut push = |vk: u8| {
        if vk != 0 && sn < strip.len() {
            strip[sn] = vk;
            sn += 1;
        }
    };

    let has = |vk: u8| !modifier_held && vk != 0 && held_vks.contains(&vk);
    let esc_down = has(VK_ESCAPE);

    // Interactive press-to-bind mode takes priority over toggle & navigation.
    if is_open() {
        let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        if st.bind_swallow_vk != 0 {
            if held_vks.contains(&st.bind_swallow_vk) {
                push(st.bind_swallow_vk);
                st.kb_toggle_held = held_vks.contains(&(MENU_VK.load(Relaxed) as u8));
                return (true, strip);
            }
            st.bind_swallow_vk = 0;
        }
        if let Some(target) = st.binding {
            for &vk in held_vks {
                push(vk);
            }
            if !target.is_pad() && st.bind_wait_kb_release {
                let trigger_still_down = held_vks
                    .iter()
                    .any(|&vk| matches!(vk, VK_RETURN | VK_SPACE));
                if !trigger_still_down {
                    st.bind_wait_kb_release = false;
                }
                return (true, strip);
            }
            if esc_down || held_vks.contains(&VK_BACK) || held_vks.contains(&VK_DELETE) {
                let clear_vk = if esc_down {
                    VK_ESCAPE
                } else if held_vks.contains(&VK_BACK) {
                    VK_BACK
                } else {
                    VK_DELETE
                };
                config::update_live(|c| target.set(c, 0), true);
                st.end_bind();
                st.bind_swallow_vk = clear_vk;
                if esc_down {
                    st.kb_keys[5].held = true;
                }
                return (true, strip);
            }
            if !target.is_pad()
                && let Some(&vk) = held_vks.iter().find(|&&vk| is_bindable_vk(vk))
            {
                config::update_live(|c| target.assign(c, u32::from(vk)), true);
                if target == BindTarget::MenuKey {
                    st.kb_toggle_held = true;
                }
                st.end_bind();
                st.bind_swallow_vk = vk;
            }
            return (true, strip);
        }
    }

    let toggle_vk = MENU_VK.load(Relaxed) as u8;
    let toggle_down = has(toggle_vk);

    let toggle_edge = {
        let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        let edge = toggle_down && !st.kb_toggle_held;
        st.kb_toggle_held = toggle_down;
        if !esc_down {
            st.kb_esc_swallow = false;
        }
        edge
    };
    if toggle_down {
        push(toggle_vk);
    }
    if toggle_edge {
        toggle();
    }

    if crate::register_vehicle::filter_keyboard(held_vks) {
        for &vk in &[
            b'W', b'S', VK_UP, VK_DOWN, VK_RETURN, VK_SPACE, VK_BACK, VK_ESCAPE,
        ] {
            if held_vks.contains(&vk) {
                push(vk);
            }
        }
        return (true, strip);
    }

    let car_active = !is_open()
        && crate::drivecam::unpaused()
        && !crate::shop::open()
        && crate::mirrors::in_vehicle();
    for (i, key) in [
        &VISOR_VK,
        &HAZARDS_VK,
        &WINDOWS_VK,
        &FUEL_VK,
        &REGISTER_VEH_VK,
    ]
    .into_iter()
    .enumerate()
    {
        let vk = key.load(Relaxed) as u8;
        let down = has(vk);
        let edge = {
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            down && !std::mem::replace(&mut st.kb_car_held[i], down)
        };
        if down && car_active {
            push(vk);
        }
        if edge && car_active {
            match i {
                0 => {
                    crate::mirrors::toggle_seat_visor();
                }
                1 => crate::mirrors::request_hazards(),
                2 => crate::mirrors::request_windows(),
                3 => crate::fuel::request_fill(),
                _ => crate::register_vehicle::queue_register(),
            }
        }
    }

    if !is_open() {
        let swallow_esc = STATE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .kb_esc_swallow;
        if swallow_esc && esc_down {
            push(VK_ESCAPE);
        }
        return (false, strip);
    }

    for &vk in &[
        b'W', b'A', b'S', b'D', b'Q', b'E', b'R', VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN,
        VK_SPACE, VK_TAB, VK_BACK, VK_DELETE, VK_ESCAPE,
    ] {
        if held_vks.contains(&vk) {
            push(vk);
        }
    }

    let mut aim_mode_change: Option<bool> = None;
    let mut save_mirrors = false;

    let close = {
        let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        if st.aim_swallow_vk != 0 {
            if held_vks.contains(&st.aim_swallow_vk) {
                return (true, strip);
            }
            st.aim_swallow_vk = 0;
        }
        if let Some(target) = st.aim {
            if st.aim_wait_kb_release {
                if !held_vks
                    .iter()
                    .any(|&vk| matches!(vk, VK_RETURN | VK_SPACE | VK_ESCAPE))
                {
                    st.aim_wait_kb_release = false;
                    st.kb_keys[4].reset();
                    st.kb_keys[5].reset();
                }
                st.aim_last_kb = Some(now);
                false
            } else {
                let dt = st
                    .aim_last_kb
                    .map(|p| {
                        now.saturating_duration_since(p)
                            .as_secs_f32()
                            .clamp(0.0, 0.05)
                    })
                    .unwrap_or(0.016);
                st.aim_last_kb = Some(now);

                let confirm_exit = st.kb_keys[4].step(has(VK_RETURN) || has(VK_SPACE), now, false);
                let esc_exit = st.kb_keys[5].step(esc_down, now, false);
                let exit_key = if confirm_exit {
                    if has(VK_RETURN) {
                        Some(VK_RETURN)
                    } else {
                        Some(VK_SPACE)
                    }
                } else if esc_exit {
                    Some(VK_ESCAPE)
                } else {
                    None
                };
                if let Some(ek) = exit_key {
                    st.aim = None;
                    st.aim_last_kb = None;
                    st.aim_last_pad = None;
                    st.aim_swallow_vk = ek;
                    st.aim_kb_reset_held = false;
                    st.kb_keys[4].held = true;
                    st.kb_keys[5].held = true;
                    save_mirrors = st.aim_dirty;
                    st.aim_dirty = false;
                    AIM_MODE.store(AIM_NONE, Relaxed);
                    aim_mode_change = Some(false);
                } else if let AimTarget::Mirror(target) = target {
                    let mut cur = target;
                    let r_down = has(b'R');
                    let flip_side = r_down && !st.aim_kb_r_held;
                    st.aim_kb_r_held = r_down;
                    let prev_m = st.kb_keys[6].step(has(b'Q'), now, false);
                    let next_m = st.kb_keys[7].step(has(b'E') || has(VK_TAB), now, false);
                    if flip_side && let Some(m) = pick_active_mirror(cur.flip_side(), 1) {
                        cur = m;
                        st.aim = Some(AimTarget::Mirror(cur));
                    } else if prev_m && let Some(m) = pick_active_mirror(cur.prev(), -1) {
                        cur = m;
                        st.aim = Some(AimTarget::Mirror(cur));
                    } else if next_m && let Some(m) = pick_active_mirror(cur.next(), 1) {
                        cur = m;
                        st.aim = Some(AimTarget::Mirror(cur));
                    }

                    let reset_down = has(VK_BACK) || has(VK_DELETE);
                    if reset_down && !st.aim_kb_reset_held {
                        crate::mirrors::reset_single_mirror(cur.bone_kind());
                        st.aim_dirty = false;
                    }
                    st.aim_kb_reset_held = reset_down;

                    let vx = f32::from(
                        i8::from(has(b'D') || has(VK_RIGHT)) - i8::from(has(b'A') || has(VK_LEFT)),
                    );
                    let vy = f32::from(
                        i8::from(has(b'S') || has(VK_DOWN)) - i8::from(has(b'W') || has(VK_UP)),
                    );
                    if vx != 0.0 || vy != 0.0 {
                        const KB_AIM_DEG_PER_SEC: f32 = 16.0;
                        crate::mirrors::nudge_mirror(
                            cur.bone_kind(),
                            vx * KB_AIM_DEG_PER_SEC * dt,
                            vy * KB_AIM_DEG_PER_SEC * dt,
                        );
                        st.aim_dirty = true;
                    }
                } else {
                    let reset_down = has(VK_BACK) || has(VK_DELETE);
                    if reset_down && !st.aim_kb_reset_held {
                        reset_camera();
                    }
                    st.aim_kb_reset_held = reset_down;
                    nudge_camera(camera_key_delta(has, dt));
                }
                false
            }
        } else {
            let was_aiming = st.aim.is_some();
            let up = st.kb_keys[0].step(has(b'W') || has(VK_UP), now, true);
            let down = st.kb_keys[1].step(has(b'S') || has(VK_DOWN), now, true);
            let left = st.kb_keys[2].step(has(b'A') || has(VK_LEFT), now, true);
            let right = st.kb_keys[3].step(has(b'D') || has(VK_RIGHT), now, true);
            let confirm = st.kb_keys[4].step(has(VK_RETURN) || has(VK_SPACE), now, false);
            let back = st.kb_keys[5].step(has(VK_BACK) || esc_down, now, false);
            let prev_tab = st.kb_keys[6].step(has(b'Q'), now, false);
            let next_tab = st.kb_keys[7].step(has(b'E') || has(VK_TAB), now, false);
            let should_close = step_nav(
                &mut st, up, down, left, right, confirm, back, prev_tab, next_tab, now,
            );
            if !was_aiming && st.aim.is_some() {
                aim_mode_change = Some(true);
            }
            if should_close && esc_down {
                st.kb_esc_swallow = true;
            }
            should_close
        }
    };
    if save_mirrors {
        crate::mirrors::save_now();
    }
    if let Some(aiming) = aim_mode_change {
        crate::platform_input::set_aim_mode(aiming);
    }
    if close {
        close_if_open();
    }
    (true, strip)
}

// ---- Editing logic -----------------------------------------------------------

fn find_preset_index(rgb: Option<[u8; 3]>) -> Option<usize> {
    COLOR_PRESETS.iter().position(|p| p.rgb == rgb)
}

/// A named set of colours for every zone, in the order low, mid, redline, needle, gear, nos, fuel,
/// panel, trim, text. `None` leaves a zone to the style.
struct Theme {
    name: &'static str,
    zones: [Option<u32>; 10],
}

const fn hex(v: u32) -> Option<u32> {
    Some(v)
}

const THEMES: [Theme; 5] = [
    Theme {
        name: "Stock",
        zones: [None; 10],
    },
    Theme {
        name: "Night Blue",
        zones: [
            hex(0x4FC3F7),
            hex(0x7C9CFF),
            hex(0xFF5A6E),
            hex(0xE8F1FF),
            hex(0x6BE0FF),
            hex(0x8AB4FF),
            hex(0x7FE0C8),
            hex(0x070D1C),
            hex(0x3A5A9C),
            hex(0x9FB8E6),
        ],
    },
    Theme {
        name: "Amber Retro",
        zones: [
            hex(0xF2D9A0),
            hex(0xFFB040),
            hex(0xE53B2F),
            hex(0xFF8A1E),
            hex(0xFFB040),
            hex(0xFFD080),
            hex(0xFFB040),
            hex(0x140E07),
            hex(0xB0884A),
            hex(0xF2D9A0),
        ],
    },
    Theme {
        name: "Red Sport",
        zones: [
            hex(0xFFFFFF),
            hex(0xFFA030),
            hex(0xFF1E2D),
            hex(0xFFFFFF),
            hex(0xFF3B3B),
            hex(0xFF7A7A),
            hex(0xFFC050),
            hex(0x100406),
            hex(0xC0202C),
            hex(0xD8C0C4),
        ],
    },
    Theme {
        name: "Green Terminal",
        zones: [
            hex(0x3DFF7A),
            hex(0xB6FF4A),
            hex(0xFF4D4D),
            hex(0xA8FFC0),
            hex(0x3DFF7A),
            hex(0x6AFFD0),
            hex(0xB6FF4A),
            hex(0x020A05),
            hex(0x1F8A4A),
            hex(0x7FD89A),
        ],
    },
];

impl Theme {
    fn colors(&self) -> DialColors {
        let z = self
            .zones
            .map(|v| v.map(|rgb| [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]));
        DialColors {
            low: z[0],
            mid: z[1],
            redline: z[2],
            needle: z[3],
            gear: z[4],
            nos: z[5],
            fuel: z[6],
            panel: z[7],
            trim: z[8],
            text: z[9],
        }
    }
}

fn theme_index(colors: DialColors) -> Option<usize> {
    THEMES.iter().position(|t| t.colors() == colors)
}

/// The name of the theme whose colours these are, or `Custom`.
fn theme_name(colors: DialColors) -> &'static str {
    theme_index(colors).map_or("Custom", |i| THEMES[i].name)
}

/// The colours of the theme after (or before) the one in use. Custom colours go to the first theme
/// forward and the last one back.
fn next_theme(colors: DialColors, dir: i32) -> DialColors {
    let n = THEMES.len();
    let next = match theme_index(colors) {
        Some(i) if dir >= 0 => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None if dir >= 0 => 0,
        None => n - 1,
    };
    THEMES[next].colors()
}

fn cycle_preset(cur: Option<[u8; 3]>, dir: i32) -> Option<[u8; 3]> {
    let n = COLOR_PRESETS.len() as isize;
    let idx = match find_preset_index(cur) {
        Some(i) => (i as isize + dir as isize).rem_euclid(n) as usize,
        None => {
            if dir >= 0 {
                1
            } else {
                COLOR_PRESETS.len() - 1
            }
        }
    };
    COLOR_PRESETS[idx].rgb
}

fn adjust_fov(cur: f32, dir: i32) -> f32 {
    if cur <= 0.0 {
        if dir > 0 {
            80.0
        } else if dir < 0 {
            130.0
        } else {
            0.0
        }
    } else {
        let next = cur + dir as f32;
        if !(60.0..=130.0).contains(&next) {
            0.0
        } else {
            next
        }
    }
}

/// True when `id` is a draggable slider item.
fn is_slider_item(id: ItemId) -> bool {
    use ItemId::*;
    match id {
        BaseExposure
        | SpeedExposure
        | CameraMotion
        | ShiftJoltScale
        | SpeedFovMax
        | BrakeFovScale
        | Fov3pFoot
        | Fov3pVehicle
        | Fov1pFoot
        | Fov1pVehicle
        | SeatClassHeight
        | SeatClassForward
        | TrafficDensity
        | ParkedDensity
        | CreepStrength
        | ThrottleCutTime
        | OverRevGuard
        | EngineWearScale
        | JakeBrakeStrength
        | KbSoftThrottleCap
        | PadSoftThrottleCap
        | WheelRangeDeg
        | WheelSoftLockCar
        | WheelSoftLockBike
        | WheelSteerLinearity
        | WheelSteerDeadzone
        | WheelPedalDeadzone
        | WheelClutchThreshold
        | WheelFfbGain
        | WheelFfbSpring
        | WheelFfbDamper
        | WheelFfbWobbleDamper
        | WheelFfbRoad
        | WheelFfbEngine
        | WheelFfbImpact
        | SpeedoScale
        | SpeedoOpacity
        | SpeedoPosX
        | SpeedoPosY
        | MinimapZoomDriving
        | MinimapZoomOnFoot
        | HdrPaperWhite
        | ColorRgb(_, _) => true,
        VisorAngle => crate::mirrors::live_status().is_some(),
        _ => false,
    }
}

/// Directly sets a slider item from a normalized `0.0..=1.0` mouse drag position.
/// Returns `true` if `row` is a slider item and was updated.
fn set_slider_frac(st: &mut MenuState, row: usize, frac: f32, now: Instant) -> bool {
    use ItemId::*;
    let Some(id) = st.entries().get(row).and_then(|e| e.item()) else {
        return false;
    };
    let f = frac.clamp(0.0, 1.0);
    let mut cfg_dirty = false;

    match id {
        SpeedoScale => {
            let v = ((0.5 + f * 2.0) * 20.0).round() / 20.0;
            config::update_live(|c| c.speedometer_scale = v.clamp(0.5, 2.5), false);
            cfg_dirty = true;
        }
        SpeedoOpacity => {
            let v = ((0.1 + f * 0.9) * 20.0).round() / 20.0;
            config::update_live(|c| c.speedometer_opacity = v.clamp(0.1, 1.0), false);
            cfg_dirty = true;
        }
        SpeedoPosX => {
            config::update_live(|c| c.speedometer_x = (f * 100.0).round(), false);
            cfg_dirty = true;
        }
        SpeedoPosY => {
            config::update_live(|c| c.speedometer_y = (f * 100.0).round(), false);
            cfg_dirty = true;
        }
        HdrPaperWhite => {
            let v = ((80.0 + f * 920.0) / 10.0).round() * 10.0;
            config::update_live(|c| c.hdr_paper_white_nits = v.clamp(80.0, 1000.0), false);
            cfg_dirty = true;
        }
        MinimapZoomDriving => {
            let span = crate::minimap::ZOOM_MAX - crate::minimap::ZOOM_MIN;
            let v = ((crate::minimap::ZOOM_MIN + f * span) * 20.0).round() / 20.0;
            config::update_live(
                |c| {
                    c.minimap_zoom_driving =
                        v.clamp(crate::minimap::ZOOM_MIN, crate::minimap::ZOOM_MAX);
                },
                false,
            );
            cfg_dirty = true;
        }
        MinimapZoomOnFoot => {
            let span = crate::minimap::ZOOM_MAX - crate::minimap::ZOOM_MIN;
            let v = ((crate::minimap::ZOOM_MIN + f * span) * 20.0).round() / 20.0;
            config::update_live(
                |c| {
                    c.minimap_zoom_on_foot =
                        v.clamp(crate::minimap::ZOOM_MIN, crate::minimap::ZOOM_MAX);
                },
                false,
            );
            cfg_dirty = true;
        }
        ColorRgb(zone, ch) => {
            let v = (f * 255.0).round().clamp(0.0, 255.0) as u8;
            config::update_live(
                |c| {
                    let mut rgb = zone
                        .get(&c.dial_colors)
                        .unwrap_or_else(|| zone.fallback_rgb());
                    rgb[ch as usize] = v;
                    zone.set(&mut c.dial_colors, Some(rgb));
                },
                false,
            );
            cfg_dirty = true;
        }
        CreepStrength => {
            let v = ((0.2 + f * 1.8) * 20.0).round() / 20.0;
            config::update_live(|c| c.manual_creep_strength = v.clamp(0.2, 2.0), false);
            cfg_dirty = true;
        }
        ThrottleCutTime => {
            let v = (((20.0 + f * 480.0) / 10.0).round() * 10.0).clamp(20.0, 500.0) as u32;
            config::update_live(|c| c.manual_shift_throttle_cut_ms = v, false);
            cfg_dirty = true;
        }
        OverRevGuard => {
            let v = if f < 0.03 {
                0.0
            } else {
                (((1.0 + f) * 20.0).round() / 20.0).clamp(1.0, 2.0)
            };
            config::update_live(|c| c.manual_over_rev_limit = v, false);
            cfg_dirty = true;
        }
        EngineWearScale => {
            let v = (((0.1 + f * 4.9) * 10.0).round() / 10.0).clamp(0.1, 5.0);
            config::update_live(|c| c.manual_engine_damage_scale = v, false);
            cfg_dirty = true;
        }
        JakeBrakeStrength => {
            let v = ((0.2 + f * 1.8) * 20.0).round() / 20.0;
            config::update_live(|c| c.jake_brake_strength = v.clamp(0.2, 2.0), false);
            cfg_dirty = true;
        }
        KbSoftThrottleCap => {
            let v = ((0.15 + f * 0.75) * 20.0).round() / 20.0;
            config::update_live(|c| c.kb_soft_throttle_cap = v.clamp(0.15, 0.90), false);
            cfg_dirty = true;
        }
        PadSoftThrottleCap => {
            let v = ((0.15 + f * 0.75) * 20.0).round() / 20.0;
            config::update_live(|c| c.pad_soft_throttle_cap = v.clamp(0.15, 0.90), false);
            cfg_dirty = true;
        }
        WheelRangeDeg => {
            let v = (((180.0 + f * 900.0) / 30.0).round() * 30.0).clamp(180.0, 1080.0);
            config::update_live(|c| c.wheel.wheel_range_deg = v, false);
            cfg_dirty = true;
        }
        WheelSoftLockCar => {
            let v = if f < 0.04 {
                0.0
            } else {
                (((180.0 + f * 900.0) / 30.0).round() * 30.0).clamp(180.0, 1080.0)
            };
            config::update_live(|c| c.wheel.soft_lock_car_deg = v, false);
            cfg_dirty = true;
        }
        WheelSoftLockBike => {
            let v = if f < 0.04 {
                0.0
            } else {
                (((90.0 + f * 450.0) / 15.0).round() * 15.0).clamp(90.0, 540.0)
            };
            config::update_live(|c| c.wheel.soft_lock_bike_deg = v, false);
            cfg_dirty = true;
        }
        WheelSteerLinearity => {
            let v = ((0.5 + f * 1.5) * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.steer_linearity = v.clamp(0.5, 2.0), false);
            cfg_dirty = true;
        }
        WheelSteerDeadzone => {
            let v = ((f * 0.20) * 100.0).round() / 100.0;
            config::update_live(|c| c.wheel.steer_deadzone = v.clamp(0.0, 0.20), false);
            cfg_dirty = true;
        }
        WheelPedalDeadzone => {
            let v = ((f * 0.20) * 100.0).round() / 100.0;
            config::update_live(|c| c.wheel.pedal_deadzone = v.clamp(0.0, 0.20), false);
            cfg_dirty = true;
        }
        WheelClutchThreshold => {
            let v = ((0.15 + f * 0.80) * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.clutch_threshold = v.clamp(0.15, 0.95), false);
            cfg_dirty = true;
        }
        WheelFfbGain => {
            let v = (f * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.ffb_gain = v.clamp(0.0, 1.0), false);
            cfg_dirty = true;
        }
        WheelFfbSpring => {
            let v = (f * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.ffb_spring = v.clamp(0.0, 1.0), false);
            cfg_dirty = true;
        }
        WheelFfbDamper => {
            let v = (f * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.ffb_damper = v.clamp(0.0, 1.0), false);
            cfg_dirty = true;
        }
        WheelFfbWobbleDamper => {
            let v = (f * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.ffb_wobble_damper = v.clamp(0.0, 1.0), false);
            cfg_dirty = true;
        }
        WheelFfbRoad => {
            let v = (f * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.ffb_road = v.clamp(0.0, 1.0), false);
            cfg_dirty = true;
        }
        WheelFfbEngine => {
            let v = (f * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.ffb_engine = v.clamp(0.0, 1.0), false);
            cfg_dirty = true;
        }
        WheelFfbImpact => {
            let v = (f * 20.0).round() / 20.0;
            config::update_live(|c| c.wheel.ffb_impact = v.clamp(0.0, 1.0), false);
            cfg_dirty = true;
        }
        BaseExposure => {
            let v = (((-4.0 + f * 6.0) * 10.0).round() / 10.0).clamp(-4.0, 2.0);
            config::update_live(|c| c.fp_vehicle_exposure_ev = v, false);
            cfg_dirty = true;
        }
        SpeedExposure => {
            let v = (((-4.0 + f * 6.0) * 10.0).round() / 10.0).clamp(-4.0, 2.0);
            config::update_live(|c| c.fp_vehicle_speed_exposure_ev = v, false);
            cfg_dirty = true;
        }
        CameraMotion => {
            let v = ((f * 20.0).round() / 20.0).clamp(0.0, 1.0);
            drivecam::update_config(
                |d| d.motion_scale = v,
                &[("motion_scale", format!("{v:.2}"))],
            );
        }
        ShiftJoltScale => {
            let v = (((f * 3.0) * 10.0).round() / 10.0).clamp(0.0, 3.0);
            drivecam::update_config(
                |d| d.shift_jolt_scale = v,
                &[("shift_jolt_scale", format!("{v:.2}"))],
            );
        }
        SpeedFovMax => {
            let v = (((f * 15.0) * 2.0).round() / 2.0).clamp(0.0, 15.0);
            drivecam::update_config(
                |d| d.speed_fov_deg = v,
                &[("speed_fov_deg", format!("{v:.1}"))],
            );
        }
        BrakeFovScale => {
            let v = (((f * 2.0) * 10.0).round() / 10.0).clamp(0.0, 2.0);
            drivecam::update_config(
                |d| d.brake_fov_scale = v,
                &[("brake_fov_scale", format!("{v:.2}"))],
            );
        }
        Fov3pFoot | Fov3pVehicle | Fov1pFoot | Fov1pVehicle => {
            let v = if f < 0.03 {
                0.0
            } else {
                (60.0 + f * 70.0).round().clamp(60.0, 130.0)
            };
            config::update_live(
                |c| match id {
                    Fov3pFoot => c.third_person_foot = v,
                    Fov3pVehicle => c.third_person_vehicle = v,
                    Fov1pFoot => c.first_person_foot = v,
                    _ => c.first_person_vehicle = v,
                },
                false,
            );
            cfg_dirty = true;
        }
        TrafficDensity => {
            let v = (((f * 3.0) * 10.0).round() / 10.0).clamp(0.0, 3.0);
            config::update_live(|c| c.traffic_density = v, false);
            cfg_dirty = true;
        }
        ParkedDensity => {
            let v = (((f * 3.0) * 10.0).round() / 10.0).clamp(0.0, 3.0);
            config::update_live(|c| c.parked_density = v, false);
            cfg_dirty = true;
        }
        SeatClassHeight | SeatClassForward => {
            let grp = st.effective_seat_group(drivecam::current_vehicle_seat());
            let v = (((-0.25 + f * 0.50) * 200.0).round() / 200.0).clamp(-0.25, 0.25);
            let (up_key, fwd_key) = grp.keys();
            if id == SeatClassHeight {
                drivecam::update_config(|d| grp.set_up(d, v), &[(up_key, format!("{v:.3}"))]);
            } else {
                drivecam::update_config(|d| grp.set_fwd(d, v), &[(fwd_key, format!("{v:.3}"))]);
            }
        }
        VisorAngle if crate::mirrors::live_status().is_some() => {
            let max = crate::mirrors::MAX_VISOR_ANGLE_DEG;
            let v = (((-max + f * (2.0 * max)) / 5.0).round() * 5.0).clamp(-max, max);
            crate::mirrors::update_current(|m| m.visor_angle_deg = v);
        }
        _ => return false,
    }

    if cfg_dirty {
        st.dirty = true;
        st.last_edit = Some(now);
    }
    true
}

fn adjust_selected(st: &mut MenuState, dir: i32, confirm: bool, now: Instant) {
    use ItemId::*;
    let Some(id) = st.selected_item() else {
        return;
    };
    let step_dir = if confirm && dir == 0 { 1 } else { dir };
    let mut cfg_dirty = false;

    match id {
        // ---- CAMERA ----
        FirstPerson => {
            config::update_live(|c| c.first_person = !c.first_person, false);
            cfg_dirty = true;
        }
        FirstPersonDrivingOnly => {
            config::update_live(
                |c| c.first_person_driving_only = !c.first_person_driving_only,
                false,
            );
            cfg_dirty = true;
        }
        PhoneFocus => {
            config::update_live(|c| c.phone_focus = !c.phone_focus, false);
            cfg_dirty = true;
        }
        PerfectFocus => {
            let step = if dir != 0 { dir } else { 1 };
            config::update_live(|c| c.perfect_focus = c.perfect_focus.cycle(step), false);
            cfg_dirty = true;
        }
        FairRaces => {
            config::update_live(|c| c.fair_races = !c.fair_races, false);
            cfg_dirty = true;
        }
        FovLodFix => {
            config::update_live(|c| c.fov_lod_fix = !c.fov_lod_fix, false);
            cfg_dirty = true;
        }
        OnFootAds => {
            config::update_live(|c| c.on_foot_auto_ads = !c.on_foot_auto_ads, false);
            cfg_dirty = true;
        }
        VehicleEntryForward => {
            config::update_live(
                |c| c.vehicle_entry_forward = !c.vehicle_entry_forward,
                false,
            );
            cfg_dirty = true;
        }
        BaseExposure if dir != 0 => {
            config::update_live(
                |c| {
                    c.fp_vehicle_exposure_ev =
                        ((c.fp_vehicle_exposure_ev + dir as f32 * 0.1) * 10.0).round() / 10.0;
                    c.fp_vehicle_exposure_ev = c.fp_vehicle_exposure_ev.clamp(-4.0, 2.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        SpeedExposure if dir != 0 => {
            config::update_live(
                |c| {
                    c.fp_vehicle_speed_exposure_ev =
                        ((c.fp_vehicle_speed_exposure_ev + dir as f32 * 0.1) * 10.0).round() / 10.0;
                    c.fp_vehicle_speed_exposure_ev =
                        c.fp_vehicle_speed_exposure_ev.clamp(-4.0, 2.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        DriveCamEnabled => {
            config::update_live(|c| c.drivecam_enabled = !c.drivecam_enabled, false);
            cfg_dirty = true;
        }
        DriveCamActive => {
            let cur = drivecam::config_snapshot();
            let next = !cur.drivecam_active;
            drivecam::update_config(
                |d| d.drivecam_active = next,
                &[("drivecam_active", next.to_string())],
            );
        }
        CameraMotion if dir != 0 => {
            let cur = drivecam::config_snapshot();
            let next =
                (((cur.motion_scale + dir as f32 * 0.05) * 20.0).round() / 20.0).clamp(0.0, 1.0);
            drivecam::update_config(
                |d| d.motion_scale = next,
                &[("motion_scale", format!("{next:.2}"))],
            );
        }
        VerticalLook => {
            let cur = drivecam::config_snapshot();
            let next = !cur.vertical_look_enabled;
            drivecam::update_config(
                |d| d.vertical_look_enabled = next,
                &[("vertical_look_enabled", next.to_string())],
            );
        }
        ShiftJolt => {
            let cur = drivecam::config_snapshot();
            let next = !cur.shift_jolt_enabled;
            drivecam::update_config(
                |d| d.shift_jolt_enabled = next,
                &[("shift_jolt_enabled", next.to_string())],
            );
        }
        ShiftJoltScale if dir != 0 => {
            let cur = drivecam::config_snapshot();
            let next =
                (((cur.shift_jolt_scale + dir as f32 * 0.1) * 10.0).round() / 10.0).clamp(0.0, 3.0);
            drivecam::update_config(
                |d| d.shift_jolt_scale = next,
                &[("shift_jolt_scale", format!("{next:.2}"))],
            );
        }
        SpeedFovBoost => {
            let cur = drivecam::config_snapshot();
            let next = !cur.speed_fov_enabled;
            drivecam::update_config(
                |d| d.speed_fov_enabled = next,
                &[("speed_fov_enabled", next.to_string())],
            );
        }
        SpeedFovMax if dir != 0 => {
            let cur = drivecam::config_snapshot();
            let next =
                (((cur.speed_fov_deg + dir as f32 * 0.5) * 2.0).round() / 2.0).clamp(0.0, 15.0);
            drivecam::update_config(
                |d| d.speed_fov_deg = next,
                &[("speed_fov_deg", format!("{next:.1}"))],
            );
        }
        BrakeFovScale if dir != 0 => {
            let cur = drivecam::config_snapshot();
            let next =
                (((cur.brake_fov_scale + dir as f32 * 0.1) * 10.0).round() / 10.0).clamp(0.0, 2.0);
            drivecam::update_config(
                |d| d.brake_fov_scale = next,
                &[("brake_fov_scale", format!("{next:.2}"))],
            );
        }
        FovEnabled => {
            config::update_live(|c| c.fov_enabled = !c.fov_enabled, false);
            cfg_dirty = true;
        }
        Fov3pFoot if dir != 0 || confirm => {
            config::update_live(
                |c| c.third_person_foot = adjust_fov(c.third_person_foot, step_dir),
                false,
            );
            cfg_dirty = true;
        }
        Fov3pVehicle if dir != 0 || confirm => {
            config::update_live(
                |c| c.third_person_vehicle = adjust_fov(c.third_person_vehicle, step_dir),
                false,
            );
            cfg_dirty = true;
        }
        Fov1pFoot if dir != 0 || confirm => {
            config::update_live(
                |c| c.first_person_foot = adjust_fov(c.first_person_foot, step_dir),
                false,
            );
            cfg_dirty = true;
        }
        Fov1pVehicle if dir != 0 || confirm => {
            config::update_live(
                |c| c.first_person_vehicle = adjust_fov(c.first_person_vehicle, step_dir),
                false,
            );
            cfg_dirty = true;
        }

        // ---- VEHICLE ----
        RepairVehicle if confirm => crate::fov::queue_repair_vehicle(),
        ClearWanted if confirm => crate::fov::queue_clear_wanted(),
        FillFuel if confirm => crate::fuel::request_fill(),
        HazardLights if confirm || dir != 0 => crate::mirrors::request_hazards(),
        AllWindows if confirm || dir != 0 => crate::mirrors::request_windows(),
        RegisterVehicle if confirm => crate::register_vehicle::queue_register(),
        RemoveTrackers if confirm => crate::register_vehicle::queue_remove_trackers(),
        AdjustVehicleCamera if confirm => {
            if let Some((cls, hash)) = drivecam::current_vehicle_seat()
                && hash != 0
            {
                if drivecam::saved_vehicle_eye(hash).is_some() {
                    drivecam::use_vehicle_eye(cls, hash, true);
                }
                st.begin_aim(AimTarget::Camera, now);
            }
        }
        CameraPositionSource if confirm || dir != 0 => {
            if let Some((cls, hash)) = drivecam::current_vehicle_seat()
                && hash != 0
            {
                let own = drivecam::vehicle_eye_override(hash).is_some();
                drivecam::use_vehicle_eye(cls, hash, !own);
            }
        }
        SeatClassSelect if dir != 0 || confirm => {
            let cur = st.effective_seat_group(drivecam::current_vehicle_seat());
            st.seat_group = cur.step(step_dir);
            st.seat_group_pinned = true;
        }
        SeatClassHeight | SeatClassForward if dir != 0 => {
            let grp = st.effective_seat_group(drivecam::current_vehicle_seat());
            let cur = drivecam::config_snapshot();
            let (cur_up, cur_fwd) = grp.get(&cur);
            let step =
                |v: f32| (((v + dir as f32 * 0.005) * 200.0).round() / 200.0).clamp(-0.25, 0.25);
            let (up_key, fwd_key) = grp.keys();
            if id == SeatClassHeight {
                let next = step(cur_up);
                drivecam::update_config(|d| grp.set_up(d, next), &[(up_key, format!("{next:.3}"))]);
            } else {
                let next = step(cur_fwd);
                drivecam::update_config(
                    |d| grp.set_fwd(d, next),
                    &[(fwd_key, format!("{next:.3}"))],
                );
            }
        }
        ResetAllSeats if confirm => {
            let def = DriveCamConfig::default();
            let pairs = [
                ("car_eye_up_m", format!("{:.3}", def.car_eye_up_m)),
                ("car_eye_fwd_m", format!("{:.3}", def.car_eye_fwd_m)),
                ("bike_eye_up_m", format!("{:.3}", def.bike_eye_up_m)),
                ("bike_eye_fwd_m", format!("{:.3}", def.bike_eye_fwd_m)),
                ("quad_eye_up_m", format!("{:.3}", def.quad_eye_up_m)),
                ("quad_eye_fwd_m", format!("{:.3}", def.quad_eye_fwd_m)),
                ("boat_eye_up_m", format!("{:.3}", def.boat_eye_up_m)),
                ("boat_eye_fwd_m", format!("{:.3}", def.boat_eye_fwd_m)),
                ("aircraft_eye_up_m", format!("{:.3}", def.aircraft_eye_up_m)),
                (
                    "aircraft_eye_fwd_m",
                    format!("{:.3}", def.aircraft_eye_fwd_m),
                ),
            ];
            drivecam::update_config(
                |d| {
                    d.car_eye_up_m = def.car_eye_up_m;
                    d.car_eye_fwd_m = def.car_eye_fwd_m;
                    d.bike_eye_up_m = def.bike_eye_up_m;
                    d.bike_eye_fwd_m = def.bike_eye_fwd_m;
                    d.quad_eye_up_m = def.quad_eye_up_m;
                    d.quad_eye_fwd_m = def.quad_eye_fwd_m;
                    d.boat_eye_up_m = def.boat_eye_up_m;
                    d.boat_eye_fwd_m = def.boat_eye_fwd_m;
                    d.aircraft_eye_up_m = def.aircraft_eye_up_m;
                    d.aircraft_eye_fwd_m = def.aircraft_eye_fwd_m;
                },
                &pairs,
            );
        }
        TrafficDensity if dir != 0 => {
            config::update_live(
                |c| {
                    c.traffic_density = (((c.traffic_density + dir as f32 * 0.1) * 10.0).round()
                        / 10.0)
                        .clamp(0.0, 3.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        ParkedDensity if dir != 0 => {
            config::update_live(
                |c| {
                    c.parked_density = (((c.parked_density + dir as f32 * 0.1) * 10.0).round()
                        / 10.0)
                        .clamp(0.0, 3.0);
                },
                false,
            );
            cfg_dirty = true;
        }

        // ---- MIRRORS ----
        AimMirrorLeft | AimMirrorRight | AimMirrorRear if confirm => {
            let target = match id {
                AimMirrorLeft => AimMirror::Left,
                AimMirrorRight => AimMirror::Right,
                _ => AimMirror::Rear,
            };
            if let Some(live) = crate::mirrors::live_status()
                && live.bones[target.bone_kind() as usize] == crate::mirrors::BoneStatus::Active
            {
                st.begin_aim(AimTarget::Mirror(target), now);
            }
        }
        DriverVisor if confirm || dir != 0 => {
            crate::mirrors::toggle_driver_visor();
        }
        PassengerVisor if confirm || dir != 0 => {
            crate::mirrors::toggle_passenger_visor();
        }
        VisorAngle if dir != 0 => {
            crate::mirrors::update_current(|m| {
                let max = crate::mirrors::MAX_VISOR_ANGLE_DEG;
                m.visor_angle_deg = (m.visor_angle_deg + dir as f32 * 5.0).clamp(-max, max);
            });
        }
        ResetMirrors if confirm => crate::mirrors::reset_current(),

        // ---- SHIFTING ----
        GatedShifting => {
            config::update_live(|c| c.manual_enabled = !c.manual_enabled, false);
            cfg_dirty = true;
        }
        ActiveShiftMode => {
            manual_gearbox::set_manual(!manual_gearbox::is_manual());
        }
        StartInManual => {
            config::update_live(|c| c.manual_start_on = !c.manual_start_on, false);
            cfg_dirty = true;
        }
        ShiftInputMode => {
            config::update_live(
                |c| {
                    c.manual_input = match (c.manual_input, step_dir >= 0) {
                        (InputMode::Auto, true) | (InputMode::Keyboard, false) => {
                            InputMode::Gamepad
                        }
                        (InputMode::Gamepad, true) | (InputMode::Auto, false) => {
                            InputMode::Keyboard
                        }
                        (InputMode::Keyboard, true) | (InputMode::Gamepad, false) => {
                            InputMode::Auto
                        }
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        BrakeToReverse => {
            config::update_live(
                |c| c.manual_brake_reverses = !c.manual_brake_reverses,
                false,
            );
            cfg_dirty = true;
        }
        IdleCreep => {
            config::update_live(|c| c.manual_idle_creep = !c.manual_idle_creep, false);
            cfg_dirty = true;
        }
        CreepStrength if dir != 0 => {
            config::update_live(
                |c| {
                    c.manual_creep_strength =
                        ((c.manual_creep_strength + dir as f32 * 0.05) * 20.0).round() / 20.0;
                    c.manual_creep_strength = c.manual_creep_strength.clamp(0.2, 2.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        UpshiftThrottleCut => {
            config::update_live(
                |c| c.manual_shift_throttle_cut = !c.manual_shift_throttle_cut,
                false,
            );
            cfg_dirty = true;
        }
        ThrottleCutTime if dir != 0 => {
            config::update_live(
                |c| {
                    let next = (c.manual_shift_throttle_cut_ms as i32 + dir * 10).clamp(20, 500);
                    c.manual_shift_throttle_cut_ms = next as u32;
                },
                false,
            );
            cfg_dirty = true;
        }
        ArmedAutoClutch => {
            config::update_live(
                |c| c.manual_auto_clutch_when_armed = !c.manual_auto_clutch_when_armed,
                false,
            );
            cfg_dirty = true;
        }
        OverRevGuard if dir != 0 || confirm => {
            config::update_live(
                |c| {
                    if c.manual_over_rev_limit <= 0.0 {
                        c.manual_over_rev_limit = if step_dir > 0 { 1.0 } else { 2.0 };
                    } else {
                        let next = ((c.manual_over_rev_limit + step_dir as f32 * 0.05) * 20.0)
                            .round()
                            / 20.0;
                        if !(1.0..=2.0).contains(&next) {
                            c.manual_over_rev_limit = 0.0;
                        } else {
                            c.manual_over_rev_limit = next;
                        }
                    }
                },
                false,
            );
            cfg_dirty = true;
        }
        EngineWear => {
            config::update_live(|c| c.manual_engine_damage = !c.manual_engine_damage, false);
            cfg_dirty = true;
        }
        EngineWearScale if dir != 0 => {
            config::update_live(
                |c| {
                    c.manual_engine_damage_scale =
                        ((c.manual_engine_damage_scale + dir as f32 * 0.1) * 10.0).round() / 10.0;
                    c.manual_engine_damage_scale = c.manual_engine_damage_scale.clamp(0.1, 5.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        EngineStall => {
            config::update_live(|c| c.manual_stall_engine = !c.manual_stall_engine, false);
            cfg_dirty = true;
        }
        LaunchControl => {
            config::update_live(
                |c| {
                    c.launch_control = if step_dir >= 0 {
                        c.launch_control.next_cycle()
                    } else {
                        c.launch_control.prev_cycle()
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        ExhaustPops => {
            config::update_live(
                |c| {
                    c.exhaust_pops = if step_dir >= 0 {
                        c.exhaust_pops.next_cycle()
                    } else {
                        c.exhaust_pops.prev_cycle()
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        JakeBrake => {
            config::update_live(
                |c| {
                    c.jake_brake = if step_dir >= 0 {
                        c.jake_brake.next_cycle()
                    } else {
                        c.jake_brake.prev_cycle()
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        JakeBrakeStrength if dir != 0 => {
            config::update_live(
                |c| {
                    c.jake_brake_strength =
                        (((c.jake_brake_strength + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.2, 2.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        KbSoftThrottle => {
            config::update_live(|c| c.kb_soft_throttle = !c.kb_soft_throttle, false);
            cfg_dirty = true;
        }
        KbSoftThrottleCap if dir != 0 => {
            config::update_live(
                |c| {
                    c.kb_soft_throttle_cap =
                        (((c.kb_soft_throttle_cap + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.15, 0.90);
                },
                false,
            );
            cfg_dirty = true;
        }
        PadSoftThrottle => {
            config::update_live(
                |c| {
                    c.pad_soft_throttle = if step_dir >= 0 {
                        c.pad_soft_throttle.next_cycle()
                    } else {
                        c.pad_soft_throttle.prev_cycle()
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        PadSoftThrottleCap if dir != 0 => {
            config::update_live(
                |c| {
                    c.pad_soft_throttle_cap =
                        (((c.pad_soft_throttle_cap + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.15, 0.90);
                },
                false,
            );
            cfg_dirty = true;
        }

        // ---- WHEEL ----
        AssistAbs => {
            config::update_live(|c| c.physics_assists.abs = !c.physics_assists.abs, false);
            cfg_dirty = true;
        }
        AssistTcs => {
            config::update_live(
                |c| {
                    c.physics_assists.tcs = if step_dir >= 0 {
                        c.physics_assists.tcs.next_cycle()
                    } else {
                        c.physics_assists.tcs.prev_cycle()
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        AssistEsp => {
            config::update_live(|c| c.physics_assists.esp = !c.physics_assists.esp, false);
            cfg_dirty = true;
        }
        AssistLsd => {
            config::update_live(|c| c.physics_assists.lsd = !c.physics_assists.lsd, false);
            cfg_dirty = true;
        }
        AssistAwd => {
            config::update_live(|c| c.physics_assists.awd = !c.physics_assists.awd, false);
            cfg_dirty = true;
        }
        PhysicsThrottleHook => {
            config::update_live(
                |c| c.physics_assists.physics_throttle = !c.physics_assists.physics_throttle,
                false,
            );
            cfg_dirty = true;
        }
        WheelEnabled => {
            config::update_live(|c| c.wheel.enabled = !c.wheel.enabled, false);
            cfg_dirty = true;
        }
        WheelSteerDirect => {
            config::update_live(|c| c.wheel.steer_direct = !c.wheel.steer_direct, false);
            cfg_dirty = true;
        }
        WheelCabinAnim => {
            config::update_live(
                |c| c.wheel.cabin_wheel_anim = !c.wheel.cabin_wheel_anim,
                false,
            );
            cfg_dirty = true;
        }
        WheelRangeDeg if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.wheel_range_deg =
                        (c.wheel.wheel_range_deg + dir as f32 * 30.0).clamp(180.0, 1080.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelSoftLockCar if dir != 0 => {
            config::update_live(
                |c| {
                    let cur = c.wheel.soft_lock_car_deg;
                    c.wheel.soft_lock_car_deg = if cur < 180.0 && dir > 0 {
                        360.0
                    } else if cur <= 180.0 && dir < 0 {
                        0.0
                    } else {
                        (cur + dir as f32 * 30.0).clamp(0.0, 1080.0)
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelSoftLockBike if dir != 0 => {
            config::update_live(
                |c| {
                    let cur = c.wheel.soft_lock_bike_deg;
                    c.wheel.soft_lock_bike_deg = if cur < 90.0 && dir > 0 {
                        180.0
                    } else if cur <= 90.0 && dir < 0 {
                        0.0
                    } else {
                        (cur + dir as f32 * 15.0).clamp(0.0, 540.0)
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelSteerLinearity if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.steer_linearity =
                        (((c.wheel.steer_linearity + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.5, 2.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelSteerDeadzone if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.steer_deadzone =
                        (((c.wheel.steer_deadzone + dir as f32 * 0.01) * 100.0).round() / 100.0)
                            .clamp(0.0, 0.20);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelPedalDeadzone if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.pedal_deadzone =
                        (((c.wheel.pedal_deadzone + dir as f32 * 0.01) * 100.0).round() / 100.0)
                            .clamp(0.0, 0.20);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelGearModeRow => {
            config::update_live(
                |c| {
                    c.wheel.gear_mode = if step_dir >= 0 {
                        c.wheel.gear_mode.next_cycle()
                    } else {
                        c.wheel.gear_mode.prev_cycle()
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelRequireClutch => {
            config::update_live(|c| c.wheel.require_clutch = !c.wheel.require_clutch, false);
            cfg_dirty = true;
        }
        WheelClutchThreshold if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.clutch_threshold =
                        (((c.wheel.clutch_threshold + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.15, 0.95);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelFfbEnabled => {
            config::update_live(|c| c.wheel.ffb_enabled = !c.wheel.ffb_enabled, false);
            cfg_dirty = true;
        }
        WheelFfbModelRow => {
            config::update_live(|c| c.wheel.ffb_model = c.wheel.ffb_model.toggle(), false);
            cfg_dirty = true;
        }
        WheelFfbInvert => {
            config::update_live(|c| c.wheel.ffb_invert = !c.wheel.ffb_invert, false);
            cfg_dirty = true;
        }
        WheelFfbGain if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.ffb_gain = (((c.wheel.ffb_gain + dir as f32 * 0.05) * 20.0).round()
                        / 20.0)
                        .clamp(0.0, 1.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelFfbSpring if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.ffb_spring =
                        (((c.wheel.ffb_spring + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.0, 1.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelFfbDamper if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.ffb_damper =
                        (((c.wheel.ffb_damper + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.0, 1.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelFfbWobbleDamper if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.ffb_wobble_damper =
                        (((c.wheel.ffb_wobble_damper + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.0, 1.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelFfbRoad if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.ffb_road = (((c.wheel.ffb_road + dir as f32 * 0.05) * 20.0).round()
                        / 20.0)
                        .clamp(0.0, 1.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelFfbEngine if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.ffb_engine =
                        (((c.wheel.ffb_engine + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.0, 1.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        WheelFfbImpact if dir != 0 => {
            config::update_live(
                |c| {
                    c.wheel.ffb_impact =
                        (((c.wheel.ffb_impact + dir as f32 * 0.05) * 20.0).round() / 20.0)
                            .clamp(0.0, 1.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        SimHubUdpRow => {
            config::update_live(|c| c.wheel.simhub_udp = !c.wheel.simhub_udp, false);
            cfg_dirty = true;
        }
        WheelInvertSteer => {
            config::update_live(|c| c.wheel.invert_steer = !c.wheel.invert_steer, false);
            cfg_dirty = true;
        }
        WheelInvertGas => {
            config::update_live(|c| c.wheel.invert_gas = !c.wheel.invert_gas, false);
            cfg_dirty = true;
        }
        WheelInvertBrake => {
            config::update_live(|c| c.wheel.invert_brake = !c.wheel.invert_brake, false);
            cfg_dirty = true;
        }
        WheelInvertClutch => {
            config::update_live(|c| c.wheel.invert_clutch = !c.wheel.invert_clutch, false);
            cfg_dirty = true;
        }
        WheelInvertHandbrake => {
            config::update_live(
                |c| c.wheel.invert_handbrake = !c.wheel.invert_handbrake,
                false,
            );
            cfg_dirty = true;
        }
        WheelBind(target) => {
            if confirm && dir == 0 {
                if wheel::active_bind_target() == Some(target) {
                    wheel::cancel_bind_capture();
                } else {
                    wheel::start_bind_capture(target);
                }
            } else if dir != 0 {
                wheel::cancel_bind_capture();
                config::update_live(|c| step_wheel_bind(&mut c.wheel, target, dir), false);
                cfg_dirty = true;
            }
        }
        ResetWheel if confirm => {
            wheel::cancel_bind_capture();
            config::update_live(|c| c.wheel = WheelConfig::default(), true);
        }

        // ---- HUD ----
        SpeedoLayout => {
            config::update_live(
                |c| {
                    c.speedometer_layout = if step_dir >= 0 {
                        c.speedometer_layout.next_cycle()
                    } else {
                        c.speedometer_layout.prev_cycle()
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        EditScope => config::set_editing_car(!config::editing_car()),
        ResetCarSettings if confirm => {
            config::reset_car_settings();
            st.ensure_selected_visible();
        }
        SpeedoLayoutVehicle => {
            if let Some((_, hash)) = crate::drivecam::current_vehicle_seat()
                && hash != 0
            {
                let next = config::SpeedoLayout::cycle_optional(
                    crate::vehicle_layouts::get(hash),
                    step_dir >= 0,
                );
                config::save_vehicle_layouts(crate::vehicle_layouts::set(hash, next));
            }
        }
        ResetVehicleLayouts => {
            config::save_vehicle_layouts(crate::vehicle_layouts::clear());
        }
        SpeedoLayoutBike => {
            config::update_live(
                |c| {
                    c.speedometer_layout_bike = config::SpeedoLayout::cycle_optional(
                        c.speedometer_layout_bike,
                        step_dir >= 0,
                    );
                },
                false,
            );
            cfg_dirty = true;
        }
        SpeedoLayoutBoat => {
            config::update_live(
                |c| {
                    c.speedometer_layout_boat = config::SpeedoLayout::cycle_optional(
                        c.speedometer_layout_boat,
                        step_dir >= 0,
                    );
                },
                false,
            );
            cfg_dirty = true;
        }
        SpeedoLayoutAir => {
            config::update_live(
                |c| {
                    c.speedometer_layout_air = config::SpeedoLayout::cycle_optional(
                        c.speedometer_layout_air,
                        step_dir >= 0,
                    );
                },
                false,
            );
            cfg_dirty = true;
        }
        SpeedoUnits => {
            config::update_live(
                |c| {
                    c.speedometer = if step_dir >= 0 {
                        c.speedometer.next_cycle()
                    } else {
                        c.speedometer.prev_cycle()
                    };
                },
                false,
            );
            cfg_dirty = true;
        }
        SpeedoBoatKnots => {
            config::update_live(
                |c| c.speedometer_boat_knots = !c.speedometer_boat_knots,
                false,
            );
            cfg_dirty = true;
        }
        SpeedoStrip => {
            config::update_live(|c| c.speedometer_strip = !c.speedometer_strip, false);
            cfg_dirty = true;
        }
        SpeedoLamps => {
            config::update_live(|c| c.speedometer_lamps = !c.speedometer_lamps, false);
            cfg_dirty = true;
        }
        SpeedoBoost => {
            config::update_live(|c| c.speedometer_boost = !c.speedometer_boost, false);
            cfg_dirty = true;
        }
        SpeedoBoostAll => {
            config::update_live(
                |c| c.speedometer_boost_all = !c.speedometer_boost_all,
                false,
            );
            cfg_dirty = true;
        }
        SpeedoPopupAvoid => {
            let step = if dir != 0 { dir } else { 1 };
            config::update_live(
                |c| c.speedometer_popup_avoid = c.speedometer_popup_avoid.cycle(step),
                false,
            );
            cfg_dirty = true;
        }
        SpeedoScale if dir != 0 => {
            config::update_live(
                |c| {
                    c.speedometer_scale =
                        ((c.speedometer_scale + dir as f32 * 0.05) * 20.0).round() / 20.0;
                    c.speedometer_scale = c.speedometer_scale.clamp(0.5, 2.5);
                },
                false,
            );
            cfg_dirty = true;
        }
        SpeedoPosX if dir != 0 => {
            config::update_live(
                |c| c.speedometer_x = (c.speedometer_x + dir as f32 * 2.0).clamp(0.0, 100.0),
                false,
            );
            cfg_dirty = true;
        }
        SpeedoPosY if dir != 0 => {
            config::update_live(
                |c| c.speedometer_y = (c.speedometer_y + dir as f32 * 2.0).clamp(0.0, 100.0),
                false,
            );
            cfg_dirty = true;
        }
        SpeedoOpacity if dir != 0 => {
            config::update_live(
                |c| {
                    c.speedometer_opacity =
                        ((c.speedometer_opacity + dir as f32 * 0.05) * 20.0).round() / 20.0;
                    c.speedometer_opacity = c.speedometer_opacity.clamp(0.1, 1.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        SpeedoDemo => {
            config::update_live(|c| c.speedometer_demo = !c.speedometer_demo, false);
            cfg_dirty = true;
        }
        Odometer => {
            config::update_live(|c| c.speedometer_odometer = !c.speedometer_odometer, false);
            cfg_dirty = true;
        }
        OdometerCounts => {
            config::update_live(
                |c| {
                    c.speedometer_odometer_per_vehicle = !c.speedometer_odometer_per_vehicle;
                },
                false,
            );
            cfg_dirty = true;
        }
        OdometerRealism if config::snapshot().speedometer_odometer_per_vehicle => {
            config::update_live(
                |c| c.speedometer_odometer_realism = !c.speedometer_odometer_realism,
                false,
            );
            cfg_dirty = true;
        }
        MinimapZoomDriving if dir != 0 => {
            config::update_live(
                |c| {
                    c.minimap_zoom_driving =
                        ((c.minimap_zoom_driving + dir as f32 * 0.05) * 20.0).round() / 20.0;
                    c.minimap_zoom_driving = c
                        .minimap_zoom_driving
                        .clamp(crate::minimap::ZOOM_MIN, crate::minimap::ZOOM_MAX);
                },
                false,
            );
            cfg_dirty = true;
        }
        MinimapZoomOnFoot if dir != 0 => {
            config::update_live(
                |c| {
                    c.minimap_zoom_on_foot =
                        ((c.minimap_zoom_on_foot + dir as f32 * 0.05) * 20.0).round() / 20.0;
                    c.minimap_zoom_on_foot = c
                        .minimap_zoom_on_foot
                        .clamp(crate::minimap::ZOOM_MIN, crate::minimap::ZOOM_MAX);
                },
                false,
            );
            cfg_dirty = true;
        }
        HdrPaperWhite if dir != 0 => {
            config::update_live(
                |c| {
                    c.hdr_paper_white_nits =
                        (c.hdr_paper_white_nits + dir as f32 * 10.0).clamp(80.0, 1000.0);
                },
                false,
            );
            cfg_dirty = true;
        }
        GpsPreset => {
            let step = if dir != 0 { dir } else { 1 };
            config::update_live(
                |c| {
                    let cur = crate::gps::GpsPreset::from_flags(
                        c.gps_best_side,
                        c.gps_ignore_one_way,
                        c.gps_shortest_distance,
                    );
                    let (best, ow, sd) = cur.cycle(step).flags();
                    c.gps_best_side = best;
                    c.gps_ignore_one_way = ow;
                    c.gps_shortest_distance = sd;
                },
                true,
            );
        }
        GpsBestSide => {
            config::update_live(|c| c.gps_best_side = !c.gps_best_side, true);
        }
        GpsIgnoreOneWay => {
            config::update_live(|c| c.gps_ignore_one_way = !c.gps_ignore_one_way, true);
        }
        GpsShortestDistance => {
            config::update_live(|c| c.gps_shortest_distance = !c.gps_shortest_distance, true);
        }
        GpsAvoidHighways => {
            let step = if dir != 0 { dir } else { 1 };
            config::update_live(
                |c| c.gps_avoid_highways = c.gps_avoid_highways.cycle(step),
                true,
            );
        }
        GpsRouteHud => {
            config::update_live(|c| c.gps_route_hud = !c.gps_route_hud, true);
        }
        GpsRouteWorld => {
            config::update_live(|c| c.gps_route_world = !c.gps_route_world, true);
        }
        ResetHud if confirm => {
            let def = Config::default();
            config::update_live(
                |c| {
                    c.speedometer = def.speedometer;
                    c.speedometer_boat_knots = def.speedometer_boat_knots;
                    c.speedometer_lamps = def.speedometer_lamps;
                    c.speedometer_boost = def.speedometer_boost;
                    c.speedometer_boost_psi = def.speedometer_boost_psi;
                    c.speedometer_boost_all = def.speedometer_boost_all;
                    c.speedometer_popup_avoid = def.speedometer_popup_avoid;
                    c.speedometer_layout = def.speedometer_layout;
                    c.speedometer_layout_bike = def.speedometer_layout_bike;
                    c.speedometer_layout_boat = def.speedometer_layout_boat;
                    c.speedometer_layout_air = def.speedometer_layout_air;
                    c.speedometer_scale = def.speedometer_scale;
                    c.speedometer_opacity = def.speedometer_opacity;
                    c.speedometer_x = def.speedometer_x;
                    c.speedometer_y = def.speedometer_y;
                    c.speedometer_demo = def.speedometer_demo;
                    c.speedometer_odometer = def.speedometer_odometer;
                    c.speedometer_odometer_per_vehicle = def.speedometer_odometer_per_vehicle;
                    c.speedometer_odometer_realism = def.speedometer_odometer_realism;
                    c.hdr_paper_white_nits = def.hdr_paper_white_nits;
                    c.minimap_zoom_driving = def.minimap_zoom_driving;
                    c.minimap_zoom_on_foot = def.minimap_zoom_on_foot;
                },
                true,
            );
        }
        ResetGps if confirm => {
            let def = Config::default();
            config::update_live(
                |c| {
                    c.gps_route_hud = def.gps_route_hud;
                    c.gps_route_world = def.gps_route_world;
                    c.gps_best_side = def.gps_best_side;
                    c.gps_ignore_one_way = def.gps_ignore_one_way;
                    c.gps_shortest_distance = def.gps_shortest_distance;
                    c.gps_avoid_highways = def.gps_avoid_highways;
                },
                true,
            );
        }

        // ---- COLORS ----
        ColorZone(zone) => {
            if confirm {
                st.rgb_open = if st.rgb_open == Some(zone) {
                    None
                } else {
                    Some(zone)
                };
                st.ensure_selected_visible();
            } else if dir != 0 {
                config::update_live(
                    |c| {
                        let cur = zone.get(&c.dial_colors);
                        let next = cycle_preset(cur, dir);
                        zone.set(&mut c.dial_colors, next);
                    },
                    false,
                );
                cfg_dirty = true;
            }
        }
        ColorTheme if dir != 0 || confirm => {
            st.rgb_open = None;
            config::update_live(
                |c| c.dial_colors = next_theme(c.dial_colors, step_dir),
                false,
            );
            cfg_dirty = true;
            st.ensure_selected_visible();
        }
        ColorRgb(zone, ch) if dir != 0 => {
            config::update_live(
                |c| {
                    let mut rgb = zone
                        .get(&c.dial_colors)
                        .unwrap_or_else(|| zone.fallback_rgb());
                    let v = (i32::from(rgb[ch as usize]) + dir * 5).clamp(0, 255) as u8;
                    rgb[ch as usize] = v;
                    zone.set(&mut c.dial_colors, Some(rgb));
                },
                false,
            );
            cfg_dirty = true;
        }
        ResetColors if confirm => {
            st.rgb_open = None;
            config::update_live(|c| c.dial_colors = DialColors::default(), true);
            st.ensure_selected_visible();
        }

        // ---- CONTROLS ----
        Bind(target) if confirm && (dir == 0 || !target.is_pad()) => st.begin_bind(target),
        Bind(target) if dir != 0 && target.is_pad() => {
            config::update_live(|c| target.cycle(c, dir), false);
            cfg_dirty = true;
        }
        ResetControls if confirm => {
            let def = Config::default();
            config::update_live(
                |c| {
                    for target in BindTarget::ALL {
                        target.set(c, target.get(&def));
                    }
                },
                true,
            );
        }
        _ => {}
    }

    if cfg_dirty {
        st.dirty = true;
        st.last_edit = Some(now);
    }
}

// ---- Scaling, Measurement & Rendering Helpers --------------------------------

fn in_rect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32) -> bool {
    px >= x && px <= x + w && py >= y && py <= y + h
}

/// Resolution scale factor (`1.0` at 1080p, `1.333` at 1440p, `2.0` at 4K, up to `3.0` at 5K+).
/// Driven by viewport height on 16:9 / ultrawide, and gently constrained by width on narrow or
/// 4:3 viewports so panels never clip horizontally.
fn ui_scale(ov: &Overlay) -> f32 {
    let s_h = ov.height / 1080.0;
    let s_w = ov.width / 1920.0;
    s_h.min(s_w * 1.15).clamp(0.60, 3.0)
}

/// Calibrates the `scale` parameter passed to `ov.text` against the active host's actual rendered
/// glyph height for `scale = 1.0`.
///
/// PengVIn's canvas pre-scales its font atlas with output height (`12 px` at 1080p, `17 px` at
/// 1440p, `26 px` at 4K), whereas Windows `raster.rs` uses fixed pixel size (`16.1 px`) at every
/// resolution. Measuring `"Hg"` at `1.0` eliminates 4K double-scaling on PengVIn (hitting its
/// pixel-perfect 1:1 native atlas at both 1440p and 4K) while keeping Windows proportions identical.
pub(crate) fn text_unit_scale(ov: &Overlay, ui_s: f32) -> f32 {
    let (_, probe_h) = measure_text(ov, "Hg", 1.0);
    let target_unit_px = 13.0 * ui_s;
    if probe_h.is_finite() && probe_h > 1.0 {
        (target_unit_px / probe_h).clamp(0.25, 4.0)
    } else {
        ui_s
    }
}

fn measure_text(ov: &Overlay, text: &str, scale: f32) -> (f32, f32) {
    let mut w = 0.0f32;
    let mut h = 0.0f32;
    unsafe { (ov.measure)(ov.ctx, Utf8::new(text), scale, &mut w, &mut h) };
    (w, h)
}

fn draw_text(ov: &Overlay, x: f32, y: f32, text: &str, scale: f32, rgba: [f32; 4], align: i32) {
    unsafe {
        (ov.text)(
            ov.ctx,
            x,
            y,
            Utf8::new(text),
            scale,
            rgba[0],
            rgba[1],
            rgba[2],
            rgba[3],
            align,
        );
    }
}

/// Draws `text` vertically centered inside `[box_y, box_y + box_h]` and shrinks `scale` cleanly
/// if the measured width exceeds `max_w`, preventing any text overflow at any resolution.
#[allow(clippy::too_many_arguments)]
fn draw_text_fitted(
    ov: &Overlay,
    x: f32,
    box_y: f32,
    box_h: f32,
    max_w: f32,
    text: &str,
    scale: f32,
    rgba: [f32; 4],
    align: i32,
) {
    if text.is_empty() {
        return;
    }
    let (tw, mut th) = measure_text(ov, text, scale);
    let fit_scale = if max_w > 2.0 && tw > max_w {
        let shrunk = (scale * (max_w / tw)).max(0.25);
        let (_, new_h) = measure_text(ov, text, shrunk);
        th = new_h;
        shrunk
    } else {
        scale
    };
    let ty = if th > 0.5 && box_h > th {
        box_y + (box_h - th) * 0.5
    } else {
        box_y
    };
    draw_text(ov, x, ty, text, fit_scale, rgba, align);
}

fn draw_rect(ov: &Overlay, x: f32, y: f32, w: f32, h: f32, rgba: [f32; 4], r: f32) {
    unsafe { (ov.rect)(ov.ctx, x, y, w, h, rgba[0], rgba[1], rgba[2], rgba[3], r) };
}

#[allow(clippy::too_many_arguments)]
fn draw_outline(ov: &Overlay, x: f32, y: f32, w: f32, h: f32, rgba: [f32; 4], r: f32, t: f32) {
    unsafe { (ov.outline)(ov.ctx, x, y, w, h, rgba[0], rgba[1], rgba[2], rgba[3], r, t) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueTone {
    Normal,
    On,
    Off,
    Action,
    Accent,
    Muted,
}

impl ValueTone {
    fn color(self, selected: bool) -> [f32; 4] {
        match self {
            Self::On => [0.38, 0.90, 0.56, 1.0],
            Self::Off => {
                if selected {
                    [0.74, 0.80, 0.88, 0.96]
                } else {
                    [0.54, 0.61, 0.72, 0.92]
                }
            }
            Self::Action => [0.46, 0.86, 1.0, 0.98],
            Self::Accent => [1.0, 0.80, 0.36, 1.0],
            Self::Muted => [0.48, 0.54, 0.64, 0.84],
            Self::Normal => {
                if selected {
                    [1.0, 0.96, 0.82, 1.0]
                } else {
                    [0.92, 0.96, 1.0, 0.97]
                }
            }
        }
    }
}

fn dim_rgba(mut c: [f32; 4], dimmed: bool) -> [f32; 4] {
    if dimmed {
        c[3] *= 0.52;
    }
    c
}

struct RowRender {
    is_header: bool,
    label: String,
    value: String,
    tone: ValueTone,
    swatch: Option<[u8; 3]>,
    bar: Option<(f32, [f32; 4])>,
    highlight: bool,
    dimmed: bool,
}

impl RowRender {
    fn header(title: &str) -> Self {
        Self {
            is_header: true,
            label: title.to_owned(),
            value: String::new(),
            tone: ValueTone::Normal,
            swatch: None,
            bar: None,
            highlight: false,
            dimmed: false,
        }
    }

    fn toggle(label: impl Into<String>, on: bool, dimmed: bool) -> Self {
        Self {
            is_header: false,
            label: label.into(),
            value: fmt_on_off(on),
            tone: if on { ValueTone::On } else { ValueTone::Off },
            swatch: None,
            bar: None,
            highlight: false,
            dimmed,
        }
    }

    fn slider(
        label: impl Into<String>,
        value: impl Into<String>,
        frac: f32,
        col: [f32; 4],
        dimmed: bool,
    ) -> Self {
        Self {
            is_header: false,
            label: label.into(),
            value: value.into(),
            tone: ValueTone::Normal,
            swatch: None,
            bar: Some((frac, col)),
            highlight: false,
            dimmed,
        }
    }

    fn item(
        label: impl Into<String>,
        value: impl Into<String>,
        tone: ValueTone,
        dimmed: bool,
    ) -> Self {
        Self {
            is_header: false,
            label: label.into(),
            value: value.into(),
            tone,
            swatch: None,
            bar: None,
            highlight: false,
            dimmed,
        }
    }
}

fn fmt_on_off(b: bool) -> String {
    if b { "ON" } else { "OFF" }.to_owned()
}

fn fmt_fov(v: f32) -> String {
    if v <= 0.0 {
        "Default".to_owned()
    } else {
        format!("{v:.0} deg")
    }
}

fn fmt_m(v: f32) -> String {
    format!("{v:+.3} m")
}

/// The fill button, named after what the current vehicle runs on.
fn fuel_row(in_vehicle: bool) -> RowRender {
    let tank = crate::fuel::current();
    let filled = crate::fuel::filled_recently();
    let electric = tank.is_some_and(|t| t.electric);
    let (val, tone) = match tank {
        Some(_) if filled && electric => ("CHARGED!".into(), ValueTone::Accent),
        Some(_) if filled => ("FILLED!".into(), ValueTone::Accent),
        Some(t) => (
            format!("{:.0}% [Click / Enter]", t.level * 100.0),
            ValueTone::Action,
        ),
        None if in_vehicle => ("No Tank".into(), ValueTone::Muted),
        None => ("(Enter Vehicle)".into(), ValueTone::Muted),
    };
    RowRender {
        is_header: false,
        label: if electric {
            "Charge Battery".into()
        } else {
            "Fill Fuel".into()
        },
        value: val,
        tone,
        swatch: None,
        bar: None,
        highlight: tank.is_some(),
        dimmed: tank.is_none(),
    }
}

fn build_rows(
    st: &MenuState,
    cfg: &Config,
    dc: &DriveCamConfig,
    cur_seat: Option<(VehicleClass, u32)>,
) -> Vec<RowRender> {
    use ItemId::*;
    let entries = st.entries();
    let mut rows = Vec::with_capacity(entries.len());

    let fov_bar = |v: f32| {
        if v <= 0.0 {
            0.0
        } else {
            ((v - 60.0) / 70.0).clamp(0.0, 1.0)
        }
    };
    let live_mirrors = if st.tab == Tab::Mirrors {
        crate::mirrors::live_status()
    } else {
        None
    };

    for entry in entries {
        let RowKind::Item(id) = entry else {
            if let RowKind::Header(title) = entry {
                rows.push(RowRender::header(title));
            }
            continue;
        };

        let row = match id {
            // ---- CAMERA ----
            FirstPerson => RowRender::toggle("First Person (4th View)", cfg.first_person, false),
            FirstPersonDrivingOnly => RowRender::toggle(
                "First Person Driving Only",
                cfg.first_person_driving_only,
                false,
            ),
            VehicleEntryForward => RowRender::toggle(
                "Vehicle Entry Forward Fix",
                cfg.vehicle_entry_forward,
                false,
            ),
            OnFootAds => RowRender::toggle(
                "On-Foot Remember ADS (Experimental)",
                cfg.on_foot_auto_ads,
                false,
            ),
            PhoneFocus => RowRender::toggle("Phone Focus Fix", cfg.phone_focus, false),
            PerfectFocus => RowRender::item(
                "Perfect Focus",
                format!("< {} >", cfg.perfect_focus.display_name()),
                if cfg.perfect_focus == config::FocusMode::Off {
                    ValueTone::Off
                } else {
                    ValueTone::Normal
                },
                false,
            ),
            FairRaces => RowRender::toggle("Fair Races", cfg.fair_races, false),
            BaseExposure => RowRender::slider(
                "Base Exposure (EV)",
                format!("{:+.1} EV", cfg.fp_vehicle_exposure_ev),
                (cfg.fp_vehicle_exposure_ev + 4.0) / 6.0,
                [1.0, 0.80, 0.35, 0.95],
                false,
            ),
            SpeedExposure => RowRender::slider(
                "Speed Exposure (EV)",
                format!("{:+.1} EV", cfg.fp_vehicle_speed_exposure_ev),
                (cfg.fp_vehicle_speed_exposure_ev + 4.0) / 6.0,
                [1.0, 0.80, 0.35, 0.95],
                false,
            ),
            DriveCamEnabled => RowRender::toggle("DriveCam Enabled", cfg.drivecam_enabled, false),
            DriveCamActive => {
                RowRender::toggle("DriveCam Motion", dc.drivecam_active, !cfg.drivecam_enabled)
            }
            CameraMotion => RowRender::slider(
                "Camera Motion",
                format!("{:.0}%", dc.motion_scale * 100.0),
                dc.motion_scale,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.drivecam_enabled && dc.drivecam_active),
            ),
            VerticalLook => RowRender::toggle(
                "Look Over Crests & Dips",
                dc.vertical_look_enabled,
                !(cfg.drivecam_enabled && dc.drivecam_active),
            ),
            ShiftJolt => RowRender::toggle(
                "Shift Head Jolt",
                dc.shift_jolt_enabled,
                !(cfg.drivecam_enabled && dc.drivecam_active),
            ),
            ShiftJoltScale => RowRender::slider(
                "Shift Jolt Scale",
                format!("{:.1}x", dc.shift_jolt_scale),
                dc.shift_jolt_scale / 3.0,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.drivecam_enabled && dc.drivecam_active && dc.shift_jolt_enabled),
            ),
            SpeedFovBoost => RowRender::toggle(
                "Speed FOV Boost",
                dc.speed_fov_enabled,
                !(cfg.drivecam_enabled && dc.drivecam_active),
            ),
            SpeedFovMax => RowRender::slider(
                "Speed FOV Max",
                format!("{:.1} deg", dc.speed_fov_deg),
                dc.speed_fov_deg / 15.0,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.drivecam_enabled && dc.drivecam_active && dc.speed_fov_enabled),
            ),
            BrakeFovScale => RowRender::slider(
                "Brake FOV Scale",
                format!("{:.1}x", dc.brake_fov_scale),
                dc.brake_fov_scale / 2.0,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.drivecam_enabled && dc.drivecam_active),
            ),
            FovEnabled => RowRender::toggle("Gameplay FOV Override", cfg.fov_enabled, false),
            FovLodFix => RowRender::toggle("Distant LOD Fix (High FOV)", cfg.fov_lod_fix, false),
            Fov3pFoot => RowRender::slider(
                "3P Foot FOV",
                fmt_fov(cfg.third_person_foot),
                fov_bar(cfg.third_person_foot),
                [0.45, 0.85, 0.55, 0.95],
                !cfg.fov_enabled,
            ),
            Fov3pVehicle => RowRender::slider(
                "3P Vehicle FOV",
                fmt_fov(cfg.third_person_vehicle),
                fov_bar(cfg.third_person_vehicle),
                [0.45, 0.85, 0.55, 0.95],
                !cfg.fov_enabled,
            ),
            Fov1pFoot => RowRender::slider(
                "1P Foot FOV",
                fmt_fov(cfg.first_person_foot),
                fov_bar(cfg.first_person_foot),
                [0.45, 0.85, 0.55, 0.95],
                !cfg.fov_enabled,
            ),
            Fov1pVehicle => RowRender::slider(
                "1P Vehicle FOV",
                fmt_fov(cfg.first_person_vehicle),
                fov_bar(cfg.first_person_vehicle),
                [0.45, 0.85, 0.55, 0.95],
                !cfg.fov_enabled,
            ),

            // ---- VEHICLE ----
            RepairVehicle => {
                let repaired = crate::fov::repaired_recently();
                let (val, tone) = if repaired {
                    ("REPAIRED!", ValueTone::Accent)
                } else if cur_seat.is_some() {
                    ("[Click / Enter]", ValueTone::Action)
                } else {
                    ("(Enter Vehicle)", ValueTone::Muted)
                };
                RowRender {
                    highlight: repaired || cur_seat.is_some(),
                    ..RowRender::item("Repair Current Vehicle", val, tone, cur_seat.is_none())
                }
            }
            ClearWanted => {
                let cleared = crate::fov::cleared_wanted_recently();
                let (val, tone) = if cleared {
                    ("CLEARED!", ValueTone::Accent)
                } else {
                    ("[Click / Enter]", ValueTone::Action)
                };
                RowRender {
                    highlight: cleared,
                    ..RowRender::item("Clear Wanted & Heat", val, tone, false)
                }
            }
            FillFuel => fuel_row(cur_seat.is_some()),
            HazardLights => {
                let state = crate::mirrors::hazards_on();
                let (val, tone) = match state {
                    Some(true) => ("ON", ValueTone::On),
                    Some(false) => ("OFF", ValueTone::Off),
                    None if cur_seat.is_some() => ("Not available", ValueTone::Muted),
                    None => ("(Enter Vehicle)", ValueTone::Muted),
                };
                RowRender {
                    highlight: state == Some(true),
                    ..RowRender::item("Hazard Lights", val, tone, state.is_none())
                }
            }
            RegisterVehicle => {
                let (val, tone) = if cur_seat.is_some() {
                    ("[Click / Enter]", ValueTone::Action)
                } else {
                    ("(Enter Vehicle)", ValueTone::Muted)
                };
                RowRender {
                    highlight: cur_seat.is_some(),
                    ..RowRender::item("Register Vehicle", val, tone, cur_seat.is_none())
                }
            }
            RemoveTrackers => {
                let (val, tone) = if cur_seat.is_some() {
                    ("[Click / Enter]", ValueTone::Action)
                } else {
                    ("(Enter Vehicle)", ValueTone::Muted)
                };
                RowRender {
                    highlight: cur_seat.is_some(),
                    ..RowRender::item("Remove All Trackers", val, tone, cur_seat.is_none())
                }
            }
            AllWindows => {
                let state = crate::mirrors::windows_down();
                let (val, tone) = match state {
                    Some(true) => ("DOWN", ValueTone::On),
                    Some(false) => ("UP", ValueTone::Off),
                    None if cur_seat.is_some() => ("Not available", ValueTone::Muted),
                    None => ("(Enter Vehicle)", ValueTone::Muted),
                };
                RowRender {
                    highlight: state == Some(true),
                    ..RowRender::item("All Windows", val, tone, state.is_none())
                }
            }
            AdjustVehicleCamera => {
                let eye = cur_seat
                    .filter(|&(_, hash)| hash != 0)
                    .map(|(cls, hash)| drivecam::vehicle_eye(cls, hash));
                let saved =
                    cur_seat.is_some_and(|(_, h)| drivecam::vehicle_eye_override(h).is_some());
                let (val, tone) = eye.map_or_else(
                    || ("(Enter Vehicle)".into(), ValueTone::Muted),
                    |e| {
                        let cm = |v: f32| v * 100.0;
                        (
                            format!(
                                "S:{:+.0} U:{:+.0} F:{:+.0} [Aim]",
                                cm(e.side),
                                cm(e.up),
                                cm(e.fwd)
                            ),
                            ValueTone::Action,
                        )
                    },
                );
                RowRender {
                    highlight: saved,
                    ..RowRender::item("Adjust This Vehicle's Camera", val, tone, eye.is_none())
                }
            }
            CameraPositionSource => {
                let has_veh = cur_seat.is_some_and(|(_, hash)| hash != 0);
                let saved =
                    cur_seat.is_some_and(|(_, h)| drivecam::vehicle_eye_override(h).is_some());
                let (val, tone) = if !has_veh {
                    ("(Enter Vehicle)", ValueTone::Muted)
                } else if saved {
                    ("< This Vehicle >", ValueTone::Normal)
                } else {
                    ("< Class >", ValueTone::Normal)
                };
                RowRender::item("Camera Position From", val, tone, !has_veh)
            }
            SeatClassSelect => {
                let grp = st.effective_seat_group(cur_seat);
                let cur_matches =
                    cur_seat.is_some_and(|(cls, _)| SeatGroup::from_vehicle_class(cls) == grp);
                let tag = if cur_matches { " *" } else { "" };
                RowRender {
                    highlight: cur_matches,
                    ..RowRender::item(
                        "Class Defaults For",
                        format!("< {}{tag} >", grp.label()),
                        ValueTone::Normal,
                        false,
                    )
                }
            }
            SeatClassHeight | SeatClassForward => {
                let grp = st.effective_seat_group(cur_seat);
                let (up, fwd) = grp.get(dc);
                let cur_matches =
                    cur_seat.is_some_and(|(cls, _)| SeatGroup::from_vehicle_class(cls) == grp);
                let (lbl, val) = if id == SeatClassHeight {
                    (format!("{} Seat Height", grp.label()), up)
                } else {
                    (format!("{} Seat Forward", grp.label()), fwd)
                };
                RowRender {
                    highlight: cur_matches,
                    ..RowRender::slider(
                        lbl,
                        fmt_m(val),
                        (val + 0.25) / 0.50,
                        [0.35, 0.85, 0.98, 0.95],
                        false,
                    )
                }
            }
            ResetAllSeats => RowRender::item(
                "Reset All Seat Offsets",
                "[Click / Enter]",
                ValueTone::Action,
                false,
            ),
            TrafficDensity => RowRender::slider(
                "Traffic Density",
                format!("{:.1}x", cfg.traffic_density),
                cfg.traffic_density / 3.0,
                [0.35, 0.85, 0.55, 0.95],
                false,
            ),
            ParkedDensity => RowRender::slider(
                "Parked Vehicle Density",
                format!("{:.1}x", cfg.parked_density),
                cfg.parked_density / 3.0,
                [0.35, 0.85, 0.55, 0.95],
                false,
            ),

            // ---- MIRRORS ----
            AimMirrorLeft | AimMirrorRight | AimMirrorRear => {
                use crate::mirrors::BoneStatus;
                let (lbl, target) = match id {
                    AimMirrorLeft => ("Adjust Left Mirror", AimMirror::Left),
                    AimMirrorRight => ("Adjust Right Mirror", AimMirror::Right),
                    _ => ("Adjust Rearview Mirror", AimMirror::Rear),
                };
                let kind = target.bone_kind();
                let status = live_mirrors.map(|l| l.bones[kind as usize]);
                let tag = match status {
                    Some(BoneStatus::Static) => " [STATIC]",
                    Some(BoneStatus::Missing) => " [N/A]",
                    _ => "",
                };
                let adj = live_mirrors.map(|l| l.adjust).unwrap_or_default();
                let active = status == Some(BoneStatus::Active);
                let (yaw, pitch) = target.angles(adj);
                let (val, tone) = if active {
                    (
                        format!("Y:{yaw:+.0} P:{pitch:+.0} [Aim]"),
                        ValueTone::Action,
                    )
                } else if live_mirrors.is_some() {
                    (tag.trim().to_owned(), ValueTone::Muted)
                } else {
                    ("(Enter Vehicle)".into(), ValueTone::Muted)
                };
                RowRender {
                    highlight: active && (yaw.abs() > 1e-2 || pitch.abs() > 1e-2),
                    ..RowRender::item(format!("{lbl}{tag}"), val, tone, !active)
                }
            }
            DriverVisor | PassengerVisor => {
                use crate::mirrors::{BoneKind, BoneStatus, SeatRole};
                let is_drv = id == DriverVisor;
                let kind = if is_drv {
                    BoneKind::VisorL
                } else {
                    BoneKind::VisorR
                };
                let status = live_mirrors.map(|l| l.bones[kind as usize]);
                let down = live_mirrors.is_some_and(|l| {
                    if is_drv {
                        l.visor_l_down
                    } else {
                        l.visor_r_down
                    }
                });
                let seat_star = match (is_drv, live_mirrors.map(|l| l.seat_role)) {
                    (true, Some(SeatRole::Driver)) | (false, Some(SeatRole::FrontPassenger)) => {
                        " *"
                    }
                    _ => "",
                };
                let tag = match status {
                    Some(BoneStatus::Static) => " [STATIC]",
                    Some(BoneStatus::Missing) => " [N/A]",
                    _ => "",
                };
                let (val, tone) = match status {
                    Some(BoneStatus::Active) if down => ("< DOWN >", ValueTone::On),
                    Some(BoneStatus::Active) => ("< UP >", ValueTone::Off),
                    Some(BoneStatus::Static) => ("STATIC", ValueTone::Muted),
                    Some(BoneStatus::Missing) => ("N/A", ValueTone::Muted),
                    None => ("(Enter Vehicle)", ValueTone::Muted),
                };
                let base_lbl = if is_drv {
                    "Driver Sunvisor"
                } else {
                    "Passenger Sunvisor"
                };
                RowRender {
                    highlight: down || !seat_star.is_empty(),
                    ..RowRender::item(
                        format!("{base_lbl}{seat_star}{tag}"),
                        val,
                        tone,
                        status != Some(BoneStatus::Active),
                    )
                }
            }
            VisorAngle => {
                let adj = live_mirrors.map(|l| l.adjust).unwrap_or_default();
                if live_mirrors.is_some() {
                    RowRender::slider(
                        "Sunvisor Flip Angle",
                        format!("{:+.0} deg", adj.visor_angle_deg),
                        (adj.visor_angle_deg + crate::mirrors::MAX_VISOR_ANGLE_DEG)
                            / (2.0 * crate::mirrors::MAX_VISOR_ANGLE_DEG),
                        [1.0, 0.78, 0.28, 0.98],
                        false,
                    )
                } else {
                    RowRender::item(
                        "Sunvisor Flip Angle",
                        "(Enter Vehicle)",
                        ValueTone::Muted,
                        true,
                    )
                }
            }
            ResetMirrors => {
                let lbl = if let Some(l) = live_mirrors {
                    format!("Reset Mirrors (0x{:08X})", l.model_hash)
                } else {
                    "Reset Mirrors & Visors".into()
                };
                let has_changes =
                    live_mirrors.is_some_and(|l| l.has_saved || l.visor_l_down || l.visor_r_down);
                RowRender::item(
                    lbl,
                    if has_changes {
                        "[Click / Enter]"
                    } else {
                        "Default"
                    },
                    if has_changes {
                        ValueTone::Action
                    } else {
                        ValueTone::Muted
                    },
                    !has_changes,
                )
            }

            // ---- SHIFTING ----
            GatedShifting => RowRender::toggle("Gated Shifting", cfg.manual_enabled, false),
            ActiveShiftMode => {
                let man = manual_gearbox::is_manual();
                RowRender {
                    highlight: man,
                    ..RowRender::item(
                        "Active Mode",
                        if man { "MANUAL" } else { "AUTO" },
                        if man {
                            ValueTone::Accent
                        } else {
                            ValueTone::Off
                        },
                        !cfg.manual_enabled,
                    )
                }
            }
            StartInManual => {
                RowRender::toggle("Start in Manual", cfg.manual_start_on, !cfg.manual_enabled)
            }
            ShiftInputMode => RowRender::item(
                "Input Mode",
                format!("< {} >", cfg.manual_input.as_ini().to_ascii_uppercase()),
                ValueTone::Normal,
                !cfg.manual_enabled,
            ),
            BrakeToReverse => {
                RowRender::toggle("Hold Brake to Reverse", cfg.manual_brake_reverses, false)
            }
            IdleCreep => RowRender::toggle(
                "Idle Creep (1st/2nd/R)",
                cfg.manual_idle_creep,
                !cfg.manual_enabled,
            ),
            CreepStrength => RowRender::slider(
                "Creep Strength",
                format!("{:.2}x", cfg.manual_creep_strength),
                (cfg.manual_creep_strength - 0.2) / 1.8,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.manual_enabled && cfg.manual_idle_creep),
            ),
            UpshiftThrottleCut => RowRender::toggle(
                "Upshift Throttle Cut",
                cfg.manual_shift_throttle_cut,
                !cfg.manual_enabled,
            ),
            ThrottleCutTime => RowRender::slider(
                "Throttle Cut Time",
                format!("{} ms", cfg.manual_shift_throttle_cut_ms),
                (cfg.manual_shift_throttle_cut_ms.saturating_sub(20)) as f32 / 480.0,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.manual_enabled && cfg.manual_shift_throttle_cut),
            ),
            ArmedAutoClutch => RowRender::toggle(
                "Armed Auto-Clutch (LB)",
                cfg.manual_auto_clutch_when_armed,
                !cfg.manual_enabled,
            ),
            OverRevGuard => RowRender::slider(
                "Over-Rev Guard",
                if cfg.manual_over_rev_limit <= 0.0 {
                    "OFF (Money-Shift)".into()
                } else {
                    format!("{:.0}%", cfg.manual_over_rev_limit * 100.0)
                },
                if cfg.manual_over_rev_limit <= 0.0 {
                    0.0
                } else {
                    (cfg.manual_over_rev_limit - 1.0).clamp(0.0, 1.0)
                },
                [1.0, 0.65, 0.25, 0.95],
                !cfg.manual_enabled,
            ),
            EngineWear => {
                RowRender::toggle("Engine Wear", cfg.manual_engine_damage, !cfg.manual_enabled)
            }
            EngineWearScale => RowRender::slider(
                "Engine Wear Scale",
                format!("{:.1}x", cfg.manual_engine_damage_scale),
                (cfg.manual_engine_damage_scale - 0.1) / 4.9,
                [0.95, 0.40, 0.30, 0.95],
                !(cfg.manual_enabled && cfg.manual_engine_damage),
            ),
            EngineStall => RowRender::toggle(
                "Engine Stall (2nd+)",
                cfg.manual_stall_engine,
                !cfg.manual_enabled,
            ),
            LaunchControl => RowRender::item(
                "Launch Control (2-Step)",
                format!("< {} >", cfg.launch_control.display_name()),
                ValueTone::Normal,
                false,
            ),
            ExhaustPops => RowRender::item(
                "Exhaust Pops",
                format!("< {} >", cfg.exhaust_pops.display_name()),
                ValueTone::Normal,
                false,
            ),
            JakeBrake => RowRender::item(
                "Jake Brake",
                format!("< {} >", cfg.jake_brake.display_name()),
                ValueTone::Normal,
                false,
            ),
            JakeBrakeStrength => RowRender::slider(
                "Jake Brake Strength",
                format!("{:.2}x", cfg.jake_brake_strength),
                (cfg.jake_brake_strength - 0.2) / 1.8,
                [1.0, 0.72, 0.22, 0.95],
                cfg.jake_brake == crate::drivetrain::JakeBrakeMode::Off,
            ),
            KbSoftThrottle => RowRender::toggle(
                "KB Soft Throttle (2x W = 100%)",
                cfg.kb_soft_throttle,
                false,
            ),
            KbSoftThrottleCap => RowRender::slider(
                "KB Soft Throttle Cap",
                format!("{}%", (cfg.kb_soft_throttle_cap * 100.0).round() as u32),
                (cfg.kb_soft_throttle_cap - 0.15) / 0.75,
                [0.40, 0.80, 1.0, 0.95],
                !cfg.kb_soft_throttle,
            ),
            PadSoftThrottle => RowRender::item(
                "Gamepad Soft Throttle",
                format!("< {} >", cfg.pad_soft_throttle.display_name()),
                ValueTone::Normal,
                false,
            ),
            PadSoftThrottleCap => RowRender::slider(
                "Gamepad Soft Cap",
                format!("{}%", (cfg.pad_soft_throttle_cap * 100.0).round() as u32),
                (cfg.pad_soft_throttle_cap - 0.15) / 0.75,
                [0.40, 0.80, 1.0, 0.95],
                cfg.pad_soft_throttle != crate::drivetrain::PadSoftThrottleMode::Cap,
            ),
            AssistAbs => RowRender::toggle("Physics ABS", cfg.physics_assists.abs, false),
            AssistTcs => RowRender::item(
                "Physics TCS",
                format!("< {} >", cfg.physics_assists.tcs.display_name()),
                if cfg.physics_assists.tcs == wheel::TcsMode::Off {
                    ValueTone::Off
                } else {
                    ValueTone::On
                },
                false,
            ),
            AssistEsp => {
                RowRender::toggle("Physics ESP (Stability)", cfg.physics_assists.esp, false)
            }
            AssistLsd => RowRender::toggle("Viscous LSD", cfg.physics_assists.lsd, false),
            AssistAwd => RowRender::toggle("Adaptive AWD", cfg.physics_assists.awd, false),
            PhysicsThrottleHook => RowRender::toggle(
                "Physics-Rate Throttle Hook",
                cfg.physics_assists.physics_throttle,
                false,
            ),

            // ---- WHEEL ----
            WheelStatusRow => {
                let ws = wheel::status();
                let (val, tone) = if !cfg.wheel.enabled {
                    ("Disabled (enable below)".to_owned(), ValueTone::Muted)
                } else if ws.connected {
                    let ffb_tag = if ws.ffb_capable {
                        if ws.lut_loaded { "FFB+LUT" } else { "FFB" }
                    } else {
                        "No FFB"
                    };
                    let aux_tag = if ws.aux_count > 0 {
                        format!(" +{}", ws.aux_count)
                    } else {
                        String::new()
                    };
                    let surf_tag = if ws.tyre_model_live {
                        format!(" {} {:.0}C", ws.surface.display_name(), ws.max_tyre_temp_c)
                    } else {
                        String::new()
                    };
                    (
                        format!(
                            "{}{aux_tag} [{ffb_tag}]{surf_tag} S:{:+.0}% G:{:.0}% B:{:.0}% C:{:.0}%",
                            ws.device_name,
                            ws.steer * 100.0,
                            ws.gas * 100.0,
                            ws.brake * 100.0,
                            ws.clutch * 100.0,
                        ),
                        ValueTone::On,
                    )
                } else {
                    ("Searching for wheel...".to_owned(), ValueTone::Off)
                };
                RowRender::item("Device Status", val, tone, false)
            }
            WheelEnabled => RowRender::toggle("Enable Wheel / Pedals", cfg.wheel.enabled, false),
            WheelSteerDirect => RowRender::toggle(
                "1:1 Direct Steering",
                cfg.wheel.steer_direct,
                !cfg.wheel.enabled,
            ),
            WheelCabinAnim => RowRender::toggle(
                "Cabin Wheel Sync",
                cfg.wheel.cabin_wheel_anim,
                !cfg.wheel.enabled,
            ),
            WheelRangeDeg => RowRender::slider(
                "Wheel Rotation Range",
                format!("{:.0} deg", cfg.wheel.wheel_range_deg),
                (cfg.wheel.wheel_range_deg - 180.0) / 900.0,
                [0.25, 0.78, 1.0, 0.95],
                !cfg.wheel.enabled,
            ),
            WheelSoftLockCar => RowRender::slider(
                "Car Soft Lock",
                if cfg.wheel.soft_lock_car_deg < 60.0 {
                    "OFF (Full)".to_owned()
                } else {
                    format!("{:.0} deg", cfg.wheel.soft_lock_car_deg)
                },
                if cfg.wheel.soft_lock_car_deg < 60.0 {
                    0.0
                } else {
                    (cfg.wheel.soft_lock_car_deg - 180.0) / 900.0
                },
                [0.25, 0.78, 1.0, 0.95],
                !cfg.wheel.enabled,
            ),
            WheelSoftLockBike => RowRender::slider(
                "Bike Soft Lock",
                if cfg.wheel.soft_lock_bike_deg < 45.0 {
                    "OFF (Full)".to_owned()
                } else {
                    format!("{:.0} deg", cfg.wheel.soft_lock_bike_deg)
                },
                if cfg.wheel.soft_lock_bike_deg < 45.0 {
                    0.0
                } else {
                    (cfg.wheel.soft_lock_bike_deg - 90.0) / 450.0
                },
                [0.25, 0.78, 1.0, 0.95],
                !cfg.wheel.enabled,
            ),
            WheelSteerLinearity => RowRender::slider(
                "Steering Linearity",
                format!("{:.2}", cfg.wheel.steer_linearity),
                (cfg.wheel.steer_linearity - 0.5) / 1.5,
                [0.25, 0.78, 1.0, 0.95],
                !cfg.wheel.enabled,
            ),
            WheelSteerDeadzone => RowRender::slider(
                "Steering Deadzone",
                format!("{}%", (cfg.wheel.steer_deadzone * 100.0).round() as u32),
                cfg.wheel.steer_deadzone / 0.20,
                [0.25, 0.78, 1.0, 0.95],
                !cfg.wheel.enabled,
            ),
            WheelPedalDeadzone => RowRender::slider(
                "Pedal Deadzone",
                format!("{}%", (cfg.wheel.pedal_deadzone * 100.0).round() as u32),
                cfg.wheel.pedal_deadzone / 0.20,
                [0.25, 0.78, 1.0, 0.95],
                !cfg.wheel.enabled,
            ),
            WheelGearModeRow => RowRender::item(
                "Shifter Mode",
                format!("< {} >", cfg.wheel.gear_mode.display_name()),
                ValueTone::Normal,
                !cfg.wheel.enabled,
            ),
            WheelRequireClutch => RowRender::toggle(
                "H-Shifter Require Clutch",
                cfg.wheel.require_clutch,
                !cfg.wheel.enabled,
            ),
            WheelClutchThreshold => RowRender::slider(
                "Clutch Bite Point",
                format!("{}%", (cfg.wheel.clutch_threshold * 100.0).round() as u32),
                (cfg.wheel.clutch_threshold - 0.15) / 0.80,
                [0.25, 0.78, 1.0, 0.95],
                !cfg.wheel.enabled,
            ),
            WheelFfbEnabled => RowRender::toggle(
                "Force Feedback (FFB)",
                cfg.wheel.ffb_enabled,
                !cfg.wheel.enabled,
            ),
            WheelFfbModelRow => RowRender::item(
                "FFB Physics Model",
                format!("< {} >", cfg.wheel.ffb_model.display_name()),
                ValueTone::Normal,
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            WheelFfbInvert => RowRender::toggle(
                "Invert FFB Direction",
                cfg.wheel.ffb_invert,
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            WheelFfbGain => RowRender::slider(
                "FFB Master Gain",
                format!("{}%", (cfg.wheel.ffb_gain * 100.0).round() as u32),
                cfg.wheel.ffb_gain,
                [0.25, 0.85, 0.55, 0.95],
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            WheelFfbSpring => RowRender::slider(
                "FFB Aligning / Centering",
                format!("{}%", (cfg.wheel.ffb_spring * 100.0).round() as u32),
                cfg.wheel.ffb_spring,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            WheelFfbDamper => RowRender::slider(
                "FFB Damping / Weight",
                format!("{}%", (cfg.wheel.ffb_damper * 100.0).round() as u32),
                cfg.wheel.ffb_damper,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            WheelFfbWobbleDamper => RowRender::slider(
                "Highway Wobble Damper",
                format!("{}%", (cfg.wheel.ffb_wobble_damper * 100.0).round() as u32),
                cfg.wheel.ffb_wobble_damper,
                [0.25, 0.78, 1.0, 0.95],
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            WheelFfbRoad => RowRender::slider(
                "FFB Road / Offroad / Flat",
                format!("{}%", (cfg.wheel.ffb_road * 100.0).round() as u32),
                cfg.wheel.ffb_road,
                [1.0, 0.72, 0.25, 0.95],
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            WheelFfbEngine => RowRender::slider(
                "FFB Engine / Shift / ABS",
                format!("{}%", (cfg.wheel.ffb_engine * 100.0).round() as u32),
                cfg.wheel.ffb_engine,
                [1.0, 0.55, 0.25, 0.95],
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            WheelFfbImpact => RowRender::slider(
                "FFB Crash Impacts",
                format!("{}%", (cfg.wheel.ffb_impact * 100.0).round() as u32),
                cfg.wheel.ffb_impact,
                [0.95, 0.35, 0.30, 0.95],
                !(cfg.wheel.enabled && cfg.wheel.ffb_enabled),
            ),
            SimHubUdpRow => RowRender::toggle(
                format!("SimHub UDP (127.0.0.1:{})", cfg.wheel.simhub_port),
                cfg.wheel.simhub_udp,
                false,
            ),
            WheelInvertSteer => RowRender::toggle(
                "  Invert Steering",
                cfg.wheel.invert_steer,
                !cfg.wheel.enabled,
            ),
            WheelInvertGas => RowRender::toggle(
                "  Invert Gas Pedal",
                cfg.wheel.invert_gas,
                !cfg.wheel.enabled,
            ),
            WheelInvertBrake => RowRender::toggle(
                "  Invert Brake Pedal",
                cfg.wheel.invert_brake,
                !cfg.wheel.enabled,
            ),
            WheelInvertClutch => RowRender::toggle(
                "  Invert Clutch Pedal",
                cfg.wheel.invert_clutch,
                !cfg.wheel.enabled,
            ),
            WheelInvertHandbrake => RowRender::toggle(
                "  Invert Handbrake Axis",
                cfg.wheel.invert_handbrake,
                !cfg.wheel.enabled,
            ),
            WheelBind(target) => {
                let capturing = wheel::active_bind_target() == Some(target);
                let val = if capturing {
                    if target.is_axis() {
                        "Move axis... (Esc cancel)".to_owned()
                    } else {
                        "Press button... (Esc cancel)".to_owned()
                    }
                } else {
                    format_wheel_bind(&cfg.wheel, target)
                };
                let tone = if capturing {
                    ValueTone::Accent
                } else if val == "< OFF >" {
                    ValueTone::Off
                } else {
                    ValueTone::Normal
                };
                RowRender {
                    highlight: capturing,
                    ..RowRender::item(wheel_bind_label(target), val, tone, !cfg.wheel.enabled)
                }
            }
            ResetWheel => RowRender::item(
                "Reset Wheel Defaults",
                "[Click / Enter]",
                ValueTone::Action,
                false,
            ),

            // ---- HUD ----
            SpeedoLayout => RowRender::item(
                "Layout",
                format!("< {} >", cfg.speedometer_layout.display_name()),
                ValueTone::Normal,
                false,
            ),
            EditScope => {
                let car = config::active_car();
                let (value, tone) = if car == 0 {
                    ("All Cars (get in a vehicle)".to_owned(), ValueTone::Muted)
                } else if config::editing_car() {
                    (format!("This Car  {car:08X}"), ValueTone::Accent)
                } else {
                    ("All Cars".to_owned(), ValueTone::Normal)
                };
                RowRender::item("Edit Settings For", format!("< {value} >"), tone, false)
            }
            ResetCarSettings => RowRender::item(
                format!(
                    "Reset This Car's Settings ({})",
                    config::car_setting_count()
                ),
                "[Click / Enter]",
                ValueTone::Action,
                false,
            ),
            SpeedoLayoutVehicle => RowRender::item(
                "This Vehicle",
                match crate::drivecam::current_vehicle_seat() {
                    Some((_, hash)) if hash != 0 => format!(
                        "< {} >",
                        crate::vehicle_layouts::get(hash)
                            .map_or("Default", config::SpeedoLayout::display_name)
                    ),
                    _ => "Get In A Vehicle".to_owned(),
                },
                ValueTone::Normal,
                false,
            ),
            ResetVehicleLayouts => RowRender::item(
                format!("Reset Vehicle Styles ({})", crate::vehicle_layouts::count()),
                "[Click / Enter]",
                ValueTone::Action,
                false,
            ),
            SpeedoLayoutBike => RowRender::item(
                "Motorcycles",
                format!(
                    "< {} >",
                    cfg.speedometer_layout_bike
                        .map_or("Default", config::SpeedoLayout::display_name)
                ),
                ValueTone::Normal,
                false,
            ),
            SpeedoLayoutBoat => RowRender::item(
                "Boats",
                format!(
                    "< {} >",
                    cfg.speedometer_layout_boat
                        .map_or("Default", config::SpeedoLayout::display_name)
                ),
                ValueTone::Normal,
                false,
            ),
            SpeedoLayoutAir => RowRender::item(
                "Aircraft",
                format!(
                    "< {} >",
                    cfg.speedometer_layout_air
                        .map_or("Default", config::SpeedoLayout::display_name)
                ),
                ValueTone::Normal,
                false,
            ),
            SpeedoUnits => RowRender::item(
                "Units",
                format!("< {} >", cfg.speedometer.as_ini().to_ascii_uppercase()),
                ValueTone::Normal,
                false,
            ),
            SpeedoBoatKnots => RowRender::toggle(
                "Boat Speed in Knots",
                cfg.speedometer_boat_knots,
                cfg.speedometer == config::SpeedoUnits::Off,
            ),
            SpeedoStrip => RowRender::toggle(
                "Status Lights",
                cfg.speedometer_strip,
                cfg.speedometer == config::SpeedoUnits::Off,
            ),
            SpeedoLamps => RowRender::toggle(
                "Indicator Lamps",
                cfg.speedometer_lamps,
                cfg.speedometer == config::SpeedoUnits::Off,
            ),
            SpeedoBoost => RowRender::toggle(
                "Boost Gauge",
                cfg.speedometer_boost,
                cfg.speedometer == config::SpeedoUnits::Off,
            ),
            SpeedoBoostAll => RowRender::toggle(
                "Boost Gauge On All Cars",
                cfg.speedometer_boost_all,
                cfg.speedometer == config::SpeedoUnits::Off || !cfg.speedometer_boost,
            ),
            SpeedoPopupAvoid => RowRender::item(
                "Avoid HUD Popups",
                format!("< {} >", cfg.speedometer_popup_avoid.display_name()),
                if cfg.speedometer_popup_avoid == config::SpeedoPopupMode::Off {
                    ValueTone::Off
                } else {
                    ValueTone::Normal
                },
                false,
            ),
            SpeedoScale => RowRender::slider(
                "Scale",
                format!("{:.2}x", cfg.speedometer_scale),
                (cfg.speedometer_scale - 0.5) / 2.0,
                [0.25, 0.78, 1.0, 0.95],
                false,
            ),
            SpeedoOpacity => RowRender::slider(
                "Opacity",
                format!("{}%", (cfg.speedometer_opacity * 100.0).round() as u32),
                (cfg.speedometer_opacity - 0.1) / 0.9,
                [0.25, 0.78, 1.0, 0.95],
                false,
            ),
            SpeedoPosX => RowRender::slider(
                "Position Left / Right",
                format!("{}%", cfg.speedometer_x.round() as u32),
                cfg.speedometer_x / 100.0,
                [0.25, 0.78, 1.0, 0.95],
                false,
            ),
            SpeedoPosY => RowRender::slider(
                "Position Up / Down",
                format!("{}%", cfg.speedometer_y.round() as u32),
                cfg.speedometer_y / 100.0,
                [0.25, 0.78, 1.0, 0.95],
                false,
            ),
            SpeedoDemo => RowRender::toggle("Demo Preview on Foot", cfg.speedometer_demo, false),
            Odometer => RowRender::toggle("Odometer", cfg.speedometer_odometer, false),
            OdometerCounts => RowRender::item(
                "Odometer Counts",
                if cfg.speedometer_odometer_per_vehicle {
                    "< PER VEHICLE >"
                } else {
                    "< ALL VEHICLES >"
                },
                ValueTone::Normal,
                !cfg.speedometer_odometer,
            ),
            OdometerRealism => {
                if cfg.speedometer_odometer_per_vehicle {
                    RowRender::toggle(
                        "Realistic Mileage",
                        cfg.speedometer_odometer_realism,
                        !cfg.speedometer_odometer,
                    )
                } else {
                    RowRender::item(
                        "Realistic Mileage",
                        "Per vehicle only",
                        ValueTone::Muted,
                        true,
                    )
                }
            }
            MinimapZoomDriving => {
                let span = crate::minimap::ZOOM_MAX - crate::minimap::ZOOM_MIN;
                let val = if (cfg.minimap_zoom_driving - 1.0).abs() < 0.005 {
                    "1.00x (Stock)".into()
                } else {
                    format!("{:.2}x", cfg.minimap_zoom_driving)
                };
                RowRender::slider(
                    "Minimap Zoom (Driving)",
                    val,
                    (cfg.minimap_zoom_driving - crate::minimap::ZOOM_MIN) / span,
                    [0.25, 0.78, 1.0, 0.95],
                    false,
                )
            }
            MinimapZoomOnFoot => {
                let span = crate::minimap::ZOOM_MAX - crate::minimap::ZOOM_MIN;
                let val = if (cfg.minimap_zoom_on_foot - 1.0).abs() < 0.005 {
                    "1.00x (Stock)".into()
                } else {
                    format!("{:.2}x", cfg.minimap_zoom_on_foot)
                };
                RowRender::slider(
                    "Minimap Zoom (On Foot)",
                    val,
                    (cfg.minimap_zoom_on_foot - crate::minimap::ZOOM_MIN) / span,
                    [0.25, 0.78, 1.0, 0.95],
                    false,
                )
            }
            HdrPaperWhite => RowRender::slider(
                "HDR Paper White",
                format!("{:.0} nits", cfg.hdr_paper_white_nits),
                (cfg.hdr_paper_white_nits - 80.0) / 920.0,
                [1.0, 0.78, 0.32, 0.95],
                false,
            ),
            GpsRouteHud => RowRender::toggle("Route in HUD", cfg.gps_route_hud, false),
            GpsRouteWorld => {
                RowRender::toggle("Route in World (3D Arrows)", cfg.gps_route_world, false)
            }
            GpsPreset => {
                if crate::gps::is_external_x3gps() {
                    RowRender::item(
                        "GPS Routing Preset",
                        "x3GPS.dll active",
                        ValueTone::Muted,
                        true,
                    )
                } else {
                    let preset = crate::gps::GpsPreset::from_flags(
                        cfg.gps_best_side,
                        cfg.gps_ignore_one_way,
                        cfg.gps_shortest_distance,
                    );
                    let tone = if preset == crate::gps::GpsPreset::Stock {
                        ValueTone::Off
                    } else {
                        ValueTone::Accent
                    };
                    RowRender::item("GPS Routing Preset", preset.label(), tone, false)
                }
            }
            GpsBestSide => RowRender::toggle(
                "Better Side of Pin",
                cfg.gps_best_side,
                crate::gps::is_external_x3gps(),
            ),
            GpsIgnoreOneWay => RowRender::toggle(
                "Ignore One-Way Streets",
                cfg.gps_ignore_one_way,
                crate::gps::is_external_x3gps(),
            ),
            GpsShortestDistance => RowRender::toggle(
                "Shortest Distance",
                cfg.gps_shortest_distance,
                crate::gps::is_external_x3gps(),
            ),
            GpsAvoidHighways => {
                let tone = if cfg.gps_avoid_highways == crate::config::GpsAvoidHighways::Off {
                    ValueTone::Off
                } else {
                    ValueTone::Accent
                };
                RowRender::item(
                    "Avoid Highways",
                    cfg.gps_avoid_highways.label(),
                    tone,
                    crate::gps::is_external_x3gps(),
                )
            }
            ResetHud => RowRender::item(
                "Reset HUD Defaults",
                "[Click / Enter]",
                ValueTone::Action,
                false,
            ),
            ResetGps => RowRender::item(
                "Reset GPS Defaults",
                "[Click / Enter]",
                ValueTone::Action,
                false,
            ),

            // ---- COLORS ----
            ColorTheme => RowRender::item(
                "Theme",
                format!("< {} >", theme_name(cfg.dial_colors)),
                ValueTone::Normal,
                false,
            ),
            ColorZone(zone) => {
                let cur = zone.get(&cfg.dial_colors);
                let swatch_rgb = cur.unwrap_or_else(|| zone.fallback_rgb());
                let val = match cur {
                    None => "< Default >".to_owned(),
                    Some([r, g, b]) => {
                        let name = find_preset_index(cur)
                            .map(|i| COLOR_PRESETS[i].name)
                            .unwrap_or("Custom");
                        format!("< {name} #{r:02X}{g:02X}{b:02X} >")
                    }
                };
                let expanded = st.rgb_open == Some(zone);
                RowRender {
                    is_header: false,
                    label: if expanded {
                        format!("v {}", zone.label())
                    } else {
                        format!("> {}", zone.label())
                    },
                    value: val,
                    tone: ValueTone::Normal,
                    swatch: Some(swatch_rgb),
                    bar: None,
                    highlight: expanded,
                    dimmed: false,
                }
            }
            ColorRgb(zone, ch) => {
                let rgb = zone
                    .get(&cfg.dial_colors)
                    .unwrap_or_else(|| zone.fallback_rgb());
                let (lbl, col) = match ch {
                    0 => ("    Red", [0.96, 0.30, 0.28, 0.95]),
                    1 => ("    Green", [0.28, 0.92, 0.48, 0.95]),
                    _ => ("    Blue", [0.28, 0.62, 1.0, 0.95]),
                };
                RowRender::slider(
                    lbl,
                    format!("{}", rgb[ch as usize]),
                    f32::from(rgb[ch as usize]) / 255.0,
                    col,
                    false,
                )
            }
            ResetColors => RowRender::item(
                "Reset All Colors",
                "[Click / Enter]",
                ValueTone::Action,
                false,
            ),

            // ---- CONTROLS ----
            Bind(target) => {
                let active = st.binding == Some(target);
                let val = target.value(cfg, st.binding);
                let tone = if active {
                    ValueTone::Accent
                } else if val == "< OFF >" || val == "OFF" {
                    ValueTone::Off
                } else {
                    ValueTone::Normal
                };
                RowRender {
                    highlight: active,
                    ..RowRender::item(target.label(), val, tone, false)
                }
            }
            ResetControls => RowRender::item(
                "Reset Controls",
                "[Click / Enter]",
                ValueTone::Action,
                false,
            ),
        };
        rows.push(row);
    }
    rows
}

/// Shared panel geometry used identically by mouse hit-testing and drawing.
struct PanelLayout {
    s: f32,
    ts: f32,
    x: f32,
    y: f32,
    panel_w: f32,
    panel_h: f32,
    pad: f32,
    header_h: f32,
    footer_h: f32,
    close_rect: (f32, f32, f32, f32),
    tab_y: f32,
    tab_h: f32,
    tab_w: f32,
    tab_gap: f32,
    list_y: f32,
    list_h: f32,
    row_x: f32,
    row_w: f32,
    slider_x: f32,
    slider_w: f32,
    needs_scroll: bool,
    max_scroll: usize,
    visible: Vec<(usize, f32, f32)>,
}

impl PanelLayout {
    fn compute(ov: &Overlay, tab: Tab, entries: &[RowKind], scroll: usize) -> Self {
        let s = ui_scale(ov);
        let ts = text_unit_scale(ov, s);
        let pad = 18.0 * s;
        let panel_w = (780.0 * s).min((ov.width - 28.0 * s).max(320.0));
        let header_h = 84.0 * s;
        let footer_h = 46.0 * s;
        let palette_h = if tab == Tab::Colors { 48.0 * s } else { 0.0 };

        let avail_list_h = (ov.height - header_h - palette_h - footer_h - 48.0 * s).max(160.0 * s);
        let max_list_h_u = (avail_list_h / s).min(MAX_LIST_H_U);
        let total_h_u = total_height_u(entries);
        let needs_scroll = total_h_u > max_list_h_u + 0.5;
        let max_scroll = max_scroll_for(entries, max_list_h_u);
        let clamped_scroll = scroll.min(max_scroll);
        let vis_end = visible_end_from(entries, clamped_scroll, max_list_h_u);

        let content_h = entries[clamped_scroll..vis_end]
            .iter()
            .map(|e| e.height_u() * s)
            .sum::<f32>();
        let list_h = if needs_scroll {
            max_list_h_u * s + 8.0 * s
        } else {
            content_h.max(ITEM_ROW_H_U * s) + 8.0 * s
        };
        let panel_h = header_h + list_h + palette_h + footer_h;
        let x = (28.0 * s).min((ov.width - panel_w).max(0.0) * 0.5);
        let y = ((ov.height - panel_h) * 0.42).max(20.0 * s);

        let close_w = 28.0 * s;
        let close_h = 26.0 * s;
        let close_rect = (x + panel_w - pad - close_w, y + 10.0 * s, close_w, close_h);

        let tab_y = y + 44.0 * s;
        let tab_h = 32.0 * s;
        let tab_gap = 5.0 * s;
        let tab_w = (panel_w - pad * 2.0 - tab_gap * (TABS.len() as f32 - 1.0)) / TABS.len() as f32;

        let list_y = y + header_h + 4.0 * s;
        let row_x = x + pad;
        let row_w = panel_w - pad * 2.0 - if needs_scroll { 12.0 * s } else { 0.0 };
        let slider_x = row_x + row_w * 0.52;
        let slider_w = (row_w * 0.22).clamp(96.0 * s, 152.0 * s);

        let mut visible = Vec::with_capacity(vis_end.saturating_sub(clamped_scroll));
        let mut cy = list_y;
        for (idx, entry) in entries
            .iter()
            .enumerate()
            .take(vis_end)
            .skip(clamped_scroll)
        {
            let rh = entry.height_u() * s;
            visible.push((idx, cy, rh));
            cy += rh;
        }

        Self {
            s,
            ts,
            x,
            y,
            panel_w,
            panel_h,
            pad,
            header_h,
            footer_h,
            close_rect,
            tab_y,
            tab_h,
            tab_w,
            tab_gap,
            list_y,
            list_h,
            row_x,
            row_w,
            slider_x,
            slider_w,
            needs_scroll,
            max_scroll,
            visible,
        }
    }
}

pub fn draw(ov: &Overlay, _base: usize) {
    crate::register_vehicle::draw_overlay(ov);
    if !is_open() || ov.width <= 0.0 || ov.height <= 0.0 {
        return;
    }
    // Auto-close on actual Pause Menu / Map / Mod Shop, NOT on AFK idle/cinematic camera.
    if crate::shop::open() || !crate::drivecam::unpaused() {
        close_if_open();
        return;
    }
    // Apply any completed live wheel axis/button/shifter bind capture immediately.
    if let Some((target, captured)) = wheel::take_captured_bind() {
        config::update_live(
            |c| apply_captured_wheel_bind(&mut c.wheel, target, captured),
            true,
        );
    }

    // Refresh auto-lapsing input block on PengVIn so no keys/mouse/pad leak to the game.
    crate::platform_input::keep_overlay_blocked();

    // Live adjust mode: collapse full panel into a compact bottom-center HUD pill so the view
    // stays unobstructed while adjusting with Left Stick / WASD and looking around.
    if is_aiming() {
        let aim = STATE.lock().unwrap_or_else(PoisonError::into_inner).aim;
        if let Some(target) = aim {
            let drawn = match target {
                AimTarget::Mirror(m) => crate::mirrors::live_status()
                    .map(|live| draw_aim_hud(ov, m, &live))
                    .is_some(),
                AimTarget::Camera => drivecam::current_vehicle_seat()
                    .filter(|&(_, hash)| hash != 0)
                    .map(|(class, hash)| {
                        draw_camera_hud(ov, drivecam::vehicle_eye(class, hash));
                        drivecam::flush_pending_save(false);
                    })
                    .is_some(),
            };
            if drawn {
                return;
            }
            // Exited vehicle while adjusting: leave the mode cleanly.
            let should_save = {
                let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
                st.aim = None;
                let d = st.aim_dirty;
                st.aim_dirty = false;
                AIM_MODE.store(AIM_NONE, Relaxed);
                d
            };
            if should_save {
                crate::mirrors::save_now();
            }
            crate::platform_input::set_aim_mode(false);
        }
    }

    // Debounced auto-save to villain_fpv.ini 400ms after last edit.
    let save_due = {
        let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        if st.dirty
            && st
                .last_edit
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(400))
        {
            st.dirty = false;
            st.last_edit = None;
            true
        } else {
            false
        }
    };
    if save_due {
        config::save_now();
    }
    drivecam::flush_pending_save(false);

    let now = Instant::now();
    let ptr = crate::platform_input::pointer_state(ov.width, ov.height);

    let mut request_close = false;
    let mut entered_aim = false;
    let mut hover_swatch: Option<usize> = None;

    // First pass: handle mouse clicks, drags, hovers, and wheel using exact PanelLayout geometry.
    if let Some((mx, my, lmb, wheel)) = ptr {
        let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        st.clamp_cursor();
        let entries = st.entries();
        let layout = PanelLayout::compute(ov, st.tab, &entries, st.scroll);
        let s = layout.s;

        let clicked = lmb && !st.mouse_lmb_was_down;
        if !lmb {
            st.dragging_row = None;
        }
        st.mouse_lmb_was_down = lmb;

        // Scroll wheel over panel.
        if wheel != 0
            && layout.needs_scroll
            && in_rect(mx, my, layout.x, layout.y, layout.panel_w, layout.panel_h)
        {
            if wheel > 0 {
                st.scroll = st.scroll.saturating_sub(1);
            } else {
                st.scroll = (st.scroll + 1).min(layout.max_scroll);
            }
        }

        let (cx, cy, cw, ch) = layout.close_rect;
        // While waiting for a key/pad bind, LMB is never allowed as a bind; only [X] closes.
        if st.binding.is_some() {
            if clicked && in_rect(mx, my, cx, cy, cw, ch) {
                st.binding = None;
                request_close = true;
            }
        } else if let Some((drag_tab, drag_row)) = st.dragging_row {
            if lmb && drag_tab == st.tab {
                let frac = ((mx - layout.slider_x) / layout.slider_w).clamp(0.0, 1.0);
                set_slider_frac(&mut st, drag_row, frac, now);
            } else {
                st.dragging_row = None;
            }
        } else {
            // Close button [X] top-right.
            if clicked && in_rect(mx, my, cx, cy, cw, ch) {
                request_close = true;
            }

            // Tab strip click.
            if clicked && my >= layout.tab_y && my <= layout.tab_y + layout.tab_h {
                for (i, &t) in TABS.iter().enumerate() {
                    let tx = layout.x + layout.pad + (layout.tab_w + layout.tab_gap) * i as f32;
                    if mx >= tx && mx <= tx + layout.tab_w {
                        st.select_tab(t);
                        break;
                    }
                }
            }

            // Row hover & click (skip non-selectable section headers).
            if mx >= layout.row_x && mx <= layout.row_x + layout.row_w {
                for &(idx, ry, rh) in &layout.visible {
                    if my < ry || my >= ry + rh {
                        continue;
                    }
                    let Some(item_id) = entries[idx].item() else {
                        break;
                    };
                    st.selected = idx;
                    if clicked {
                        let in_slider_x = mx >= layout.slider_x - 6.0 * s
                            && mx <= layout.slider_x + layout.slider_w + 6.0 * s;
                        if in_slider_x
                            && set_slider_frac(
                                &mut st,
                                idx,
                                (mx - layout.slider_x) / layout.slider_w,
                                now,
                            )
                        {
                            st.dragging_row = Some((st.tab, idx));
                        } else if matches!(item_id, ItemId::ColorZone(_)) {
                            if mx >= layout.row_x + layout.row_w * 0.56 {
                                let dir = if mx < layout.row_x + layout.row_w * 0.78 {
                                    -1
                                } else {
                                    1
                                };
                                adjust_selected(&mut st, dir, false, now);
                            } else {
                                adjust_selected(&mut st, 0, true, now);
                            }
                        } else if !in_slider_x && is_slider_item(item_id) {
                            if mx > layout.slider_x + layout.slider_w + 6.0 * s {
                                let val_mid = layout.slider_x
                                    + layout.slider_w
                                    + ((layout.row_x + layout.row_w)
                                        - (layout.slider_x + layout.slider_w))
                                        * 0.5;
                                let dir = if mx < val_mid { -1 } else { 1 };
                                adjust_selected(&mut st, dir, false, now);
                            }
                        } else {
                            let dir = if mx >= layout.row_x + layout.row_w * 0.55
                                && mx < layout.row_x + layout.row_w * 0.77
                            {
                                -1
                            } else {
                                1
                            };
                            let was_aiming = st.aim.is_some();
                            adjust_selected(&mut st, dir, true, now);
                            if st.binding.is_some() {
                                st.bind_wait_kb_release = false;
                                st.bind_wait_pad_release = false;
                            }
                            if !was_aiming && st.aim.is_some() {
                                st.aim_wait_kb_release = false;
                                st.aim_wait_pad_release = false;
                                entered_aim = true;
                            }
                        }
                    }
                    break;
                }
            }

            // Color swatch strip hover & click (COLORS tab).
            if st.tab == Tab::Colors {
                let py = layout.list_y + layout.list_h + 16.0 * s;
                let strip_w = layout.panel_w - layout.pad * 2.0;
                let n = COLOR_PRESETS.len();
                let gap = 3.0 * s;
                let sw = (strip_w - gap * (n as f32 - 1.0)) / n as f32;
                let sh = 20.0 * s;
                if my >= py - 2.0 * s && my <= py + sh + 4.0 * s {
                    for (i, preset) in COLOR_PRESETS.iter().enumerate() {
                        let sx = layout.x + layout.pad + (sw + gap) * i as f32;
                        if mx >= sx && mx <= sx + sw {
                            hover_swatch = Some(i);
                            if clicked {
                                let target_zone = match st.selected_item() {
                                    Some(ItemId::ColorZone(z) | ItemId::ColorRgb(z, _)) => Some(z),
                                    _ => st.rgb_open.or(Some(ColorZone::Low)),
                                };
                                if let Some(zone) = target_zone {
                                    config::update_live(
                                        |c| zone.set(&mut c.dial_colors, preset.rgb),
                                        false,
                                    );
                                    st.dirty = true;
                                    st.last_edit = Some(now);
                                }
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    if entered_aim {
        crate::platform_input::set_aim_mode(true);
        return;
    }
    if request_close {
        close_if_open();
        return;
    }

    let cfg = config::snapshot();
    let dc = drivecam::config_snapshot();
    let cur_seat = drivecam::current_vehicle_seat();
    let (tab, selected, scroll, entries, rows, active_swatch_idx, binding) = {
        let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        st.clamp_cursor();
        let entries = st.entries();
        let rows = build_rows(&st, &cfg, &dc, cur_seat);
        let swatch_idx = if st.tab == Tab::Colors {
            match st.selected_item() {
                Some(ItemId::ColorZone(z) | ItemId::ColorRgb(z, _)) => {
                    find_preset_index(z.get(&cfg.dial_colors))
                }
                _ => None,
            }
        } else {
            None
        };
        (
            st.tab,
            st.selected,
            st.scroll,
            entries,
            rows,
            swatch_idx,
            st.binding,
        )
    };

    let layout = PanelLayout::compute(ov, tab, &entries, scroll);
    let s = layout.s;
    let ts = layout.ts;

    // Main panel background + crisp hairline border.
    draw_rect(
        ov,
        layout.x,
        layout.y,
        layout.panel_w,
        layout.panel_h,
        [0.055, 0.068, 0.095, 0.93],
        10.0 * s,
    );
    draw_outline(
        ov,
        layout.x,
        layout.y,
        layout.panel_w,
        layout.panel_h,
        [0.28, 0.42, 0.60, 0.76],
        10.0 * s,
        1.5 * s,
    );

    // Title bar: brand + muted version + status badge + [X] close button.
    let title_y = layout.y + 8.0 * s;
    let title_h = 30.0 * s;
    let brand = "VILLAIN-FPV";
    let brand_scale = 1.18 * ts;
    draw_text_fitted(
        ov,
        layout.x + layout.pad,
        title_y,
        title_h,
        layout.panel_w * 0.42,
        brand,
        brand_scale,
        [0.96, 0.98, 1.0, 0.99],
        0,
    );
    let (brand_w, _) = measure_text(ov, brand, brand_scale);
    draw_text_fitted(
        ov,
        layout.x + layout.pad + brand_w + 10.0 * s,
        title_y + 1.0 * s,
        title_h,
        layout.panel_w * 0.25,
        &format!("v{}", crate::VERSION),
        0.82 * ts,
        [0.54, 0.64, 0.78, 0.92],
        0,
    );

    let (close_x, close_y, close_w, close_h) = layout.close_rect;
    let close_hover =
        ptr.is_some_and(|(mx, my, _, _)| in_rect(mx, my, close_x, close_y, close_w, close_h));
    draw_rect(
        ov,
        close_x,
        close_y,
        close_w,
        close_h,
        if close_hover {
            [0.78, 0.22, 0.24, 0.95]
        } else {
            [0.14, 0.17, 0.24, 0.88]
        },
        5.0 * s,
    );
    draw_text_fitted(
        ov,
        close_x + close_w * 0.5,
        close_y,
        close_h,
        close_w - 4.0 * s,
        "X",
        0.88 * ts,
        [1.0, 1.0, 1.0, 0.96],
        1,
    );

    let layout_hint = if cfg.speedometer_layout == SpeedoLayout::Off {
        "HUD OFF"
    } else {
        "LIVE PREVIEW"
    };
    let hint_col = if cfg.speedometer_layout == SpeedoLayout::Off {
        [0.62, 0.68, 0.78, 0.88]
    } else {
        [0.42, 0.86, 1.0, 0.95]
    };
    draw_text_fitted(
        ov,
        close_x - 12.0 * s,
        title_y,
        title_h,
        layout.panel_w * 0.24,
        layout_hint,
        0.80 * ts,
        hint_col,
        2,
    );

    // Tab strip with active bottom accent bar.
    for (i, &t) in TABS.iter().enumerate() {
        let tx = layout.x + layout.pad + (layout.tab_w + layout.tab_gap) * i as f32;
        let active = t == tab;
        let hovered = ptr.is_some_and(|(mx, my, _, _)| {
            in_rect(mx, my, tx, layout.tab_y, layout.tab_w, layout.tab_h)
        });
        let bg = if active {
            [0.14, 0.30, 0.50, 0.95]
        } else if hovered {
            [0.14, 0.18, 0.26, 0.92]
        } else {
            [0.09, 0.11, 0.16, 0.85]
        };
        let fg = if active {
            [1.0, 1.0, 1.0, 1.0]
        } else if hovered {
            [0.92, 0.96, 1.0, 0.98]
        } else {
            [0.62, 0.70, 0.80, 0.90]
        };
        draw_rect(
            ov,
            tx,
            layout.tab_y,
            layout.tab_w,
            layout.tab_h,
            bg,
            5.0 * s,
        );
        if active {
            draw_rect(
                ov,
                tx + 6.0 * s,
                layout.tab_y + layout.tab_h - 2.5 * s,
                layout.tab_w - 12.0 * s,
                2.5 * s,
                [0.36, 0.82, 1.0, 1.0],
                1.2 * s,
            );
        }
        draw_text_fitted(
            ov,
            tx + layout.tab_w * 0.5,
            layout.tab_y,
            layout.tab_h - if active { 2.0 * s } else { 0.0 },
            layout.tab_w - 8.0 * s,
            t.label(),
            0.84 * ts,
            fg,
            1,
        );
    }

    // Subtle divider under tab bar.
    draw_rect(
        ov,
        layout.x + layout.pad,
        layout.y + layout.header_h - 1.0 * s,
        layout.panel_w - layout.pad * 2.0,
        1.0 * s,
        [0.20, 0.28, 0.38, 0.55],
        0.0,
    );

    // Rows (section headers + selectable items).
    for &(idx, ry, rh) in &layout.visible {
        let Some(row) = rows.get(idx) else {
            break;
        };
        if row.is_header {
            let hdr_scale = 0.76 * ts;
            let hdr_x = layout.row_x + 4.0 * s;
            let hdr_col = [0.46, 0.76, 0.98, 0.92];
            draw_text_fitted(
                ov,
                hdr_x,
                ry + 4.0 * s,
                rh - 4.0 * s,
                layout.row_w * 0.7,
                &row.label,
                hdr_scale,
                hdr_col,
                0,
            );
            let (tw, _) = measure_text(ov, &row.label, hdr_scale);
            let rule_x = hdr_x + tw + 10.0 * s;
            let rule_w = (layout.row_x + layout.row_w - 4.0 * s) - rule_x;
            if rule_w > 12.0 * s {
                draw_rect(
                    ov,
                    rule_x,
                    ry + 4.0 * s + (rh - 4.0 * s) * 0.5,
                    rule_w,
                    1.0 * s,
                    [0.24, 0.36, 0.50, 0.45],
                    0.0,
                );
            }
            continue;
        }

        let is_sel = idx == selected;
        let box_h = rh - 2.0 * s;
        if is_sel {
            draw_rect(
                ov,
                layout.row_x,
                ry,
                layout.row_w,
                box_h,
                [0.14, 0.30, 0.50, 0.86],
                5.0 * s,
            );
            draw_rect(
                ov,
                layout.row_x,
                ry + 3.0 * s,
                3.0 * s,
                box_h - 6.0 * s,
                [0.36, 0.82, 1.0, 1.0],
                1.5 * s,
            );
            draw_outline(
                ov,
                layout.row_x,
                ry,
                layout.row_w,
                box_h,
                [0.38, 0.74, 0.98, 0.65],
                5.0 * s,
                1.0 * s,
            );
        }

        let lbl_col = if is_sel {
            [1.0, 1.0, 1.0, 1.0]
        } else if row.highlight {
            [0.52, 0.92, 1.0, 0.96]
        } else {
            dim_rgba([0.86, 0.90, 0.96, 0.97], row.dimmed)
        };
        let label_x = layout.row_x + 12.0 * s;
        let label_max_w = if row.bar.is_some() {
            (layout.slider_x - label_x - 10.0 * s).max(40.0 * s)
        } else {
            layout.row_w * 0.54
        };
        draw_text_fitted(
            ov,
            label_x,
            ry,
            box_h,
            label_max_w,
            &row.label,
            0.94 * ts,
            lbl_col,
            0,
        );

        let val_right = layout.row_x + layout.row_w - 12.0 * s;
        if let Some([r, g, b]) = row.swatch {
            let sw = 18.0 * s;
            let sx = val_right - sw;
            let sy = ry + (box_h - sw) * 0.5;
            draw_rect(
                ov,
                sx,
                sy,
                sw,
                sw,
                [
                    f32::from(r) / 255.0,
                    f32::from(g) / 255.0,
                    f32::from(b) / 255.0,
                    1.0,
                ],
                3.0 * s,
            );
            draw_outline(ov, sx, sy, sw, sw, [1.0, 1.0, 1.0, 0.78], 3.0 * s, 1.0 * s);
            draw_text_fitted(
                ov,
                sx - 8.0 * s,
                ry,
                box_h,
                layout.row_w * 0.36,
                &row.value,
                0.88 * ts,
                [0.95, 0.97, 1.0, 0.98],
                2,
            );
        } else {
            let val_max_w = if row.bar.is_some() {
                (val_right - (layout.slider_x + layout.slider_w + 10.0 * s)).max(40.0 * s)
            } else {
                layout.row_w * 0.42
            };
            let val_col = dim_rgba(row.tone.color(is_sel), row.dimmed && !is_sel);
            draw_text_fitted(
                ov,
                val_right,
                ry,
                box_h,
                val_max_w,
                &row.value,
                0.92 * ts,
                val_col,
                2,
            );
        }

        if let Some((frac, col)) = row.bar {
            let bh = 6.0 * s;
            let by = ry + (box_h - bh) * 0.5;
            let fill_col = dim_rgba(col, row.dimmed && !is_sel);
            draw_rect(
                ov,
                layout.slider_x,
                by,
                layout.slider_w,
                bh,
                [0.15, 0.18, 0.25, 0.95],
                3.0 * s,
            );
            let f = frac.clamp(0.0, 1.0);
            if f > 0.005 {
                draw_rect(
                    ov,
                    layout.slider_x,
                    by,
                    layout.slider_w * f,
                    bh,
                    fill_col,
                    3.0 * s,
                );
            }
            let kw = 8.0 * s;
            let kh = bh + 6.0 * s;
            let kx = (layout.slider_x + layout.slider_w * f - kw * 0.5)
                .clamp(layout.slider_x, layout.slider_x + layout.slider_w - kw);
            draw_rect(
                ov,
                kx,
                by - 3.0 * s,
                kw,
                kh,
                dim_rgba([0.96, 0.98, 1.0, 0.98], row.dimmed && !is_sel),
                4.0 * s,
            );
        }
    }

    // Scrollbar when tab has more content than fits in the list viewport.
    if layout.needs_scroll && layout.max_scroll > 0 {
        let track_x = layout.x + layout.panel_w - layout.pad - 4.0 * s;
        let track_y = layout.list_y;
        let track_h = (layout.list_h - 10.0 * s).max(20.0 * s);
        draw_rect(
            ov,
            track_x,
            track_y,
            4.0 * s,
            track_h,
            [0.14, 0.17, 0.24, 0.85],
            2.0 * s,
        );
        let vis_frac = (layout.visible.len() as f32 / entries.len().max(1) as f32).clamp(0.12, 1.0);
        let thumb_h = (track_h * vis_frac).max(20.0 * s);
        let scroll_frac =
            (scroll.min(layout.max_scroll) as f32 / layout.max_scroll as f32).clamp(0.0, 1.0);
        let thumb_y = track_y + (track_h - thumb_h) * scroll_frac;
        draw_rect(
            ov,
            track_x,
            thumb_y,
            4.0 * s,
            thumb_h,
            [0.38, 0.78, 1.0, 0.92],
            2.0 * s,
        );
    }

    // Clickable color swatch strip on COLORS tab.
    if tab == Tab::Colors {
        let strip_top = layout.list_y + layout.list_h;
        let label_text = hover_swatch
            .or(active_swatch_idx)
            .map(|i| format!("QUICK PALETTE  -  {}", COLOR_PRESETS[i].name))
            .unwrap_or_else(|| "QUICK PALETTE".to_owned());
        draw_text_fitted(
            ov,
            layout.x + layout.pad + 2.0 * s,
            strip_top,
            14.0 * s,
            layout.panel_w - layout.pad * 2.0,
            &label_text,
            0.70 * ts,
            [0.54, 0.72, 0.90, 0.90],
            0,
        );
        let py = strip_top + 16.0 * s;
        let strip_w = layout.panel_w - layout.pad * 2.0;
        let n = COLOR_PRESETS.len();
        let gap = 3.0 * s;
        let sw = (strip_w - gap * (n as f32 - 1.0)) / n as f32;
        let sh = 20.0 * s;
        for (i, preset) in COLOR_PRESETS.iter().enumerate() {
            let sx = layout.x + layout.pad + (sw + gap) * i as f32;
            let col = match preset.rgb {
                Some([r, g, b]) => [
                    f32::from(r) / 255.0,
                    f32::from(g) / 255.0,
                    f32::from(b) / 255.0,
                    1.0,
                ],
                None => [0.22, 0.26, 0.34, 0.95],
            };
            draw_rect(ov, sx, py, sw, sh, col, 3.0 * s);
            if active_swatch_idx == Some(i) || hover_swatch == Some(i) {
                draw_outline(
                    ov,
                    sx - 1.0 * s,
                    py - 1.0 * s,
                    sw + 2.0 * s,
                    sh + 2.0 * s,
                    [1.0, 1.0, 1.0, 1.0],
                    3.0 * s,
                    1.5 * s,
                );
            }
        }
    }

    // Footer: contextual description for the highlighted item + compact navigation hint.
    let fy = layout.y + layout.panel_h - layout.footer_h;
    draw_rect(
        ov,
        layout.x + layout.pad,
        fy,
        layout.panel_w - layout.pad * 2.0,
        1.0 * s,
        [0.22, 0.30, 0.42, 0.58],
        0.0,
    );
    let selected_desc = entries
        .get(selected)
        .and_then(|e| e.item())
        .map(item_description)
        .unwrap_or("Mouse: Click & Drag  |  WASD / Arrows: Nav  |  Q/E or LB/RB: Tabs");
    let footer_max_w = layout.panel_w - layout.pad * 2.0;
    draw_text_fitted(
        ov,
        layout.x + layout.pad,
        fy + 5.0 * s,
        18.0 * s,
        footer_max_w,
        selected_desc,
        0.74 * ts,
        [0.82, 0.90, 0.98, 0.96],
        0,
    );
    let menu_key_label = config::key::name(cfg.menu_key).to_ascii_uppercase();
    let hint2 = if tab == Tab::Mirrors {
        "Note: Crisp mirror reflections need full-resolution reflections.  |  Q/E or LB/RB: Tabs"
            .to_owned()
    } else if binding.is_some() {
        "Esc: Set OFF  |  View / Back / Select: Cancel".to_owned()
    } else {
        format!(
            "WASD / Mouse: Adjust  |  Q/E or LB/RB: Tabs  |  Esc / B / {menu_key_label} / [X]: Close"
        )
    };
    draw_text_fitted(
        ov,
        layout.x + layout.pad,
        fy + 24.0 * s,
        18.0 * s,
        footer_max_w,
        &hint2,
        0.70 * ts,
        if tab == Tab::Mirrors {
            [1.0, 0.80, 0.36, 0.95]
        } else {
            [0.56, 0.66, 0.78, 0.88]
        },
        0,
    );

    // On Windows where the game hides the OS cursor, draw a resolution-scaled pointer dot.
    #[cfg(windows)]
    if let Some((mx, my, _, _)) = ptr {
        let r_out = 5.0 * s;
        let r_in = 3.5 * s;
        draw_rect(
            ov,
            mx - r_out,
            my - r_out,
            r_out * 2.0,
            r_out * 2.0,
            [0.05, 0.06, 0.09, 0.95],
            r_out,
        );
        draw_rect(
            ov,
            mx - r_in,
            my - r_in,
            r_in * 2.0,
            r_in * 2.0,
            [1.0, 1.0, 1.0, 0.98],
            r_in,
        );
    }
}

fn wheel_bind_label(target: WheelBindTarget) -> &'static str {
    use WheelBindTarget::*;
    match target {
        AxisSteer => "Steering Axis",
        AxisGas => "Gas Pedal Axis",
        AxisBrake => "Brake Pedal Axis",
        AxisClutch => "Clutch Pedal Axis",
        AxisHandbrake => "Handbrake Axis",
        BtnPaddleUp => "Paddle Shift Up",
        BtnPaddleDown => "Paddle Shift Down",
        BtnHandbrake => "Handbrake Button",
        BtnSignalLeft => "Left Turn Signal",
        BtnSignalRight => "Right Turn Signal",
        BtnHazards => "Hazard Lights",
        BtnCruise => "Cruise Control",
        BtnHorn => "Horn",
        BtnLookBack => "Look Back",
        ShifterR => "H-Shifter Reverse (R)",
        Shifter1 => "H-Shifter Gear 1",
        Shifter2 => "H-Shifter Gear 2",
        Shifter3 => "H-Shifter Gear 3",
        Shifter4 => "H-Shifter Gear 4",
        Shifter5 => "H-Shifter Gear 5",
        Shifter6 => "H-Shifter Gear 6",
    }
}

fn wheel_axis_slot(w: &mut WheelConfig, target: WheelBindTarget) -> Option<&mut i8> {
    use WheelBindTarget::*;
    Some(match target {
        AxisSteer => &mut w.axis_steer,
        AxisGas => &mut w.axis_gas,
        AxisBrake => &mut w.axis_brake,
        AxisClutch => &mut w.axis_clutch,
        AxisHandbrake => &mut w.axis_handbrake,
        _ => return None,
    })
}

fn wheel_btn_slot(w: &mut WheelConfig, target: WheelBindTarget) -> Option<&mut u8> {
    use WheelBindTarget::*;
    Some(match target {
        BtnPaddleUp => &mut w.btn_paddle_up,
        BtnPaddleDown => &mut w.btn_paddle_down,
        BtnHandbrake => &mut w.btn_handbrake,
        BtnSignalLeft => &mut w.btn_signal_left,
        BtnSignalRight => &mut w.btn_signal_right,
        BtnHazards => &mut w.btn_hazards,
        BtnCruise => &mut w.btn_cruise,
        BtnHorn => &mut w.btn_horn,
        BtnLookBack => &mut w.btn_look_back,
        ShifterR => &mut w.shifter_btns[0],
        Shifter1 => &mut w.shifter_btns[1],
        Shifter2 => &mut w.shifter_btns[2],
        Shifter3 => &mut w.shifter_btns[3],
        Shifter4 => &mut w.shifter_btns[4],
        Shifter5 => &mut w.shifter_btns[5],
        Shifter6 => &mut w.shifter_btns[6],
        _ => return None,
    })
}

fn format_wheel_bind(w: &WheelConfig, target: WheelBindTarget) -> String {
    let mut copy = *w;
    if let Some(a) = wheel_axis_slot(&mut copy, target) {
        if *a < 0 {
            "< OFF >".to_owned()
        } else {
            format!("< {} >", wheel::axis_name(*a))
        }
    } else if let Some(b) = wheel_btn_slot(&mut copy, target) {
        if *b == 0 {
            "< OFF >".to_owned()
        } else {
            format!("< Button {} >", *b)
        }
    } else {
        "< OFF >".to_owned()
    }
}

fn step_wheel_bind(w: &mut WheelConfig, target: WheelBindTarget, dir: i32) {
    if let Some(a) = wheel_axis_slot(w, target) {
        let cur = i32::from(*a);
        let next = ((cur + 1 + dir).rem_euclid(9)) - 1;
        *a = next as i8;
    } else if let Some(b) = wheel_btn_slot(w, target) {
        let next = (i32::from(*b) + dir).rem_euclid(33);
        *b = next as u8;
    }
}

fn apply_captured_wheel_bind(w: &mut WheelConfig, target: WheelBindTarget, cap: CapturedBind) {
    match cap {
        CapturedBind::Axis(idx) => {
            if let Some(slot) = wheel_axis_slot(w, target) {
                *slot = idx;
            }
        }
        CapturedBind::Button(btn) => {
            if let Some(slot) = wheel_btn_slot(w, target) {
                *slot = btn;
            }
        }
    }
}

fn item_description(id: ItemId) -> &'static str {
    use ItemId::*;
    match id {
        // CAMERA
        FirstPerson => "Adds First Person as the 4th camera view on View / V.",
        FirstPersonDrivingOnly => "Glides into 1P when entering a vehicle and back to 3P on foot.",
        VehicleEntryForward => "Keeps the 1P camera facing forward when climbing into a vehicle.",
        OnFootAds => {
            "In 1P on foot, aim starts down the sights if your last aim ended there. Your own R3 clicks while aiming are what it remembers."
        }
        PhoneFocus => "Keeps the world sharp instead of blurred during 1P phone calls.",
        PerfectFocus => {
            "Sharp world whenever the game pulls focus close (cards, books, phone, speaker calls, close-ups). ALWAYS removes all depth of field."
        }
        BaseExposure => "Base exterior exposure offset (EV) while seated in 1P vehicles.",
        SpeedExposure => "Target exterior exposure (EV) ramped smoothly as speed climbs.",
        DriveCamEnabled => "Hooks 1P driving camera for head physics, speed FOV & seat offsets.",
        DriveCamActive => {
            "Toggle live 1P driving camera sway & head physics (hold V / View in car)."
        }
        CameraMotion => "Overall strength of braking, cornering, bump and shift camera motion.",
        VerticalLook => "Tilts the 1P driving camera to look over hills, crests, dips and jumps.",
        ShiftJolt => "Adds a subtle head nod when upshifting or downshifting.",
        ShiftJoltScale => "Strength multiplier for gear-shift head jolt.",
        SpeedFovBoost => "Widens 1P driving FOV smoothly as vehicle speed rises.",
        SpeedFovMax => "Maximum extra degrees of FOV added at top speed.",
        BrakeFovScale => "How much 1P driving FOV tightens under hard braking.",
        FovEnabled => "Overrides stock gameplay FOV using the four sliders below.",
        FovLodFix => "Compensates LOD distance at high FOV (90+ deg) to keep distant detail sharp.",
        Fov3pFoot => "Horizontal FOV (16:9) on foot in third person (0 = stock).",
        Fov3pVehicle => "Horizontal FOV (16:9) in vehicles in third person (0 = stock).",
        Fov1pFoot => "Horizontal FOV (16:9) on foot in first person (0 = stock).",
        Fov1pVehicle => "Horizontal FOV (16:9) in vehicles in first person (0 = stock).",
        // VEHICLE
        RepairVehicle => "Instantly repairs the current vehicle and refills its tank or battery.",
        ClearWanted => {
            "Full wanted wipe: clears stars, player/vehicle heat, dispatch, and map heat."
        }
        FillFuel => "Refills fuel tank or recharges battery to 100%.",
        HazardLights => "Toggles hazard blinkers on the current vehicle.",
        AllWindows => "Rolls every window down or back up on the current vehicle.",
        RemoveTrackers => {
            "Strips every anti-theft tracker from the current vehicle (no claim, no garage save)."
        }
        RegisterVehicle => {
            "Claims the current vehicle (tracker off, map blip) and saves it to a free garage space."
        }
        AdjustVehicleCamera => {
            "Live 1P seat camera adjust for this model (L-Stick/WASD + LT/RT or Q/E)."
        }
        CameraPositionSource => {
            "Switch this vehicle between its own saved seat position and its class default."
        }
        SeatClassSelect => "Choose which vehicle class the Height & Forward defaults below edit.",
        SeatClassHeight => "Default vertical 1P eye offset for the selected vehicle class.",
        SeatClassForward => "Default forward/back 1P eye offset for the selected vehicle class.",
        ResetAllSeats => "Resets all five vehicle-class default seat offsets back to stock.",
        TrafficDensity => "Live multiplier for moving traffic vehicles (1.0x = stock).",
        ParkedDensity => "Live multiplier for parked vehicles (1.0x = stock).",
        FairRaces => {
            "Removes the race catch-up: opponents behind get no boost, leaders are not held back."
        }
        // MIRRORS
        AimMirrorLeft | AimMirrorRight | AimMirrorRear => {
            "Enter / A / Click to live-aim mirror (L-Stick/WASD aim, R-Stick/Mouse look)."
        }
        DriverVisor | PassengerVisor => "Smoothly flips the sunvisor down or up.",
        VisorAngle => "Adjusts how far down the sunvisor rotates for this vehicle.",
        ResetMirrors => "Resets saved mirror angles and sunvisors for this vehicle.",
        // SHIFTING
        GatedShifting => "Enables gated manual gearbox with dedicated gas/brake and Park (P).",
        ActiveShiftMode => "Switches the current vehicle between MANUAL and AUTO shifting.",
        StartInManual => "Starts every vehicle in Manual mode when you get in.",
        ShiftInputMode => "Choose Gamepad, Keyboard, or Auto (both simultaneously).",
        BrakeToReverse => "Hold brake once stopped to shift into Reverse (like automatic).",
        IdleCreep => "Gentle roll in 1st, 2nd and Reverse when off brakes and clutch.",
        CreepStrength => "Strength of idle creep pull when off throttle.",
        UpshiftThrottleCut => "Briefly cuts throttle on upshifts for crisp rev drops.",
        ThrottleCutTime => "Duration of the upshift throttle cut in milliseconds.",
        ArmedAutoClutch => "Returns LB to the game for drive-by aiming while armed.",
        OverRevGuard => {
            "Blocks dangerous downshifts above this RPM limit (OFF allows money-shifts)."
        }
        EngineWear => "Redlining and bad downshifts wear engine health (clamped at 10%).",
        EngineWearScale => "Multiplier for how quickly engine wear builds up.",
        EngineStall => "Lugging the engine in 2nd gear or higher can stall the car.",
        LaunchControl => "2-step launch control: hold brake/clutch + gas while stopped in 1st.",
        ExhaustPops => "Triggers exhaust crackles & pops on lift-off, upshifts, and 2-step.",
        JakeBrake => "Diesel/engine compression brake when coasting off gas + exhaust rumble.",
        JakeBrakeStrength => "Deceleration strength multiplier for the Jake Brake.",
        KbSoftThrottle => "Single W hold caps gas for smooth cruising; double-tap W gives 100%.",
        KbSoftThrottleCap => "Throttle cap used when holding W once with KB Soft Throttle on.",
        PadSoftThrottle => {
            "Smooth Curve eases the low end. Soft Cap limits partial pulls; pulling RT to the end gives 100%."
        }
        PadSoftThrottleCap => {
            "Throttle limit for partial RT pulls in Soft Cap mode. A firm pull to the end (or a double-pull) gives 100%."
        }
        AssistAbs => "Physics-rate per-wheel ABS: releases locked wheels & flashes ABS badge.",
        AssistTcs => {
            "Physics-rate traction control: cuts throttle or brakes spinning driven wheels."
        }
        AssistEsp => "Stability control: counter-brakes corners on oversteer/understeer.",
        AssistLsd => {
            "Viscous limited-slip diff: shifts drive torque from spinning to gripping wheel."
        }
        AssistAwd => "Adaptive AWD: shifts torque between front & rear axles on slip or slide.",
        PhysicsThrottleHook => {
            "Runs launch control & TCS throttle cuts directly inside physics substeps."
        }
        // WHEEL
        WheelStatusRow => {
            "Shows detected wheel, FFB/LUT, live surface, tyre temp, and pedal readings."
        }
        WheelEnabled => "Enables cross-platform steering wheel, pedals, H-shifter, and FFB.",
        WheelSteerDirect => "1:1 direct road-wheel steering hook (bypasses pad curve & assist).",
        WheelCabinAnim => "Turns the in-car steering wheel degree-for-degree with your wheel.",
        WheelRangeDeg => "Your wheel's physical lock-to-lock degrees (e.g. 900 deg for G29/T300).",
        WheelSoftLockCar => "Optional FFB endstop wall for cars (OFF = full wheel rotation).",
        WheelSoftLockBike => "Optional FFB endstop wall for motorcycles (default 180 deg).",
        WheelSteerLinearity => "1.00 = linear steering; >1.0 softens center, <1.0 sharpens center.",
        WheelSteerDeadzone => "Small center deadzone to prevent wobble on loose wheels.",
        WheelPedalDeadzone => "Low-end pedal deadzone to eliminate resting sensor noise.",
        WheelGearModeRow => "Choose Automatic, Paddle Shifters (Sequential), or H-Shifter gates.",
        WheelRequireClutch => {
            "Require pressing clutch past bite point before H-shifter gates engage."
        }
        WheelClutchThreshold => "How far the clutch pedal must be pressed to disengage drive.",
        WheelFfbEnabled => {
            "Enables Force Feedback effects (Linux evdev EV_FF / Windows DirectInput8)."
        }
        WheelFfbModelRow => {
            "Real Tyre (ikt): live GTA VI tyre slip/force/load; Classic Road: synthetic caster."
        }
        WheelFfbInvert => "Flip this if your wheel pulls away from center instead of centering.",
        WheelFfbGain => "Master Force Feedback motor strength ceiling.",
        WheelFfbSpring => "Self-aligning torque, pneumatic trail, slide & understeer rack feel.",
        WheelFfbDamper => {
            "Speed-progressive steering weight, parking scrub, and engine-off weight."
        }
        WheelFfbWobbleDamper => "Speed-scaled viscous damper that stops hands-off highway weave.",
        WheelFfbRoad => {
            "FL/FR kerb kicks, per-surface rumble (gravel/dirt/sand/kerb), flat-tyre wobble."
        }
        WheelFfbEngine => {
            "Engine RPM vibration, gear-shift kick, ABS pulse, and jump landing thump."
        }
        WheelFfbImpact => "Directional steering jolts from crashes and curb strikes.",
        SimHubUdpRow => {
            "Streams 70-float Codemasters UDP telemetry to SimHub dashboards & shakers."
        }
        WheelInvertSteer | WheelInvertGas | WheelInvertBrake | WheelInvertClutch
        | WheelInvertHandbrake => "Flips axis direction if the pedal reads 100% when untouched.",
        WheelBind(t) if t.is_axis() => {
            "Enter / Click: move wheel or pedal to bind  |  Left/Right: cycle axes."
        }
        WheelBind(_) => "Enter / Click: press wheel button or H-shifter gate  |  Left/Right: step.",
        ResetWheel => "Resets all wheel axes, buttons, H-shifter gates, and FFB to defaults.",
        // HUD
        SpeedoLayout => {
            "The speedometer style. Cycle through them all, or set one for each type of vehicle on the STYLES tab."
        }
        EditScope => {
            "All Cars changes every car. This Car keeps the changes below that suit one car (assists, exhaust, shifting, FOV, lamps) for the car you are in; the rest stays global. Resets when the menu closes."
        }
        ResetCarSettings => "Clears this car's own settings so it follows All Cars again.",
        SpeedoLayoutVehicle => {
            "Gives the vehicle you are in its own style, remembered by model. Default uses the style for its type, or the main one."
        }
        ResetVehicleLayouts => "Clears every vehicle's own style.",
        SpeedoLayoutBike => {
            "The style used on motorcycles. Default keeps the main style; Sport TFT and Retro Clocks are made for bikes."
        }
        SpeedoLayoutBoat => "The style used on boats. Default keeps the main style.",
        SpeedoLayoutAir => {
            "The style used in planes and helicopters. Default keeps the main style."
        }
        SpeedoUnits => "Speed & odometer display units (MPH, KMH, or OFF).",
        SpeedoBoatKnots => {
            "Displays speed in knots (KTS) and odometer in nautical miles (NM) when on boats."
        }
        SpeedoStrip => {
            "Every light under the speedometer: turn signals, driving aids (ABS, TCS, ESP), cruise, launch and the lamps below. Off hides them all."
        }
        SpeedoLamps => {
            "Shows headlights, boat underglow/anchor, check engine, wheel slip & landing gear lamps."
        }
        SpeedoBoost => {
            "Round turbo gauge beside the dial speedometers, read from the engine. Turbo cars only."
        }
        SpeedoBoostAll => {
            "Shows the boost gauge in every car, not only those the game gives a turbo."
        }
        SpeedoPopupAvoid => {
            "Moves or hides the speedometer for phone cards, prompts, races, and hidden HUD."
        }
        SpeedoScale => "Size multiplier for the speedometer overlay.",
        SpeedoOpacity => "Transparency of the speedometer overlay.",
        SpeedoPosX => {
            "Where the speedometer sits across the screen. 0 is the left edge, 100 the right."
        }
        SpeedoPosY => {
            "Where the speedometer sits down the screen. 0 is the top edge, 100 the bottom."
        }
        SpeedoDemo => {
            "Shows a live preview speedometer on foot while tuning size, opacity, and colors."
        }
        Odometer => "Shows a rolling mileage counter on the speedometer.",
        OdometerCounts => "Track one total across all vehicles, or each vehicle's own mileage.",
        OdometerRealism => {
            "Gives each new vehicle realistic starting mileage based on class and wear."
        }
        MinimapZoomDriving => {
            "Minimap zoom while driving (lower = zoomed out wider, 1.00x = stock)."
        }
        MinimapZoomOnFoot => "Minimap zoom on foot (lower = zoomed out wider, 1.00x = stock).",
        HdrPaperWhite => "Windows HDR overlay brightness in nits (default 250 nits).",
        GpsRouteHud => {
            "Shows next turn arrow, distance to turn, and distance remaining above the speedometer."
        }
        GpsRouteWorld => {
            "Draws 3D race chevrons at upcoming turns and a tall pin at the GPS destination."
        }
        GpsPreset => "x3GPS waypoint routing preset: Stock (Off), Smart, Shortest, or Legal.",
        GpsBestSide => {
            "Tests nearby road points around your pin to avoid wrong-carriageway detours."
        }
        GpsIgnoreOneWay => "Allows waypoint routes to go against one-way streets while driving.",
        GpsShortestDistance => "Plans waypoint routes by distance (metres) instead of travel time.",
        GpsAvoidHighways => {
            "Keeps waypoint routes off highways (Off, Bikes & Scooters, or Always)."
        }
        ResetHud => "Resets speedometer, odometer, minimap zoom, and HDR defaults.",
        ResetGps => "Resets GPS display, 3D world arrows, and x3GPS routing defaults.",
        // COLORS
        ColorTheme => {
            "Left/Right: load a whole set of colors (replaces all 10 below)  |  Custom = your own."
        }
        ColorZone(zone) => match zone {
            self::ColorZone::Low => {
                "Low RPM: ticks, bar and numbers  |  Left/Right: presets  |  Enter: RGB sliders."
            }
            self::ColorZone::Mid => {
                "Mid RPM, just before the redline  |  Left/Right: presets  |  Enter: RGB sliders."
            }
            self::ColorZone::Redline => {
                "Redline bands, ticks and warnings  |  Left/Right: presets  |  Enter: RGB sliders."
            }
            self::ColorZone::Needle => {
                "Needles, and the big speed on Sport TFT and Truck / Bus  |  Left/Right: presets  |  Enter: RGB."
            }
            self::ColorZone::Gear => {
                "The gear letter and its box  |  Left/Right: presets  |  Enter: RGB sliders."
            }
            self::ColorZone::Nos => {
                "The nitrous bar and icon  |  Left/Right: presets  |  Enter: RGB sliders."
            }
            self::ColorZone::Fuel => {
                "The fuel or charge bar and icon  |  Left/Right: presets  |  Enter: RGB sliders."
            }
            self::ColorZone::Panel => {
                "Face and background of Sport TFT, Retro Clocks, Truck / Bus  |  Left/Right: presets  |  Enter: RGB."
            }
            self::ColorZone::Trim => {
                "Bezels and borders of Sport TFT, Retro Clocks, Truck / Bus  |  Left/Right: presets  |  Enter: RGB."
            }
            self::ColorZone::Text => {
                "Scale numbers, the unit and AUTO on every style  |  Left/Right: presets  |  Enter: RGB."
            }
        },
        ColorRgb(_, _) => "Drag slider or Left/Right to fine-tune this RGB channel (0 - 255).",
        ResetColors => "Resets all 10 speedometer color zones back to default.",
        // CONTROLS
        Bind(t) if t.is_pad() => {
            "Enter / A: press new gamepad button  |  Left/Right: cycle choices."
        }
        Bind(_) => "Enter / Click: press any key to bind  |  Esc clears to OFF.",
        ResetControls => "Resets all keyboard and gamepad bindings to defaults.",
    }
}

fn draw_aim_hud(ov: &Overlay, target: AimMirror, live: &crate::mirrors::LiveStatus) {
    let (yaw, pitch) = target.angles(live.adjust);
    let help = if live.folded[target.bone_kind() as usize] {
        "This mirror is folded. Start the engine and wait for it to open."
    } else {
        "L-Stick / WASD: Aim   |   R-Stick / Mouse: Look   |   Y / R: Left<->Right"
    };
    draw_adjust_pill(
        ov,
        ((yaw + 35.0) / 70.0, (pitch + 25.0) / 50.0),
        &format!("AIMING {}", target.label()),
        &format!("Yaw {yaw:+5.1} deg   Pitch {pitch:+5.1} deg"),
        [
            help,
            "LB/RB or Q/E: Cycle All   |   X / Backspace: Reset   |   A/B/Enter: Save",
        ],
    );
}

fn draw_camera_hud(ov: &Overlay, eye: EyeOffset) {
    let dc = drivecam::config_snapshot();
    let help = if dc.enabled {
        "L-Stick / WASD: Move   |   R-Stick / Mouse: Look   |   LT/RT or Q/E: Back / Forward"
    } else {
        "Turn on DriveCam Enabled in the CAMERA tab to see camera changes"
    };
    let cm = |v: f32| v * 100.0;
    draw_adjust_pill(
        ov,
        ((eye.side + 0.25) / 0.50, (0.25 - eye.up) / 0.50),
        "CAMERA POSITION",
        &format!(
            "Side {:+.1}   Up {:+.1}   Fwd {:+.1} cm",
            cm(eye.side),
            cm(eye.up),
            cm(eye.fwd)
        ),
        [
            help,
            "D-Pad: Fine Step   |   X / Backspace: Reset   |   A/B/Enter: Save",
        ],
    );
}

/// Bottom-center pill of the live adjust mode. `dot` is the marker position, `0.0..=1.0` from the
/// left and top of the crosshair box.
fn draw_adjust_pill(ov: &Overlay, dot: (f32, f32), title: &str, values: &str, help: [&str; 2]) {
    let s = ui_scale(ov);
    let ts = text_unit_scale(ov, s);
    let w = (680.0 * s).min(ov.width - 32.0 * s);
    let h = 86.0 * s;
    let x = (ov.width - w) * 0.5;
    let y = ov.height - h - 26.0 * s;
    let pad = 16.0 * s;

    draw_rect(ov, x, y, w, h, [0.055, 0.068, 0.095, 0.90], 10.0 * s);
    draw_outline(ov, x, y, w, h, [0.34, 0.78, 1.0, 0.85], 10.0 * s, 1.5 * s);

    // Compact 2D crosshair pad on the right side of the pill.
    let box_w = 58.0 * s;
    let box_h = 44.0 * s;
    let bx = x + w - pad - box_w;
    let by = y + (h - box_h) * 0.5;
    draw_rect(ov, bx, by, box_w, box_h, [0.10, 0.14, 0.21, 0.95], 5.0 * s);
    draw_outline(
        ov,
        bx,
        by,
        box_w,
        box_h,
        [0.35, 0.45, 0.58, 0.75],
        5.0 * s,
        1.0 * s,
    );
    draw_rect(
        ov,
        bx + 3.0 * s,
        by + box_h * 0.5,
        box_w - 6.0 * s,
        1.0 * s,
        [0.35, 0.45, 0.58, 0.45],
        0.0,
    );
    draw_rect(
        ov,
        bx + box_w * 0.5,
        by + 3.0 * s,
        1.0 * s,
        box_h - 6.0 * s,
        [0.35, 0.45, 0.58, 0.45],
        0.0,
    );
    let nx = dot.0.clamp(0.0, 1.0);
    let ny = dot.1.clamp(0.0, 1.0);
    let dot_r = 4.0 * s;
    let dx = bx + 4.0 * s + nx * (box_w - 8.0 * s) - dot_r;
    let dy = by + 4.0 * s + ny * (box_h - 8.0 * s) - dot_r;
    draw_rect(
        ov,
        dx,
        dy,
        dot_r * 2.0,
        dot_r * 2.0,
        [0.35, 0.90, 1.0, 1.0],
        dot_r,
    );

    let text_area_w = (bx - 16.0 * s) - (x + pad);
    // Top row: what is being adjusted + live values.
    draw_text_fitted(
        ov,
        x + pad,
        y + 10.0 * s,
        22.0 * s,
        text_area_w * 0.48,
        title,
        0.96 * ts,
        [0.35, 0.88, 1.0, 1.0],
        0,
    );
    draw_text_fitted(
        ov,
        bx - 16.0 * s,
        y + 10.0 * s,
        22.0 * s,
        text_area_w * 0.50,
        values,
        0.92 * ts,
        [1.0, 0.88, 0.45, 1.0],
        2,
    );

    // Bottom rows: concise live controls.
    draw_text_fitted(
        ov,
        x + pad,
        y + 39.0 * s,
        18.0 * s,
        text_area_w,
        help[0],
        0.74 * ts,
        [0.82, 0.88, 0.96, 0.95],
        0,
    );
    draw_text_fitted(
        ov,
        x + pad,
        y + 58.0 * s,
        18.0 * s,
        text_area_w,
        help[1],
        0.70 * ts,
        [0.64, 0.74, 0.86, 0.92],
        0,
    );
}

#[cfg(test)]
pub(crate) static TEST_OVERLAY_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::{THEMES, next_theme, theme_name};
    use crate::dial::Colors as TestColors;

    #[test]
    fn every_theme_is_told_apart_and_the_cycle_goes_round() {
        for (i, a) in THEMES.iter().enumerate() {
            for b in &THEMES[i + 1..] {
                assert_ne!(a.colors(), b.colors(), "{} and {} match", a.name, b.name);
            }
            assert_eq!(theme_name(a.colors()), a.name);
        }
        let mut at = THEMES[0].colors();
        for _ in 0..THEMES.len() {
            at = next_theme(at, 1);
        }
        assert_eq!(at, THEMES[0].colors());
        assert_eq!(
            next_theme(THEMES[0].colors(), -1),
            THEMES[THEMES.len() - 1].colors()
        );
    }

    #[test]
    fn colours_that_match_no_theme_are_custom_and_leave_to_the_first_or_last_theme() {
        let custom = TestColors {
            low: Some([1, 2, 3]),
            ..TestColors::default()
        };
        assert_eq!(theme_name(custom), "Custom");
        assert_eq!(next_theme(custom, 1), THEMES[0].colors());
        assert_eq!(next_theme(custom, -1), THEMES[THEMES.len() - 1].colors());
        assert_eq!(THEMES[0].colors(), TestColors::default());
    }

    use super::*;

    #[test]
    fn color_preset_cycling_wraps_cleanly() {
        assert_eq!(cycle_preset(None, 1), COLOR_PRESETS[1].rgb);
        assert_eq!(
            cycle_preset(None, -1),
            COLOR_PRESETS[COLOR_PRESETS.len() - 1].rgb
        );
        assert_eq!(cycle_preset(COLOR_PRESETS[1].rgb, -1), None);
    }

    #[test]
    fn fov_adjust_steps_and_wraps_to_default() {
        assert_eq!(adjust_fov(0.0, 1), 80.0);
        assert_eq!(adjust_fov(90.0, 1), 91.0);
        assert_eq!(adjust_fov(60.0, -1), 0.0);
        assert_eq!(adjust_fov(130.0, 1), 0.0);
    }

    #[test]
    fn bindable_vk_rejects_mouse_buttons_and_modifiers() {
        for vk in [
            0x00, 0x01, 0x02, 0x04, 0x05, 0x06, 0x08, 0x0D, 0x10, 0x11, 0x12, 0x1B, 0x20, 0x2E,
        ] {
            assert!(!is_bindable_vk(vk), "vk {vk:#x} must not be bindable");
        }
        for vk in [
            0x75,
            0x77,
            b'R',
            b'0',
            0x60,
            0x6A,
            0x6B,
            0x6D,
            0x6E,
            0x6F,
            0xBA,
            config::key::INSERT,
            config::key::HOME,
            config::key::BACKTICK,
        ] {
            assert!(is_bindable_vk(vk), "vk {vk:#x} should be bindable");
        }
    }

    #[test]
    fn every_numpad_key_can_be_bound_to_any_keyboard_hotkey() {
        let _guard = TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let saved = config::snapshot();
        let vks: Vec<u8> = (0x60..=0x6F).filter(|&vk| vk != 0x6C).collect();
        for target in BindTarget::ALL.into_iter().filter(|t| !t.is_pad()) {
            for &vk in &vks {
                if config::key::parse(&config::key::name(vk)) != Some(vk) {
                    continue;
                }
                let now = Instant::now();
                OPEN.store(true, Relaxed);
                {
                    let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
                    st.reset_inputs();
                    st.binding = Some(target);
                    st.bind_wait_kb_release = false;
                }
                config::update_live(|c| target.set(c, 0), false);
                let _ = filter_keyboard(&[vk], false, now);
                let got = {
                    let mut value = 0;
                    config::update_live(
                        |c| {
                            value = target.get(c);
                        },
                        false,
                    );
                    value
                };
                assert_eq!(
                    got,
                    u32::from(vk),
                    "{target:?} did not take numpad key {vk:#x}"
                );
                let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
                st.reset_inputs();
                drop(st);
                OPEN.store(false, Relaxed);
            }
        }
        config::update_live(|c| *c = saved, false);
    }

    #[test]
    fn cross_device_aim_and_bind_wait_flags_do_not_race() {
        let _guard = TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();

        OPEN.store(true, Relaxed);
        AIM_MODE.store(AIM_MIRROR, Relaxed);
        {
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            st.reset_inputs();
            st.aim = Some(AimTarget::Mirror(AimMirror::Left));
            st.aim_wait_kb_release = true;
            st.aim_wait_pad_release = true;
            st.aim_last_kb = Some(now);
            st.aim_last_pad = Some(now);
        }

        let (_, lx, ly) = filter_pad(0, 0.5, -0.5, (0.0, 0.0), now + Duration::from_millis(16));
        assert_eq!((lx, ly), (0.0, 0.0));
        assert!(is_aiming_mirror());

        let (open, _) = filter_keyboard(&[VK_RETURN], false, now + Duration::from_millis(16));
        assert!(open);
        assert!(is_aiming_mirror());

        let _ = filter_keyboard(&[], false, now + Duration::from_millis(32));
        assert!(is_aiming_mirror());
        let _ = filter_keyboard(&[VK_RETURN], false, now + Duration::from_millis(48));
        assert!(!is_aiming_mirror());

        {
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            st.reset_inputs();
            st.binding = Some(BindTarget::RepairPad);
            st.bind_wait_pad_release = true;
            st.bind_wait_kb_release = false;
        }
        let _ = filter_keyboard(&[], false, now + Duration::from_millis(64));
        let (_, lx2, ly2) = filter_pad(
            pad::A,
            0.8,
            0.8,
            (0.0, 0.0),
            now + Duration::from_millis(80),
        );
        assert_eq!((lx2, ly2), (0.0, 0.0));
        {
            let st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(st.binding, Some(BindTarget::RepairPad));
            assert!(st.bind_wait_pad_release);
        }

        OPEN.store(true, Relaxed);
        AIM_MODE.store(AIM_MIRROR, Relaxed);
        {
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            st.reset_inputs();
            st.aim = Some(AimTarget::Mirror(AimMirror::Left));
            st.aim_wait_kb_release = false;
            st.aim_wait_pad_release = false;
            st.aim_last_pad = Some(now);
        }
        let aim_out = crate::manual_gearbox::filter_pad(
            pad::A,
            0.9,
            0.8,
            0.7,
            -0.6,
            0.42,
            -0.33,
            now + Duration::from_millis(96),
        );
        assert_eq!(aim_out.left_trigger, 0.0);
        assert_eq!(aim_out.right_trigger, 0.0);
        assert_eq!((aim_out.left_x, aim_out.left_y), (0.0, 0.0));
        OPEN.store(true, Relaxed);
        AIM_MODE.store(AIM_MIRROR, Relaxed);
        {
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            st.reset_inputs();
            st.aim = Some(AimTarget::Mirror(AimMirror::Left));
            st.aim_last_pad = Some(now);
        }
        let aim_look = crate::manual_gearbox::filter_pad(
            0,
            0.9,
            0.8,
            0.5,
            -0.5,
            0.42,
            -0.33,
            now + Duration::from_millis(112),
        );
        assert_eq!(aim_look.left_trigger, 0.0);
        assert_eq!(aim_look.right_trigger, 0.0);
        assert_eq!((aim_look.left_x, aim_look.left_y), (0.0, 0.0));
        assert_eq!((aim_look.right_x, aim_look.right_y), (0.42, -0.33));

        close_if_open();
    }

    #[test]
    fn camera_adjust_routes_axes_and_leaves_mirrors_alone() {
        let near = |a: EyeOffset, side: f32, up: f32, fwd: f32| {
            (a.side - side).abs() < 1e-5 && (a.up - up).abs() < 1e-5 && (a.fwd - fwd).abs() < 1e-5
        };
        assert!(near(
            camera_pad_delta(1.0, 0.1, (0.0, 0.0), 0.05),
            0.006,
            0.0,
            0.0
        ));
        assert!(near(
            camera_pad_delta(0.1, -1.0, (0.0, 0.0), 0.05),
            0.0,
            -0.006,
            0.0
        ));
        let triggers = |lt: f32, rt: f32| camera_pad_delta(0.0, 0.0, (lt, rt), 0.05);
        assert!(near(triggers(0.0, 1.0), 0.0, 0.0, 0.006));
        assert!(near(triggers(1.0, 0.0), 0.0, 0.0, -0.006));
        assert!(near(triggers(0.1, 0.1), 0.0, 0.0, 0.0));
        assert!(near(triggers(1.0, 1.0), 0.0, 0.0, 0.0));
        assert!(near(
            camera_key_delta(|k| k == b'A', 0.05),
            -0.004,
            0.0,
            0.0
        ));
        assert!(near(camera_key_delta(|k| k == b'W', 0.05), 0.0, 0.004, 0.0));
        assert!(near(camera_key_delta(|k| k == b'E', 0.05), 0.0, 0.0, 0.004));

        let _guard = TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        OPEN.store(true, Relaxed);
        let start = |at: Instant| {
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            st.reset_inputs();
            st.begin_aim(AimTarget::Camera, at);
        };

        start(now);
        let _ = filter_pad(
            pad::A,
            0.0,
            0.0,
            (0.0, 0.0),
            now + Duration::from_millis(16),
        );
        assert!(is_aiming() && !is_aiming_mirror());
        let _ = filter_pad(0, 0.0, 0.0, (0.0, 0.0), now + Duration::from_millis(32));
        let (b, lx, ly) = filter_pad(
            pad::RB,
            0.9,
            0.9,
            (0.0, 1.0),
            now + Duration::from_millis(48),
        );
        assert_eq!((b, lx, ly), (0, 0.0, 0.0));
        assert!(is_aiming() && !is_aiming_mirror());
        let _ = filter_pad(
            pad::A,
            0.0,
            0.0,
            (0.0, 0.0),
            now + Duration::from_millis(64),
        );
        assert!(!is_aiming() && is_open());

        let later = now + Duration::from_secs(1);
        start(later);
        let _ = filter_keyboard(&[], false, later + Duration::from_millis(16));
        let _ = filter_keyboard(b"E", false, later + Duration::from_millis(32));
        assert!(is_aiming() && !is_aiming_mirror());
        let _ = filter_keyboard(&[VK_ESCAPE], false, later + Duration::from_millis(48));
        assert!(!is_aiming() && is_open());

        close_if_open();
    }

    #[test]
    fn vehicle_tab_groups_actions_seats_and_world_cleanly() {
        let mut st = MenuState::new();
        st.select_tab(Tab::Seats);
        for seat in [None, Some((VehicleClass::Motorbike, 0xD3E3_CCE2))] {
            let entries = st.entries();
            let rows = build_rows(&st, &Config::default(), &DriveCamConfig::default(), seat);
            assert_eq!(rows.len(), entries.len());
            assert!(rows[0].is_header && rows[0].label == "QUICK ACTIONS");
            assert!(rows[1].label.starts_with("Repair"));
            assert!(rows[2].label.starts_with("Clear Wanted"));
            assert!(rows[3].label.starts_with("Fill Fuel"));
            assert!(rows[4].label.starts_with("Hazard Lights"));
            assert!(rows[5].label.starts_with("All Windows"));
            assert!(rows[6].label.starts_with("Register Vehicle"));
            assert!(rows[7].label.starts_with("Remove All Trackers"));
            assert!(rows[8].is_header && rows[8].label == "SEAT & CAMERA POSITION");
            let expected_class = if seat.is_some() { "Bike" } else { "Car" };
            assert!(rows[11].value.contains(expected_class));
            assert!(rows[12].label.starts_with(expected_class));
            assert!(rows[13].label.starts_with(expected_class));
            assert!(rows[15].is_header && rows[15].label == "WORLD & TRAFFIC");
            assert!(rows[16].label.starts_with("Traffic Density"));
            assert!(rows[17].label.starts_with("Parked Vehicle Density"));
            assert!(rows[18].label.starts_with("Fair Races"));
            assert!(max_scroll_for(&entries, MAX_LIST_H_U) <= 5);
        }
    }

    #[test]
    fn fill_row_is_named_after_what_the_vehicle_runs_on() {
        use crate::fuel::{Tank, set_for_test};
        let _guard = TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let car = Some((0x1_0000, 1));
        let shown = |tank: Option<Tank>, in_vehicle| {
            set_for_test(car.filter(|_| in_vehicle), tank);
            let row = fuel_row(in_vehicle);
            (row.label, row.value)
        };
        let tank = |level, electric| Some(Tank { level, electric });
        let row = |label: &str, value: &str| (label.to_owned(), value.to_owned());
        assert_eq!(
            shown(tank(0.42, false), true),
            row("Fill Fuel", "42% [Click / Enter]")
        );
        assert_eq!(
            shown(tank(1.0, true), true),
            row("Charge Battery", "100% [Click / Enter]")
        );
        assert_eq!(shown(None, true), row("Fill Fuel", "No Tank"));
        assert_eq!(shown(None, false), row("Fill Fuel", "(Enter Vehicle)"));
        set_for_test(None, None);
    }

    #[test]
    fn every_tab_draws_its_entries_and_navigation_skips_headers() {
        let mut st = MenuState::new();
        for tab in TABS {
            st.select_tab(tab);
            let entries = st.entries();
            let rows = build_rows(&st, &Config::default(), &DriveCamConfig::default(), None);
            assert_eq!(rows.len(), entries.len(), "{tab:?}");
            assert!(entries[st.selected].item().is_some(), "{tab:?}");
            for (i, (entry, row)) in entries.iter().zip(&rows).enumerate() {
                assert_eq!(entry.item().is_none(), row.is_header, "{tab:?} row {i}");
                if let Some(id) = entry.item() {
                    assert_eq!(
                        row.bar.is_some(),
                        is_slider_item(id),
                        "{tab:?} {}",
                        row.label
                    );
                }
            }
            let item_count = entries.iter().filter(|e| e.item().is_some()).count();
            let start = st.selected;
            for _ in 0..item_count {
                st.move_selection(1);
                assert!(entries[st.selected].item().is_some(), "{tab:?}");
            }
            assert_eq!(st.selected, start, "{tab:?} wrap down");
            for _ in 0..item_count {
                st.move_selection(-1);
                assert!(entries[st.selected].item().is_some(), "{tab:?}");
            }
            assert_eq!(st.selected, start, "{tab:?} wrap up");
        }
    }

    #[test]
    fn ui_and_text_scale_linearly_at_4k_on_both_pengvin_and_windows_hosts() {
        use std::mem::MaybeUninit;

        struct MockMeasure {
            base_h: f32,
        }
        unsafe extern "C" fn mock_measure(
            ctx: usize,
            text: Utf8,
            scale: f32,
            out_w: *mut f32,
            out_h: *mut f32,
        ) {
            let m = unsafe { &*(ctx as *const MockMeasure) };
            let chars = unsafe { text.text(256) }.map_or(0, |s| s.chars().count()) as f32;
            let h = m.base_h * scale;
            unsafe {
                if !out_w.is_null() {
                    *out_w = chars * h * 0.6;
                }
                if !out_h.is_null() {
                    *out_h = h;
                }
            }
        }
        fn make_ov(w: f32, h: f32, mock: &MockMeasure) -> Overlay {
            let mut ov = MaybeUninit::<Overlay>::zeroed();
            let p = ov.as_mut_ptr();
            unsafe {
                (*p).ctx = std::ptr::from_ref(mock) as usize;
                (*p).width = w;
                (*p).height = h;
                (*p).measure = mock_measure;
                ov.assume_init()
            }
        }

        for (w, h, atlas_h, want_s) in [
            (1920.0, 1080.0, 12.0, 1.0),
            (2560.0, 1440.0, 17.0, 1440.0 / 1080.0),
            (3840.0, 2160.0, 26.0, 2.0),
        ] {
            let mock = MockMeasure { base_h: atlas_h };
            let ov = make_ov(w, h, &mock);
            let s = ui_scale(&ov);
            assert!((s - want_s).abs() < 1e-4, "{w}x{h} s={s}");
            let ts = text_unit_scale(&ov, s);
            let (_, rendered_h) = measure_text(&ov, "Hg", ts);
            assert!(
                (rendered_h - 13.0 * s).abs() < 0.2,
                "PengVIn {w}x{h}: rendered_h={rendered_h}, expected {}",
                13.0 * s
            );
            if h >= 2160.0 {
                assert!((ts - 1.0).abs() <= 0.02, "PengVIn 4K ts={ts}");
            }
            for tab in TABS {
                let entries = tab_entries(tab, None);
                let layout = PanelLayout::compute(&ov, tab, &entries, 0);
                assert!(layout.x >= 0.0 && layout.x + layout.panel_w <= w + 0.5);
                assert!(layout.y >= 0.0 && layout.y + layout.panel_h <= h + 0.5);
            }
        }

        for (w, h, want_s) in [
            (1920.0, 1080.0, 1.0),
            (2560.0, 1440.0, 1440.0 / 1080.0),
            (3840.0, 2160.0, 2.0),
        ] {
            let mock = MockMeasure { base_h: 16.1 };
            let ov = make_ov(w, h, &mock);
            let s = ui_scale(&ov);
            let ts = text_unit_scale(&ov, s);
            let (_, rendered_h) = measure_text(&ov, "Hg", ts);
            assert!(
                (rendered_h - 13.0 * want_s).abs() < 0.2,
                "Windows {w}x{h}: rendered_h={rendered_h}"
            );
        }
    }

    #[test]
    fn controls_rows_edit_their_own_setting() {
        for (i, target) in BindTarget::ALL.into_iter().enumerate() {
            assert_eq!(target as usize, i);
            let mut c = Config::default();
            assert_eq!(matches!(target.slot(&mut c), Slot::Pad(_)), target.is_pad());
            target.set(&mut c, 0x20);
            let changed = BindTarget::ALL
                .into_iter()
                .filter(|t| t.get(&c) != t.get(&Config::default()));
            assert_eq!(changed.collect::<Vec<_>>(), [target]);
            // Label and prompt share one line, with 48 characters of room on Windows.
            assert!(target.label().len() + target.value(&c, Some(target)).len() < 46);
        }
    }

    #[test]
    fn a_new_bind_trades_places_with_the_old_one() {
        let mut c = Config::default();
        BindTarget::ShiftUpPad.assign(&mut c, pad::X);
        assert_eq!((c.manual_up, c.manual_down), (pad::X, pad::B));
        assert_eq!(c.manual_hud_cycle, pad::B);
        BindTarget::ShiftDownKey.assign(&mut c, u32::from(b'0'));
        assert_eq!(c.manual_key_down, b'0');
        assert_eq!(c.manual_key_hud_cycle, config::key::RBRACKET);
        BindTarget::HoldPad.assign(&mut c, pad::RB);
        assert_eq!((c.manual_hands_off, c.menu_button), (pad::RB, pad::DOWN));

        let mut seen = Vec::new();
        loop {
            BindTarget::ClutchPad.cycle(&mut c, 1);
            if seen.contains(&c.manual_clutch) {
                break;
            }
            seen.push(c.manual_clutch);
        }
        assert!(seen.contains(&0) && seen.contains(&pad::LB) && seen.contains(&pad::A));
        assert!(![pad::X, pad::B, pad::RB].iter().any(|b| seen.contains(b)));
    }

    #[test]
    fn a_bind_press_is_not_also_a_menu_press() {
        let _guard = TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let press = |buttons: u32, ms: u64| filter_pad(buttons, 0.0, 0.0, (0.0, 0.0), at(ms));
        let state = || STATE.lock().unwrap_or_else(PoisonError::into_inner);
        let before = config::snapshot();
        OPEN.store(true, Relaxed);
        {
            let mut st = state();
            st.reset_inputs();
            st.select_tab(Tab::Controls);
            st.selected = st
                .entries()
                .iter()
                .position(|&e| e == RowKind::Item(ItemId::Bind(BindTarget::RepairPad)))
                .unwrap();
            adjust_selected(&mut st, 0, true, start);
            assert_eq!(st.binding, Some(BindTarget::RepairPad));
        }
        press(pad::A, 16);
        press(0, 32);
        press(pad::VIEW, 48);
        assert_eq!(state().binding, None);
        assert_eq!(config::snapshot(), before);

        press(0, 52);
        state().begin_bind(BindTarget::RepairKey);
        press(pad::VIEW, 56);
        assert_eq!(state().binding, None);

        press(0, 64);
        state().begin_bind(BindTarget::RepairPad);
        press(0, 80);
        press(before.manual_hands_off, 88);
        assert_eq!(state().binding, Some(BindTarget::RepairPad));
        assert_eq!(config::snapshot(), before);
        press(before.manual_hands_off | pad::LS, 96);
        press(before.manual_hands_off | pad::LS, 112);
        assert_eq!(config::snapshot().repair_button, pad::LS);
        assert_eq!(config::snapshot().manual_hands_off, before.manual_hands_off);

        press(0, 128);
        state().begin_bind(BindTarget::RepairPad);
        press(0, 144);
        press(pad::LB, 160);
        press(pad::LB, 176);
        assert_eq!(config::snapshot().repair_button, pad::LB);
        assert_eq!(state().tab, Tab::Controls);
        assert_eq!(state().binding, None);
        assert!(is_open());

        config::update_live(|c| *c = before, false);
        state().select_tab(Tab::CamFov);
        close_if_open();
    }
}
