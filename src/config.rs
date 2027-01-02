//! Live-reloading `villain_fpv.ini` configuration for Villain-FPV (PengVIn + Windows).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::dial::Colors as DialColors;
use crate::drivetrain::{ExhaustPopMode, JakeBrakeMode, LaunchMode, PadSoftThrottleMode};
use crate::fov::{MAX_DEG, MIN_DEG};
use crate::manual_gearbox::pad;
use crate::settings_file::{self, Part, Stamp};
use crate::wheel::{self, PhysicsAssistConfig, TcsMode, WheelConfig, WheelFfbModel, WheelGearMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpsAvoidHighways {
    Off,
    BikesScooters,
    Always,
}

impl GpsAvoidHighways {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::BikesScooters => 1,
            Self::Always => 2,
        }
    }

    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::BikesScooters => "bikes",
            Self::Always => "always",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::BikesScooters => "Bikes & Scooters",
            Self::Always => "Always",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "none" | "false" | "never" => Some(Self::Off),
            "1" | "bikes" | "bike" | "scooters" | "bikes_scooters" | "bicycles" => {
                Some(Self::BikesScooters)
            }
            "2" | "always" | "all" | "on" | "true" => Some(Self::Always),
            _ => None,
        }
    }

    pub fn cycle(self, dir: i32) -> Self {
        const ALL: [GpsAvoidHighways; 3] = [
            GpsAvoidHighways::Off,
            GpsAvoidHighways::BikesScooters,
            GpsAvoidHighways::Always,
        ];
        let idx = self.as_u8() as i32;
        ALL[(idx + dir).rem_euclid(3) as usize]
    }
}

/// How the camera's depth of field is handled (`perfect_focus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusMode {
    /// The game's own depth of field.
    Off,
    /// The game's depth of field, except sharp world whenever the game pulls focus close (phone, card, book, text).
    Close,
    /// No depth of field anywhere.
    Always,
}

impl FocusMode {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Close => "close",
            Self::Always => "always",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Close => "CLOSE-UPS",
            Self::Always => "ALWAYS",
        }
    }

    pub fn parse(val: &str) -> Option<Self> {
        match val.trim().to_ascii_lowercase().as_str() {
            "close" | "closeups" | "close-ups" | "close_ups" | "true" | "on" | "1" => {
                Some(Self::Close)
            }
            "always" | "all" => Some(Self::Always),
            "off" | "false" | "0" | "none" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn cycle(self, dir: i32) -> Self {
        const ALL: [FocusMode; 3] = [FocusMode::Off, FocusMode::Close, FocusMode::Always];
        let idx = ALL.iter().position(|m| *m == self).unwrap_or(1) as i32;
        ALL[(idx + dir).rem_euclid(3) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedoPopupMode {
    MoveAway,
    Hide,
    Off,
}

impl SpeedoPopupMode {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::MoveAway => "move",
            Self::Hide => "hide",
            Self::Off => "off",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::MoveAway => "MOVE AWAY",
            Self::Hide => "HIDE",
            Self::Off => "OFF",
        }
    }

    pub fn parse(val: &str) -> Option<Self> {
        match val.to_ascii_lowercase().as_str() {
            "move" | "move_away" | "dodge" | "avoid" | "1" | "true" | "on" => Some(Self::MoveAway),
            "hide" | "fade" => Some(Self::Hide),
            "off" | "none" | "0" | "false" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn cycle(self, dir: i32) -> Self {
        const ALL: [SpeedoPopupMode; 3] = [
            SpeedoPopupMode::MoveAway,
            SpeedoPopupMode::Hide,
            SpeedoPopupMode::Off,
        ];
        let idx = match self {
            Self::MoveAway => 0,
            Self::Hide => 1,
            Self::Off => 2,
        };
        ALL[(idx + dir).rem_euclid(3) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedoUnits {
    Off,
    Mph,
    Kmh,
}

impl SpeedoUnits {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Mph => "mph",
            Self::Kmh => "kmh",
            Self::Off => "off",
        }
    }

    pub fn next_cycle(self) -> Self {
        match self {
            Self::Mph => Self::Kmh,
            Self::Kmh => Self::Off,
            Self::Off => Self::Mph,
        }
    }

    pub fn prev_cycle(self) -> Self {
        match self {
            Self::Mph => Self::Off,
            Self::Kmh => Self::Mph,
            Self::Off => Self::Kmh,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedoLayout {
    Dial,
    Forza,
    Nfs,
    Sport,
    Retro,
    Cruiser,
    Truck,
    Marine,
    Aviation,
    Tape,
    Man6,
    Gear,
    Off,
}

impl SpeedoLayout {
    pub const ALL: [Self; 13] = [
        Self::Dial,
        Self::Forza,
        Self::Nfs,
        Self::Sport,
        Self::Retro,
        Self::Cruiser,
        Self::Truck,
        Self::Marine,
        Self::Aviation,
        Self::Tape,
        Self::Man6,
        Self::Gear,
        Self::Off,
    ];

    pub fn next_cycle(self) -> Self {
        let n = Self::ALL.iter().position(|&l| l == self).unwrap_or(0);
        Self::ALL[(n + 1) % Self::ALL.len()]
    }

    pub fn prev_cycle(self) -> Self {
        let n = Self::ALL.iter().position(|&l| l == self).unwrap_or(0);
        Self::ALL[(n + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    /// The layout after (or before) `current` in the list that starts with `None`, which stands
    /// for no layout of its own: the one that applies otherwise.
    pub fn cycle_optional(current: Option<Self>, forward: bool) -> Option<Self> {
        let count = Self::ALL.len() + 1;
        let at = current.map_or(0, |l| {
            1 + Self::ALL.iter().position(|&a| a == l).unwrap_or(0)
        });
        let to = if forward {
            (at + 1) % count
        } else {
            (at + count - 1) % count
        };
        to.checked_sub(1).map(|n| Self::ALL[n])
    }

    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Dial => "dial",
            Self::Forza => "forza",
            Self::Nfs => "nfs",
            Self::Sport => "sport",
            Self::Retro => "retro",
            Self::Cruiser => "cruiser",
            Self::Truck => "truck",
            Self::Marine => "marine",
            Self::Aviation => "aviation",
            Self::Tape => "tape",
            Self::Man6 => "man6",
            Self::Gear => "gear",
            Self::Off => "off",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Dial => "Dial",
            Self::Forza => "Forza",
            Self::Nfs => "NFS",
            Self::Sport => "Sport TFT",
            Self::Retro => "Retro Clocks",
            Self::Cruiser => "Cruiser Clock",
            Self::Truck => "Truck / Bus",
            Self::Marine => "Marine Gauge",
            Self::Aviation => "Aviation ASI",
            Self::Tape => "Speed Tape",
            Self::Man6 => "Man6 Box",
            Self::Gear => "Gear Only",
            Self::Off => "Off",
        }
    }

    /// The layout a setting's value names.
    pub fn parse(val: &str) -> Option<Self> {
        Some(match val.trim().to_ascii_lowercase().as_str() {
            "dial" | "classic" | "verbose" => Self::Dial,
            "forza" => Self::Forza,
            "nfs" | "needforspeed" | "street" => Self::Nfs,
            "sport" | "tft" | "sportbike" => Self::Sport,
            "retro" | "clocks" | "cafe" | "twin" => Self::Retro,
            "cruiser" | "chopper" | "bobber" => Self::Cruiser,
            "truck" | "bus" | "hgv" => Self::Truck,
            "marine" | "boat" => Self::Marine,
            "aviation" | "asi" | "airspeed" => Self::Aviation,
            "tape" | "pfd" | "glass" => Self::Tape,
            "man6" | "box" => Self::Man6,
            "gear" | "gear_only" | "minimal" => Self::Gear,
            "off" | "none" | "hidden" => Self::Off,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    Auto,
    Gamepad,
    Keyboard,
}

impl InputMode {
    pub fn as_ini(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Gamepad => "gamepad",
            Self::Keyboard => "keyboard",
        }
    }
}

pub mod key {
    pub const MINUS: u8 = 0xBD;
    pub const EQUALS: u8 = 0xBB;
    pub const LBRACKET: u8 = 0xDB;
    pub const RBRACKET: u8 = 0xDD;
    pub const F6: u8 = 0x75;
    pub const INSERT: u8 = 0x2D;
    pub const HOME: u8 = 0x24;
    pub const END: u8 = 0x23;
    pub const PGUP: u8 = 0x21;
    pub const PGDN: u8 = 0x22;
    pub const BACKTICK: u8 = 0xC0;

    const PUNCT: [(char, u8); 11] = [
        ('-', MINUS),
        ('=', EQUALS),
        ('[', LBRACKET),
        (']', RBRACKET),
        ('\\', 0xDC),
        (';', 0xBA),
        ('\'', 0xDE),
        (',', 0xBC),
        ('.', 0xBE),
        ('/', 0xBF),
        ('`', BACKTICK),
    ];

    const NAMED: [(&str, u8); 22] = [
        ("INSERT", INSERT),
        ("DELETE", 0x2E),
        ("HOME", HOME),
        ("END", END),
        ("PGUP", PGUP),
        ("PGDN", PGDN),
        ("TAB", 0x09),
        ("PAUSE", 0x13),
        ("SCROLL", 0x91),
        ("NUMLOCK", 0x90),
        ("PRTSC", 0x2C),
        ("BACKTICK", BACKTICK),
        ("SEMICOLON", 0xBA),
        ("NUM*", 0x6A),
        ("NUM+", 0x6B),
        ("NUM-", 0x6D),
        ("NUM.", 0x6E),
        ("NUM/", 0x6F),
        ("LEFT", 0x25),
        ("UP", 0x26),
        ("RIGHT", 0x27),
        ("DOWN", 0x28),
    ];

    pub fn parse(raw: &str) -> Option<u8> {
        let s = raw.trim();
        let lo = s.to_ascii_lowercase();
        if matches!(lo.as_str(), "0x0" | "off" | "none" | "false") {
            return Some(0);
        }
        match lo.as_str() {
            "ins" | "insert" => return Some(INSERT),
            "del" | "delete" => return Some(0x2E),
            "home" => return Some(HOME),
            "end" => return Some(END),
            "pgup" | "pageup" | "page_up" => return Some(PGUP),
            "pgdn" | "pagedown" | "page_down" => return Some(PGDN),
            "tab" => return Some(0x09),
            "pause" => return Some(0x13),
            "scroll" | "scrolllock" => return Some(0x91),
            "numlock" => return Some(0x90),
            "prtsc" | "printscreen" => return Some(0x2C),
            "backtick" | "tilde" | "grave" => return Some(BACKTICK),
            "semicolon" => return Some(0xBA),
            "num*" | "numpad*" | "nummul" | "multiply" => return Some(0x6A),
            "num+" | "numpad+" | "numadd" | "numplus" | "add" => return Some(0x6B),
            "num-" | "numpad-" | "numsub" | "numminus" | "subtract" => return Some(0x6D),
            "num." | "numpad." | "numdec" | "numdot" | "decimal" => return Some(0x6E),
            "num/" | "numpad/" | "numdiv" | "divide" => return Some(0x6F),
            "left" => return Some(0x25),
            "up" => return Some(0x26),
            "right" => return Some(0x27),
            "down" => return Some(0x28),
            _ => {}
        }
        if let Some(rest) = lo.strip_prefix("numpad").or_else(|| lo.strip_prefix("num"))
            && rest.len() == 1
        {
            let b = rest.as_bytes()[0];
            if b.is_ascii_digit() {
                return Some(0x60 + (b - b'0'));
            }
        }
        if let Some(hex) = lo.strip_prefix("0x")
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            return Some(v);
        }
        let bytes = s.as_bytes();
        if bytes.len() == 1 {
            let c = (bytes[0] as char).to_ascii_uppercase();
            if c.is_ascii_uppercase() || c.is_ascii_digit() {
                return Some(c as u8);
            }
            for &(pc, vk) in &PUNCT {
                if pc == c {
                    return Some(vk);
                }
            }
            return None;
        }
        if (bytes.len() == 2 || bytes.len() == 3) && (bytes[0] as char).eq_ignore_ascii_case(&'F') {
            if bytes[1] == b'0' {
                return None;
            }
            let n: u8 = s[1..].parse().ok()?;
            if (1..=24).contains(&n) {
                return Some(0x70 + n - 1);
            }
        }
        None
    }

    pub fn name(vk: u8) -> String {
        if vk == 0 {
            return "off".to_owned();
        }
        if vk.is_ascii_uppercase() || vk.is_ascii_digit() {
            return (vk as char).to_string();
        }
        if (0x70..=0x87).contains(&vk) {
            return format!("F{}", vk - 0x70 + 1);
        }
        if (0x60..=0x69).contains(&vk) {
            return format!("NUM{}", vk - 0x60);
        }
        for &(label, nvk) in &NAMED {
            if nvk == vk {
                return label.to_owned();
            }
        }
        for &(pc, pvk) in &PUNCT {
            if pvk == vk {
                return pc.to_string();
            }
        }
        format!("0x{vk:02X}")
    }
}

pub fn button_name(mask: u32) -> &'static str {
    match mask {
        0 => "off",
        pad::A => "A",
        pad::B => "B",
        pad::X => "X",
        pad::Y => "Y",
        pad::LB => "LB",
        pad::RB => "RB",
        pad::LS => "LS",
        pad::RS => "RS",
        pad::UP => "UP",
        pad::DOWN => "DOWN",
        pad::LEFT => "LEFT",
        pad::RIGHT => "RIGHT",
        pad::VIEW => "VIEW",
        _ => "off",
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub speedometer: SpeedoUnits,
    pub speedometer_boat_knots: bool,
    pub speedometer_lamps: bool,
    pub speedometer_strip: bool,
    pub speedometer_boost: bool,
    pub speedometer_boost_psi: f32,
    pub speedometer_boost_all: bool,
    pub speedometer_popup_avoid: SpeedoPopupMode,
    pub speedometer_layout: SpeedoLayout,
    /// The layout on a motorcycle, on a boat and in an aircraft; `None` uses `speedometer_layout`
    /// there too.
    pub speedometer_layout_bike: Option<SpeedoLayout>,
    pub speedometer_layout_boat: Option<SpeedoLayout>,
    pub speedometer_layout_air: Option<SpeedoLayout>,
    pub speedometer_scale: f32,
    pub speedometer_opacity: f32,
    pub speedometer_x: f32,
    pub speedometer_y: f32,
    pub speedometer_demo: bool,
    pub speedometer_odometer: bool,
    pub speedometer_odometer_per_vehicle: bool,
    pub speedometer_odometer_realism: bool,
    pub hdr_paper_white_nits: f32,
    pub minimap_zoom_driving: f32,
    pub minimap_zoom_on_foot: f32,
    pub gps_best_side: bool,
    pub gps_ignore_one_way: bool,
    pub gps_shortest_distance: bool,
    pub gps_avoid_highways: GpsAvoidHighways,
    pub gps_route_hud: bool,
    pub gps_route_world: bool,
    pub dial_colors: DialColors,

    // NativeTransmission gearbox (defaults keep Villain-FPV / Manual-6 B up, X down)
    pub manual_enabled: bool,
    pub manual_start_on: bool,
    pub manual_input: InputMode,
    pub manual_up: u32,
    pub manual_down: u32,
    pub manual_clutch: u32,
    pub manual_hands_off: u32,
    pub manual_hud_cycle: u32,
    pub manual_key_up: u8,
    pub manual_key_down: u8,
    pub manual_key_clutch: u8,
    pub manual_key_toggle: u8,
    pub manual_key_hud_cycle: u8,
    pub manual_key_park: u8,
    pub manual_over_rev_limit: f32,
    pub manual_idle_creep: bool,
    pub manual_creep_strength: f32,
    pub manual_shift_throttle_cut: bool,
    pub manual_shift_throttle_cut_ms: u32,
    pub manual_auto_clutch_when_armed: bool,
    pub manual_engine_damage: bool,
    pub manual_engine_damage_scale: f32,
    pub manual_stall_engine: bool,
    /// LT held at a standstill selects reverse; in reverse LT is the gas and RT the brake.
    pub manual_brake_reverses: bool,

    // Driving assists & feel (launch control, exhaust pops, jake brake, soft throttle, cruise, turn signals)
    pub launch_control: LaunchMode,
    pub exhaust_pops: ExhaustPopMode,
    pub jake_brake: JakeBrakeMode,
    pub jake_brake_strength: f32,
    pub kb_soft_throttle: bool,
    pub kb_soft_throttle_cap: f32,
    pub pad_soft_throttle: PadSoftThrottleMode,
    pub pad_soft_throttle_cap: f32,
    pub signal_left_key: u8,
    pub signal_right_key: u8,
    pub signal_left_button: u32,
    pub signal_right_button: u32,
    pub cruise_key: u8,
    pub cruise_up_key: u8,
    pub cruise_down_key: u8,
    pub cruise_button: u32,

    // Steering wheel, pedals, H-shifter, Force Feedback, and SimHub UDP
    pub wheel: WheelConfig,
    // Physics-rate brake-pass & throttle driving assists
    pub physics_assists: PhysicsAssistConfig,

    // In-game settings overlay menu, quick repair, and sunvisor hotkeys
    pub menu_key: u8,
    pub menu_button: u32,
    pub repair_key: u8,
    pub repair_button: u32,
    pub clear_wanted_key: u8,
    pub clear_wanted_button: u32,
    pub fuel_key: u8,
    pub fuel_button: u32,
    pub register_vehicle_key: u8,
    pub register_vehicle_button: u32,
    pub visor_key: u8,
    pub visor_button: u32,
    pub hazards_key: u8,
    pub hazards_button: u32,
    pub windows_key: u8,
    pub windows_button: u32,

    pub first_person: bool,
    pub first_person_driving_only: bool,
    pub phone_focus: bool,
    pub perfect_focus: FocusMode,
    pub fair_races: bool,
    pub fov_lod_fix: bool,
    pub vehicle_entry_forward: bool,
    pub on_foot_auto_ads: bool,
    pub aim_probe: bool,
    pub traffic_density: f32,
    pub parked_density: f32,
    pub fp_vehicle_exposure_ev: f32,
    pub fp_vehicle_speed_exposure_ev: f32,

    pub drivecam_enabled: bool,

    pub fov_enabled: bool,
    pub third_person_foot: f32,
    pub third_person_vehicle: f32,
    pub first_person_foot: f32,
    pub first_person_vehicle: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            speedometer: SpeedoUnits::Mph,
            speedometer_boat_knots: false,
            speedometer_lamps: true,
            speedometer_strip: true,
            speedometer_boost: true,
            speedometer_boost_psi: 20.0,
            speedometer_boost_all: false,
            speedometer_popup_avoid: SpeedoPopupMode::MoveAway,
            speedometer_layout: SpeedoLayout::Dial,
            speedometer_layout_bike: None,
            speedometer_layout_boat: None,
            speedometer_layout_air: None,
            speedometer_scale: 1.0,
            speedometer_opacity: 0.80,
            speedometer_x: 98.0,
            speedometer_y: 84.0,
            speedometer_demo: false,
            speedometer_odometer: true,
            speedometer_odometer_per_vehicle: false,
            speedometer_odometer_realism: false,
            hdr_paper_white_nits: 250.0,
            minimap_zoom_driving: 1.0,
            minimap_zoom_on_foot: 1.0,
            gps_best_side: false,
            gps_ignore_one_way: false,
            gps_shortest_distance: false,
            gps_avoid_highways: GpsAvoidHighways::Off,
            gps_route_hud: true,
            gps_route_world: false,
            dial_colors: DialColors::default(),

            manual_enabled: true,
            manual_start_on: false,
            manual_input: InputMode::Auto,
            manual_up: pad::B,
            manual_down: pad::X,
            manual_clutch: pad::LB,
            manual_hands_off: pad::DOWN,
            manual_hud_cycle: pad::B,
            manual_key_up: key::LBRACKET,
            manual_key_down: key::RBRACKET,
            manual_key_clutch: key::MINUS,
            manual_key_toggle: key::EQUALS,
            manual_key_hud_cycle: b'0',
            manual_key_park: b'P',
            manual_over_rev_limit: 1.15,
            manual_idle_creep: true,
            manual_creep_strength: 1.0,
            manual_shift_throttle_cut: true,
            manual_shift_throttle_cut_ms: 120,
            manual_auto_clutch_when_armed: true,
            manual_engine_damage: true,
            manual_engine_damage_scale: 1.0,
            manual_stall_engine: false,
            manual_brake_reverses: false,

            launch_control: LaunchMode::Off,
            exhaust_pops: ExhaustPopMode::Off,
            jake_brake: JakeBrakeMode::Off,
            jake_brake_strength: 1.0,
            kb_soft_throttle: false,
            kb_soft_throttle_cap: 0.45,
            pad_soft_throttle: PadSoftThrottleMode::Off,
            pad_soft_throttle_cap: 0.45,
            signal_left_key: 0xBC,  // ,
            signal_right_key: 0xBE, // .
            signal_left_button: 0,
            signal_right_button: 0,
            cruise_key: b'K',
            cruise_up_key: 0x6B,   // NUM+
            cruise_down_key: 0x6D, // NUM-
            cruise_button: 0,

            wheel: WheelConfig::default(),
            physics_assists: PhysicsAssistConfig::default(),

            menu_key: key::F6,
            menu_button: pad::RB,
            repair_key: 0,
            repair_button: 0,
            clear_wanted_key: 0,
            clear_wanted_button: 0,
            fuel_key: 0,
            fuel_button: 0,
            register_vehicle_key: 0,
            register_vehicle_button: 0,
            visor_key: 0,
            visor_button: 0,
            hazards_key: 0,
            hazards_button: 0,
            windows_key: 0,
            windows_button: 0,

            first_person: true,
            first_person_driving_only: false,
            phone_focus: true,
            perfect_focus: FocusMode::Close,
            fair_races: true,
            fov_lod_fix: true,
            vehicle_entry_forward: true,
            on_foot_auto_ads: false,
            aim_probe: false,
            traffic_density: 1.0,
            parked_density: 1.0,
            fp_vehicle_exposure_ev: 0.0,
            fp_vehicle_speed_exposure_ev: -1.5,

            drivecam_enabled: true,

            fov_enabled: true,
            third_person_foot: 0.0,
            third_person_vehicle: 0.0,
            first_person_foot: 0.0,
            first_person_vehicle: 0.0,
        }
    }
}

impl Config {
    #[cfg(test)]
    pub fn default_ini() -> &'static str {
        Part::Main
            .text(include_str!("../all-settings.ini"))
            .unwrap()
    }

    /// `text` with only the settings that differ from the defaults.
    pub fn condense(text: &str, notes: bool) -> String {
        settings_file::condense(text, notes, ini_key_val, |t| {
            (
                Self::parse(t),
                crate::vehicle_layouts::parse(t),
                crate::vehicle_profiles::parse(t),
            )
        })
    }

    pub fn parse(text: &str) -> Self {
        Self::parse_onto(Self::default(), text)
    }

    /// `cfg` with the settings in `text` laid over it.
    pub fn parse_onto(mut cfg: Self, text: &str) -> Self {
        for raw in text.lines() {
            let Some((key, val)) = ini_key_val(raw) else {
                continue;
            };
            match key.to_ascii_lowercase().as_str() {
                "speedometer" | "speed_unit" => match val.to_ascii_lowercase().as_str() {
                    "mph" | "1" | "on" | "true" => cfg.speedometer = SpeedoUnits::Mph,
                    "kmh" | "km/h" | "kph" => cfg.speedometer = SpeedoUnits::Kmh,
                    "off" | "0" | "false" | "none" => cfg.speedometer = SpeedoUnits::Off,
                    _ => {}
                },
                "speedometer_boat_knots" | "boat_knots" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_boat_knots = b;
                    }
                }
                "speedometer_strip" | "speedo_strip" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_strip = b;
                    }
                }
                "speedometer_lamps" | "speedo_lamps" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_lamps = b;
                    }
                }
                "speedometer_boost" | "speedo_boost" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_boost = b;
                    }
                }
                "speedometer_boost_all" | "boost_all_cars" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_boost_all = b;
                    }
                }
                "speedometer_boost_psi" | "boost_full_psi" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.speedometer_boost_psi = v.clamp(
                            crate::dial::boost::FULL_PSI_MIN,
                            crate::dial::boost::FULL_PSI_MAX,
                        );
                    }
                }
                "speedometer_popup_avoid" | "speedo_popup_avoid" => {
                    if let Some(m) = SpeedoPopupMode::parse(val) {
                        cfg.speedometer_popup_avoid = m;
                    }
                }
                "speedometer_layout" => {
                    if let Some(l) = SpeedoLayout::parse(val) {
                        cfg.speedometer_layout = l;
                    }
                }
                "speedometer_layout_bike" | "speedo_layout_bike" | "bike_layout" => {
                    if let Some(l) = parse_class_layout(val) {
                        cfg.speedometer_layout_bike = l;
                    }
                }
                "speedometer_layout_boat" | "speedo_layout_boat" | "boat_layout" => {
                    if let Some(l) = parse_class_layout(val) {
                        cfg.speedometer_layout_boat = l;
                    }
                }
                "speedometer_layout_air"
                | "speedo_layout_air"
                | "air_layout"
                | "aircraft_layout" => {
                    if let Some(l) = parse_class_layout(val) {
                        cfg.speedometer_layout_air = l;
                    }
                }
                "dial_color_low" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.low = c;
                    }
                }
                "hdr_paper_white_nits" | "hdr_paper_white" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.hdr_paper_white_nits = v.clamp(80.0, 1000.0);
                    }
                }
                "minimap_zoom_driving" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.minimap_zoom_driving =
                            v.clamp(crate::minimap::ZOOM_MIN, crate::minimap::ZOOM_MAX);
                    }
                }
                "minimap_zoom_on_foot" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.minimap_zoom_on_foot =
                            v.clamp(crate::minimap::ZOOM_MIN, crate::minimap::ZOOM_MAX);
                    }
                }
                "gps_preset" | "gps_routing" => {
                    if let Some(p) = crate::gps::GpsPreset::parse(val) {
                        let (best, ow, sd) = p.flags();
                        cfg.gps_best_side = best;
                        cfg.gps_ignore_one_way = ow;
                        cfg.gps_shortest_distance = sd;
                    }
                }
                "gps_best_side" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.gps_best_side = b;
                    }
                }
                "gps_ignore_one_way" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.gps_ignore_one_way = b;
                    }
                }
                "gps_shortest_distance" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.gps_shortest_distance = b;
                    }
                }
                "gps_avoid_highways" => {
                    if let Some(m) = GpsAvoidHighways::parse(val) {
                        cfg.gps_avoid_highways = m;
                    }
                }
                "gps_route_hud" | "route_in_hud" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.gps_route_hud = b;
                    }
                }
                "gps_route_world" | "route_in_world" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.gps_route_world = b;
                    }
                }
                "dial_color_mid" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.mid = c;
                    }
                }
                "dial_color_redline" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.redline = c;
                    }
                }
                "dial_color_needle" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.needle = c;
                    }
                }
                "dial_color_gear" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.gear = c;
                    }
                }
                "dial_color_nos" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.nos = c;
                    }
                }
                "dial_color_fuel" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.fuel = c;
                    }
                }
                "dial_color_panel" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.panel = c;
                    }
                }
                "dial_color_trim" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.trim = c;
                    }
                }
                "dial_color_text" => {
                    if let Some(c) = parse_hex_color(val) {
                        cfg.dial_colors.text = c;
                    }
                }
                "speedometer_scale" => {
                    if let Ok(n) = val.parse::<f32>()
                        && n.is_finite()
                    {
                        cfg.speedometer_scale = n.clamp(0.5, 2.5);
                    }
                }
                "speedometer_opacity" | "speedometer_alpha" => {
                    if let Ok(n) = val.parse::<f32>()
                        && n.is_finite()
                    {
                        cfg.speedometer_opacity = n.clamp(0.1, 1.0);
                    }
                }
                "speedometer_x" | "speedometer_pos_x" => {
                    if let Ok(n) = val.parse::<f32>()
                        && n.is_finite()
                    {
                        cfg.speedometer_x = n.clamp(0.0, 100.0);
                    }
                }
                "speedometer_y" | "speedometer_pos_y" => {
                    if let Ok(n) = val.parse::<f32>()
                        && n.is_finite()
                    {
                        cfg.speedometer_y = n.clamp(0.0, 100.0);
                    }
                }
                "speedometer_demo" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_demo = b;
                    }
                }
                "speedometer_odometer" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_odometer = b;
                    }
                }
                "speedometer_odometer_per_vehicle" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_odometer_per_vehicle = b;
                    }
                }
                "speedometer_odometer_realism" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.speedometer_odometer_realism = b;
                    }
                }
                "menu_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.menu_key = vk;
                    }
                }
                "menu_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.menu_button = b;
                    }
                }
                "repair_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.repair_key = vk;
                    }
                }
                "repair_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.repair_button = b;
                    }
                }
                "clear_wanted_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.clear_wanted_key = vk;
                    }
                }
                "clear_wanted_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.clear_wanted_button = b;
                    }
                }
                "fuel_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.fuel_key = vk;
                    }
                }
                "fuel_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.fuel_button = b;
                    }
                }
                "register_vehicle_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.register_vehicle_key = vk;
                    }
                }
                "register_vehicle_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.register_vehicle_button = b;
                    }
                }
                "visor_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.visor_key = vk;
                    }
                }
                "visor_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.visor_button = b;
                    }
                }
                "hazards_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.hazards_key = vk;
                    }
                }
                "hazards_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.hazards_button = b;
                    }
                }
                "windows_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.windows_key = vk;
                    }
                }
                "windows_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.windows_button = b;
                    }
                }
                "manual_enabled" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.manual_enabled = b;
                    }
                }
                "manual_start_on" | "start_manual" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.manual_start_on = b;
                    }
                }
                "manual_input" => match val.to_ascii_lowercase().as_str() {
                    "auto" | "both" => cfg.manual_input = InputMode::Auto,
                    "gamepad" | "controller" | "pad" => cfg.manual_input = InputMode::Gamepad,
                    "keyboard" | "kb" => cfg.manual_input = InputMode::Keyboard,
                    _ => {}
                },
                "manual_up" | "shift_up" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.manual_up = b;
                    }
                }
                "manual_down" | "shift_down" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.manual_down = b;
                    }
                }
                "manual_clutch" | "clutch" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.manual_clutch = b;
                    }
                }
                "manual_hands_off" | "hands_off" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.manual_hands_off = b;
                    }
                }
                "manual_hud_cycle" | "gauge_toggle" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.manual_hud_cycle = b;
                    }
                }
                "manual_key_up" | "key_up" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.manual_key_up = vk;
                    }
                }
                "manual_key_down" | "key_down" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.manual_key_down = vk;
                    }
                }
                "manual_key_clutch" | "key_clutch" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.manual_key_clutch = vk;
                    }
                }
                "manual_key_toggle" | "key_toggle" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.manual_key_toggle = vk;
                    }
                }
                "manual_key_hud_cycle" | "key_gauge" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.manual_key_hud_cycle = vk;
                    }
                }
                "manual_key_park" | "key_park" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.manual_key_park = vk;
                    }
                }
                "launch_control" => {
                    if let Some(m) = LaunchMode::parse(val) {
                        cfg.launch_control = m;
                    }
                }
                "exhaust_pops" => {
                    if let Some(m) = ExhaustPopMode::parse(val) {
                        cfg.exhaust_pops = m;
                    }
                }
                "jake_brake" => {
                    if let Some(m) = JakeBrakeMode::parse(val) {
                        cfg.jake_brake = m;
                    }
                }
                "jake_brake_strength" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.jake_brake_strength = v.clamp(0.2, 2.0);
                    }
                }
                "kb_soft_throttle" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.kb_soft_throttle = b;
                    }
                }
                "kb_soft_throttle_cap" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.kb_soft_throttle_cap = v.clamp(0.15, 0.90);
                    }
                }
                "pad_soft_throttle" => {
                    if let Some(m) = PadSoftThrottleMode::parse(val) {
                        cfg.pad_soft_throttle = m;
                    }
                }
                "pad_soft_throttle_cap" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.pad_soft_throttle_cap = v.clamp(0.15, 0.90);
                    }
                }
                "signal_left_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.signal_left_key = vk;
                    }
                }
                "signal_right_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.signal_right_key = vk;
                    }
                }
                "signal_left_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.signal_left_button = b;
                    }
                }
                "signal_right_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.signal_right_button = b;
                    }
                }
                "cruise_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.cruise_key = vk;
                    }
                }
                "cruise_up_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.cruise_up_key = vk;
                    }
                }
                "cruise_down_key" => {
                    if let Some(vk) = key::parse(val) {
                        cfg.cruise_down_key = vk;
                    }
                }
                "cruise_button" => {
                    if let Some(b) = parse_pad_or_off(val) {
                        cfg.cruise_button = b;
                    }
                }
                "wheel_enabled" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.enabled = b;
                    }
                }
                "wheel_steer_direct" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.steer_direct = b;
                    }
                }
                "wheel_cabin_anim" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.cabin_wheel_anim = b;
                    }
                }
                "wheel_range_deg" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.wheel_range_deg = v.clamp(180.0, 1080.0);
                    }
                }
                "wheel_steer_deadzone" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.steer_deadzone = v.clamp(0.0, 0.20);
                    }
                }
                "wheel_steer_linearity" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.steer_linearity = v.clamp(0.5, 2.0);
                    }
                }
                "wheel_pedal_deadzone" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.pedal_deadzone = v.clamp(0.0, 0.20);
                    }
                }
                "wheel_invert_steer" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.invert_steer = b;
                    }
                }
                "wheel_invert_gas" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.invert_gas = b;
                    }
                }
                "wheel_invert_brake" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.invert_brake = b;
                    }
                }
                "wheel_invert_clutch" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.invert_clutch = b;
                    }
                }
                "wheel_invert_handbrake" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.invert_handbrake = b;
                    }
                }
                "wheel_axis_steer" => {
                    if let Some(a) = wheel::parse_axis(val) {
                        cfg.wheel.axis_steer = a;
                    }
                }
                "wheel_axis_gas" => {
                    if let Some(a) = wheel::parse_axis(val) {
                        cfg.wheel.axis_gas = a;
                    }
                }
                "wheel_axis_brake" => {
                    if let Some(a) = wheel::parse_axis(val) {
                        cfg.wheel.axis_brake = a;
                    }
                }
                "wheel_axis_clutch" => {
                    if let Some(a) = wheel::parse_axis(val) {
                        cfg.wheel.axis_clutch = a;
                    }
                }
                "wheel_axis_handbrake" => {
                    if let Some(a) = wheel::parse_axis(val) {
                        cfg.wheel.axis_handbrake = a;
                    }
                }
                "wheel_gear_mode" => {
                    if let Some(m) = WheelGearMode::parse(val) {
                        cfg.wheel.gear_mode = m;
                    }
                }
                "wheel_require_clutch" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.require_clutch = b;
                    }
                }
                "wheel_clutch_threshold" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.clutch_threshold = v.clamp(0.15, 0.95);
                    }
                }
                "wheel_btn_paddle_up" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_paddle_up = n;
                    }
                }
                "wheel_btn_paddle_down" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_paddle_down = n;
                    }
                }
                "wheel_btn_handbrake" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_handbrake = n;
                    }
                }
                "wheel_btn_signal_left" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_signal_left = n;
                    }
                }
                "wheel_btn_signal_right" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_signal_right = n;
                    }
                }
                "wheel_btn_hazards" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_hazards = n;
                    }
                }
                "wheel_btn_cruise" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_cruise = n;
                    }
                }
                "wheel_btn_horn" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_horn = n;
                    }
                }
                "wheel_btn_look_back" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.btn_look_back = n;
                    }
                }
                "wheel_shifter_r" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.shifter_btns[0] = n;
                    }
                }
                "wheel_shifter_1" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.shifter_btns[1] = n;
                    }
                }
                "wheel_shifter_2" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.shifter_btns[2] = n;
                    }
                }
                "wheel_shifter_3" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.shifter_btns[3] = n;
                    }
                }
                "wheel_shifter_4" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.shifter_btns[4] = n;
                    }
                }
                "wheel_shifter_5" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.shifter_btns[5] = n;
                    }
                }
                "wheel_shifter_6" => {
                    if let Some(n) = parse_wheel_btn(val) {
                        cfg.wheel.shifter_btns[6] = n;
                    }
                }
                "wheel_ffb_enabled" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.ffb_enabled = b;
                    }
                }
                "wheel_ffb_invert" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.ffb_invert = b;
                    }
                }
                "wheel_ffb_gain" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.ffb_gain = v.clamp(0.0, 1.0);
                    }
                }
                "wheel_ffb_spring" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.ffb_spring = v.clamp(0.0, 1.0);
                    }
                }
                "wheel_ffb_damper" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.ffb_damper = v.clamp(0.0, 1.0);
                    }
                }
                "wheel_ffb_road" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.ffb_road = v.clamp(0.0, 1.0);
                    }
                }
                "wheel_ffb_engine" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.ffb_engine = v.clamp(0.0, 1.0);
                    }
                }
                "wheel_ffb_impact" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.ffb_impact = v.clamp(0.0, 1.0);
                    }
                }
                "wheel_ffb_model" => {
                    if let Some(m) = WheelFfbModel::parse(val) {
                        cfg.wheel.ffb_model = m;
                    }
                }
                "wheel_soft_lock_car_deg" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.soft_lock_car_deg = if v < 60.0 {
                            0.0
                        } else {
                            v.clamp(180.0, 1080.0)
                        };
                    }
                }
                "wheel_soft_lock_bike_deg" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.soft_lock_bike_deg =
                            if v < 45.0 { 0.0 } else { v.clamp(90.0, 540.0) };
                    }
                }
                "wheel_ffb_wobble_damper" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.wheel.ffb_wobble_damper = v.clamp(0.0, 1.0);
                    }
                }
                "wheel_ffb_lut_path" => {
                    wheel::set_lut_path(val.trim());
                }
                "simhub_udp" | "codemasters_udp" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.wheel.simhub_udp = b;
                    }
                }
                "simhub_udp_port" => {
                    if let Ok(p) = val.parse::<u16>()
                        && p >= 1024
                    {
                        cfg.wheel.simhub_port = p;
                    }
                }
                "assist_abs" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.physics_assists.abs = b;
                    }
                }
                "assist_abs_filter_native" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.physics_assists.abs_filter_native = b;
                    }
                }
                "assist_tcs" => {
                    if let Some(m) = TcsMode::parse(val) {
                        cfg.physics_assists.tcs = m;
                    }
                }
                "assist_esp" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.physics_assists.esp = b;
                    }
                }
                "assist_lsd" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.physics_assists.lsd = b;
                    }
                }
                "assist_awd" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.physics_assists.awd = b;
                    }
                }
                "physics_throttle_hook" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.physics_assists.physics_throttle = b;
                    }
                }
                "manual_over_rev_limit" | "over_rev_limit" => {
                    let lo = val.to_ascii_lowercase();
                    if matches!(lo.as_str(), "off" | "none" | "0" | "false") {
                        cfg.manual_over_rev_limit = 0.0;
                    } else if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.manual_over_rev_limit = v.clamp(1.0, 2.0);
                    }
                }
                "manual_idle_creep" | "idle_creep" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.manual_idle_creep = b;
                    }
                }
                "manual_creep_strength" | "creep_strength" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.manual_creep_strength = v.clamp(0.2, 2.0);
                    }
                }
                "manual_shift_throttle_cut" | "shift_throttle_cut" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.manual_shift_throttle_cut = b;
                    }
                }
                "manual_shift_throttle_cut_ms" | "shift_throttle_cut_ms" => {
                    if let Ok(v) = val.parse::<u32>() {
                        cfg.manual_shift_throttle_cut_ms = v.clamp(20, 500);
                    }
                }
                "manual_auto_clutch_when_armed" | "auto_clutch_when_armed" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.manual_auto_clutch_when_armed = b;
                    }
                }
                "manual_engine_damage" | "engine_damage" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.manual_engine_damage = b;
                    }
                }
                "manual_engine_damage_scale" | "engine_damage_scale" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.manual_engine_damage_scale = v.clamp(0.1, 5.0);
                    }
                }
                "manual_stall_engine" | "stall_engine" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.manual_stall_engine = b;
                    }
                }
                "manual_brake_reverses" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.manual_brake_reverses = b;
                    }
                }
                "first_person" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.first_person = b;
                    }
                }
                "first_person_driving_only" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.first_person_driving_only = b;
                    }
                }
                "phone_focus" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.phone_focus = b;
                    }
                }
                "perfect_focus" => {
                    if let Some(m) = FocusMode::parse(val) {
                        cfg.perfect_focus = m;
                    }
                }
                "fair_races" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.fair_races = b;
                    }
                }
                "fov_lod_fix" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.fov_lod_fix = b;
                    }
                }
                "aim_probe" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.aim_probe = b;
                    }
                }
                "on_foot_auto_ads" | "first_person_auto_ads" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.on_foot_auto_ads = b;
                    }
                }
                "vehicle_entry_forward" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.vehicle_entry_forward = b;
                    }
                }
                "traffic_density" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.traffic_density = v.clamp(0.0, 3.0);
                    }
                }
                "parked_density" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.parked_density = v.clamp(0.0, 3.0);
                    }
                }
                "fp_vehicle_exposure_ev" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.fp_vehicle_exposure_ev = v.clamp(-4.0, 2.0);
                    }
                }
                "fp_vehicle_speed_exposure_ev" => {
                    if let Ok(v) = val.parse::<f32>()
                        && v.is_finite()
                    {
                        cfg.fp_vehicle_speed_exposure_ev = v.clamp(-4.0, 2.0);
                    }
                }
                "drivecam_enabled" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.drivecam_enabled = b;
                    }
                }
                "fov_enabled" | "enabled" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.fov_enabled = b;
                    }
                }
                "third_person_foot" | "fov_third_person_foot" => {
                    if let Some(v) = parse_fov_value(val) {
                        cfg.third_person_foot = v;
                    }
                }
                "third_person_vehicle" | "fov_third_person_vehicle" => {
                    if let Some(v) = parse_fov_value(val) {
                        cfg.third_person_vehicle = v;
                    }
                }
                "first_person_foot" | "fov_first_person_foot" => {
                    if let Some(v) = parse_fov_value(val) {
                        cfg.first_person_foot = v;
                    }
                }
                "first_person_vehicle" | "fov_first_person_vehicle" => {
                    if let Some(v) = parse_fov_value(val) {
                        cfg.first_person_vehicle = v;
                    }
                }
                _ => {}
            }
        }
        if cfg.manual_up == cfg.manual_down && cfg.manual_up != 0 {
            cfg.manual_up = pad::B;
            cfg.manual_down = pad::X;
        }
        cfg
    }

    /// Puts `cfg` into existing INI text, keeping its comments and the settings that the menu does
    /// not change. Settings at their default are left out.
    /// Every setting with the text it has in the settings file.
    pub fn ini_pairs(cfg: &Config) -> Vec<(&'static str, String)> {
        let fmt_color = |c: Option<[u8; 3]>| match c {
            Some([r, g, b]) => format!("#{r:02X}{g:02X}{b:02X}"),
            None => "default".to_owned(),
        };
        let fmt_over_rev = if cfg.manual_over_rev_limit <= 0.0 {
            "off".to_owned()
        } else {
            format!("{:.2}", cfg.manual_over_rev_limit)
        };
        let fmt_fov = |v: f32| {
            if v <= 0.0 {
                "default".to_owned()
            } else {
                format!("{v:.0}")
            }
        };
        vec![
            ("speedometer", cfg.speedometer.as_ini().to_owned()),
            (
                "speedometer_boat_knots",
                cfg.speedometer_boat_knots.to_string(),
            ),
            ("speedometer_lamps", cfg.speedometer_lamps.to_string()),
            ("speedometer_strip", cfg.speedometer_strip.to_string()),
            ("speedometer_boost", cfg.speedometer_boost.to_string()),
            (
                "speedometer_boost_psi",
                settings_file::num(cfg.speedometer_boost_psi, 1),
            ),
            (
                "speedometer_boost_all",
                cfg.speedometer_boost_all.to_string(),
            ),
            (
                "speedometer_popup_avoid",
                cfg.speedometer_popup_avoid.as_ini().to_owned(),
            ),
            (
                "speedometer_layout",
                cfg.speedometer_layout.as_ini().to_owned(),
            ),
            (
                "speedometer_layout_bike",
                cfg.speedometer_layout_bike
                    .map_or("same", SpeedoLayout::as_ini)
                    .to_owned(),
            ),
            (
                "speedometer_layout_boat",
                cfg.speedometer_layout_boat
                    .map_or("same", SpeedoLayout::as_ini)
                    .to_owned(),
            ),
            (
                "speedometer_layout_air",
                cfg.speedometer_layout_air
                    .map_or("same", SpeedoLayout::as_ini)
                    .to_owned(),
            ),
            (
                "speedometer_scale",
                settings_file::num(cfg.speedometer_scale, 2),
            ),
            (
                "speedometer_opacity",
                settings_file::num(cfg.speedometer_opacity, 2),
            ),
            ("speedometer_x", settings_file::num(cfg.speedometer_x, 1)),
            ("speedometer_y", settings_file::num(cfg.speedometer_y, 1)),
            ("speedometer_demo", cfg.speedometer_demo.to_string()),
            ("speedometer_odometer", cfg.speedometer_odometer.to_string()),
            (
                "speedometer_odometer_per_vehicle",
                cfg.speedometer_odometer_per_vehicle.to_string(),
            ),
            (
                "speedometer_odometer_realism",
                cfg.speedometer_odometer_realism.to_string(),
            ),
            (
                "hdr_paper_white_nits",
                settings_file::num(cfg.hdr_paper_white_nits, 0),
            ),
            (
                "minimap_zoom_driving",
                settings_file::num(cfg.minimap_zoom_driving, 2),
            ),
            (
                "minimap_zoom_on_foot",
                settings_file::num(cfg.minimap_zoom_on_foot, 2),
            ),
            ("gps_best_side", cfg.gps_best_side.to_string()),
            ("gps_ignore_one_way", cfg.gps_ignore_one_way.to_string()),
            (
                "gps_shortest_distance",
                cfg.gps_shortest_distance.to_string(),
            ),
            (
                "gps_avoid_highways",
                cfg.gps_avoid_highways.as_ini().to_owned(),
            ),
            ("gps_route_hud", cfg.gps_route_hud.to_string()),
            ("gps_route_world", cfg.gps_route_world.to_string()),
            ("dial_color_low", fmt_color(cfg.dial_colors.low)),
            ("dial_color_mid", fmt_color(cfg.dial_colors.mid)),
            ("dial_color_redline", fmt_color(cfg.dial_colors.redline)),
            ("dial_color_needle", fmt_color(cfg.dial_colors.needle)),
            ("dial_color_gear", fmt_color(cfg.dial_colors.gear)),
            ("dial_color_nos", fmt_color(cfg.dial_colors.nos)),
            ("dial_color_fuel", fmt_color(cfg.dial_colors.fuel)),
            ("dial_color_panel", fmt_color(cfg.dial_colors.panel)),
            ("dial_color_trim", fmt_color(cfg.dial_colors.trim)),
            ("dial_color_text", fmt_color(cfg.dial_colors.text)),
            ("menu_key", key::name(cfg.menu_key)),
            ("menu_button", button_name(cfg.menu_button).to_owned()),
            ("repair_key", key::name(cfg.repair_key)),
            ("repair_button", button_name(cfg.repair_button).to_owned()),
            ("clear_wanted_key", key::name(cfg.clear_wanted_key)),
            (
                "clear_wanted_button",
                button_name(cfg.clear_wanted_button).to_owned(),
            ),
            ("fuel_key", key::name(cfg.fuel_key)),
            ("fuel_button", button_name(cfg.fuel_button).to_owned()),
            ("register_vehicle_key", key::name(cfg.register_vehicle_key)),
            (
                "register_vehicle_button",
                button_name(cfg.register_vehicle_button).to_owned(),
            ),
            ("visor_key", key::name(cfg.visor_key)),
            ("visor_button", button_name(cfg.visor_button).to_owned()),
            ("hazards_key", key::name(cfg.hazards_key)),
            ("hazards_button", button_name(cfg.hazards_button).to_owned()),
            ("windows_key", key::name(cfg.windows_key)),
            ("windows_button", button_name(cfg.windows_button).to_owned()),
            ("manual_enabled", cfg.manual_enabled.to_string()),
            ("manual_start_on", cfg.manual_start_on.to_string()),
            ("manual_input", cfg.manual_input.as_ini().to_owned()),
            ("manual_up", button_name(cfg.manual_up).to_owned()),
            ("manual_down", button_name(cfg.manual_down).to_owned()),
            ("manual_clutch", button_name(cfg.manual_clutch).to_owned()),
            (
                "manual_hands_off",
                button_name(cfg.manual_hands_off).to_owned(),
            ),
            (
                "manual_hud_cycle",
                button_name(cfg.manual_hud_cycle).to_owned(),
            ),
            ("manual_key_up", key::name(cfg.manual_key_up)),
            ("manual_key_down", key::name(cfg.manual_key_down)),
            ("manual_key_clutch", key::name(cfg.manual_key_clutch)),
            ("manual_key_toggle", key::name(cfg.manual_key_toggle)),
            ("manual_key_hud_cycle", key::name(cfg.manual_key_hud_cycle)),
            ("manual_key_park", key::name(cfg.manual_key_park)),
            ("launch_control", cfg.launch_control.as_ini().to_owned()),
            ("exhaust_pops", cfg.exhaust_pops.as_ini().to_owned()),
            ("jake_brake", cfg.jake_brake.as_ini().to_owned()),
            (
                "jake_brake_strength",
                settings_file::num(cfg.jake_brake_strength, 2),
            ),
            ("kb_soft_throttle", cfg.kb_soft_throttle.to_string()),
            (
                "kb_soft_throttle_cap",
                settings_file::num(cfg.kb_soft_throttle_cap, 2),
            ),
            (
                "pad_soft_throttle",
                cfg.pad_soft_throttle.as_ini().to_owned(),
            ),
            (
                "pad_soft_throttle_cap",
                settings_file::num(cfg.pad_soft_throttle_cap, 2),
            ),
            ("signal_left_key", key::name(cfg.signal_left_key)),
            ("signal_right_key", key::name(cfg.signal_right_key)),
            (
                "signal_left_button",
                button_name(cfg.signal_left_button).to_owned(),
            ),
            (
                "signal_right_button",
                button_name(cfg.signal_right_button).to_owned(),
            ),
            ("cruise_key", key::name(cfg.cruise_key)),
            ("cruise_up_key", key::name(cfg.cruise_up_key)),
            ("cruise_down_key", key::name(cfg.cruise_down_key)),
            ("cruise_button", button_name(cfg.cruise_button).to_owned()),
            ("wheel_enabled", cfg.wheel.enabled.to_string()),
            ("wheel_steer_direct", cfg.wheel.steer_direct.to_string()),
            ("wheel_cabin_anim", cfg.wheel.cabin_wheel_anim.to_string()),
            (
                "wheel_range_deg",
                settings_file::num(cfg.wheel.wheel_range_deg, 0),
            ),
            (
                "wheel_steer_deadzone",
                settings_file::num(cfg.wheel.steer_deadzone, 2),
            ),
            (
                "wheel_steer_linearity",
                settings_file::num(cfg.wheel.steer_linearity, 2),
            ),
            (
                "wheel_pedal_deadzone",
                settings_file::num(cfg.wheel.pedal_deadzone, 2),
            ),
            ("wheel_invert_steer", cfg.wheel.invert_steer.to_string()),
            ("wheel_invert_gas", cfg.wheel.invert_gas.to_string()),
            ("wheel_invert_brake", cfg.wheel.invert_brake.to_string()),
            ("wheel_invert_clutch", cfg.wheel.invert_clutch.to_string()),
            (
                "wheel_invert_handbrake",
                cfg.wheel.invert_handbrake.to_string(),
            ),
            (
                "wheel_axis_steer",
                wheel::axis_name(cfg.wheel.axis_steer).to_ascii_lowercase(),
            ),
            (
                "wheel_axis_gas",
                wheel::axis_name(cfg.wheel.axis_gas).to_ascii_lowercase(),
            ),
            (
                "wheel_axis_brake",
                wheel::axis_name(cfg.wheel.axis_brake).to_ascii_lowercase(),
            ),
            (
                "wheel_axis_clutch",
                wheel::axis_name(cfg.wheel.axis_clutch).to_ascii_lowercase(),
            ),
            (
                "wheel_axis_handbrake",
                wheel::axis_name(cfg.wheel.axis_handbrake).to_ascii_lowercase(),
            ),
            ("wheel_gear_mode", cfg.wheel.gear_mode.as_ini().to_owned()),
            ("wheel_require_clutch", cfg.wheel.require_clutch.to_string()),
            (
                "wheel_clutch_threshold",
                settings_file::num(cfg.wheel.clutch_threshold, 2),
            ),
            (
                "wheel_btn_paddle_up",
                fmt_wheel_btn(cfg.wheel.btn_paddle_up),
            ),
            (
                "wheel_btn_paddle_down",
                fmt_wheel_btn(cfg.wheel.btn_paddle_down),
            ),
            (
                "wheel_btn_handbrake",
                fmt_wheel_btn(cfg.wheel.btn_handbrake),
            ),
            (
                "wheel_btn_signal_left",
                fmt_wheel_btn(cfg.wheel.btn_signal_left),
            ),
            (
                "wheel_btn_signal_right",
                fmt_wheel_btn(cfg.wheel.btn_signal_right),
            ),
            ("wheel_btn_hazards", fmt_wheel_btn(cfg.wheel.btn_hazards)),
            ("wheel_btn_cruise", fmt_wheel_btn(cfg.wheel.btn_cruise)),
            ("wheel_btn_horn", fmt_wheel_btn(cfg.wheel.btn_horn)),
            (
                "wheel_btn_look_back",
                fmt_wheel_btn(cfg.wheel.btn_look_back),
            ),
            ("wheel_shifter_r", fmt_wheel_btn(cfg.wheel.shifter_btns[0])),
            ("wheel_shifter_1", fmt_wheel_btn(cfg.wheel.shifter_btns[1])),
            ("wheel_shifter_2", fmt_wheel_btn(cfg.wheel.shifter_btns[2])),
            ("wheel_shifter_3", fmt_wheel_btn(cfg.wheel.shifter_btns[3])),
            ("wheel_shifter_4", fmt_wheel_btn(cfg.wheel.shifter_btns[4])),
            ("wheel_shifter_5", fmt_wheel_btn(cfg.wheel.shifter_btns[5])),
            ("wheel_shifter_6", fmt_wheel_btn(cfg.wheel.shifter_btns[6])),
            ("wheel_ffb_enabled", cfg.wheel.ffb_enabled.to_string()),
            ("wheel_ffb_invert", cfg.wheel.ffb_invert.to_string()),
            ("wheel_ffb_gain", settings_file::num(cfg.wheel.ffb_gain, 2)),
            (
                "wheel_ffb_spring",
                settings_file::num(cfg.wheel.ffb_spring, 2),
            ),
            (
                "wheel_ffb_damper",
                settings_file::num(cfg.wheel.ffb_damper, 2),
            ),
            ("wheel_ffb_road", settings_file::num(cfg.wheel.ffb_road, 2)),
            (
                "wheel_ffb_engine",
                settings_file::num(cfg.wheel.ffb_engine, 2),
            ),
            (
                "wheel_ffb_impact",
                settings_file::num(cfg.wheel.ffb_impact, 2),
            ),
            ("wheel_ffb_model", cfg.wheel.ffb_model.as_ini().to_owned()),
            (
                "wheel_soft_lock_car_deg",
                settings_file::num(cfg.wheel.soft_lock_car_deg, 0),
            ),
            (
                "wheel_soft_lock_bike_deg",
                settings_file::num(cfg.wheel.soft_lock_bike_deg, 0),
            ),
            (
                "wheel_ffb_wobble_damper",
                settings_file::num(cfg.wheel.ffb_wobble_damper, 2),
            ),
            ("wheel_ffb_lut_path", wheel::lut_path()),
            ("simhub_udp", cfg.wheel.simhub_udp.to_string()),
            ("simhub_udp_port", cfg.wheel.simhub_port.to_string()),
            ("assist_abs", cfg.physics_assists.abs.to_string()),
            (
                "assist_abs_filter_native",
                cfg.physics_assists.abs_filter_native.to_string(),
            ),
            ("assist_tcs", cfg.physics_assists.tcs.as_ini().to_owned()),
            ("assist_esp", cfg.physics_assists.esp.to_string()),
            ("assist_lsd", cfg.physics_assists.lsd.to_string()),
            ("assist_awd", cfg.physics_assists.awd.to_string()),
            (
                "physics_throttle_hook",
                cfg.physics_assists.physics_throttle.to_string(),
            ),
            ("manual_idle_creep", cfg.manual_idle_creep.to_string()),
            (
                "manual_creep_strength",
                settings_file::num(cfg.manual_creep_strength, 2),
            ),
            (
                "manual_shift_throttle_cut",
                cfg.manual_shift_throttle_cut.to_string(),
            ),
            (
                "manual_shift_throttle_cut_ms",
                cfg.manual_shift_throttle_cut_ms.to_string(),
            ),
            (
                "manual_auto_clutch_when_armed",
                cfg.manual_auto_clutch_when_armed.to_string(),
            ),
            ("manual_over_rev_limit", fmt_over_rev),
            ("manual_engine_damage", cfg.manual_engine_damage.to_string()),
            (
                "manual_engine_damage_scale",
                settings_file::num(cfg.manual_engine_damage_scale, 2),
            ),
            ("manual_stall_engine", cfg.manual_stall_engine.to_string()),
            (
                "manual_brake_reverses",
                cfg.manual_brake_reverses.to_string(),
            ),
            ("first_person", cfg.first_person.to_string()),
            (
                "first_person_driving_only",
                cfg.first_person_driving_only.to_string(),
            ),
            ("phone_focus", cfg.phone_focus.to_string()),
            ("perfect_focus", cfg.perfect_focus.as_ini().to_string()),
            ("fair_races", cfg.fair_races.to_string()),
            ("fov_lod_fix", cfg.fov_lod_fix.to_string()),
            (
                "vehicle_entry_forward",
                cfg.vehicle_entry_forward.to_string(),
            ),
            ("on_foot_auto_ads", cfg.on_foot_auto_ads.to_string()),
            ("aim_probe", cfg.aim_probe.to_string()),
            (
                "traffic_density",
                settings_file::num(cfg.traffic_density, 2),
            ),
            ("parked_density", settings_file::num(cfg.parked_density, 2)),
            (
                "fp_vehicle_exposure_ev",
                settings_file::num(cfg.fp_vehicle_exposure_ev, 2),
            ),
            (
                "fp_vehicle_speed_exposure_ev",
                settings_file::num(cfg.fp_vehicle_speed_exposure_ev, 2),
            ),
            ("drivecam_enabled", cfg.drivecam_enabled.to_string()),
            ("fov_enabled", cfg.fov_enabled.to_string()),
            ("third_person_foot", fmt_fov(cfg.third_person_foot)),
            ("third_person_vehicle", fmt_fov(cfg.third_person_vehicle)),
            ("first_person_foot", fmt_fov(cfg.first_person_foot)),
            ("first_person_vehicle", fmt_fov(cfg.first_person_vehicle)),
        ]
    }

    pub fn update_ini_text(existing: &str, cfg: &Config) -> String {
        let updates = Self::ini_pairs(cfg);
        let mut map: HashMap<&str, (&str, bool)> = HashMap::with_capacity(updates.len());
        for (k, v) in &updates {
            map.insert(*k, (v.as_str(), false));
        }

        let newline = if existing.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let mut out_lines: Vec<String> = Vec::new();
        for line in existing.lines() {
            if let Some((k, _)) = ini_key_val(line) {
                let lo = k.to_ascii_lowercase();
                if let Some((new_val, seen)) = map.get_mut(lo.as_str()) {
                    *seen = true;
                    out_lines.push(format!("{k} = {new_val}"));
                    continue;
                }
            }
            out_lines.push(line.to_owned());
        }

        let mut missing: Vec<String> = Vec::new();
        for (k, v) in &updates {
            if map.get(*k).is_some_and(|(_, seen)| !*seen) {
                missing.push(format!("{k} = {v}"));
            }
        }
        out_lines.extend(missing);

        let mut out = out_lines.join(newline);
        out.push_str(newline);
        Self::condense(&out, true)
    }
}

/// A layout for a kind of vehicle: `same` for none, else a layout's name. `None` for neither.
fn parse_class_layout(val: &str) -> Option<Option<SpeedoLayout>> {
    if matches!(val.trim().to_ascii_lowercase().as_str(), "same" | "auto") {
        Some(None)
    } else {
        SpeedoLayout::parse(val).map(Some)
    }
}

fn parse_wheel_btn(val: &str) -> Option<u8> {
    let lo = val.trim().to_ascii_lowercase();
    if matches!(lo.as_str(), "0" | "off" | "none" | "false") {
        return Some(0);
    }
    let digits = lo
        .strip_prefix("btn")
        .or_else(|| lo.strip_prefix('b'))
        .unwrap_or(&lo);
    digits.parse::<u8>().ok().filter(|&n| n <= 128)
}

fn fmt_wheel_btn(n: u8) -> String {
    if n == 0 {
        "off".to_owned()
    } else {
        n.to_string()
    }
}

fn parse_pad_or_off(val: &str) -> Option<u32> {
    let lo = val.to_ascii_lowercase();
    if matches!(lo.as_str(), "0" | "off" | "none" | "false") {
        Some(0)
    } else {
        pad::named(val)
    }
}

pub(crate) fn ini_key_val(raw: &str) -> Option<(&str, &str)> {
    let s = raw.trim_start_matches('\u{feff}').trim();
    if s.is_empty() || s.starts_with('#') || s.starts_with(';') || s.starts_with('[') {
        return None;
    }
    let (k, v) = s.split_once('=')?;
    let key = k.trim();
    if key.is_empty() {
        return None;
    }
    // Preserve literal `;` or `#` when it's a single-char semicolon binding or #RRGGBB hex color.
    let v_trim = v.trim();
    let val = if let Some(rest) = v_trim.strip_prefix('#') {
        let hex = rest.split_whitespace().next().unwrap_or("");
        if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            &v_trim[..7]
        } else {
            ""
        }
    } else if let Some(rest) = v_trim.strip_prefix(';') {
        let after = rest.trim_start();
        if after.is_empty() || after.starts_with('#') {
            ";"
        } else {
            ""
        }
    } else {
        let v = v_trim.split(';').next().unwrap_or("").trim();
        v.split('#').next().unwrap_or("").trim()
    };
    Some((key, val))
}

fn parse_hex_color(raw: &str) -> Option<Option<[u8; 3]>> {
    let s = raw.trim();
    if matches!(
        s.to_ascii_lowercase().as_str(),
        "default" | "auto" | "none" | "off"
    ) {
        return Some(None);
    }
    let hex = s
        .strip_prefix('#')
        .or_else(|| s.strip_prefix("0x"))
        .unwrap_or(s);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Some([r, g, b]))
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_fov_value(raw: &str) -> Option<f32> {
    let s = raw.trim().to_ascii_lowercase();
    if matches!(s.as_str(), "default" | "game" | "off" | "none") {
        return Some(0.0);
    }
    let cleaned = s
        .trim_end_matches("degrees")
        .trim_end_matches("deg")
        .trim_end_matches('\u{b0}')
        .trim();
    let n: f32 = cleaned.parse().ok()?;
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    if n == 0.0 {
        Some(0.0)
    } else {
        Some(n.clamp(MIN_DEG, MAX_DEG))
    }
}

/// Shared live config + INI path so the in-game overlay and Cycle HUD can mutate and persist
/// settings cleanly without fighting the 1-second `IniWatcher`.
struct SharedConfig {
    path: Option<PathBuf>,
    /// The settings in force: the global ones with the active car's own laid over them.
    current: Config,
    /// Our part of the file as last loaded or saved, to tell outside edits from our own saves.
    file_text: Option<String>,
    /// The global settings while the active car has settings of its own, else `None`, when they
    /// are `current`.
    global: Option<Config>,
    /// The model hash of the vehicle the player is in, `0` on foot.
    active: u32,
    /// Edits go to the active car's own settings, not the global ones.
    edit_car: bool,
    /// A car's own settings changed and are not saved yet.
    profiles_dirty: bool,
}

impl SharedConfig {
    fn global(&self) -> Config {
        self.global.unwrap_or(self.current)
    }

    /// Works out the settings in force again, from the global ones and the active car's own.
    fn refresh(&mut self) {
        let global = self.global();
        let own = crate::vehicle_profiles::get(self.active);
        if own.is_empty() {
            self.current = global;
            self.global = None;
        } else {
            self.current = with_car_settings(&global, &own);
            self.global = Some(global);
        }
    }
}

/// `global` with a car's own settings laid over it.
pub(crate) fn with_car_settings(
    global: &Config,
    own: &crate::vehicle_profiles::Settings,
) -> Config {
    let text: String = own.iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
    Config::parse_onto(*global, &text)
}

/// Sorts out an edit made while editing for one car: `before` to `after` is the change to the
/// settings in force. What a car can have of its own goes to its own settings (and is dropped from
/// them when it matches the global value again); the rest goes to the global settings. Returns the
/// car's own settings and the global ones.
fn route_car_edit(
    global: &Config,
    own: &crate::vehicle_profiles::Settings,
    before: &Config,
    after: &Config,
) -> (crate::vehicle_profiles::Settings, Config) {
    let mut own = own.clone();
    let mut rest = String::new();
    let global_pairs = Config::ini_pairs(global);
    let after_pairs = Config::ini_pairs(after);
    for ((key, was), (_, now)) in Config::ini_pairs(before).into_iter().zip(after_pairs) {
        if was == now {
            continue;
        }
        if crate::vehicle_profiles::eligible(key) {
            if global_pairs.iter().any(|(k, v)| *k == key && *v == now) {
                own.remove(key);
            } else {
                own.insert(key.to_owned(), now);
            }
        } else {
            rest.push_str(&format!("{key} = {now}\n"));
        }
    }
    (own, Config::parse_onto(*global, &rest))
}

static SHARED: Mutex<SharedConfig> = Mutex::new(SharedConfig {
    path: None,
    current: Config {
        speedometer: SpeedoUnits::Mph,
        speedometer_boat_knots: false,
        speedometer_lamps: true,
        speedometer_strip: true,
        speedometer_boost: true,
        speedometer_boost_psi: 20.0,
        speedometer_boost_all: false,
        speedometer_popup_avoid: SpeedoPopupMode::MoveAway,
        speedometer_layout: SpeedoLayout::Dial,
        speedometer_layout_bike: None,
        speedometer_layout_boat: None,
        speedometer_layout_air: None,
        speedometer_scale: 1.0,
        speedometer_opacity: 0.80,
        speedometer_x: 98.0,
        speedometer_y: 84.0,
        speedometer_demo: false,
        speedometer_odometer: true,
        speedometer_odometer_per_vehicle: false,
        speedometer_odometer_realism: false,
        hdr_paper_white_nits: 250.0,
        minimap_zoom_driving: 1.0,
        minimap_zoom_on_foot: 1.0,
        gps_best_side: false,
        gps_ignore_one_way: false,
        gps_shortest_distance: false,
        gps_avoid_highways: GpsAvoidHighways::Off,
        gps_route_hud: true,
        gps_route_world: false,
        dial_colors: DialColors {
            low: None,
            mid: None,
            redline: None,
            needle: None,
            gear: None,
            nos: None,
            fuel: None,
            panel: None,
            trim: None,
            text: None,
        },
        manual_enabled: true,
        manual_start_on: false,
        manual_input: InputMode::Auto,
        manual_up: pad::B,
        manual_down: pad::X,
        manual_clutch: pad::LB,
        manual_hands_off: pad::DOWN,
        manual_hud_cycle: pad::B,
        manual_key_up: key::LBRACKET,
        manual_key_down: key::RBRACKET,
        manual_key_clutch: key::MINUS,
        manual_key_toggle: key::EQUALS,
        manual_key_hud_cycle: b'0',
        manual_key_park: b'P',
        manual_over_rev_limit: 1.15,
        manual_idle_creep: true,
        manual_creep_strength: 1.0,
        manual_shift_throttle_cut: true,
        manual_shift_throttle_cut_ms: 120,
        manual_auto_clutch_when_armed: true,
        manual_engine_damage: true,
        manual_engine_damage_scale: 1.0,
        manual_stall_engine: false,
        manual_brake_reverses: false,
        launch_control: LaunchMode::Off,
        exhaust_pops: ExhaustPopMode::Off,
        jake_brake: JakeBrakeMode::Off,
        jake_brake_strength: 1.0,
        kb_soft_throttle: false,
        kb_soft_throttle_cap: 0.45,
        pad_soft_throttle: PadSoftThrottleMode::Off,
        pad_soft_throttle_cap: 0.45,
        signal_left_key: 0xBC,
        signal_right_key: 0xBE,
        signal_left_button: 0,
        signal_right_button: 0,
        cruise_key: b'K',
        cruise_up_key: 0x6B,
        cruise_down_key: 0x6D,
        cruise_button: 0,
        wheel: WheelConfig {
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
            axis_steer: 0,
            axis_gas: 1,
            axis_brake: 5,
            axis_clutch: 6,
            axis_handbrake: -1,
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
            simhub_port: 20777,
        },
        physics_assists: PhysicsAssistConfig {
            abs: false,
            abs_filter_native: true,
            tcs: TcsMode::Off,
            esp: false,
            lsd: false,
            awd: false,
            physics_throttle: true,
        },
        menu_key: key::F6,
        menu_button: pad::RB,
        repair_key: 0,
        repair_button: 0,
        clear_wanted_key: 0,
        clear_wanted_button: 0,
        fuel_key: 0,
        fuel_button: 0,
        register_vehicle_key: 0,
        register_vehicle_button: 0,
        visor_key: 0,
        visor_button: 0,
        hazards_key: 0,
        hazards_button: 0,
        windows_key: 0,
        windows_button: 0,
        first_person: true,
        first_person_driving_only: false,
        phone_focus: true,
        perfect_focus: FocusMode::Close,
        fair_races: true,
        fov_lod_fix: true,
        vehicle_entry_forward: true,
        on_foot_auto_ads: false,
        aim_probe: false,
        traffic_density: 1.0,
        parked_density: 1.0,
        fp_vehicle_exposure_ev: 0.0,
        fp_vehicle_speed_exposure_ev: -1.5,
        drivecam_enabled: true,
        fov_enabled: true,
        third_person_foot: 0.0,
        third_person_vehicle: 0.0,
        first_person_foot: 0.0,
        first_person_vehicle: 0.0,
    },
    file_text: None,
    global: None,
    active: 0,
    edit_car: false,
    profiles_dirty: false,
});

/// The settings in force: the global ones, with the car the player is in laid over them.
pub fn snapshot() -> Config {
    SHARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .current
}

/// Applies an in-memory edit from the overlay menu or Cycle HUD immediately, optionally saving
/// to `villain_fpv.ini`. While editing for a car, what a car can have of its own is saved to it
/// and not to the global settings. Returns the settings in force.
pub fn update_live(mutator: impl FnOnce(&mut Config), persist: bool) -> Config {
    let (cfg, path) = {
        let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        if g.edit_car && g.active != 0 {
            let before = g.current;
            let mut after = before;
            mutator(&mut after);
            let own = crate::vehicle_profiles::get(g.active);
            let (own, global) = route_car_edit(&g.global(), &own, &before, &after);
            crate::vehicle_profiles::set(g.active, own);
            g.global = Some(global);
            g.profiles_dirty = true;
        } else {
            let mut global = g.global();
            mutator(&mut global);
            g.global = Some(global);
        }
        g.refresh();
        (g.current, g.path.clone())
    };
    crate::apply_all(&cfg, false);
    if persist && let Some(p) = path {
        persist_all(&p);
    }
    cfg
}

/// Switches settings to the car the player is in: its own settings go over the global ones and
/// the ones of the car before come off. Called every frame.
pub fn vehicle_tick() {
    let model = crate::drivecam::current_vehicle_seat().map_or(0, |(_, hash)| hash);
    let menu_open = crate::overlay_menu::is_open();
    let in_force = {
        let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        if g.edit_car && (model != g.active || !menu_open) {
            g.edit_car = false;
        }
        if g.active == model {
            return;
        }
        let had_own = !crate::vehicle_profiles::get(g.active).is_empty();
        g.active = model;
        let own = crate::vehicle_profiles::get(model);
        if !had_own && own.is_empty() {
            return;
        }
        g.refresh();
        (g.current, own.contains_key("manual_start_on"))
    };
    let (in_force, starts_in_manual) = in_force;
    crate::apply_all(&in_force, false);
    // A car that has its own choice of starting in manual starts that way each time it is entered.
    if starts_in_manual {
        crate::manual_gearbox::set_manual(in_force.manual_enabled && in_force.manual_start_on);
    }
}

/// Whether edits go to the car the player is in, and not to every car.
pub fn editing_car() -> bool {
    let g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    g.edit_car && g.active != 0
}

/// The model hash of the car the player is in, `0` on foot.
pub fn active_car() -> u32 {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner).active
}

/// Sends edits to the car the player is in (`true`) or to every car. Only a car can be edited for.
pub fn set_editing_car(on: bool) {
    let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    g.edit_car = on && g.active != 0;
}

/// How many settings the car the player is in has of its own.
pub fn car_setting_count() -> usize {
    let active = active_car();
    crate::vehicle_profiles::get(active).len()
}

/// Gives the car the player is in the global settings again.
pub fn reset_car_settings() {
    let (cfg, path) = {
        let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        if g.active == 0 {
            return;
        }
        crate::vehicle_profiles::set(g.active, crate::vehicle_profiles::Settings::new());
        g.profiles_dirty = true;
        g.refresh();
        (g.current, g.path.clone())
    };
    crate::apply_all(&cfg, false);
    if let Some(p) = path {
        persist_all(&p);
    }
}

/// Saves the edit of a vehicle's own layout (see `vehicle_layouts`) to `villain_fpv.ini`.
pub fn save_vehicle_layouts(edit: impl FnOnce(&str) -> String) {
    let path = SHARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .path
        .clone();
    if let Some(p) = path
        && let Some(saved) = settings_file::update(&p, Part::Main, edit)
    {
        let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        g.file_text = Some(saved.text);
    }
}

pub fn save_now() {
    let path = SHARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .path
        .clone();
    if let Some(p) = path {
        persist_all(&p);
    }
}

/// Saves the global settings, and the cars' own when they have changed.
fn persist_all(path: &Path) {
    let (global, dirty) = {
        let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        (g.global(), std::mem::take(&mut g.profiles_dirty))
    };
    persist_to_disk(path, &global);
    if dirty {
        let profiles = crate::vehicle_profiles::all();
        let saved = settings_file::update(path, Part::Main, |old| {
            crate::vehicle_profiles::rewrite(old, &profiles)
        });
        if let Some(saved) = saved {
            let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
            g.file_text = Some(saved.text);
        }
    }
}

pub(crate) fn write_file_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("villain_fpv.ini");
    let tmp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&tmp, content)?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = fs::remove_file(&tmp);
            fs::write(path, content)
        }
    }
}

fn persist_to_disk(path: &Path, cfg: &Config) {
    let saved = settings_file::update(path, Part::Main, |old| Config::update_ini_text(old, cfg));
    if let Some(saved) = saved {
        let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        g.file_text = Some(saved.text);
    }
}

pub struct IniWatcher {
    path: PathBuf,
    stamp: Option<Stamp>,
    /// Changed text seen once, applied when the next read still matches it.
    unsettled: Option<String>,
    pub current: Config,
}

impl IniWatcher {
    pub fn new(path: PathBuf) -> Self {
        if settings_file::is_blank(&path) {
            let migrated = path
                .parent()
                .map(|dir| dir.join("villain_fps.ini"))
                .filter(|legacy| legacy != &path && legacy.exists())
                .and_then(|legacy| fs::read_to_string(legacy).ok());
            if let Some(old) = migrated {
                let _ = fs::write(&path, old);
            } else {
                let _ = fs::write(&path, format!("{}\n", settings_file::HEADER));
            }
        }
        if let Some(dir) = path.parent() {
            let legacy_ini = dir.join("villain_fps.ini");
            if legacy_ini != path && path.exists() && legacy_ini.exists() {
                let _ = fs::remove_file(&legacy_ini);
            }
        }
        settings_file::import_old(&path);
        settings_file::shorten_old(&path);
        let mut w = Self {
            path: path.clone(),
            stamp: None,
            unsettled: None,
            current: Config::default(),
        };
        w.reload(true);
        {
            let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
            g.path = Some(path);
            g.global = Some(w.current);
            g.refresh();
        }
        w
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn reload(&mut self, force: bool) -> bool {
        let _io = settings_file::lock();
        let Some(stamp) = settings_file::stamp(&self.path) else {
            return false;
        };
        if !force && self.stamp == Some(stamp) {
            self.unsettled = None;
            return false;
        }
        let Ok(file) = settings_file::read(&self.path) else {
            return false;
        };
        let text = Part::Main.text(&file).unwrap_or_default().to_owned();
        if !force {
            let (ours, shared_current) = {
                let g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
                (
                    g.file_text
                        .as_deref()
                        .is_some_and(|ours| settings_file::same_text(ours, &text)),
                    g.global(),
                )
            };
            if ours {
                self.unsettled = None;
                // Keep watcher's baseline synced with our own overlay write so a subsequent
                // external revert back to the pre-overlay value is detected as a change.
                self.current = shared_current;
                self.stamp = Some(stamp);
                return false;
            }
            // An editor may still be writing the file, so wait until two reads in a row match.
            if file.trim().is_empty() || self.unsettled.as_ref() != Some(&text) {
                self.unsettled = Some(text);
                return false;
            }
        }
        self.unsettled = None;
        let parsed = Config::parse(&text);
        crate::vehicle_layouts::load(&text);
        crate::vehicle_profiles::load(&text);
        let changed = force || parsed != self.current;
        self.current = parsed;
        self.stamp = Some(stamp);
        let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        g.global = Some(parsed);
        g.refresh();
        g.file_text = Some(text);
        changed
    }
}

/// Removes any leftover legacy `villain_fps` / `villain-fps` binaries, folders, logs, and
/// PengVIn `state.toml` entries beside `villain_fpv` so old versions never double-load.
/// Never deletes `self_filename` if the user manually renamed our binary.
pub fn cleanup_legacy_install(mod_dir: &Path, self_filename: Option<&str>) {
    let self_lo = self_filename.map(|s| s.to_ascii_lowercase());
    let is_self = |name: &str| {
        self_lo
            .as_deref()
            .is_some_and(|s| s == name.to_ascii_lowercase())
    };

    // Delete stale `.old` leftovers first so Windows renames of active locked `.dll`s succeed.
    const LEGACY_FILES: &[&str] = &[
        "villain_fps.dll.old",
        "villain-fps.dll.old",
        "villain_fps.so",
        "libvillain_fps.so",
        "villain-fps.so",
        "libvillain-fps.so",
        "villain_fps.dll",
        "villain-fps.dll",
        "villain_fps.log",
    ];

    for &name in LEGACY_FILES {
        if is_self(name) {
            continue;
        }
        let path = mod_dir.join(name);
        if !path.is_file() {
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => crate::log(&format!("villain-fpv: removed legacy {name}")),
            Err(_) if !name.ends_with(".old") => {
                // On Windows a loaded DLL cannot be unlinked in place, but NTFS allows renaming it
                // so the launcher skips it next launch and we delete the `.old` file then.
                let disabled = mod_dir.join(format!("{name}.old"));
                let _ = fs::remove_file(&disabled);
                if fs::rename(&path, &disabled).is_ok() {
                    crate::log(&format!(
                        "villain-fpv: disabled active legacy {name} -> {name}.old (will delete next launch)"
                    ));
                }
            }
            Err(_) => {}
        }
    }

    for dir_name in ["villain-fps", "villain_fps"] {
        let dir = mod_dir.join(dir_name);
        if !dir.is_dir() {
            continue;
        }
        const SUB_BINS: &[&str] = &[
            "villain_fps.so",
            "libvillain_fps.so",
            "villain-fps.so",
            "libvillain-fps.so",
            "villain_fps.dll",
            "villain-fps.dll",
        ];
        let has_legacy_bin = SUB_BINS.iter().any(|f| dir.join(f).is_file());
        if has_legacy_bin {
            if fs::remove_dir_all(&dir).is_ok() {
                crate::log(&format!("villain-fpv: removed legacy folder {dir_name}/"));
            } else {
                // On Windows a DLL inside a legacy subfolder may be loaded; rename it to `.old`.
                for &bin in SUB_BINS {
                    let p = dir.join(bin);
                    if !p.is_file() {
                        continue;
                    }
                    let disabled = dir.join(format!("{bin}.old"));
                    let _ = fs::remove_file(&disabled);
                    if fs::remove_file(&p).is_err() && fs::rename(&p, &disabled).is_ok() {
                        crate::log(&format!(
                            "villain-fpv: disabled active legacy {dir_name}/{bin} -> {bin}.old"
                        ));
                    }
                }
            }
        }
    }

    let state_path = mod_dir.join(".pengvin").join("state.toml");
    if let Ok(text) = fs::read_to_string(&state_path)
        && let Some(updated) = migrate_pengvin_state_toml(&text)
        && fs::write(&state_path, updated).is_ok()
    {
        crate::log("villain-fpv: migrated state.toml entry from villain_fps");
    }
}

/// Section-aware TOML migration for PengVIn's `.pengvin/state.toml` `[enabled]` table:
/// removes `villain_fps` / `villain-fps` (unquoted or quoted) and inserts `villain_fpv = true`
/// inside `[enabled]` before any subsequent `[section]` header if the legacy entry was `true`.
fn migrate_pengvin_state_toml(text: &str) -> Option<String> {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut in_enabled = false;
    let mut saw_legacy_enabled = false;
    let mut saw_fpv = false;
    let mut changed = false;
    let mut enabled_insert_idx: Option<usize> = None;
    let mut out_lines: Vec<String> = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        let no_comment = strip_toml_comment(trimmed).trim();
        if let Some(sec) = no_comment
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
        {
            in_enabled = sec.trim().eq_ignore_ascii_case("enabled");
            out_lines.push(line.to_owned());
            if in_enabled {
                enabled_insert_idx = Some(out_lines.len());
            }
            continue;
        }
        if in_enabled && let Some((raw_k, raw_v)) = no_comment.split_once('=') {
            let key = raw_k
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_ascii_lowercase();
            let val = raw_v.trim();
            if matches!(key.as_str(), "villain_fps" | "villain-fps") {
                if val.eq_ignore_ascii_case("true") {
                    saw_legacy_enabled = true;
                }
                changed = true;
                continue;
            }
            if matches!(key.as_str(), "villain_fpv" | "villain-fpv") {
                saw_fpv = true;
            }
        }
        out_lines.push(line.to_owned());
        if in_enabled && !trimmed.is_empty() {
            enabled_insert_idx = Some(out_lines.len());
        }
    }

    if !changed {
        return None;
    }
    if saw_legacy_enabled && !saw_fpv {
        if let Some(idx) = enabled_insert_idx {
            out_lines.insert(idx, "villain_fpv = true".to_owned());
        } else {
            out_lines.push("[enabled]".to_owned());
            out_lines.push("villain_fpv = true".to_owned());
        }
    }
    let mut out = out_lines.join(eol);
    out.push_str(eol);
    Some(out)
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..i],
            _ => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_parse_and_name_roundtrip() {
        assert_eq!(key::parse("["), Some(key::LBRACKET));
        assert_eq!(key::parse("]"), Some(key::RBRACKET));
        assert_eq!(key::parse("-"), Some(key::MINUS));
        assert_eq!(key::parse("="), Some(key::EQUALS));
        assert_eq!(key::parse("0"), Some(b'0'));
        assert_eq!(key::parse("F6"), Some(key::F6));
        assert_eq!(key::parse("off"), Some(0));
        assert_eq!(key::name(key::LBRACKET), "[");
        assert_eq!(key::name(key::F6), "F6");
        assert_eq!(key::name(0), "off");
    }

    #[test]
    fn every_layout_name_parses_back_and_the_cycle_visits_them_all() {
        for layout in SpeedoLayout::ALL {
            assert_eq!(SpeedoLayout::parse(layout.as_ini()), Some(layout));
        }
        let mut seen = vec![SpeedoLayout::Dial];
        let mut at = SpeedoLayout::Dial.next_cycle();
        while at != SpeedoLayout::Dial {
            seen.push(at);
            at = at.next_cycle();
        }
        assert_eq!(seen, SpeedoLayout::ALL);
        assert_eq!(SpeedoLayout::Dial.prev_cycle(), SpeedoLayout::Off);
        assert_eq!(SpeedoLayout::parse("bus"), Some(SpeedoLayout::Truck));
        assert_eq!(SpeedoLayout::parse("nonsense"), None);
    }

    #[test]
    fn the_optional_layout_cycle_goes_through_none() {
        let mut at = None;
        let mut visited = 0;
        loop {
            at = SpeedoLayout::cycle_optional(at, true);
            visited += 1;
            if at.is_none() {
                break;
            }
        }
        assert_eq!(visited, SpeedoLayout::ALL.len() + 1);
        assert_eq!(
            SpeedoLayout::cycle_optional(None, false),
            Some(SpeedoLayout::Off)
        );
        assert_eq!(
            SpeedoLayout::cycle_optional(Some(SpeedoLayout::Dial), false),
            None
        );
    }

    #[test]
    fn the_panel_trim_and_text_colours_save_and_load() {
        let mut cfg = Config::default();
        cfg.dial_colors.panel = Some([0x01, 0x02, 0x03]);
        cfg.dial_colors.trim = Some([0x0A, 0x0B, 0x0C]);
        cfg.dial_colors.text = Some([0xF0, 0xE0, 0xD0]);
        let saved = Config::update_ini_text(Config::default_ini(), &cfg);
        assert!(saved.contains("dial_color_panel = #010203"));
        assert!(saved.contains("dial_color_trim = #0A0B0C"));
        assert!(saved.contains("dial_color_text = #F0E0D0"));
        assert_eq!(Config::parse(&saved).dial_colors, cfg.dial_colors);
    }

    #[test]
    fn the_focus_mode_reads_words_and_the_old_true_false_and_cycles() {
        assert_eq!(FocusMode::parse("close"), Some(FocusMode::Close));
        assert_eq!(FocusMode::parse("always"), Some(FocusMode::Always));
        assert_eq!(FocusMode::parse("off"), Some(FocusMode::Off));
        assert_eq!(FocusMode::parse("true"), Some(FocusMode::Close));
        assert_eq!(FocusMode::parse("false"), Some(FocusMode::Off));
        assert_eq!(FocusMode::parse("nonsense"), None);
        assert_eq!(FocusMode::Off.cycle(1), FocusMode::Close);
        assert_eq!(FocusMode::Always.cycle(1), FocusMode::Off);
        assert_eq!(FocusMode::Off.cycle(-1), FocusMode::Always);
        assert_eq!(Config::default().perfect_focus, FocusMode::Close);
    }

    #[test]
    fn the_on_foot_aim_settings_save_and_load_and_start_off() {
        let off = Config::default();
        assert!(!off.on_foot_auto_ads && !off.aim_probe);
        let cfg = Config {
            on_foot_auto_ads: true,
            aim_probe: true,
            ..Config::default()
        };
        let saved = Config::update_ini_text(Config::default_ini(), &cfg);
        assert!(saved.contains("on_foot_auto_ads = true"));
        assert!(saved.contains("aim_probe = true"));
        let back = Config::parse(&saved);
        assert!(back.on_foot_auto_ads && back.aim_probe);
        assert!(Config::parse("first_person_auto_ads = true\n").on_foot_auto_ads);
    }

    #[test]
    fn a_cars_own_settings_go_over_the_global_ones() {
        let global = Config::default();
        let mut own = crate::vehicle_profiles::Settings::new();
        own.insert("exhaust_pops".to_owned(), "sport".to_owned());
        own.insert("assist_abs".to_owned(), "true".to_owned());
        let car = with_car_settings(&global, &own);
        assert_eq!(car.exhaust_pops, ExhaustPopMode::Sport);
        assert!(car.physics_assists.abs);
        assert_eq!(car.speedometer_layout, global.speedometer_layout);
        assert_eq!(with_car_settings(&global, &Default::default()), global);
    }

    #[test]
    fn an_edit_for_one_car_keeps_what_suits_a_car_and_sends_the_rest_to_every_car() {
        let global = Config::default();
        let before = global;
        let mut after = before;
        after.exhaust_pops = ExhaustPopMode::Sport;
        after.physics_assists.abs = true;
        after.menu_key = key::HOME;
        let (own, new_global) = route_car_edit(&global, &Default::default(), &before, &after);
        assert_eq!(own.get("exhaust_pops").map(String::as_str), Some("sport"));
        assert_eq!(own.get("assist_abs").map(String::as_str), Some("true"));
        assert!(!own.contains_key("menu_key"));
        assert_eq!(new_global.menu_key, key::HOME);
        assert_eq!(new_global.exhaust_pops, global.exhaust_pops);
        assert!(!new_global.physics_assists.abs);
    }

    #[test]
    fn setting_a_car_back_to_the_global_value_drops_its_own() {
        let global = Config::default();
        let mut on = global;
        on.exhaust_pops = ExhaustPopMode::Sport;
        let (own, _) = route_car_edit(&global, &Default::default(), &global, &on);
        assert_eq!(own.len(), 1);
        let car = with_car_settings(&global, &own);
        let (own, _) = route_car_edit(&global, &own, &car, &global);
        assert!(own.is_empty());
    }

    #[test]
    #[ignore = "changes the shared settings of the whole process; run it alone"]
    fn editing_for_a_car_changes_only_that_car_and_every_car_still_follows_the_global() {
        let enter = |model: u32| {
            let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
            g.active = model;
            g.refresh();
        };
        enter(0x1111);
        let stock = snapshot().exhaust_pops;
        assert_ne!(stock, ExhaustPopMode::Sport);

        set_editing_car(true);
        assert!(editing_car());
        update_live(|c| c.exhaust_pops = ExhaustPopMode::Sport, false);
        assert_eq!(snapshot().exhaust_pops, ExhaustPopMode::Sport);
        assert_eq!(car_setting_count(), 1);

        enter(0x2222);
        assert_eq!(
            snapshot().exhaust_pops,
            stock,
            "another car keeps the global value"
        );

        // An edit for every car reaches the other car but not the one with its own value.
        set_editing_car(false);
        update_live(|c| c.exhaust_pops = ExhaustPopMode::Loud, false);
        assert_eq!(snapshot().exhaust_pops, ExhaustPopMode::Loud);
        enter(0x1111);
        assert_eq!(snapshot().exhaust_pops, ExhaustPopMode::Sport);

        reset_car_settings();
        assert_eq!(snapshot().exhaust_pops, ExhaustPopMode::Loud);
        assert_eq!(car_setting_count(), 0);

        enter(0);
        update_live(|c| c.exhaust_pops = stock, false);
    }

    #[test]
    fn a_cars_own_settings_survive_a_save_of_the_global_ones() {
        let mut own = crate::vehicle_profiles::Settings::new();
        own.insert("exhaust_pops".to_owned(), "sport".to_owned());
        let profiles = std::collections::BTreeMap::from([(0x1234_abcdu32, own)]);
        let with_car = crate::vehicle_profiles::rewrite(Config::default_ini(), &profiles);
        let saved = Config::update_ini_text(&with_car, &Config::default());
        assert_eq!(crate::vehicle_profiles::parse(&saved), profiles);
        assert_eq!(Config::parse(&saved), Config::default());
    }

    #[test]
    fn the_layouts_for_bikes_boats_and_aircraft_save_and_load() {
        let cfg = Config {
            speedometer_layout_bike: Some(SpeedoLayout::Sport),
            speedometer_layout_boat: Some(SpeedoLayout::Truck),
            speedometer_layout_air: Some(SpeedoLayout::Retro),
            ..Config::default()
        };
        let saved = Config::update_ini_text(Config::default_ini(), &cfg);
        assert!(saved.contains("speedometer_layout_bike = sport"));
        assert!(saved.contains("speedometer_layout_boat = truck"));
        assert!(saved.contains("speedometer_layout_air = retro"));
        let back = Config::parse(&saved);
        assert_eq!(back.speedometer_layout_bike, Some(SpeedoLayout::Sport));
        assert_eq!(back.speedometer_layout_boat, Some(SpeedoLayout::Truck));
        assert_eq!(back.speedometer_layout_air, Some(SpeedoLayout::Retro));
        assert_eq!(
            Config::parse("bike_layout = same\n").speedometer_layout_bike,
            None
        );
    }

    #[test]
    fn update_ini_preserves_comments_and_roundtrips() {
        let mut cfg = Config {
            speedometer_layout: SpeedoLayout::Gear,
            speedometer_scale: 1.35,
            manual_idle_creep: false,
            manual_over_rev_limit: 0.0,
            ..Config::default()
        };
        cfg.dial_colors.low = Some([0x11, 0x22, 0x33]);
        let updated = Config::update_ini_text(Config::default_ini(), &cfg);
        assert!(updated.contains("dial_color_low = #112233"));
        assert!(updated.contains("manual_over_rev_limit = off"));
        let parsed = Config::parse(&updated);
        assert_eq!(parsed.speedometer_layout, SpeedoLayout::Gear);
        assert!((parsed.speedometer_scale - 1.35).abs() < 1e-4);
        assert_eq!(parsed.dial_colors.low, Some([0x11, 0x22, 0x33]));
        assert!(!parsed.manual_idle_creep);
        assert_eq!(parsed.manual_over_rev_limit, 0.0);
    }

    #[test]
    fn saving_lists_only_changed_settings() {
        let mut cfg = Config {
            manual_hands_off: pad::LB,
            ..Config::default()
        };
        let start = "# mine\nmanual_hands_off = LB\nspeed_unit = kmh\n";
        // An old name for a setting must not win over the value now in use.
        let text = Config::update_ini_text(start, &cfg);
        assert_eq!(text, "# mine\nmanual_hands_off = LB\n");
        cfg.speedometer = SpeedoUnits::Kmh;
        let changed = Config::update_ini_text(&text, &cfg);
        assert_eq!(changed, format!("{text}speedometer = kmh\n"));
        cfg.speedometer = SpeedoUnits::Mph;
        assert_eq!(Config::update_ini_text(&changed, &cfg), text);
        assert_eq!(Config::update_ini_text("", &Config::default()), "");
    }

    #[test]
    fn every_key_and_button_survives_a_save() {
        let mut cfg = Config::default();
        for (up, down) in [(pad::X, pad::B), (pad::LEFT, pad::VIEW), (0, 0)] {
            (cfg.manual_up, cfg.manual_down) = (up, down);
            let text = Config::update_ini_text("shift_up = RB\n", &cfg);
            assert_eq!(Config::parse(&text), cfg, "{text}");
        }
        for vk in (0..=u8::MAX).filter(|&vk| key::parse(&key::name(vk)) == Some(vk)) {
            cfg.manual_key_up = vk;
            cfg.manual_key_toggle = vk;
            let text = Config::update_ini_text("", &cfg);
            assert_eq!(Config::parse(&text), cfg, "{text}");
        }
    }

    #[test]
    fn cleanup_legacy_install_removes_old_files_folders_and_state() {
        let dir =
            std::env::temp_dir().join(format!("villain_fpv_legacy_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".pengvin")).unwrap();
        fs::create_dir_all(dir.join("villain-fps")).unwrap();
        fs::write(dir.join("villain_fps.so"), b"old").unwrap();
        fs::write(dir.join("villain_fps.dll"), b"old").unwrap();
        fs::write(dir.join("villain_fps.dll.old"), b"old").unwrap();
        fs::write(dir.join("villain_fpv.so"), b"new").unwrap();
        fs::write(dir.join("villain-fps/libvillain_fps.so"), b"old").unwrap();
        fs::write(
            dir.join(".pengvin/state.toml"),
            "[enabled]\nvillain-wear = true\nvillain_fps = true\n",
        )
        .unwrap();

        cleanup_legacy_install(&dir, Some("villain_fpv.so"));

        assert!(!dir.join("villain_fps.so").exists());
        assert!(!dir.join("villain_fps.dll").exists());
        assert!(!dir.join("villain_fps.dll.old").exists());
        assert!(!dir.join("villain-fps").exists());
        assert!(dir.join("villain_fpv.so").exists());
        let st = fs::read_to_string(dir.join(".pengvin/state.toml")).unwrap();
        assert!(st.contains("villain-wear = true"));
        assert!(st.contains("villain_fpv = true"));
        assert!(!st.contains("villain_fps"));

        // Self-protection: never delete self if renamed to villain_fps.so.
        fs::write(dir.join("villain_fps.so"), b"self").unwrap();
        cleanup_legacy_install(&dir, Some("villain_fps.so"));
        assert!(dir.join("villain_fps.so").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn semicolon_binding_roundtrips_through_ini() {
        assert_eq!(key::name(0xBA), "SEMICOLON");
        assert_eq!(key::parse("SEMICOLON"), Some(0xBA));
        assert_eq!(key::parse(";"), Some(0xBA));

        // Literal `;` in user-edited INI must parse as 0xBA (not stripped as comment).
        let cfg_lit = Config::parse("menu_key = ;\nvisor_key = ; # comment\n");
        assert_eq!(cfg_lit.menu_key, 0xBA);
        assert_eq!(cfg_lit.visor_key, 0xBA);

        // Serializing writes SEMICOLON and round-trips cleanly.
        let updated = Config::update_ini_text(Config::default_ini(), &cfg_lit);
        assert!(updated.contains("menu_key = SEMICOLON"));
        assert!(updated.contains("visor_key = SEMICOLON"));
        let reparsed = Config::parse(&updated);
        assert_eq!(reparsed.menu_key, 0xBA);
        assert_eq!(reparsed.visor_key, 0xBA);
    }

    #[test]
    fn state_toml_migration_stays_in_enabled_section_with_quotes_and_comments() {
        let toml = concat!(
            "[enabled]\n",
            "\"villain-fps\" = true # legacy mod\n",
            "other = true\n",
            "\n",
            "[order]\n",
            "villain_fps = 1\n",
        );
        let migrated = migrate_pengvin_state_toml(toml).expect("should migrate");
        let enabled_pos = migrated.find("[enabled]").unwrap();
        let fpv_pos = migrated.find("villain_fpv = true").unwrap();
        let order_pos = migrated.find("[order]").unwrap();
        assert!(
            enabled_pos < fpv_pos && fpv_pos < order_pos,
            "villain_fpv must be placed inside [enabled], got:\n{migrated}"
        );
        assert!(
            migrated.contains("villain_fps = 1"),
            "other sections untouched"
        );
        assert!(!migrated[..order_pos].contains("villain-fps"));
    }

    #[test]
    fn gps_routing_settings_and_presets_round_trip() {
        let smart = Config::parse("gps_preset = smart\ngps_avoid_highways = bikes\n");
        assert!(smart.gps_best_side);
        assert!(smart.gps_ignore_one_way);
        assert!(!smart.gps_shortest_distance);
        assert_eq!(smart.gps_avoid_highways, GpsAvoidHighways::BikesScooters);

        let saved = Config::update_ini_text("", &smart);
        assert_eq!(Config::parse(&saved), smart);

        let stock = Config::parse(Config::default_ini());
        assert!(!stock.gps_best_side);
        assert!(!stock.gps_ignore_one_way);
        assert!(!stock.gps_shortest_distance);
        assert_eq!(stock.gps_avoid_highways, GpsAvoidHighways::Off);
    }

    #[test]
    fn hazard_and_window_keys_round_trip() {
        let text = "hazards_key = H\nhazards_button = LB\nwindows_key = J\nwindows_button = X\n";
        let c = Config::parse(text);
        assert_eq!((c.hazards_key, c.windows_key), (b'H', b'J'));
        assert_eq!((c.hazards_button, c.windows_button), (pad::LB, pad::X));
        let d = Config::parse(Config::default_ini());
        assert_eq!((d.hazards_key, d.hazards_button), (0, 0));
        assert_eq!((d.windows_key, d.windows_button), (0, 0));
    }

    #[test]
    fn ini_watcher_detects_external_revert_after_self_write() {
        // Menu tests save to the file of the newest watcher, so they must not run alongside this.
        let _guard = crate::overlay_menu::TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let dir =
            std::env::temp_dir().join(format!("villain_fpv_revert_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("villain_fpv.ini");
        fs::write(&path, Config::default_ini()).unwrap();

        let mut watcher = IniWatcher::new(path.clone());
        assert_eq!(watcher.current.speedometer, SpeedoUnits::Mph);

        // Simulate overlay writing a change (`kmh`).
        let mut modified = watcher.current;
        modified.speedometer = SpeedoUnits::Kmh;
        {
            let mut g = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
            g.current = modified;
        }
        persist_to_disk(&path, &modified);
        // Self-write returns false (no reload) but syncs watcher.current -> kmh.
        assert!(!watcher.reload(false));
        assert_eq!(watcher.current.speedometer, SpeedoUnits::Kmh);

        // External user reverts the file back to `mph` (with different len/content so stamp differs).
        let reverted = format!("{}\n# user reverted\n", Config::default_ini());
        fs::write(&path, reverted).unwrap();
        // The first read only notes the change, the second matching one applies it.
        assert!(!watcher.reload(false));
        assert_eq!(watcher.current.speedometer, SpeedoUnits::Kmh);
        assert!(watcher.reload(false));
        assert_eq!(watcher.current.speedometer, SpeedoUnits::Mph);

        // A file caught half written never replaces the settings.
        let kmh = Config::default_ini().replace("speedometer = mph", "speedometer = kmh");
        fs::write(&path, kmh).unwrap();
        assert!(!watcher.reload(false) && watcher.reload(false));
        assert_eq!(watcher.current.speedometer, SpeedoUnits::Kmh);
        for half in ["", "speedometer_"] {
            fs::write(&path, half).unwrap();
            assert!(!watcher.reload(false));
            assert_eq!(watcher.current.speedometer, SpeedoUnits::Kmh);
        }
        fs::write(&path, "").unwrap();
        assert!(!watcher.reload(false) && !watcher.reload(false));
        assert_eq!(watcher.current.speedometer, SpeedoUnits::Kmh);

        // Another part saving to the same file keeps live edits that are not saved yet.
        let mut live = watcher.current;
        live.speedometer = SpeedoUnits::Off;
        persist_to_disk(&path, &watcher.current);
        SHARED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .current = live;
        settings_file::update(&path, Part::Camera, |_| "enabled = false\n".into()).unwrap();
        assert!(!watcher.reload(false) && !watcher.reload(false));
        assert_eq!(snapshot().speedometer, SpeedoUnits::Off);
        persist_to_disk(&path, &live);
        let camera = settings_file::read_part(&path, Part::Camera).unwrap();
        assert_eq!(camera, "enabled = false\n");

        let _ = fs::remove_dir_all(&dir);
    }
}
