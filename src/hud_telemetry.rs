//! Read-only HUD telemetry for Villain-FPV (retail `1.0.2.1`, Linux PengVIn + Windows):
//!
//! 1. **Vehicle Indicator Lamps ("idiot lights")** — headlights (low/high beam), boat underglow,
//!    boat anchor, check engine (warn <70% / critical <20%), debounced driven wheel slip,
//!    aircraft landing gear, native turn signals, and active nitrous.
//!    Adapted from Vinxai/YetAnotherSimpleSpeedo (MIT, Copyright (c) 2026 Vinxai).
//! 2. **Smart Speedometer HUD Dodge** — reads the title's UI layout tree (bottom-right card stack,
//!    button prompts, race activity display, wide panels, HUD-hidden state, cinematic camera) and
//!    computes smooth critically-damped `(dx, dy, alpha)` so the speedometer lifts above phone
//!    cards/calls/races and slides left of prompts/panels without bobbing.
//!    Adapted from Vinxai/YetAnotherSimpleSpeedo (MIT, Copyright (c) 2026 Vinxai).
//! 3. **GPS Route in HUD (Turn-by-Turn)** — reads the active map/x3GPS/mission route from
//!    `GPS_MGR` (`+0x07BC7E88`) and computes next turn angle/distance and remaining distance.
//!    Adapted from evaildev/DriveHUD (GPL-3.0-or-later).
//!
//! Every memory read goes through `crate::read_mem` — zero hooks, zero writes, zero native calls,
//! crash-safe on the overlay render thread.

use std::f32::consts::PI;
use std::sync::atomic::Ordering::Relaxed;

use crate::config::SpeedoPopupMode;

// ---- Build 1.0.2.1 RVAs & offsets ------------------------------------------

const LOCAL_PLAYER: usize = 0x0AB5_6E38;
const ENTITY_TYPE_VEHICLE: u8 = 2;
const ENTITY_TYPE_PED: u8 = 3;
const MODEL_TYPE_MASK: u8 = 0x07;
const MODEL_TYPE_VEHICLE: u8 = 5;
const VEH_MODEL_TYPE_OFF: usize = 0x1DC;
const ENT_POS_OFF: usize = 0x70;
const ENT_SEC_OFF: usize = 0x7C;
const SECTOR_SIZE_M: f32 = 32.0;

struct CompStore {
    stride: usize,
    map: usize,
    pools: usize,
}

const PED_COMPS: CompStore = CompStore {
    stride: 0x0ABB_EECC,
    map: 0x0ABB_EED8,
    pools: 0x0ABB_EEE8,
};
const VEH_COMPS: CompStore = CompStore {
    stride: 0x0ABB_DFE4,
    map: 0x0ABB_DFF0,
    pools: 0x0ABB_E000,
};

const PED_COMP_VEH_ALT: u32 = 0x46;
const PED_COMP_VEHICLE: u32 = 0x47;
const PED_IN_VEHICLE_BIT: u32 = 0x20;
const PED_ALT_VEHICLE_BIT: u32 = 0x800;

const VEH_COMP_POWERTRAIN: u32 = 0x12;
const VEH_COMP_LANDING_GEAR: u32 = 0x1A;
const VEH_COMP_LIGHTS: u32 = 0x1C;
const VEH_COMP_HULL: u32 = 0x2A;
const VEH_COMP_HULL2: u32 = 0x30;
const VEH_COMP_DRIVETRAIN: u32 = 0x32;

const KINDS_TABLE: usize = 0x0ABB_F3B0;
const KIND_STRIDE: usize = 0x238;
const COMMON_FIELD_ENGINE_DAMAGE: usize = 0x4D;

const LIGHT_GROUPS_GLOBAL: usize = 0x0763_B510;
const LIGHT_NAMES_GLOBAL: usize = 0x0763_B518;
// Left indicator, right indicator, low beam, high beam, boat underglow
const LIGHT_HASHES: [u32; 5] = [
    0xE91D_4563,
    0xF9C8_D7FC,
    0xC6A2_C4F2,
    0xE3A0_BAC9,
    0x7A89_0C87,
];

// UI tree globals (YetAnotherSimpleSpeedo, 1.0.2.1)
const UI_LAYOUT_GLOBAL: usize = 0x074E_1860;
const UI_LAYOUT_VTABLE: usize = 0x062E_BA80;
const UI_ROOT_A: usize = 0x074E_40B0;
const UI_ROOT_LAYER: usize = 0x074E_C7E0;
const UI_ROOT_PROMPTS: usize = 0x074F_2870;
const UI_ROOT_VTABLE: usize = 0x0631_0BD0;
const UI_ELEM_VTABLE: usize = 0x0631_AD00;
const CINEMATIC_GLOBAL: usize = 0x098C_1478;
const MSG_MGR_GLOBAL: usize = 0x09E2_49B0;

const K_COLUMN: [u32; 5] = [
    0x5D7D_553F,
    0x8A59_6BB3,
    0x521B_F930,
    0x5E5A_F3EA,
    0xBF1F_310E,
];
const K_PROMPTS: [u32; 6] = [
    0x8C7C_61E8,
    0x8A59_6BB3,
    0x07D0_E461,
    0x817F_94DE,
    0xF26B_8A3A,
    0x35E6_8B68,
];
const K_MAP: [u32; 6] = [
    0x5D7D_553F,
    0x8A59_6BB3,
    0xFE95_B939,
    0xA906_6DF6,
    0x2626_9827,
    0xAA6D_871E,
];
const K_LAYER: [u32; 2] = [0x24F6_1680, 0x92A2_F722];
const K_STACK: u32 = 0xC600_E536;
const K_ACTIVITY: u32 = 0xC779_FD23;
const K_PANELS: [u32; 2] = [0x0E1A_AF4F, 0x3758_F040];
const K_ACTIVITY_BODY: u32 = 0xA233_6F11;
const K_PLACE_ROW: u32 = 0x5944_0A75;
const K_PLACE_TEXT: u32 = 0x3248_26A4;
const K_COLUMN_LEFT: f32 = 2912.0;

// GPS route manager (DriveHUD, 1.0.2.1)
const GPS_MGR_GLOBAL: usize = 0x07BC_7E88;
const GPS_SLOTS_OFF: usize = 0x30;
const GPS_SLOT_COUNT: usize = 4;
const GPS_SLOT_SIZE: usize = 0x2_FB90;
const GPS_COUNT_OFF: usize = 0x10;
const GPS_MAX_POINTS: i32 = 0x9FF;
const GPS_POINTS_OFF: usize = 0xA0;
const GPS_POINT_STRIDE: usize = 16;
const GPS_IN_USE_OFF: usize = 0x2_F990;
const GPS_COLOR_OFF: usize = 0x2_F9B0;
const GPS_ON_MAP_OFF: usize = 0x2_FA49;
const GPS_PLAYER_AT_OFF: usize = 0x2_FA7C;
const GPS_COLOR_WAYPOINT: u32 = 0x2799_C363;
const GPS_COLOR_OBJECTIVE: u32 = 0x0490_DEB3;

#[inline]
fn ptr_ok(p: usize) -> bool {
    p >= 0x1_0000 && (p >> 47) == 0 && (p & 3) == 0
}

#[inline]
fn addr_ok(addr: usize) -> bool {
    addr >= 0x1_0000 && (addr >> 47) == 0
}

#[inline]
fn read_at<T: Copy>(addr: usize) -> Option<T> {
    if !addr_ok(addr) {
        return None;
    }
    crate::read_mem::<T>(addr)
}

#[inline]
fn read_global<T: Copy>(base: usize, rva: usize) -> Option<T> {
    crate::read_mem::<T>(base.checked_add(rva)?)
}

fn comp_lookup_raw(rows: usize, cols: usize, width: u32, handle: u32, col: u32) -> Option<usize> {
    if !addr_ok(rows) || (rows & 1) != 0 || !ptr_ok(cols) || width == 0 || col >= width {
        return None;
    }
    let idx = (handle & 0x1_FFFF) as usize;
    let place = read_at::<u16>(rows.checked_add((idx * (width as usize) + (col as usize)) * 2)?)?;
    if place == 0xFFFF {
        return None;
    }
    let entry = cols.checked_add((col as usize) * 16)?;
    let start = read_at::<usize>(entry)?;
    let size = read_at::<usize>(entry + 8)?;
    if !ptr_ok(start) || size == 0 || size > 0x10_0000 {
        return None;
    }
    start.checked_add((place as usize) * size)
}

fn comp_lookup(base: usize, store: &CompStore, handle: u32, col: u32) -> Option<usize> {
    let width = read_global::<u32>(base, store.stride)?;
    let rows = read_global::<usize>(base, store.map)?;
    let cols = read_global::<usize>(base, store.pools)?;
    comp_lookup_raw(rows, cols, width, handle, col)
}

fn common_comp(base: usize, handle: u32, field_off: usize) -> Option<usize> {
    let kind_idx = ((handle >> 17) & 31) as usize;
    let kind_base = base.checked_add(KINDS_TABLE + kind_idx * KIND_STRIDE)?;
    let col = read_at::<u8>(kind_base + field_off)?;
    if col == 0xFF {
        return None;
    }
    let width = read_at::<u32>(kind_base + 0x14)?;
    let rows = read_at::<usize>(kind_base + 0x20)?;
    let cols = read_at::<usize>(kind_base + 0x30)?;
    comp_lookup_raw(rows, cols, width, handle, u32::from(col))
}

fn owner_matches(comp: usize, expected_owner: usize) -> bool {
    read_at::<usize>(comp + 8).is_some_and(|raw| (raw & !0xF) == expected_owner)
}

fn read_entity_pos(ent: usize) -> Option<[f32; 3]> {
    let pos = read_at::<[f32; 3]>(ent + ENT_POS_OFF)?;
    let sec = read_at::<[i16; 2]>(ent + ENT_SEC_OFF)?;
    if !pos[0].is_finite() || !pos[1].is_finite() || !pos[2].is_finite() {
        return None;
    }
    Some([
        f32::from(sec[0]) * SECTOR_SIZE_M + pos[0],
        f32::from(sec[1]) * SECTOR_SIZE_M + pos[1],
        pos[2],
    ])
}

/// Reads `(veh_ptr, veh_handle, veh_type)` for the vehicle the local player is seated in.
fn current_vehicle(base: usize) -> Option<(usize, u32, u32)> {
    let ped = read_global::<usize>(base, LOCAL_PLAYER)?;
    if !ptr_ok(ped) || read_at::<u8>(ped + 0x30)? != ENTITY_TYPE_PED {
        return None;
    }
    let ped_handle = read_at::<u32>(ped + 0x9C)?;
    let mut veh = 0usize;
    if let Some(comp) = comp_lookup(base, &PED_COMPS, ped_handle, PED_COMP_VEHICLE)
        && owner_matches(comp, ped)
    {
        let flags = read_at::<u32>(comp + 0x10).unwrap_or(0);
        if (flags & PED_IN_VEHICLE_BIT) != 0 {
            veh = read_at::<usize>(comp + 0x898).unwrap_or(0) & !0xF;
        } else if (flags & PED_ALT_VEHICLE_BIT) != 0 {
            veh = read_at::<usize>(comp + 0x8E8).unwrap_or(0) & !0xF;
        }
    }
    if veh == 0
        && let Some(comp) = comp_lookup(base, &PED_COMPS, ped_handle, PED_COMP_VEH_ALT)
        && owner_matches(comp, ped)
        && read_at::<u8>(comp + 0xDB2).is_some_and(|f| (f & 1) != 0)
    {
        veh = read_at::<usize>(comp + 0xDA0).unwrap_or(0) & !0xF;
    }
    if !ptr_ok(veh) || read_at::<u8>(veh + 0x30)? != ENTITY_TYPE_VEHICLE {
        return None;
    }
    let veh_handle = read_at::<u32>(veh + 0x9C)?;
    if veh_handle == 0 {
        return None;
    }
    let vt = read_at::<usize>(veh + 0x20)
        .filter(|&mi| ptr_ok(mi))
        .filter(|&mi| {
            read_at::<u8>(mi + 0x99).is_some_and(|t| (t & MODEL_TYPE_MASK) == MODEL_TYPE_VEHICLE)
        })
        .and_then(|mi| read_at::<u32>(mi + VEH_MODEL_TYPE_OFF))
        .unwrap_or(0);
    Some((veh, veh_handle, vt))
}

/// The game's vehicle type for a motorcycle.
const VEH_TYPE_BIKE: u32 = 7;

/// Whether the player is seated on a motorcycle.
pub fn on_motorbike(base: usize) -> bool {
    current_vehicle(base).is_some_and(|(_, _, model_type)| model_type == VEH_TYPE_BIKE)
}

fn vehicle_kind(model_type: u32) -> VehicleKind {
    match model_type {
        1 | 5 | 6 => VehicleKind::Aircraft,
        9..=11 => VehicleKind::Boat,
        _ => VehicleKind::Road,
    }
}

// ============================================================================
// Turbo boost (read from the engine object; zero hooks, zero writes)
// ============================================================================

/// Powertrain component: engine count and the first engine's pointer (the fields the drivecam reads).
const POWER_ENGINE_COUNT_OFF: usize = 0xEC;
const POWER_ENGINES_OFF: usize = 0xF0;
/// Engine object: its data, and the turbo level the game steps every update. The level runs from
/// -1 (vacuum) to +1 (full boost) and is the `boost` of the game's torque function, which scales
/// torque by `0.5 * boost + 0.5` between the two turbo torque changes below.
const ENGINE_DATA_OFF: usize = 0x10;
const ENGINE_BOOST_OFF: usize = 0x44;
/// Engine data: torque change at full boost and with no boost (`fTurboTorqueIncrease`,
/// `fTurboTorqueReduction`). Both are 0 on an engine without a turbo.
const DATA_TURBO_INCREASE_OFF: usize = 0x50;
const DATA_TURBO_REDUCTION_OFF: usize = 0x54;
/// Any turbo torque change smaller than this counts as none.
const TURBO_EPSILON: f32 = 1e-3;

/// The engine has a turbo: the game gives it a torque change.
pub fn has_turbo(increase: f32, reduction: f32) -> bool {
    increase.is_finite()
        && reduction.is_finite()
        && (increase.abs() > TURBO_EPSILON || reduction.abs() > TURBO_EPSILON)
}

/// The game's turbo level kept to `-1.0..=1.0`; `None` for a value that cannot be one. (A little
/// past the range is rounding; the game clamps the level to it every update.)
pub fn boost_level_checked(level: f32) -> Option<f32> {
    (level.is_finite() && (-1.5..=1.5).contains(&level)).then(|| level.clamp(-1.0, 1.0))
}

static BOOST_LOGGED_ENGINE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The player's turbo level, `-1.0` (vacuum) to `1.0` (full boost), read live from the engine.
/// `None` on foot, in an aircraft or boat, or (unless `any_car`) in a car whose engine data has no
/// turbo.
pub fn boost_level(base: usize, any_car: bool) -> Option<f32> {
    let (veh, handle, model_type) = current_vehicle(base)?;
    if vehicle_kind(model_type) != VehicleKind::Road {
        return None;
    }
    let power = comp_lookup(base, &VEH_COMPS, handle, VEH_COMP_POWERTRAIN)?;
    if !owner_matches(power, veh) || read_at::<u32>(power + POWER_ENGINE_COUNT_OFF)? == 0 {
        return None;
    }
    let engine = read_at::<usize>(power + POWER_ENGINES_OFF).filter(|&p| ptr_ok(p))?;
    let data = read_at::<usize>(engine + ENGINE_DATA_OFF).filter(|&p| ptr_ok(p))?;
    let increase = read_at::<f32>(data + DATA_TURBO_INCREASE_OFF)?;
    let reduction = read_at::<f32>(data + DATA_TURBO_REDUCTION_OFF)?;
    let level = read_at::<f32>(engine + ENGINE_BOOST_OFF)?;
    if BOOST_LOGGED_ENGINE.swap(engine, Relaxed) != engine {
        crate::log(&format!(
            "boost gauge: engine {engine:#x} turbo torque +{increase:.3} / {reduction:.3}, level {level:.3} ({})",
            if has_turbo(increase, reduction) {
                "turbo"
            } else {
                "no turbo, gauge hidden"
            }
        ));
    }
    if !any_car && !has_turbo(increase, reduction) {
        return None;
    }
    boost_level_checked(level)
}

// ============================================================================
// 1. Vehicle Indicator Lamps (YetAnotherSimpleSpeedo, MIT)
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VehicleKind {
    #[default]
    Road,
    Boat,
    Aircraft,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LandingGear {
    #[default]
    None,
    Down,
    Moving,
    Up,
    Broken,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleLamps {
    pub kind: VehicleKind,
    pub left_ind: bool,
    pub right_ind: bool,
    pub low_beam: bool,
    pub high_beam: bool,
    pub has_underglow: bool,
    pub underglow: bool,
    pub anchored: bool,
    pub landing_gear: LandingGear,
    pub engine_warn: bool,
    pub engine_critical: bool,
    pub wheelspin: bool,
    pub nitrous_active: bool,
}

#[derive(Clone, Copy, Default)]
struct WheelSlot {
    addr: usize,
    radius: f32,
    driven: bool,
}

/// Comes on after 30 ms of sustained wheelspin and stays lit for 200 ms to avoid flicker.
#[derive(Clone, Copy, Default)]
struct SlipDebouncer {
    since_s: Option<f64>,
    until_s: f64,
}

impl SlipDebouncer {
    fn reset(&mut self) {
        self.since_s = None;
        self.until_s = 0.0;
    }

    fn update(&mut self, slipping: bool, now_s: f64) -> bool {
        if !slipping {
            self.since_s = None;
        } else {
            let start = *self.since_s.get_or_insert(now_s);
            if now_s - start >= 0.030 {
                self.until_s = now_s + 0.200;
            }
        }
        now_s < self.until_s
    }
}

pub struct LampReader {
    light_bits: [u8; 5],
    lights_resolved: bool,
    last_veh: usize,
    underglow_checked: bool,
    has_underglow: bool,
    wheel_count: usize,
    wheels: [WheelSlot; 16],
    slip: SlipDebouncer,
}

impl LampReader {
    pub const fn new() -> Self {
        Self {
            light_bits: [64; 5],
            lights_resolved: false,
            last_veh: 0,
            underglow_checked: false,
            has_underglow: false,
            wheel_count: 0,
            wheels: [WheelSlot {
                addr: 0,
                radius: 0.0,
                driven: false,
            }; 16],
            slip: SlipDebouncer {
                since_s: None,
                until_s: 0.0,
            },
        }
    }

    fn resolve_lights(&mut self, base: usize) -> bool {
        if self.lights_resolved {
            return true;
        }
        let Some(blocks) = read_global::<u32>(base, LIGHT_GROUPS_GLOBAL) else {
            return false;
        };
        let Some(table) = read_global::<usize>(base, LIGHT_NAMES_GLOBAL) else {
            return false;
        };
        if blocks == 0 || blocks > 64 || !ptr_ok(table) {
            return false;
        }
        for i in 0..(blocks as usize) {
            let Some(block) = read_at::<[u8; 144]>(table + i * 144) else {
                break;
            };
            for k in 0..16 {
                if (block[k] & 0x80) != 0 {
                    continue;
                }
                let off = 16 + k * 8;
                let name = u32::from_le_bytes([
                    block[off],
                    block[off + 1],
                    block[off + 2],
                    block[off + 3],
                ]);
                let bit = u32::from_le_bytes([
                    block[off + 4],
                    block[off + 5],
                    block[off + 6],
                    block[off + 7],
                ]);
                if bit < 64 {
                    for (slot, &hash) in LIGHT_HASHES.iter().enumerate() {
                        if name == hash {
                            self.light_bits[slot] = bit as u8;
                        }
                    }
                }
            }
        }
        self.lights_resolved = self.light_bits[..4].iter().all(|&b| b < 64);
        self.lights_resolved
    }

    fn reset_vehicle(&mut self, veh: usize) {
        self.last_veh = veh;
        self.underglow_checked = false;
        self.has_underglow = false;
        self.wheel_count = 0;
        self.slip.reset();
    }

    pub fn sample(&mut self, base: usize, now_s: f64) -> VehicleLamps {
        let Some((veh, handle, vt)) = current_vehicle(base) else {
            if self.last_veh != 0 {
                self.reset_vehicle(0);
            }
            return VehicleLamps::default();
        };
        if veh != self.last_veh {
            self.reset_vehicle(veh);
        }

        let kind = vehicle_kind(vt);
        let mut out = VehicleLamps {
            kind,
            ..VehicleLamps::default()
        };

        // Powertrain: throttle (for wheelspin guard) and active nitrous flag.
        let mut throttle = 0.0f32;
        if let Some(pt) = comp_lookup(base, &VEH_COMPS, handle, VEH_COMP_POWERTRAIN)
            && owner_matches(pt, veh)
        {
            throttle = read_at::<f32>(pt + 0x128)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let bottle = read_at::<f32>(pt + 0xA8).unwrap_or(0.0);
            if bottle > 0.0 && bottle.is_finite() {
                out.nitrous_active = read_at::<u8>(pt + 0xAC).unwrap_or(0) != 0;
            }
        }

        // Engine damage (common component 0x4D, +0x70 = 0..1 damage; warn <0.7 health, crit <0.2).
        if let Some(dmg_comp) = common_comp(base, handle, COMMON_FIELD_ENGINE_DAMAGE)
            && owner_matches(dmg_comp, veh)
            && let Some(dmg) = read_at::<f32>(dmg_comp + 0x70)
            && (0.0..=1.0).contains(&dmg)
        {
            let health = 1.0 - dmg;
            out.engine_warn = health < 0.7;
            out.engine_critical = health < 0.2;
        }

        // Lights (indicators, low/high beam, boat underglow).
        if self.resolve_lights(base)
            && let Some(lamps) = comp_lookup(base, &VEH_COMPS, handle, VEH_COMP_LIGHTS)
            && owner_matches(lamps, veh)
            && let Some(mask) = read_at::<u64>(lamps + 0x20)
        {
            let lit = |idx: usize| -> bool {
                let bit = self.light_bits[idx];
                bit < 64 && ((mask >> bit) & 1) != 0
            };
            if kind == VehicleKind::Boat {
                if !self.underglow_checked {
                    self.underglow_checked = true;
                    if let (Some(cnt), Some(list)) =
                        (read_at::<u32>(lamps + 0x6C), read_at::<usize>(lamps + 0x70))
                        && cnt <= 64
                        && ptr_ok(list)
                    {
                        for i in 0..(cnt as usize) {
                            if let Some(grp) = read_at::<usize>(list + i * 0x28 + 8)
                                && ptr_ok(grp)
                                && read_at::<u32>(grp + 0x10) == Some(LIGHT_HASHES[4])
                            {
                                self.has_underglow = true;
                                break;
                            }
                        }
                    }
                }
                out.has_underglow = self.has_underglow;
                out.underglow = self.has_underglow && lit(4);
            } else if kind == VehicleKind::Road {
                out.left_ind = lit(0);
                out.right_ind = lit(1);
                out.low_beam = lit(2);
                out.high_beam = lit(3);
            }
        }

        // Boat anchor (component 0x2A +0x118 & 1, fallback 0x30 +0x7E8 & 1).
        if kind == VehicleKind::Boat {
            if let Some(hull) = comp_lookup(base, &VEH_COMPS, handle, VEH_COMP_HULL)
                && owner_matches(hull, veh)
            {
                out.anchored = read_at::<u8>(hull + 0x118).is_some_and(|s| (s & 1) != 0);
            } else if let Some(hull2) = comp_lookup(base, &VEH_COMPS, handle, VEH_COMP_HULL2)
                && owner_matches(hull2, veh)
            {
                out.anchored = read_at::<u8>(hull2 + 0x7E8).is_some_and(|s| (s & 1) != 0);
            }
        }

        // Aircraft retractable landing gear (component 0x1A: +0x14 != 0, +0x40 state).
        if kind == VehicleKind::Aircraft
            && let Some(lg) = comp_lookup(base, &VEH_COMPS, handle, VEH_COMP_LANDING_GEAR)
            && owner_matches(lg, veh)
            && read_at::<u32>(lg + 0x14).unwrap_or(0) != 0
            && let Some(state) = read_at::<u32>(lg + 0x40)
        {
            out.landing_gear = match state {
                5..=8 => LandingGear::Moving,
                9..=12 => LandingGear::Up,
                13 => LandingGear::Broken,
                _ => LandingGear::Down,
            };
        }

        // Driven wheel slip (road vehicles under throttle).
        let mut raw_slip = false;
        if kind == VehicleKind::Road
            && throttle > 0.05
            && let Some(dt_comp) = comp_lookup(base, &VEH_COMPS, handle, VEH_COMP_DRIVETRAIN)
            && owner_matches(dt_comp, veh)
        {
            if self.wheel_count == 0
                && let (Some(cnt), Some(list)) = (
                    read_at::<u32>(dt_comp + 0x94),
                    read_at::<usize>(dt_comp + 0x98),
                )
                && (1..=16).contains(&cnt)
                && ptr_ok(list)
            {
                let mut ok = true;
                for (i, slot) in self.wheels.iter_mut().enumerate().take(cnt as usize) {
                    let Some(wptr) = read_at::<usize>(list + i * 8) else {
                        ok = false;
                        break;
                    };
                    let (Some(flags), Some(radius)) =
                        (read_at::<u32>(wptr + 0x1198), read_at::<f32>(wptr + 0x1290))
                    else {
                        ok = false;
                        break;
                    };
                    *slot = WheelSlot {
                        addr: wptr,
                        radius: if radius.is_finite() { radius } else { 0.0 },
                        driven: (flags & 0x10) != 0,
                    };
                }
                if ok {
                    self.wheel_count = cnt as usize;
                }
            }
            for &w in self.wheels.iter().take(self.wheel_count) {
                if !w.driven || w.radius <= 0.0 {
                    continue;
                }
                if read_at::<u32>(w.addr + 0xA0).unwrap_or(0) == 0 {
                    continue;
                }
                let (Some(turning), Some(road)) = (
                    read_at::<f32>(w.addr + 0x14),
                    read_at::<f32>(w.addr + 0xB94),
                ) else {
                    continue;
                };
                let tread = (turning * w.radius).abs();
                let road_abs = road.abs();
                if tread.is_finite()
                    && road_abs.is_finite()
                    && tread < 1000.0
                    && tread - road_abs > (road_abs * 0.18).max(1.0)
                {
                    raw_slip = true;
                    break;
                }
            }
        }
        out.wheelspin = self.slip.update(raw_slip, now_s);
        out
    }
}

// ============================================================================
// 2. Smart HUD Popup Dodge (YetAnotherSimpleSpeedo, MIT)
// ============================================================================

/// Critically-damped lead-follow filter: starts softly, never overshoots, FPS-independent.
#[derive(Clone, Copy, Default)]
pub struct SmoothMotion {
    value: f64,
    lead: f64,
}

impl SmoothMotion {
    pub const fn new() -> Self {
        Self {
            value: 0.0,
            lead: 0.0,
        }
    }

    pub fn jump(&mut self, to: f64) {
        self.value = to;
        self.lead = to;
    }

    pub fn step(&mut self, target: f64, dt_s: f64, response_s: f64) -> f64 {
        if dt_s <= 0.0 || response_s <= 0.0 {
            return self.value;
        }
        let passed = 3.89 * dt_s / response_s;
        let left = (-passed).exp();
        let gap = self.lead - target;
        self.value = target + (self.value - target + gap * passed) * left;
        self.lead = target + gap * left;
        self.value
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct HudUiSnapshot {
    pub hud_scale: f32,
    /// Fraction of screen height taken by the bottom-right card column (0 when unknown/empty).
    pub cards_frac: f32,
    /// Left edge of button prompts / wide panel as fraction of 16:9 HUD width (0 = none).
    pub prompts_left: f32,
    /// Left edge of race display as fraction of 16:9 HUD width (0 = none).
    pub activity_left: f32,
    pub card_shown: bool,
    pub popup_card: bool,
    pub activity_shown: bool,
    pub panel_shown: bool,
    pub hud_hidden: bool,
    pub phone_in_view: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DodgeResult {
    /// Horizontal offset in pixels (<= 0 moves left).
    pub dx: f32,
    /// Vertical offset in pixels (<= 0 moves up).
    pub dy: f32,
    /// Smooth opacity multiplier in `0.0..=1.0`.
    pub alpha: f32,
}

pub struct HudDodge {
    layout_w: f32,
    layout_h: f32,
    next_search_s: f64,
    column: usize,
    stack: usize,
    activity: usize,
    panels: [usize; 2],
    prompts: usize,
    map_el: usize,
    layer_el: usize,
    snap: HudUiSnapshot,
    // Smoothing state
    fade: f64,
    lift: SmoothMotion,
    aside: SmoothMotion,
    popup_until: f64,
    popup_started: f64,
    phone_until: f64,
    prompts_until: f64,
    activity_until: f64,
    panel_until: f64,
    activity_left_hold: f64,
    side_hold: f64,
    side_at: f64,
    side_until: f64,
    strip_hold: f64,
    strip_at: f64,
}

impl HudDodge {
    pub const fn new() -> Self {
        Self {
            layout_w: 3840.0,
            layout_h: 2160.0,
            next_search_s: 0.0,
            column: 0,
            stack: 0,
            activity: 0,
            panels: [0, 0],
            prompts: 0,
            map_el: 0,
            layer_el: 0,
            snap: HudUiSnapshot {
                hud_scale: 1.0,
                cards_frac: 0.0,
                prompts_left: 0.0,
                activity_left: 0.0,
                card_shown: false,
                popup_card: false,
                activity_shown: false,
                panel_shown: false,
                hud_hidden: false,
                phone_in_view: false,
            },
            fade: 1.0,
            lift: SmoothMotion::new(),
            aside: SmoothMotion::new(),
            popup_until: 0.0,
            popup_started: 0.0,
            phone_until: 0.0,
            prompts_until: 0.0,
            activity_until: 0.0,
            panel_until: 0.0,
            activity_left_hold: K_COLUMN_LEFT as f64 / 3840.0,
            side_hold: 1.0,
            side_at: 0.0,
            side_until: 0.0,
            strip_hold: 0.0,
            strip_at: 0.0,
        }
    }

    fn hud_scale(&self) -> f32 {
        let denom = self.layout_w.min(self.layout_h * (16.0 / 9.0)).max(1.0);
        3840.0 / denom
    }

    fn right_aligned_x(&self, x: f32) -> f32 {
        3840.0 - (self.layout_w - x) * self.hud_scale()
    }

    fn column_left(&self) -> f32 {
        3840.0 - (3840.0 - K_COLUMN_LEFT) * self.hud_scale()
    }

    fn child(element: usize, name: u32) -> usize {
        if !ptr_ok(element) {
            return 0;
        }
        let (Some(cnt), Some(list)) = (
            read_at::<u32>(element + 0x16C),
            read_at::<usize>(element + 0x170),
        ) else {
            return 0;
        };
        if cnt == 0 || cnt > 64 || !ptr_ok(list) {
            return 0;
        }
        for i in 0..(cnt as usize) {
            let Some(ch) = read_at::<usize>(list + i * 8) else {
                continue;
            };
            if ptr_ok(ch) && read_at::<u32>(ch + 0x134) == Some(name) {
                return ch;
            }
        }
        0
    }

    fn find_element(base: usize, root_rva: usize, path: &[u32]) -> usize {
        let Some(root) = base.checked_add(root_rva) else {
            return 0;
        };
        if read_at::<usize>(root) != base.checked_add(UI_ROOT_VTABLE) {
            return 0;
        }
        let mut el = root;
        for &hash in path {
            el = Self::child(el, hash);
            if el == 0 {
                return 0;
            }
        }
        el
    }

    fn shown_height(el: usize, name: u32) -> f32 {
        if !ptr_ok(el)
            || read_at::<usize>(el + 0xE0) != Some(el)
            || read_at::<u32>(el + 0x134) != Some(name)
        {
            return -1.0;
        }
        let a = read_at::<u8>(el + 0x154).unwrap_or(0) != 0;
        let b = read_at::<u8>(el + 0x155).unwrap_or(0) != 0;
        if a && b {
            read_at::<f32>(el + 0x11C)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
        } else {
            0.0
        }
    }

    fn is_off(el: usize, name: u32) -> bool {
        if !ptr_ok(el)
            || read_at::<usize>(el + 0xE0) != Some(el)
            || read_at::<u32>(el + 0x134) != Some(name)
        {
            return false;
        }
        let a = read_at::<u8>(el + 0x154).unwrap_or(0) != 0;
        let b = read_at::<u8>(el + 0x155).unwrap_or(0) != 0;
        !(a && b)
    }

    pub fn sample_ui(&mut self, base: usize, now_s: f64) {
        // Refresh layout size + cached UI element pointers every 1 second.
        if now_s >= self.next_search_s {
            self.next_search_s = now_s + 1.0;
            if let Some(layout_addr) = base.checked_add(UI_LAYOUT_GLOBAL)
                && read_at::<usize>(layout_addr) == base.checked_add(UI_LAYOUT_VTABLE)
                && let Some(sz) = read_at::<[f32; 2]>(layout_addr + 0xD0)
                && (640.0..=16384.0).contains(&sz[0])
                && (480.0..=8640.0).contains(&sz[1])
                && sz[0] / sz[1] > 1.2
            {
                self.layout_w = sz[0];
                self.layout_h = sz[1];
            }
            self.column = Self::find_element(base, UI_ROOT_A, &K_COLUMN);
            self.stack = if self.column != 0 {
                Self::child(self.column, K_STACK)
            } else {
                0
            };
            self.activity = if self.column != 0 {
                Self::child(self.column, K_ACTIVITY)
            } else {
                0
            };
            for i in 0..2 {
                self.panels[i] = if self.column != 0 {
                    Self::child(self.column, K_PANELS[i])
                } else {
                    0
                };
            }
            self.prompts = Self::find_element(base, UI_ROOT_PROMPTS, &K_PROMPTS);
            self.map_el = Self::find_element(base, UI_ROOT_A, &K_MAP);
            self.layer_el = Self::find_element(base, UI_ROOT_LAYER, &K_LAYER);
        }

        let elem_vt = base.checked_add(UI_ELEM_VTABLE).unwrap_or(0);
        let stack_h = Self::shown_height(self.stack, K_STACK);
        let card_shown = stack_h > 20.0 && stack_h < 2160.0;
        let activity_shown = Self::shown_height(self.activity, K_ACTIVITY) > 20.0;
        let panel_shown = Self::shown_height(self.panels[0], K_PANELS[0]) > 20.0
            || Self::shown_height(self.panels[1], K_PANELS[1]) > 20.0;

        let mut prompts_left = 0.0f32;
        if ptr_ok(self.prompts)
            && read_at::<usize>(self.prompts) == Some(elem_vt)
            && read_at::<u32>(self.prompts + 0x134) == Some(K_PROMPTS[5])
            && read_at::<u8>(self.prompts + 0x154).unwrap_or(0) != 0
            && read_at::<u8>(self.prompts + 0x155).unwrap_or(0) != 0
        {
            let w = read_at::<f32>(self.prompts + 0x118).unwrap_or(0.0);
            let x = read_at::<f32>(self.prompts + 0x120).unwrap_or(0.0);
            let left = self.right_aligned_x(x);
            if w > 8.0 && left > 1920.0 && left < 3840.0 {
                prompts_left = left / 3840.0;
            }
        }
        if panel_shown {
            prompts_left = self.column_left() / 3840.0;
        }

        let mut cards_frac = 0.0f32;
        if ptr_ok(self.column)
            && read_at::<usize>(self.column) == Some(elem_vt)
            && read_at::<u32>(self.column + 0x134) == Some(K_COLUMN[4])
        {
            let top = read_at::<f32>(self.column + 0x124).unwrap_or(0.0);
            if top > 0.0 && top <= self.layout_h {
                cards_frac = 1.0 - top / self.layout_h;
            }
        } else {
            self.column = 0;
        }

        let mut activity_left = 0.0f32;
        if activity_shown {
            let body = Self::child(self.activity, K_ACTIVITY_BODY);
            if let (Some(cnt), Some(list)) =
                (read_at::<u32>(body + 0x16C), read_at::<usize>(body + 0x170))
                && cnt > 0
                && cnt <= 32
                && ptr_ok(list)
            {
                let mut left = 3840.0f32;
                let col_l = self.column_left();
                for i in 0..(cnt as usize) {
                    let Some(row) = read_at::<usize>(list + i * 8) else {
                        continue;
                    };
                    if !ptr_ok(row)
                        || read_at::<u8>(row + 0x154).unwrap_or(0) == 0
                        || read_at::<u8>(row + 0x155).unwrap_or(0) == 0
                    {
                        continue;
                    }
                    let rw = read_at::<f32>(row + 0x118).unwrap_or(0.0);
                    if !rw.is_finite() || rw <= 8.0 {
                        continue;
                    }
                    let mut rx = read_at::<f32>(row + 0x120).unwrap_or(0.0);
                    if read_at::<u32>(row + 0x134) == Some(K_PLACE_ROW) {
                        let txt = Self::child(row, K_PLACE_TEXT);
                        if let Some(tx) = read_at::<f32>(txt + 0x120) {
                            rx = tx - 45.0;
                        }
                    }
                    let edge = self.right_aligned_x(rx);
                    if edge >= col_l - 1.0 && edge < left {
                        left = edge;
                    }
                }
                if left < 3840.0 {
                    activity_left = left / 3840.0;
                }
            }
        }

        let cinematic = read_global::<usize>(base, CINEMATIC_GLOBAL)
            .filter(|&p| ptr_ok(p))
            .and_then(|p| read_at::<u8>(p + 0x3F6))
            .is_some_and(|b| (b & 1) != 0);
        let map_off = Self::is_off(self.map_el, K_MAP[5]);
        let layer_off = Self::is_off(self.layer_el, K_LAYER[1]);
        let hud_hidden = (map_off && layer_off) || cinematic;

        // HUD message manager popup check (type 14 = phone card / bottom-right popup).
        let mut popup_card = false;
        if let Some(mgr) = read_global::<usize>(base, MSG_MGR_GLOBAL)
            && ptr_ok(mgr)
            && let Some(ids) = read_at::<[u32; 28]>(mgr + 0x250)
        {
            // Types 0..13 are native HUD message types; card_shown covers type 14 directly.
            // Keep an eye on any active message slot if needed, without false-triggering on top notices.
            let _ = ids;
            popup_card = false;
        }

        self.snap = HudUiSnapshot {
            hud_scale: self.hud_scale(),
            cards_frac,
            prompts_left,
            activity_left,
            card_shown,
            popup_card,
            activity_shown,
            panel_shown,
            hud_hidden,
            phone_in_view: layer_off,
        };
    }

    /// Steps smooth dodge motion for one rendered frame.
    ///
    /// `(base_x, base_y, box_w, box_h)` is the speedometer's resting rect on `(screen_w, screen_h)`.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        mode: SpeedoPopupMode,
        phone_out: bool,
        screen_w: f32,
        screen_h: f32,
        base_x: f32,
        base_y: f32,
        box_w: f32,
        box_h: f32,
        now_s: f64,
        dt_s: f64,
    ) -> DodgeResult {
        const POPUP_HOLD: f64 = 0.60;
        const CARD_HOLD: f64 = 0.15;
        const CARD_GONE: f64 = 0.03;
        const POPUP_STRIP: f64 = 0.18;
        const CARD_WAIT: f64 = 0.30;
        const FADE_TAU: f64 = 0.08;

        if mode == SpeedoPopupMode::Off {
            self.fade = 1.0;
            self.lift.jump(0.0);
            self.aside.jump(0.0);
            return DodgeResult {
                dx: 0.0,
                dy: 0.0,
                alpha: 1.0,
            };
        }

        let s = self.snap;
        let hud = f64::from(s.hud_scale.max(0.5));
        let dt = dt_s.clamp(0.0, 0.1);

        // Hide immediately when the title hides its own HUD (weapon wheel, car menu, cinematic cam).
        if s.hud_hidden {
            self.fade = 0.0;
            return DodgeResult {
                dx: 0.0,
                dy: 0.0,
                alpha: 0.0,
            };
        }

        // Only dodge/hide for bottom-right popups when the speedometer sits in the bottom-right zone.
        let in_br_zone = (base_x + box_w) > screen_w * 0.52 && (base_y + box_h) > screen_h * 0.45;
        if !in_br_zone {
            self.fade += (1.0 - self.fade) * (1.0 - (-dt / FADE_TAU).exp());
            let dy = -self.lift.step(0.0, dt, 0.28) as f32;
            let dx = -self.aside.step(0.0, dt, 0.28) as f32;
            return DodgeResult {
                dx,
                dy,
                alpha: self.fade.clamp(0.0, 1.0) as f32,
            };
        }

        let popup_starts =
            |popup_until: f64, activity_until: f64, started: &mut f64, strip: &mut f64| {
                if now_s < popup_until || now_s < activity_until {
                    return;
                }
                *started = now_s;
                *strip = 0.0;
            };

        if s.card_shown || s.popup_card {
            popup_starts(
                self.popup_until,
                self.activity_until,
                &mut self.popup_started,
                &mut self.strip_hold,
            );
            let hold = if s.popup_card || !s.card_shown {
                POPUP_HOLD
            } else {
                CARD_HOLD
            };
            self.popup_until = self.popup_until.max(now_s + hold);
        }
        if phone_out && (s.phone_in_view || !s.card_shown) {
            self.phone_until = now_s + POPUP_HOLD;
        }
        if s.prompts_left > 0.0 {
            self.prompts_until = now_s + POPUP_HOLD;
        }
        if s.activity_shown {
            popup_starts(
                self.popup_until,
                self.activity_until,
                &mut self.popup_started,
                &mut self.strip_hold,
            );
            self.activity_until = now_s + CARD_HOLD;
            self.activity_left_hold = if s.activity_left > 0.0 {
                f64::from(s.activity_left)
            } else {
                1.0 - (1.0 - f64::from(K_COLUMN_LEFT) / 3840.0) * hud
            };
        }
        if s.panel_shown {
            self.panel_until = now_s + POPUP_HOLD;
        }

        let racing = now_s < self.activity_until;
        let busy = now_s < self.popup_until;
        let phone = now_s < self.phone_until;
        let prompted = now_s < self.prompts_until;
        let panel = now_s < self.panel_until;

        let hidden = phone || ((busy || prompted || panel) && mode == SpeedoPopupMode::Hide);
        let target_fade = if hidden { 0.0 } else { 1.0 };
        self.fade += (target_fade - self.fade) * (1.0 - (-dt / FADE_TAU).exp());

        let mut target_lift = 0.0f64;
        if !panel && (racing || (busy && mode == SpeedoPopupMode::MoveAway)) {
            let cards = f64::from(s.cards_frac);
            if cards > CARD_GONE * hud
                && (cards >= self.strip_hold || now_s - self.strip_at > POPUP_HOLD)
            {
                self.strip_hold = cards;
            }
            if cards >= self.strip_hold {
                self.strip_at = now_s;
            }
            let guess =
                self.strip_hold == 0.0 && (cards == 0.0 || now_s - self.popup_started > CARD_WAIT);
            let card_top_y = f64::from(screen_h)
                * (1.0
                    - if guess {
                        POPUP_STRIP * hud
                    } else {
                        self.strip_hold
                    });
            let bottom_y = f64::from(base_y + box_h) + 12.0;
            target_lift = (bottom_y - card_top_y).clamp(0.0, (f64::from(base_y) - 48.0).max(0.0));
        }

        let hud_w = f64::from(screen_w.min(screen_h * (16.0 / 9.0)));
        let hud_left_x = (f64::from(screen_w) - hud_w) * 0.5;
        let reach = if prompted && s.prompts_left > 0.0 && mode == SpeedoPopupMode::MoveAway {
            f64::from(s.prompts_left)
        } else {
            1.0
        };
        if reach < 1.0 {
            if now_s >= self.side_until
                || reach <= self.side_hold
                || now_s - self.side_at > POPUP_HOLD
            {
                self.side_hold = reach;
            }
            if reach <= self.side_hold {
                self.side_at = now_s;
            }
            self.side_until = now_s + POPUP_HOLD;
        }
        let mut target_aside = 0.0f64;
        if now_s < self.side_until && target_lift == 0.0 {
            let prompt_x = hud_left_x + hud_w * self.side_hold;
            let right_x = f64::from(base_x + box_w) + 16.0;
            target_aside = (right_x - prompt_x).clamp(0.0, (f64::from(base_x) - 24.0).max(0.0));
        }

        let dy = -self.lift.step(target_lift, dt, 0.28) as f32;
        let dx = -self.aside.step(target_aside, dt, 0.28) as f32;
        DodgeResult {
            dx,
            dy,
            alpha: self.fade.clamp(0.0, 1.0) as f32,
        }
    }
}

// ============================================================================
// 3. GPS Route Turn-by-Turn Reader (DriveHUD, GPL-3.0-or-later)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistUnit {
    Imperial,
    Metric,
    Nautical,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GpsDirections {
    /// RGB tint matching the map route color (e.g. waypoint purple, objective yellow).
    pub color: [f32; 3],
    /// Remaining metres to destination.
    pub left_m: u32,
    /// Optional next turn: `(degrees, distance_m)` where `degrees` is left-positive
    /// (`±45`, `±90`, `±135`, `±180`). `None` means straight to destination.
    pub next_turn: Option<(i32, u32)>,
}

/// Formats metres into readable navigation text (10-unit steps near, 50-unit steps farther).
pub fn format_distance(metres: u32, unit: DistUnit) -> String {
    let m = metres as f32;
    let (small, small_u, big, big_u, big_thresh) = match unit {
        DistUnit::Imperial => (m * 3.280_84, "ft", m / 1609.344, "mi", 1000.0),
        DistUnit::Metric => (m, "m", m / 1000.0, "km", 1000.0),
        DistUnit::Nautical => (m, "m", m / 1852.0, "nm", 1000.0),
    };
    let step = if small < 300.0 { 10.0 } else { 50.0 };
    let stepped = (small / step).round() * step;
    if stepped < big_thresh {
        format!("{stepped:.0} {small_u}")
    } else if big < 9.95 {
        format!("{big:.1} {big_u}")
    } else {
        format!("{big:.0} {big_u}")
    }
}

/// Maps known GTA VI 1.0.2.1 GPS route color name hashes to clean RGB colors.
pub fn route_color_rgb(color_hash: u32, slot: usize) -> [f32; 3] {
    match color_hash {
        GPS_COLOR_WAYPOINT => [0.74, 0.44, 1.00], // Waypoint purple
        GPS_COLOR_OBJECTIVE => [1.00, 0.84, 0.24], // Mission / objective yellow
        _ if slot == 0 => [0.74, 0.44, 1.00],
        _ => [1.00, 0.84, 0.24],
    }
}

// ---- Pure route geometry (adapted from DriveHUD zrox/src/route.rs) ---------

const TURN_AHEAD: f32 = 1500.0;
const STEP: f32 = 5.0;
const CHORD: f32 = 15.0;
const TURN_LEAST: f32 = 40.0;
const BEND_SEEN: f32 = 25.0;
const CORNER_NEAR: f32 = 25.0;
const BACK_DEG: f32 = 150.0;
const BACK_ASIDE: f32 = 1.5;
const BACK_SOON: i32 = 4;
const BEND_LEAST: f32 = 15.0;
const TURN_ALONE: f32 = 60.0;
const OTHER_WAY: f32 = 12.0;

#[inline]
fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[inline]
fn heading_xy(v: [f32; 3]) -> f32 {
    (-v[0]).atan2(v[1])
}

#[inline]
fn wrap_rad(mut a: f32) -> f32 {
    while a > PI {
        a -= 2.0 * PI;
    }
    while a <= -PI {
        a += 2.0 * PI;
    }
    a
}

struct RouteLine {
    points: Vec<[f32; 3]>,
    left: Vec<f32>,
}

impl RouteLine {
    fn new(points: Vec<[f32; 3]>) -> Option<Self> {
        if points.len() < 2 {
            return None;
        }
        let mut left = vec![0.0f32; points.len()];
        for i in (0..points.len() - 1).rev() {
            left[i] = left[i + 1] + dist3(points[i], points[i + 1]);
        }
        (left[0] > 1.0).then_some(Self { points, left })
    }

    fn length(&self) -> f32 {
        self.left[0]
    }

    fn place(&self, me: [f32; 3], near: Option<usize>) -> (f32, f32) {
        let last = self.points.len() - 1;
        let round = |from: usize, to: usize| {
            let mut best = (self.left[from], f32::INFINITY);
            for i in from..to {
                let (a, b) = (self.points[i], self.points[i + 1]);
                let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let len2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
                let t = if len2 > 0.0 {
                    (((me[0] - a[0]) * ab[0] + (me[1] - a[1]) * ab[1] + (me[2] - a[2]) * ab[2])
                        / len2)
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let p = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
                let d = dist3(me, p);
                if d < best.1 {
                    best = (self.left[i] + (self.left[i + 1] - self.left[i]) * t, d);
                }
            }
            best
        };
        if let Some(n) = near {
            let found = round(n.min(last).saturating_sub(3), (n + 12).min(last));
            if found.1 < 40.0 {
                return found;
            }
        }
        round(0, last)
    }

    fn at(&self, left: f32) -> [f32; 3] {
        let left = left.clamp(0.0, self.left[0]);
        let i = self.left.partition_point(|&l| l > left);
        if i == 0 {
            return self.points[0];
        }
        let (a, b) = (i - 1, i.min(self.points.len() - 1));
        let span = self.left[a] - self.left[b];
        let t = if span > 0.0 {
            (self.left[a] - left) / span
        } else {
            0.0
        };
        let (pa, pb) = (self.points[a], self.points[b]);
        [
            pa[0] + (pb[0] - pa[0]) * t,
            pa[1] + (pb[1] - pa[1]) * t,
            pa[2] + (pb[2] - pa[2]) * t,
        ]
    }

    fn way(&self, from: f32, to: f32) -> Option<[f32; 3]> {
        let a = self.at(from);
        let b = self.at(to);
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        (d[0] * d[0] + d[1] * d[1] > 1.0).then_some(d)
    }

    fn bend(&self, left: f32, reach: f32) -> f32 {
        match (self.way(left + reach, left), self.way(left, left - reach)) {
            (Some(a), Some(b)) => wrap_rad(heading_xy(b) - heading_xy(a)).to_degrees(),
            _ => 0.0,
        }
    }

    fn turned(&self, from: f32, to: f32) -> f32 {
        const FINE: f32 = 2.5;
        let mut last: Option<f32> = None;
        let mut sum = 0.0f32;
        for k in 0..(((from - to) / FINE) as i32).max(1) {
            let l = from - k as f32 * FINE;
            let Some(way) = self.way(l, l - FINE) else {
                continue;
            };
            let h = heading_xy(way);
            if let Some(before) = last {
                sum += wrap_rad(h - before).to_degrees();
            }
            last = Some(h);
        }
        sum
    }

    fn way_back(&self, start: f32, end: f32, total: f32) -> f32 {
        let start = start.min(self.length());
        let Some((a, b)) = self.way(start, start - 5.0).zip(self.way(end + 5.0, end)) else {
            return total;
        };
        let turn = wrap_rad(heading_xy(b) - heading_xy(a)).to_degrees();
        if total.abs() <= BACK_DEG && (turn.abs() <= BACK_DEG || total.abs() > 90.0) {
            return total;
        }
        let len = (a[0] * a[0] + a[1] * a[1]).sqrt().max(1e-6);
        let ax = a[0] / len;
        let ay = a[1] / len;
        let (ps, pe) = (self.at(start), self.at(end));
        let side_by = ax * (pe[1] - ps[1]) - ay * (pe[0] - ps[0]);
        let side = if side_by < -BACK_ASIDE { -1.0 } else { 1.0 };
        total.abs().max(turn.abs()).min(180.0) * side
    }

    fn own(&self, from: f32, by: f32, side: f32, least: f32) -> f32 {
        let on = |k: i32| from + k as f32 * by.signum();
        (1..=by.abs() as i32)
            .map(on)
            .take_while(|&l| self.bend(l, STEP) * side.signum() > -least)
            .last()
            .unwrap_or(from)
    }

    fn bend_start(&self, from: f32, to: f32, left_turn: bool) -> f32 {
        let mut most = (0.0f32, from);
        for i in 1..self.points.len() - 1 {
            if self.left[i] > from || self.left[i] < to {
                continue;
            }
            let a = [
                self.points[i][0] - self.points[i - 1][0],
                self.points[i][1] - self.points[i - 1][1],
                0.0,
            ];
            let b = [
                self.points[i + 1][0] - self.points[i][0],
                self.points[i + 1][1] - self.points[i][1],
                0.0,
            ];
            if a[0] * a[0] + a[1] * a[1] < 0.01 || b[0] * b[0] + b[1] * b[1] < 0.01 {
                continue;
            }
            let raw = wrap_rad(heading_xy(b) - heading_xy(a));
            let turn = if raw.to_degrees().abs() > BACK_DEG {
                raw.abs()
            } else if left_turn {
                raw
            } else {
                -raw
            };
            if turn > most.0 + 0.01 {
                let near = self.left[i - 1] - self.left[i] <= CORNER_NEAR;
                most = (turn, self.left[if near { i - 1 } else { i }]);
            }
        }
        most.1
    }

    /// Returns `(quantized_degrees, turn_left_m)` for the next significant turn within `TURN_AHEAD`.
    fn next_turn(&self, from: f32) -> Option<(i32, f32)> {
        let first = (from / STEP) as i32;
        let last = ((from - TURN_AHEAD).max(STEP) / STEP) as i32;
        let bend = |i: i32| self.bend(i as f32 * STEP, CHORD);
        let mut i = first;
        while i >= last {
            let mut here = bend(i);
            if here.abs() >= BEND_SEEN {
                if here.abs() <= BACK_DEG
                    && let Some(k) = (1..=BACK_SOON)
                        .map(|d| i - d)
                        .find(|&k| k >= last && bend(k).abs() > BACK_DEG)
                {
                    i = k;
                    here = bend(k);
                }
                let same =
                    |k: i32| bend(k) * here.signum() >= BEND_LEAST || bend(k).abs() > BACK_DEG;
                let (mut before, mut after) = (i, i);
                while before < i + 4 && same(before + 1) {
                    before += 1;
                }
                while after > i - 10 && after > 1 && same(after - 1) {
                    after -= 1;
                }
                let (mut start, mut end) =
                    (before as f32 * STEP + CHORD, after as f32 * STEP - CHORD);
                let mut total = self.way_back(start, end, self.turned(start, end));
                if here.abs() <= BACK_DEG
                    && total.abs() <= BACK_DEG
                    && (total.abs() < TURN_LEAST || total * here < 0.0)
                {
                    let (s, e) = (
                        self.own(start - CHORD, CHORD, here, OTHER_WAY),
                        self.own(end + CHORD, -CHORD, here, OTHER_WAY),
                    );
                    let alone = self.turned(s, e);
                    if alone * here.signum() >= TURN_ALONE {
                        start = s;
                        end = e;
                        total = alone;
                    }
                }
                if total.abs() < TURN_LEAST {
                    i = after - 1;
                    continue;
                }
                let counted = self.bend_start(start, end, total > 0.0).min(from);
                let deg = match total.abs() {
                    s if s < 65.0 => 45,
                    s if s < 115.0 => 90,
                    s if s < 150.0 => 135,
                    _ => 180,
                };
                return Some((if total < 0.0 { -deg } else { deg }, counted));
            }
            i -= 1;
        }
        None
    }
}

pub struct GpsRouteReader {
    next_poll_s: f64,
    last_valid: Option<(GpsDirections, f64)>,
}

impl GpsRouteReader {
    pub const fn new() -> Self {
        Self {
            next_poll_s: 0.0,
            last_valid: None,
        }
    }

    pub fn sample(&mut self, base: usize, now_s: f64) -> Option<GpsDirections> {
        if now_s < self.next_poll_s {
            return self
                .last_valid
                .as_ref()
                .filter(|(_, t)| now_s - *t < 1.2)
                .map(|(d, _)| d.clone());
        }
        self.next_poll_s = now_s + 0.10;

        if let Some(dir) = Self::read_live(base) {
            self.last_valid = Some((dir.clone(), now_s));
            return Some(dir);
        }
        // Hold last route briefly (1.2s) while game/x3GPS recomputes a fresh path.
        self.last_valid
            .as_ref()
            .filter(|(_, t)| now_s - *t < 1.2)
            .map(|(d, _)| d.clone())
    }

    fn read_live(base: usize) -> Option<GpsDirections> {
        let mgr = read_global::<usize>(base, GPS_MGR_GLOBAL)?;
        if !ptr_ok(mgr) {
            return None;
        }
        let slots = read_at::<usize>(mgr + GPS_SLOTS_OFF)?;
        if !ptr_ok(slots) {
            return None;
        }

        let mut found: Option<(usize, usize)> = None;
        for i in 0..GPS_SLOT_COUNT {
            let s = slots.checked_add(i * GPS_SLOT_SIZE)?;
            if read_at::<u8>(s + GPS_IN_USE_OFF).unwrap_or(0) != 0
                && read_at::<u8>(s + GPS_ON_MAP_OFF).unwrap_or(0) != 0
            {
                found = Some((i, s));
                break;
            }
        }
        let (slot_idx, slot) = found?;
        let count = read_at::<i32>(slot + GPS_COUNT_OFF)?;
        if !(2..=GPS_MAX_POINTS).contains(&count) {
            return None;
        }

        let mut points = Vec::with_capacity(count as usize);
        for i in 0..(count as usize) {
            let p = read_at::<[f32; 3]>(slot + GPS_POINTS_OFF + i * GPS_POINT_STRIDE)?;
            if !p[0].is_finite()
                || !p[1].is_finite()
                || !p[2].is_finite()
                || p[0].abs() > 50_000.0
                || p[1].abs() > 50_000.0
                || p[2].abs() > 5_000.0
            {
                return None;
            }
            points.push(p);
        }
        // Re-check count & active flag to discard torn concurrent updates.
        if read_at::<i32>(slot + GPS_COUNT_OFF) != Some(count)
            || read_at::<u8>(slot + GPS_IN_USE_OFF).unwrap_or(0) == 0
        {
            return None;
        }

        let player_at = read_at::<i32>(slot + GPS_PLAYER_AT_OFF)
            .filter(|&a| (0..count).contains(&a))
            .map(|a| a as usize);
        let color_hash = read_at::<u32>(slot + GPS_COLOR_OFF).unwrap_or(0);

        let route = RouteLine::new(points)?;
        let me = current_vehicle(base)
            .and_then(|(v, _, _)| read_entity_pos(v))
            .or_else(|| read_global::<usize>(base, LOCAL_PLAYER).and_then(read_entity_pos))?;

        let (left_m, _off) = route.place(me, player_at);
        if left_m < 8.0 {
            return None;
        }
        let next_turn = route.next_turn(left_m).and_then(|(deg, turn_left)| {
            let dist = (left_m - turn_left).max(0.0);
            // Suppress turns right on top of the goal (< 15 m before destination).
            (turn_left >= 15.0).then_some((deg, dist.round() as u32))
        });

        Some(GpsDirections {
            color: route_color_rgb(color_hash, slot_idx),
            left_m: left_m.round() as u32,
            next_turn,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turbo_needs_a_torque_change() {
        assert!(!has_turbo(0.0, 0.0));
        assert!(!has_turbo(0.0004, -0.0004));
        assert!(has_turbo(0.25, 0.0));
        assert!(has_turbo(0.0, -0.1));
        assert!(!has_turbo(f32::NAN, 0.5));
        assert!(!has_turbo(0.5, f32::INFINITY));
    }

    #[test]
    fn boost_level_is_kept_to_the_games_range() {
        assert_eq!(boost_level_checked(-1.0), Some(-1.0));
        assert_eq!(boost_level_checked(0.25), Some(0.25));
        assert_eq!(boost_level_checked(1.0), Some(1.0));
        // a little past the range clamps; far past or not a number is no reading
        assert_eq!(boost_level_checked(1.2), Some(1.0));
        assert_eq!(boost_level_checked(-1.2), Some(-1.0));
        assert_eq!(boost_level_checked(7.0), None);
        assert_eq!(boost_level_checked(f32::NAN), None);
    }

    #[test]
    fn model_types_map_to_kinds() {
        assert_eq!(vehicle_kind(1), VehicleKind::Aircraft);
        assert_eq!(vehicle_kind(5), VehicleKind::Aircraft);
        assert_eq!(vehicle_kind(6), VehicleKind::Aircraft);
        assert_eq!(vehicle_kind(9), VehicleKind::Boat);
        assert_eq!(vehicle_kind(11), VehicleKind::Boat);
        assert_eq!(vehicle_kind(0), VehicleKind::Road);
        assert_eq!(vehicle_kind(2), VehicleKind::Road);
    }

    #[test]
    fn slip_debouncer_requires_30ms_and_holds_200ms() {
        let mut s = SlipDebouncer::default();
        assert!(!s.update(true, 1.00));
        assert!(!s.update(true, 1.02));
        assert!(s.update(true, 1.035));
        assert!(s.update(false, 1.15));
        assert!(!s.update(false, 1.25));
    }

    #[test]
    fn smooth_motion_converges_without_overshoot() {
        let mut m = SmoothMotion::new();
        for _ in 0..60 {
            let v = m.step(100.0, 1.0 / 60.0, 0.28);
            assert!((0.0..=100.001).contains(&v), "overshot: {v}");
        }
        assert!(m.step(100.0, 1.0 / 60.0, 0.28) > 98.0);
    }

    #[test]
    fn distance_formatting_matches_units() {
        assert_eq!(format_distance(43, DistUnit::Metric), "40 m");
        assert_eq!(format_distance(312, DistUnit::Metric), "300 m");
        assert_eq!(format_distance(1249, DistUnit::Metric), "1.2 km");
        assert_eq!(format_distance(12600, DistUnit::Metric), "13 km");
        assert_eq!(format_distance(30, DistUnit::Imperial), "100 ft");
        assert_eq!(format_distance(1609, DistUnit::Imperial), "1.0 mi");
        assert_eq!(format_distance(1852, DistUnit::Nautical), "1.0 nm");
    }

    #[test]
    fn route_line_detects_left_and_right_90_degree_turns() {
        // Heading north (+Y) for 100 m, then turning left (-X) for 100 m.
        let mut pts_left = Vec::new();
        for i in 0..=20 {
            pts_left.push([0.0, i as f32 * 5.0, 0.0]);
        }
        for i in 1..=20 {
            pts_left.push([-(i as f32) * 5.0, 100.0, 0.0]);
        }
        let r = RouteLine::new(pts_left).unwrap();
        let (deg, turn_left) = r.next_turn(r.length()).unwrap();
        assert_eq!(deg, 90);
        assert!((turn_left - 100.0).abs() < 30.0, "turn_left={turn_left}");

        // Heading north (+Y) for 100 m, then turning right (+X) for 100 m.
        let mut pts_right = Vec::new();
        for i in 0..=20 {
            pts_right.push([0.0, i as f32 * 5.0, 0.0]);
        }
        for i in 1..=20 {
            pts_right.push([i as f32 * 5.0, 100.0, 0.0]);
        }
        let r2 = RouteLine::new(pts_right).unwrap();
        let (deg2, _) = r2.next_turn(r2.length()).unwrap();
        assert_eq!(deg2, -90);
    }

    #[test]
    fn route_line_straight_road_reports_no_turn() {
        let pts: Vec<[f32; 3]> = (0..=40).map(|i| [0.0, i as f32 * 5.0, 0.0]).collect();
        let r = RouteLine::new(pts).unwrap();
        assert_eq!(r.next_turn(r.length()), None);
    }

    #[test]
    fn addr_ok_allows_unaligned_byte_and_u16_field_offsets() {
        let base: usize = 0x1_4000_0000;
        // Odd byte offsets (like +0x155, +0x2FA49, +0x4D, +0x99) and odd u16 slots must pass addr_ok.
        assert!(addr_ok(base + 0x155));
        assert!(addr_ok(base + 0x2FA49));
        assert!(addr_ok(base + 0x4D));
        assert!(addr_ok(base + 0x99));
        assert!(addr_ok(base + 2));
        // ptr_ok still enforces 4-byte alignment for struct base pointers.
        assert!(ptr_ok(base));
        assert!(!ptr_ok(base + 0x155));
        assert!(!addr_ok(0x100));
        assert!(!addr_ok(usize::MAX));
    }
}
