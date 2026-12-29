//! Improved GTA VI GPS waypoint routing (build 1.0.2.1), ported from Alexr03/x3GPS (MIT License).
//!
//! Copyright (c) 2026 Alexr03 — https://github.com/Alexr03/x3GPS (MIT)
//!
//! Features ported for Villain-FPV (cross-platform Linux PengVIn `.so` + Windows `.dll`):
//! - **Route rules** (`start_route` entry hook at `+0x2A780B0`):
//!   - Ignore one-way streets (clear bit 1 of `request + 0x18`)
//!   - Shortest distance vs. quickest time (set bit 2 of `request + 0x18`)
//!   - Avoid highways (clear bit 0 of `request + 0x24`, with automatic fallback when the pin
//!     or player is on a highway, and optional bikes/scooters-only mode)
//! - **Better side of the pin** (`best_side`):
//!   - Runs trial routes in unused GPS slot 3 (leaving slot 1 missions and slot 2 RydeMe intact)
//!     to a hidden helper blip placed on 14 m / 28 m rings around the waypoint, and re-aims slot 0
//!     when a substantially shorter carriageway is found.
//! - **Only while driving**:
//!   - Stands aside on foot or as a passenger (taxis / RydeMe) so NPC drivers keep stock routes.
//! - **Pause-map live re-planning** (`+0x00B0C990`):
//!   - Re-plans the active waypoint when settings change while paused.
//!
//! Minimap zoom is intentionally omitted because Villain-FPV already provides it in `minimap.rs`.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use pengvin_mod::{Install, RegsEx};

use crate::config::{Config, GpsAvoidHighways};

// ---- Build 1.0.2.1 RVAs & verified prologues -------------------------------

/// Title `start_route(manager, request)`: every route of every slot begins here.
/// Frees `request->destination` after calling `START_INNER_RVA`.
const START_ROUTE_RVA: usize = 0x02A7_80B0;
const START_ROUTE_PROLOGUE: [u8; 8] = [0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xD6];

/// Inner route starter (`start_route` without freeing `destination`).
const START_INNER_RVA: usize = 0x02A7_80E0;
const START_INNER_PROLOGUE: [u8; 16] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x58,
];

/// Main-thread frame tick that still runs while the game is paused (`pause_safe_tick`).
const FRAME_RVA: usize = 0x00B0_C990;
const FRAME_PROLOGUE: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x28];

/// Recursive native lock shared by all script native handlers.
const NATIVE_LOCK_RVA: usize = 0x0AAD_44E0;
const LOCK_ENTER_RVA: usize = 0x0000_4B40;
const LOCK_LEAVE_RVA: usize = 0x04D9_DAB0;

/// Script VM single native dispatch site (`vzeroupper; call r15`).
const DISPATCH_RVA: usize = 0x03DE_750B;
const DISPATCH_BYTES: [u8; 6] = [0xC5, 0xF8, 0x77, 0x41, 0xFF, 0xD7];

/// Script natives hooked to receive a 60 Hz script-thread tick when no ViceHook is present.
const TICK_GET_GAME_TIMER_RVA: usize = 0x03E8_5810;
const TICK_GET_GAME_TIMER_PROLOGUE: [u8; 5] = [0x56, 0x48, 0x83, 0xEC, 0x20];

const TICK_GET_FRAME_TIME_RVA: usize = 0x03E8_5740;
const TICK_GET_FRAME_TIME_PROLOGUE: [u8; 5] = [0x56, 0x48, 0x83, 0xEC, 0x20];

const TICK_CAN_ENTER_PHONE_RVA: usize = 0x04C1_2590;
const TICK_CAN_ENTER_PHONE_PROLOGUE: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x38];

// Script native handler RVAs (build 1.0.2.1).
const N_HAS: usize = 0x03C0_D490; // PATH::_HAS_ROUTE_IN_GPS_SLOT
const N_PENDING: usize = 0x03C0_EE30; // PATH::_IS_PENDING_ROUTE_IN_GPS_SLOT
const N_LENGTH: usize = 0x03C0_C4B0; // PATH::_GET_ROUTE_LENGTH_IN_GPS_SLOT
const N_COUNT: usize = 0x03C0_C0F0; // PATH::_GET_POINTS_COUNT_OF_ROUTE_IN_GPS_SLOT
const N_POINT: usize = 0x03C0_C090; // PATH::_GET_POINT_OF_ROUTE_IN_GPS_SLOT
const N_STOP: usize = 0x03C1_7590; // PATH::_STOP_ROUTE_IN_GPS_SLOT
const N_BLIP_COORDS: usize = 0x044B_E560; // MAP::GET_BLIP_COORDS
const N_SET_BLIP_COORDS: usize = 0x044C_28C0; // MAP::SET_BLIP_COORDS
const N_ADD_BLIP: usize = 0x044B_BFE0; // MAP::BLIP_ADD_FOR_COORDS
const N_REMOVE_BLIP: usize = 0x044C_2080; // MAP::REMOVE_BLIP
const N_BLIP_SCALE: usize = 0x044B_CE30; // HUD::SET_BLIP_SCALE
const N_BLIP_MODIFIER: usize = 0x044B_C2F0; // MAP::BLIP_ADD_MODIFIER
const N_WAYPOINT_ACTIVE: usize = 0x044C_0DE0; // MAP::IS_WAYPOINT_ACTIVE
const N_LAST_VEHICLE: usize = 0x0450_1530; // PLAYER::GET_PLAYERS_LAST_VEHICLE
const N_MODEL: usize = 0x03C0_A460; // ENTITY::GET_ENTITY_MODEL
const N_IS_BICYCLE: usize = 0x04A8_9720; // VEHICLE::IS_THIS_MODEL_A_BICYCLE
const N_IS_BIKE: usize = 0x04A8_9780; // VEHICLE::IS_THIS_MODEL_A_BIKE
const N_TOP_SPEED: usize = 0x04A8_66B0; // VEHICLE::GET_VEHICLE_ESTIMATED_MAX_SPEED
const N_PLAYER_PED: usize = 0x0450_4480; // PLAYER::PLAYER_PED_ID
const N_VEHICLE_IN: usize = 0x04BF_5050; // PED::GET_VEHICLE_PED_IS_IN
const N_SEAT: usize = 0x04A8_5110; // VEHICLE::GET_PED_IN_VEHICLE_SEAT

// ---- Route request & search constants --------------------------------------

const REQUEST_BYTES: usize = 0x58;
const OFF_SLOT: usize = 0x00;
const OFF_SHOW: usize = 0x01;
const OFF_RULES: usize = 0x18;
const OFF_KINDS: usize = 0x24;
const OFF_DESTINATION: usize = 0x48;

const RULE_ONE_WAY: u32 = 1 << 1;
const RULE_BY_DISTANCE: u32 = 1 << 2;
const KIND_HIGHWAY: u32 = 1 << 0;

const DESTINATION_BYTES: usize = 0x18;
const OFF_DEST_KIND: usize = 0x08;
const OFF_DEST_BLIP: usize = 0x10;
const BLIP_KIND: u8 = 4;

const WAYPOINT_SLOT: u8 = 0;
const TRIAL_SLOT: u8 = 3;

/// `"blip_style_objective"`
const HELPER_STYLE: u32 = 0x1857_A152;
/// `joaat("blip_modifier_hidden")`
const HIDDEN_MODIFIER: u32 = 0xB946_AEF0;

const RINGS: [f32; 2] = [14.0, 28.0];
const DIRECTIONS: usize = 8;
const TRIALS: usize = DIRECTIONS * RINGS.len();
const END_SLACK: f32 = 30.0;
const MIN_GAIN: f32 = 60.0;
const MIN_GAIN_SHARE: f32 = 0.10;
const TOO_SHORT: f32 = 150.0;
const CLEAR_GAIN: f32 = 0.25;
const TRIAL_TIMEOUT_MS: u64 = 2500;
const SCOOTER_MAX_SPEED_MPS: f32 = 30.0;

// Settings bitmask matching x3GPS.
const BIT_BEST_SIDE: u32 = 1 << 0;
const BIT_IGNORE_ONE_WAY: u32 = 1 << 1;
const BIT_SHORTEST_DISTANCE: u32 = 1 << 2;
const BIT_AVOID_HIGHWAYS: u32 = 1 << 3;

// ---- Presets ---------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpsPreset {
    Stock,
    Smart,
    Shortest,
    Legal,
    Custom,
}

impl GpsPreset {
    pub const CYCLABLE: [Self; 4] = [Self::Stock, Self::Smart, Self::Shortest, Self::Legal];

    pub fn from_flags(best_side: bool, ignore_one_way: bool, shortest_distance: bool) -> Self {
        match (best_side, ignore_one_way, shortest_distance) {
            (false, false, false) => Self::Stock,
            (true, true, false) => Self::Smart,
            (true, true, true) => Self::Shortest,
            (true, false, false) => Self::Legal,
            _ => Self::Custom,
        }
    }

    pub fn flags(self) -> (bool, bool, bool) {
        match self {
            Self::Stock => (false, false, false),
            Self::Smart => (true, true, false),
            Self::Shortest => (true, true, true),
            Self::Legal => (true, false, false),
            Self::Custom => (true, true, false),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "stock" | "default" | "off" | "game" | "none" => Some(Self::Stock),
            "smart" => Some(Self::Smart),
            "shortest" => Some(Self::Shortest),
            "legal" => Some(Self::Legal),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stock => "Stock (Off)",
            Self::Smart => "Smart",
            Self::Shortest => "Shortest",
            Self::Legal => "Legal",
            Self::Custom => "Custom",
        }
    }

    pub fn cycle(self, dir: i32) -> Self {
        let len = Self::CYCLABLE.len() as i32;
        let idx = Self::CYCLABLE
            .iter()
            .position(|&p| p == self)
            .map(|i| i as i32);
        let next = match idx {
            Some(i) => (i + dir).rem_euclid(len),
            None => {
                if dir >= 0 {
                    1 // Custom -> Smart
                } else {
                    0 // Custom -> Stock
                }
            }
        };
        Self::CYCLABLE[next as usize]
    }
}

// ---- Global atomics & state ------------------------------------------------

const DEFAULT_IMAGE_SIZE: u32 = 0x0B06_D000;

static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static TITLE_SIZE: AtomicU32 = AtomicU32::new(DEFAULT_IMAGE_SIZE);
static EXTERNAL_X3GPS: AtomicBool = AtomicBool::new(false);
static INSTALLED: AtomicBool = AtomicBool::new(false);
static DEAD: AtomicBool = AtomicBool::new(false);

/// Gate for our 3 native tick hooks (`1` = active, `0` = bypassed when ViceHook takes over).
static TICK_GATE: AtomicU64 = AtomicU64::new(1);
static TICKING: AtomicBool = AtomicBool::new(false);
static LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);
static LAST_SCRIPT_TICK_MS: AtomicU64 = AtomicU64::new(0);
static CHAINED_LOGGED: AtomicBool = AtomicBool::new(false);
static TICK_SOURCE_LOGGED: [AtomicBool; 3] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];

// Live config atomics.
static CFG_BEST_SIDE: AtomicBool = AtomicBool::new(false);
static CFG_IGNORE_ONE_WAY: AtomicBool = AtomicBool::new(false);
static CFG_SHORTEST_DISTANCE: AtomicBool = AtomicBool::new(false);
static CFG_AVOID_HIGHWAYS: AtomicU8 = AtomicU8::new(0); // 0=Off, 1=BikesScooters, 2=Always

// Shared routing state updated by ticks and read by `start_route`.
static WITH_HIGHWAYS: AtomicBool = AtomicBool::new(false);
static SMALL_BIKE: AtomicBool = AtomicBool::new(false);

/// Who is driving: 0 = Unknown (no tick yet), 1 = Other (on foot or passenger), 2 = Player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Wheel {
    Unknown = 0,
    Other = 1,
    Player = 2,
}

impl Wheel {
    fn load() -> Self {
        match WHEEL.load(Ordering::Acquire) {
            1 => Self::Other,
            2 => Self::Player,
            _ => Self::Unknown,
        }
    }

    fn store(self) {
        WHEEL.store(self as u8, Ordering::Release);
    }
}

static WHEEL: AtomicU8 = AtomicU8::new(Wheel::Unknown as u8);

/// True when `TickState` currently owns a helper blip, an active trial, or non-zero applied settings.
static NEEDS_TICK_WORK: AtomicBool = AtomicBool::new(false);
/// Set on live config changes after startup so an existing waypoint re-plans even on the first tick.
static CONFIG_DIRTY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Point {
    x: f32,
    y: f32,
    z: f32,
}

#[derive(Clone, Copy)]
struct Seen {
    request: [u8; REQUEST_BYTES],
    destination: [u8; DESTINATION_BYTES],
    manager: usize,
    waypoint: i32,
    fresh: bool,
}

impl Seen {
    const fn empty() -> Self {
        Self {
            request: [0; REQUEST_BYTES],
            destination: [0; DESTINATION_BYTES],
            manager: 0,
            waypoint: 0,
            fresh: false,
        }
    }
}

struct SeenState {
    seen: Seen,
    answer_for: i32,
    helper: i32,
    rules_for: i32,
    game_rules: u32,
    game_kinds: u32,
}

impl SeenState {
    const fn new() -> Self {
        Self {
            seen: Seen::empty(),
            answer_for: 0,
            helper: 0,
            rules_for: 0,
            game_rules: 0,
            game_kinds: 0,
        }
    }
}

static SEEN: Mutex<SeenState> = Mutex::new(SeenState::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Baseline,
    Trial,
}

struct TickState {
    phase: Phase,
    job: Seen,
    have_job: bool,
    pin: Point,
    best: Point,
    game_length: f32,
    game_end: f32,
    best_length: f32,
    trial: usize,
    trial_began_ms: u64,
    trials_began_ms: u64,
    asked_ms: u64,
    clear: bool,
    last_settings: u32,
    paused_plan: u32,
    aside: bool,
    take_over: bool,
    wheel_read_ms: u64,
    bike_read_ms: u64,
    bike_model_was: u64,
    paused_read_ms: u64,
}

impl TickState {
    const fn new() -> Self {
        Self {
            phase: Phase::Idle,
            job: Seen::empty(),
            have_job: false,
            pin: Point {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            best: Point {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            game_length: 0.0,
            game_end: 0.0,
            best_length: 0.0,
            trial: 0,
            trial_began_ms: 0,
            trials_began_ms: 0,
            asked_ms: 0,
            clear: false,
            last_settings: u32::MAX,
            paused_plan: u32::MAX,
            aside: false,
            take_over: false,
            wheel_read_ms: 0,
            bike_read_ms: 0,
            bike_model_was: 0,
            paused_read_ms: 0,
        }
    }
}

static TICK_STATE: Mutex<TickState> = Mutex::new(TickState::new());

std::thread_local! {
    static IN_TICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    (START.get_or_init(Instant::now).elapsed().as_millis() as u64).saturating_add(1)
}

// ---- Public config / status API --------------------------------------------

pub fn apply_config(cfg: &Config) {
    let prev_best = CFG_BEST_SIDE.swap(cfg.gps_best_side, Ordering::AcqRel);
    let prev_ow = CFG_IGNORE_ONE_WAY.swap(cfg.gps_ignore_one_way, Ordering::AcqRel);
    let prev_sd = CFG_SHORTEST_DISTANCE.swap(cfg.gps_shortest_distance, Ordering::AcqRel);
    let prev_hw = CFG_AVOID_HIGHWAYS.swap(cfg.gps_avoid_highways.as_u8(), Ordering::AcqRel);
    let changed = prev_best != cfg.gps_best_side
        || prev_ow != cfg.gps_ignore_one_way
        || prev_sd != cfg.gps_shortest_distance
        || prev_hw != cfg.gps_avoid_highways.as_u8();
    if changed && INSTALLED.load(Ordering::Acquire) {
        CONFIG_DIRTY.store(true, Ordering::Release);
        NEEDS_TICK_WORK.store(true, Ordering::Release);
    } else if any_feature_enabled() {
        NEEDS_TICK_WORK.store(true, Ordering::Release);
    }
}

/// Wakes the script-thread tick so one-shot script actions (e.g. Register Vehicle) run even
/// when GPS routing is set to Stock (Off).
pub fn wake_script_tick() {
    NEEDS_TICK_WORK.store(true, Ordering::Release);
}

/// True when standalone `x3GPS.dll` was detected in the process and Villain-FPV backed off.
pub fn is_external_x3gps() -> bool {
    EXTERNAL_X3GPS.load(Ordering::Acquire)
}

fn any_feature_enabled() -> bool {
    CFG_BEST_SIDE.load(Ordering::Acquire)
        || CFG_IGNORE_ONE_WAY.load(Ordering::Acquire)
        || CFG_SHORTEST_DISTANCE.load(Ordering::Acquire)
        || CFG_AVOID_HIGHWAYS.load(Ordering::Acquire) != 0
}

fn current_settings_bits() -> u32 {
    let highways = CFG_AVOID_HIGHWAYS.load(Ordering::Acquire);
    let avoid = highways == GpsAvoidHighways::Always.as_u8()
        || (highways == GpsAvoidHighways::BikesScooters.as_u8()
            && SMALL_BIKE.load(Ordering::Acquire));
    let mut bits = 0u32;
    if CFG_BEST_SIDE.load(Ordering::Acquire) {
        bits |= BIT_BEST_SIDE;
    }
    if CFG_IGNORE_ONE_WAY.load(Ordering::Acquire) {
        bits |= BIT_IGNORE_ONE_WAY;
    }
    if CFG_SHORTEST_DISTANCE.load(Ordering::Acquire) {
        bits |= BIT_SHORTEST_DISTANCE;
    }
    if avoid {
        bits |= BIT_AVOID_HIGHWAYS;
    }
    bits
}

// ---- Pure route-rule & trial math (unit-tested) ----------------------------

fn apply_rules_to_request(
    req: &mut [u8; REQUEST_BYTES],
    bits: u32,
    with_highways: bool,
    wheel: Wheel,
) {
    if wheel == Wheel::Other || bits == 0 {
        return;
    }
    let mut rules = u32::from_le_bytes(req[OFF_RULES..OFF_RULES + 4].try_into().unwrap());
    if (bits & BIT_IGNORE_ONE_WAY) != 0 {
        rules &= !RULE_ONE_WAY;
    }
    if (bits & BIT_SHORTEST_DISTANCE) != 0 {
        rules |= RULE_BY_DISTANCE;
    }
    req[OFF_RULES..OFF_RULES + 4].copy_from_slice(&rules.to_le_bytes());

    if (bits & BIT_AVOID_HIGHWAYS) != 0 && !with_highways {
        let mut kinds = u32::from_le_bytes(req[OFF_KINDS..OFF_KINDS + 4].try_into().unwrap());
        kinds &= !KIND_HIGHWAY;
        req[OFF_KINDS..OFF_KINDS + 4].copy_from_slice(&kinds.to_le_bytes());
    }
}

fn trial_point(pin: Point, trial: usize) -> Point {
    const ORDER: [usize; DIRECTIONS] = [0, 4, 2, 6, 1, 5, 3, 7];
    let ring = RINGS[trial / DIRECTIONS];
    let angle = std::f32::consts::TAU * (ORDER[trial % DIRECTIONS] as f32) / (DIRECTIONS as f32);
    Point {
        x: pin.x + ring * angle.cos(),
        y: pin.y + ring * angle.sin(),
        z: pin.z,
    }
}

fn is_worth_reaiming(game_length: f32, best_length: f32) -> bool {
    if best_length <= 0.0 || !best_length.is_finite() || !game_length.is_finite() {
        return false;
    }
    let gain = game_length - best_length;
    gain >= MIN_GAIN && gain >= game_length * MIN_GAIN_SHARE
}

// ---- Title native invocation -----------------------------------------------

#[repr(C)]
struct NativeFrame {
    args: *mut u64,
    returns: *mut u64,
    count: i32,
    reserved: i32,
}

/// 32-byte aligned buffer: native handlers store vectors with aligned AVX moves.
#[repr(C, align(32))]
struct NativeBuf([u64; 16]);

#[repr(C, align(16))]
struct Vec4([f32; 4]);

struct NativeCall {
    args: NativeBuf,
    returns: NativeBuf,
    count: i32,
}

impl NativeCall {
    fn new() -> Self {
        Self {
            args: NativeBuf([0; 16]),
            returns: NativeBuf([0; 16]),
            count: 0,
        }
    }

    fn push_u64(&mut self, v: u64) {
        if (self.count as usize) < 16 {
            self.args.0[self.count as usize] = v;
            self.count += 1;
        }
    }

    fn push_i32(&mut self, v: i32) {
        self.push_u64(v as u32 as u64);
    }

    fn push_u32(&mut self, v: u32) {
        self.push_u64(v as u64);
    }

    fn push_f32(&mut self, v: f32) {
        self.push_u64(v.to_bits() as u64);
    }

    fn push_point(&mut self, p: Point) {
        let xy = (p.x.to_bits() as u64) | ((p.y.to_bits() as u64) << 32);
        self.push_u64(xy);
        self.push_u64(p.z.to_bits() as u64);
    }

    fn run(&mut self, rva: usize) -> bool {
        if DEAD.load(Ordering::Acquire) {
            return false;
        }
        let base = TITLE_BASE.load(Ordering::Acquire);
        if base == 0 {
            return false;
        }
        let handler_addr = base + rva;
        if crate::read_mem::<u8>(handler_addr).is_none() {
            DEAD.store(true, Ordering::Release);
            crate::log(&format!(
                "gps: native handler at +{rva:#x} unreadable; GPS routing disabled"
            ));
            return false;
        }
        let mut frame = NativeFrame {
            args: self.args.0.as_mut_ptr(),
            returns: self.returns.0.as_mut_ptr(),
            count: self.count,
            reserved: 0,
        };
        unsafe {
            let f: unsafe extern "win64" fn(*mut NativeFrame) = std::mem::transmute(handler_addr);
            f(&mut frame);
        }
        true
    }
}

fn slot_flag(native: usize, slot: u8) -> bool {
    let mut c = NativeCall::new();
    c.push_i32(slot as i32);
    c.run(native) && (c.returns.0[0] & 0xFF) != 0
}

fn route_ready(slot: u8) -> bool {
    slot_flag(N_HAS, slot) && !slot_flag(N_PENDING, slot)
}

fn route_length(slot: u8) -> f32 {
    let mut c = NativeCall::new();
    c.push_i32(slot as i32);
    if c.run(N_LENGTH) {
        f32::from_bits(c.returns.0[0] as u32)
    } else {
        0.0
    }
}

fn route_end(slot: u8) -> Option<Point> {
    let mut count = NativeCall::new();
    count.push_i32(slot as i32);
    if !count.run(N_COUNT) {
        return None;
    }
    let n = count.returns.0[0] as u32 as i32;
    if n < 1 {
        return None;
    }
    let mut last = n - 1;
    let mut at = Vec4([0.0; 4]);
    let mut point = NativeCall::new();
    point.push_i32(slot as i32);
    point.push_u64((&mut last as *mut i32) as usize as u64);
    point.push_u64(at.0.as_mut_ptr() as usize as u64);
    if !point.run(N_POINT) || (point.returns.0[0] & 0xFF) == 0 {
        return None;
    }
    Some(Point {
        x: at.0[0],
        y: at.0[1],
        z: at.0[2],
    })
}

fn stop_route(slot: u8) {
    let mut c = NativeCall::new();
    c.push_i32(slot as i32);
    c.run(N_STOP);
}

fn blip_coords(blip: i32) -> Option<Point> {
    let mut c = NativeCall::new();
    c.push_i32(blip);
    if !c.run(N_BLIP_COORDS) {
        return None;
    }
    Some(Point {
        x: f32::from_bits(c.returns.0[0] as u32),
        y: f32::from_bits((c.returns.0[0] >> 32) as u32),
        z: f32::from_bits(c.returns.0[1] as u32),
    })
}

fn move_blip(blip: i32, to: Point) {
    let mut c = NativeCall::new();
    c.push_i32(blip);
    c.push_point(to);
    c.run(N_SET_BLIP_COORDS);
}

fn waypoint_active() -> bool {
    let mut c = NativeCall::new();
    c.run(N_WAYPOINT_ACTIVE) && (c.returns.0[0] & 0xFF) != 0
}

fn drop_helper() {
    let mut blip = {
        let Ok(mut st) = SEEN.lock() else { return };
        let b = st.helper;
        st.helper = 0;
        st.answer_for = 0;
        b
    };
    if blip == 0 {
        return;
    }
    let mut c = NativeCall::new();
    c.push_u64((&mut blip as *mut i32) as usize as u64);
    c.run(N_REMOVE_BLIP);
}

/// Starts a route in `slot` to blip `to`, preserving the waypoint request's original rules
/// and applying Villain-FPV's active GPS rules under the natives' recursive lock.
fn ask(from: &Seen, slot: u8, to: i32) {
    let base = TITLE_BASE.load(Ordering::Acquire);
    if base == 0 || from.manager < 0x10000 || DEAD.load(Ordering::Acquire) {
        return;
    }
    let mut request = from.request;
    let mut destination = from.destination;
    destination[OFF_DEST_BLIP..OFF_DEST_BLIP + 4].copy_from_slice(&to.to_le_bytes());
    request[OFF_SLOT] = slot;
    apply_rules_to_request(
        &mut request,
        current_settings_bits(),
        WITH_HIGHWAYS.load(Ordering::Acquire),
        Wheel::load(),
    );
    if slot != WAYPOINT_SLOT {
        request[OFF_SHOW] = 0;
        request[OFF_SHOW + 1] = 0;
    }
    let dest_ptr = destination.as_ptr() as usize as u64;
    request[OFF_DESTINATION..OFF_DESTINATION + 8].copy_from_slice(&dest_ptr.to_le_bytes());

    unsafe {
        let lock = (base + NATIVE_LOCK_RVA) as *mut c_void;
        let lock_enter: unsafe extern "win64" fn(*mut c_void) =
            std::mem::transmute(base + LOCK_ENTER_RVA);
        let lock_leave: unsafe extern "win64" fn(*mut c_void) =
            std::mem::transmute(base + LOCK_LEAVE_RVA);
        let start_inner: unsafe extern "win64" fn(*mut c_void, *mut u8) =
            std::mem::transmute(base + START_INNER_RVA);

        lock_enter(lock);
        start_inner(from.manager as *mut c_void, request.as_mut_ptr());
        lock_leave(lock);
    }
}

// ---- `start_route` hook ----------------------------------------------------

unsafe extern "win64" fn before_start_route(regs_ptr: *mut RegsEx) {
    if regs_ptr.is_null() || DEAD.load(Ordering::Acquire) {
        return;
    }
    let regs = unsafe { &*regs_ptr };
    let manager = regs.rcx as usize;
    let req_addr = regs.rdx as usize;
    if req_addr < 0x10000 {
        return;
    }
    let Some(mut req) = crate::read_mem::<[u8; REQUEST_BYTES]>(req_addr) else {
        return;
    };
    if req[OFF_SLOT] != WAYPOINT_SLOT {
        return;
    }

    let dest_addr = u64::from_le_bytes(
        req[OFF_DESTINATION..OFF_DESTINATION + 8]
            .try_into()
            .unwrap(),
    ) as usize;
    if dest_addr >= 0x10000
        && let Some(dest) = crate::read_mem::<[u8; DESTINATION_BYTES]>(dest_addr)
        && dest[OFF_DEST_KIND] == BLIP_KIND
    {
        let blip = i32::from_le_bytes(dest[OFF_DEST_BLIP..OFF_DEST_BLIP + 4].try_into().unwrap());
        if let Ok(mut st) = SEEN.lock() {
            if blip != st.rules_for && blip != st.helper {
                st.rules_for = blip;
                st.game_rules =
                    u32::from_le_bytes(req[OFF_RULES..OFF_RULES + 4].try_into().unwrap());
                st.game_kinds =
                    u32::from_le_bytes(req[OFF_KINDS..OFF_KINDS + 4].try_into().unwrap());
            } else {
                // Restore the game's original rules for this pin before applying ours,
                // since the game copies the slot's last request for re-plans.
                req[OFF_RULES..OFF_RULES + 4].copy_from_slice(&st.game_rules.to_le_bytes());
                let mut kinds =
                    u32::from_le_bytes(req[OFF_KINDS..OFF_KINDS + 4].try_into().unwrap());
                kinds = (kinds & !KIND_HIGHWAY) | (st.game_kinds & KIND_HIGHWAY);
                req[OFF_KINDS..OFF_KINDS + 4].copy_from_slice(&kinds.to_le_bytes());
            }

            if blip == st.answer_for && st.helper != 0 {
                // Game re-requested a pin we already solved: keep aiming at helper blip.
                let _ = crate::write_mem(dest_addr + OFF_DEST_BLIP, st.helper);
            } else if blip != st.helper {
                st.seen.request = req;
                st.seen.destination = dest;
                st.seen.manager = manager;
                st.seen.waypoint = blip;
                st.seen.fresh = true;
            }
        }
    }

    let bits = current_settings_bits();
    let mut final_req = req;
    apply_rules_to_request(
        &mut final_req,
        bits,
        WITH_HIGHWAYS.load(Ordering::Acquire),
        Wheel::load(),
    );

    // Only write back the two fields we manage (`+0x18` rules and `+0x24` kinds).
    let rules = u32::from_le_bytes(final_req[OFF_RULES..OFF_RULES + 4].try_into().unwrap());
    let kinds = u32::from_le_bytes(final_req[OFF_KINDS..OFF_KINDS + 4].try_into().unwrap());
    let _ = crate::write_mem(req_addr + OFF_RULES, rules);
    let _ = crate::write_mem(req_addr + OFF_KINDS, kinds);
}

// ---- Best-side trial state machine & vehicle checks ------------------------

fn begin_trial(st: &mut TickState, helper: i32, now: u64) {
    stop_route(TRIAL_SLOT);
    move_blip(helper, trial_point(st.pin, st.trial));
    ask(&st.job, TRIAL_SLOT, helper);
    st.trial_began_ms = now;
}

fn finish_trials(st: &mut TickState, helper: i32, now: u64) {
    stop_route(TRIAL_SLOT);
    st.phase = Phase::Idle;
    let elapsed_s = now.saturating_sub(st.trials_began_ms) as f64 / 1000.0;
    if !is_worth_reaiming(st.game_length, st.best_length) {
        crate::log(&format!(
            "gps: kept game route {:.0} m (best trial {:.0} m, {:.1} s)",
            st.game_length, st.best_length, elapsed_s
        ));
        drop_helper();
        return;
    }
    move_blip(helper, st.best);
    if let Ok(mut seen) = SEEN.lock() {
        seen.answer_for = st.job.waypoint;
    }
    ask(&st.job, WAYPOINT_SLOT, helper);
    let offset = (st.best.x - st.pin.x).hypot(st.best.y - st.pin.y);
    crate::log(&format!(
        "gps: re-aimed route {:.0} m instead of {:.0} m ({:.0} m from pin, {:.1} s)",
        st.best_length, st.game_length, offset, elapsed_s
    ));
}

fn stand_aside(st: &mut TickState, fresh: bool) {
    if fresh {
        st.have_job = true;
    }
    if st.aside {
        return;
    }
    st.aside = true;
    st.take_over = false;
    let has_helper = SEEN.lock().is_ok_and(|s| s.helper != 0);
    let planned = current_settings_bits() != 0 || has_helper;
    if st.phase == Phase::Trial {
        stop_route(TRIAL_SLOT);
    }
    drop_helper();
    st.phase = Phase::Idle;
    if st.have_job && !waypoint_active() {
        st.have_job = false;
    }
    if st.have_job && planned {
        ask(&st.job, WAYPOINT_SLOT, st.job.waypoint);
    }
}

fn update_who_drives(st: &mut TickState, now: u64) {
    if now.saturating_sub(st.wheel_read_ms) < 100 {
        return;
    }
    st.wheel_read_ms = now;
    let mut me = NativeCall::new();
    if !me.run(N_PLAYER_PED) || (me.returns.0[0] | me.returns.0[1]) == 0 {
        return;
    }
    let mut veh_in = NativeCall::new();
    veh_in.push_u64(me.returns.0[0]);
    veh_in.push_u64(me.returns.0[1]);
    veh_in.push_u64(0);
    if !veh_in.run(N_VEHICLE_IN) {
        return;
    }
    if (veh_in.returns.0[0] | veh_in.returns.0[1]) == 0 {
        Wheel::Other.store();
        return;
    }
    let mut seat = NativeCall::new();
    seat.push_u64(veh_in.returns.0[0]);
    seat.push_u64(veh_in.returns.0[1]);
    seat.push_i32(-1);
    if !seat.run(N_SEAT) {
        return;
    }
    let is_driver = seat.returns.0[0] == me.returns.0[0] && seat.returns.0[1] == me.returns.0[1];
    if is_driver {
        Wheel::Player.store();
    } else {
        Wheel::Other.store();
    }
}

fn update_small_bike(st: &mut TickState, now: u64) {
    if CFG_AVOID_HIGHWAYS.load(Ordering::Acquire) != GpsAvoidHighways::BikesScooters.as_u8() {
        return;
    }
    if now.saturating_sub(st.bike_read_ms) < 500 {
        return;
    }
    st.bike_read_ms = now;
    let mut veh = NativeCall::new();
    if !veh.run(N_LAST_VEHICLE) || (veh.returns.0[0] | veh.returns.0[1]) == 0 {
        return;
    }
    let mut model = NativeCall::new();
    model.push_u64(veh.returns.0[0]);
    model.push_u64(veh.returns.0[1]);
    if !model.run(N_MODEL) || model.returns.0[0] == st.bike_model_was {
        return;
    }
    st.bike_model_was = model.returns.0[0];
    let mut bicycle = NativeCall::new();
    bicycle.push_u64(st.bike_model_was);
    let mut bike = NativeCall::new();
    bike.push_u64(st.bike_model_was);
    let mut speed = NativeCall::new();
    speed.push_u64(veh.returns.0[0]);
    speed.push_u64(veh.returns.0[1]);

    let is_bicycle = bicycle.run(N_IS_BICYCLE) && (bicycle.returns.0[0] & 0xFF) != 0;
    let is_bike = bike.run(N_IS_BIKE) && (bike.returns.0[0] & 0xFF) != 0;
    let top = if speed.run(N_TOP_SPEED) {
        f32::from_bits(speed.returns.0[0] as u32)
    } else {
        0.0
    };
    let small = is_bicycle || (is_bike && top > 0.0 && top < SCOOTER_MAX_SPEED_MPS);
    SMALL_BIKE.store(small, Ordering::Release);
}

fn on_script_tick(now: u64) {
    LAST_SCRIPT_TICK_MS.store(now, Ordering::Release);
    crate::register_vehicle::tick_script_thread();
    crate::gps_arrows::tick_script_thread(TITLE_BASE.load(Ordering::Acquire), now);
    if EXTERNAL_X3GPS.load(Ordering::Acquire) {
        if !crate::register_vehicle::has_pending_work() && !crate::gps_arrows::needs_tick() {
            NEEDS_TICK_WORK.store(false, Ordering::Release);
        }
        return;
    }
    let Ok(mut st) = TICK_STATE.try_lock() else {
        return;
    };

    // Fast idle path: when all GPS routing options are stock and no helper/active state remains,
    // skip all native calls completely so stock users pay zero cost.
    let helper_exists = SEEN.lock().is_ok_and(|s| s.helper != 0);
    if !any_feature_enabled()
        && !CONFIG_DIRTY.load(Ordering::Acquire)
        && !crate::register_vehicle::has_pending_work()
        && !crate::gps_arrows::needs_tick()
        && !helper_exists
        && st.phase == Phase::Idle
        && (st.last_settings == 0 || st.last_settings == u32::MAX)
        && st.paused_plan == u32::MAX
    {
        st.last_settings = 0;
        NEEDS_TICK_WORK.store(false, Ordering::Release);
        return;
    }

    update_who_drives(&mut st, now);
    update_small_bike(&mut st, now);

    let paused_plan = st.paused_plan != u32::MAX;
    st.paused_plan = u32::MAX;

    let fresh = if let Ok(mut seen) = SEEN.lock() {
        let f = seen.seen.fresh;
        if f {
            st.job = seen.seen;
            seen.seen.fresh = false;
        }
        f
    } else {
        false
    };

    if Wheel::load() == Wheel::Other {
        stand_aside(&mut st, fresh);
        return;
    }

    if st.aside {
        st.aside = false;
        st.take_over = current_settings_bits() != 0;
    }

    if fresh {
        if st.phase == Phase::Trial {
            stop_route(TRIAL_SLOT);
        }
        drop_helper();
        st.phase = Phase::Baseline;
        st.have_job = true;
        WITH_HIGHWAYS.store(false, Ordering::Release);
        st.asked_ms = now;
        return;
    }

    let now_bits = current_settings_bits();
    let dirty = CONFIG_DIRTY.swap(false, Ordering::AcqRel);
    let changed = (now_bits != st.last_settings && st.last_settings != u32::MAX)
        || dirty
        || paused_plan
        || st.take_over;
    if now_bits != st.last_settings {
        crate::log(&format!(
            "gps: settings best_side={} one_way={} shortest={} avoid_highways={}",
            (now_bits & BIT_BEST_SIDE) != 0,
            (now_bits & BIT_IGNORE_ONE_WAY) != 0,
            (now_bits & BIT_SHORTEST_DISTANCE) != 0,
            (now_bits & BIT_AVOID_HIGHWAYS) != 0,
        ));
    }
    st.last_settings = now_bits;
    st.take_over = false;

    let helper = SEEN.lock().map(|s| s.helper).unwrap_or(0);
    if st.phase == Phase::Idle && helper == 0 && !(changed && st.have_job) {
        return;
    }

    if !waypoint_active() {
        if st.phase == Phase::Trial {
            stop_route(TRIAL_SLOT);
        }
        drop_helper();
        st.phase = Phase::Idle;
        st.have_job = false;
        return;
    }

    if changed {
        if st.phase == Phase::Trial {
            stop_route(TRIAL_SLOT);
        }
        drop_helper();
        WITH_HIGHWAYS.store(false, Ordering::Release);
        st.asked_ms = now;
        ask(&st.job, WAYPOINT_SLOT, st.job.waypoint);
        st.phase = Phase::Baseline;
        return;
    }

    match st.phase {
        Phase::Idle => {}
        Phase::Baseline => {
            if !route_ready(WAYPOINT_SLOT) {
                if (now_bits & BIT_AVOID_HIGHWAYS) != 0
                    && !WITH_HIGHWAYS.load(Ordering::Acquire)
                    && now.saturating_sub(st.asked_ms) > 1500
                    && !slot_flag(N_HAS, WAYPOINT_SLOT)
                    && !slot_flag(N_PENDING, WAYPOINT_SLOT)
                {
                    WITH_HIGHWAYS.store(true, Ordering::Release);
                    st.asked_ms = now;
                    ask(&st.job, WAYPOINT_SLOT, st.job.waypoint);
                    crate::log("gps: no route off highways; falling back to highways");
                }
                return;
            }
            st.game_length = route_length(WAYPOINT_SLOT);
            st.phase = Phase::Idle;
            if (now_bits & BIT_BEST_SIDE) == 0 || st.game_length < TOO_SHORT {
                return;
            }
            let Some(pin) = blip_coords(st.job.waypoint) else {
                return;
            };
            let Some(game_end) = route_end(WAYPOINT_SLOT) else {
                return;
            };
            st.pin = pin;
            st.game_end = (game_end.x - pin.x).hypot(game_end.y - pin.y);

            let mut add = NativeCall::new();
            add.push_u32(HELPER_STYLE);
            add.push_point(pin);
            let new_helper = if add.run(N_ADD_BLIP) {
                add.returns.0[0] as u32 as i32
            } else {
                0
            };
            if new_helper == 0 {
                return;
            }
            if let Ok(mut seen) = SEEN.lock() {
                seen.helper = new_helper;
            }

            let mut hide = NativeCall::new();
            hide.push_i32(new_helper);
            hide.push_u32(HIDDEN_MODIFIER);
            let _ = hide.run(N_BLIP_MODIFIER);

            let mut shrink = NativeCall::new();
            shrink.push_i32(new_helper);
            shrink.push_f32(0.0);
            let _ = shrink.run(N_BLIP_SCALE);

            st.best_length = 0.0;
            st.trial = 0;
            st.clear = false;
            st.trials_began_ms = now;
            st.phase = Phase::Trial;
            begin_trial(&mut st, new_helper, now);
        }
        Phase::Trial => {
            if helper == 0 {
                st.phase = Phase::Idle;
                return;
            }
            let ready = route_ready(TRIAL_SLOT);
            if !ready && now.saturating_sub(st.trial_began_ms) < TRIAL_TIMEOUT_MS {
                return;
            }
            if ready
                && let Some(end) = route_end(TRIAL_SLOT)
                && (end.x - st.pin.x).hypot(end.y - st.pin.y) <= st.game_end + END_SLACK
            {
                let length = route_length(TRIAL_SLOT);
                if length > 0.0 && (st.best_length <= 0.0 || length < st.best_length) {
                    st.best_length = length;
                    st.best = trial_point(st.pin, st.trial);
                    st.clear = length < st.game_length * (1.0 - CLEAR_GAIN);
                }
            }
            let gain = is_worth_reaiming(st.game_length, st.best_length);
            st.trial += 1;
            if st.trial < TRIALS && !st.clear && !(gain && st.trial % DIRECTIONS == 0) {
                begin_trial(&mut st, helper, now);
            } else {
                finish_trials(&mut st, helper, now);
            }
        }
    }
}

/// Runs from `FRAME_RVA` while paused (when no script tick has arrived for 500 ms) so
/// changing GPS routing on the pause map immediately updates the displayed waypoint route.
fn on_paused_tick(now: u64) {
    let Ok(mut st) = TICK_STATE.try_lock() else {
        return;
    };
    if now.saturating_sub(st.paused_read_ms) < 500 || Wheel::load() == Wheel::Other {
        return;
    }
    st.paused_read_ms = now;
    let now_bits = current_settings_bits();
    let dirty = CONFIG_DIRTY.load(Ordering::Acquire);
    if st.last_settings == u32::MAX && !dirty {
        st.last_settings = now_bits;
        return;
    }
    let active_bits = if st.paused_plan != u32::MAX {
        st.paused_plan
    } else {
        st.last_settings
    };
    if now_bits == active_bits && !dirty {
        return;
    }
    CONFIG_DIRTY.store(false, Ordering::Release);
    let pin = match SEEN.lock() {
        Ok(s) => s.seen,
        Err(_) => return,
    };
    if pin.manager < 0x10000 || !waypoint_active() {
        return;
    }
    st.paused_plan = now_bits;
    ask(&pin, WAYPOINT_SLOT, pin.waypoint);
}

// ---- Tick hooks & caller validation ----------------------------------------

fn in_title(addr: usize) -> bool {
    let base = TITLE_BASE.load(Ordering::Acquire);
    let size = TITLE_SIZE.load(Ordering::Acquire) as usize;
    base != 0 && addr.wrapping_sub(base) < size
}

fn dispatch_hooked() -> bool {
    let base = TITLE_BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    crate::read_mem::<[u8; 6]>(base + DISPATCH_RVA).is_some_and(|b| b != DISPATCH_BYTES)
}

#[cfg(windows)]
fn caller_is_script_vm(caller: usize) -> bool {
    if in_title(caller) {
        return true;
    }
    if dispatch_hooked() {
        return !in_self_win(caller);
    }
    through_a_hook_win()
}

#[cfg(not(windows))]
fn caller_is_script_vm(caller: usize) -> bool {
    in_title(caller) || dispatch_hooked()
}

#[cfg(windows)]
fn in_self_win(addr: usize) -> bool {
    let base = crate::win::dll_module() as usize;
    if base == 0 {
        return false;
    }
    let size = read_pe_image_size(base).unwrap_or(0x400_000) as usize;
    addr.wrapping_sub(base) < size
}

#[cfg(windows)]
fn through_a_hook_win() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn RtlCaptureStackBackTrace(
            frames_to_skip: u32,
            frames_to_capture: u32,
            back_trace: *mut *mut c_void,
            back_trace_hash: *mut u32,
        ) -> u16;
    }
    let mut frames = [std::ptr::null_mut::<c_void>(); 8];
    let got = unsafe { RtlCaptureStackBackTrace(0, 8, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let mut others = 0usize;
    for &f in &frames[..(got as usize).min(8)] {
        let addr = f as usize;
        if in_self_win(addr) {
            continue;
        }
        if in_title(addr) {
            return true;
        }
        others += 1;
        if others >= 3 {
            return false;
        }
    }
    false
}

fn tick_from(caller: usize, which: usize) {
    if DEAD.load(Ordering::Acquire) || !NEEDS_TICK_WORK.load(Ordering::Acquire) {
        return;
    }
    if IN_TICK.with(|c| c.get()) {
        return;
    }
    let now = now_ms();
    if now.saturating_sub(LAST_TICK_MS.load(Ordering::Relaxed)) < 16 {
        return;
    }
    if !caller_is_script_vm(caller) {
        return;
    }
    if !in_title(caller) && !CHAINED_LOGGED.swap(true, Ordering::AcqRel) {
        crate::log("gps: ticking through another mod's native hook");
    }
    if TICKING
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    LAST_TICK_MS.store(now, Ordering::Release);
    IN_TICK.with(|c| c.set(true));
    if which < 3 && !TICK_SOURCE_LOGGED[which].swap(true, Ordering::AcqRel) {
        const NAMES: [&str; 3] = [
            "MISC::GET_GAME_TIMER",
            "MISC::GET_FRAME_TIME",
            "MOBILE::_CAN_PED_ENTER_MOBILE_PHONE_STATE",
        ];
        crate::log(&format!("gps: script ticks active via {}", NAMES[which]));
    }
    on_script_tick(now);
    IN_TICK.with(|c| c.set(false));
    TICKING.store(false, Ordering::Release);
}

unsafe extern "win64" fn before_tick_timer(regs_ptr: *mut RegsEx) {
    if !regs_ptr.is_null() {
        tick_from(unsafe { (*regs_ptr).ret } as usize, 0);
    }
}

unsafe extern "win64" fn before_tick_frame_time(regs_ptr: *mut RegsEx) {
    if !regs_ptr.is_null() {
        tick_from(unsafe { (*regs_ptr).ret } as usize, 1);
    }
}

unsafe extern "win64" fn before_tick_phone(regs_ptr: *mut RegsEx) {
    if !regs_ptr.is_null() {
        tick_from(unsafe { (*regs_ptr).ret } as usize, 2);
    }
}

unsafe extern "win64" fn before_frame_tick(_regs_ptr: *mut RegsEx) {
    if DEAD.load(Ordering::Acquire) || !NEEDS_TICK_WORK.load(Ordering::Acquire) {
        return;
    }
    let now = now_ms();
    if now.saturating_sub(LAST_SCRIPT_TICK_MS.load(Ordering::Acquire)) <= 500 {
        return;
    }
    if TICKING
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    on_paused_tick(now);
    TICKING.store(false, Ordering::Release);
}

// ---- Windows ViceHook / standalone x3GPS coexistence -----------------------

#[cfg(windows)]
mod win_extender {
    use super::*;
    use crate::win::ffi;

    type ScriptWait = unsafe extern "C" fn(u32);
    type ScriptRegister = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());

    static VICE_WAIT: AtomicUsize = AtomicUsize::new(0);

    fn wide_lit(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn external_x3gps_loaded() -> bool {
        let name = wide_lit("x3GPS.dll");
        !unsafe { ffi::GetModuleHandleW(name.as_ptr()) }.is_null()
    }

    unsafe extern "C" fn extender_script() {
        let wait_addr = VICE_WAIT.load(Ordering::Acquire);
        if wait_addr == 0 {
            return;
        }
        let script_wait: ScriptWait = unsafe { std::mem::transmute(wait_addr) };
        // ViceHook now owns our script ticks: bypass our native tick hooks completely.
        TICK_GATE.store(0, Ordering::Release);
        crate::log("gps: script ticks active via ViceHook.dll");

        let mut idle = 0u32;
        while idle < 1000 && !DEAD.load(Ordering::Acquire) {
            if NEEDS_TICK_WORK.load(Ordering::Acquire)
                && TICKING
                    .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
            {
                IN_TICK.with(|c| c.set(true));
                on_script_tick(now_ms());
                IN_TICK.with(|c| c.set(false));
                TICKING.store(false, Ordering::Release);
            }
            let before = now_ms();
            unsafe { script_wait(16) };
            idle = if now_ms() == before { idle + 1 } else { 0 };
        }
        // If ViceHook stopped waiting, fall back to our native tick hooks.
        TICK_GATE.store(1, Ordering::Release);
        crate::log("gps: ViceHook scriptWait returned immediately; falling back to native tick");
    }

    pub fn spawn_vicehook_watcher() {
        let _ = std::thread::Builder::new()
            .name("villain-fpv-gps-vh".into())
            .spawn(|| {
                let vise_name = wide_lit("vise_core.dll");
                let vice_name = wide_lit("ViceHook.dll");
                let tries = if !unsafe { ffi::GetModuleHandleW(vise_name.as_ptr()) }.is_null() {
                    2400 // up to 120 s when VISE is present
                } else {
                    200 // up to 10 s otherwise
                };
                let mut vice = unsafe { ffi::GetModuleHandleW(vice_name.as_ptr()) };
                for _ in 0..tries {
                    if !vice.is_null() || DEAD.load(Ordering::Acquire) {
                        break;
                    }
                    unsafe { ffi::Sleep(50) };
                    vice = unsafe { ffi::GetModuleHandleW(vice_name.as_ptr()) };
                }
                if vice.is_null() {
                    return;
                }
                let wait = unsafe { ffi::GetProcAddress(vice, c"scriptWait".as_ptr()) };
                let reg = unsafe { ffi::GetProcAddress(vice, c"scriptRegister".as_ptr()) };
                let self_mod = crate::win::dll_module();
                if wait.is_null() || reg.is_null() || self_mod.is_null() {
                    return;
                }
                VICE_WAIT.store(wait as usize, Ordering::Release);
                let script_register: ScriptRegister = unsafe { std::mem::transmute(reg) };
                unsafe { script_register(self_mod, extender_script) };
            });
    }
}

fn read_pe_image_size(base: usize) -> Option<u32> {
    let mz = crate::read_mem::<[u8; 2]>(base)?;
    if mz != *b"MZ" {
        return None;
    }
    let pe = crate::read_mem::<u32>(base + 0x3C)? as usize;
    let sig = crate::read_mem::<[u8; 4]>(base + pe)?;
    if sig != *b"PE\0\0" {
        return None;
    }
    crate::read_mem::<u32>(base + pe + 0x50)
}

// ---- Installation ----------------------------------------------------------

pub fn install(base: usize, inst: &mut Install) -> bool {
    if INSTALLED.load(Ordering::Acquire) {
        return true;
    }

    crate::register_vehicle::set_title_base(base);

    let img_size = read_pe_image_size(base).unwrap_or(DEFAULT_IMAGE_SIZE);
    TITLE_BASE.store(base, Ordering::Release);
    TITLE_SIZE.store(img_size, Ordering::Release);

    #[cfg(windows)]
    let external_x3gps = win_extender::external_x3gps_loaded();
    #[cfg(not(windows))]
    let external_x3gps = false;

    let mut route_ok = false;
    let mut frame_ok = false;
    if external_x3gps {
        EXTERNAL_X3GPS.store(true, Ordering::Release);
        crate::log(
            "gps: standalone x3GPS.dll detected; Villain-FPV GPS routing disabled (script tick kept for Register Vehicle)",
        );
    } else {
        // Verify `start_inner` prologue to confirm exact build 1.0.2.1 before hooking.
        let inner_ok = crate::read_mem::<[u8; 16]>(base + START_INNER_RVA)
            .is_some_and(|b| b == START_INNER_PROLOGUE);
        if inner_ok {
            route_ok = unsafe {
                inst.entry_ex(
                    base + START_ROUTE_RVA,
                    &START_ROUTE_PROLOGUE,
                    Some(before_start_route),
                    None,
                    None,
                )
            };
            if route_ok {
                frame_ok = unsafe {
                    inst.entry_ex(
                        base + FRAME_RVA,
                        &FRAME_PROLOGUE,
                        Some(before_frame_tick),
                        None,
                        None,
                    )
                };
            } else {
                crate::log(
                    "gps: failed to hook start_route (already hooked or wrong build); GPS routing disabled",
                );
            }
        } else {
            crate::log("gps: start_inner signature mismatch; GPS routing disabled");
        }
    }

    let mut tick_hooks = 0u32;
    if unsafe {
        inst.entry_ex(
            base + TICK_GET_GAME_TIMER_RVA,
            &TICK_GET_GAME_TIMER_PROLOGUE,
            Some(before_tick_timer),
            None,
            Some(&TICK_GATE),
        )
    } {
        tick_hooks += 1;
    }
    if unsafe {
        inst.entry_ex(
            base + TICK_GET_FRAME_TIME_RVA,
            &TICK_GET_FRAME_TIME_PROLOGUE,
            Some(before_tick_frame_time),
            None,
            Some(&TICK_GATE),
        )
    } {
        tick_hooks += 1;
    }
    if unsafe {
        inst.entry_ex(
            base + TICK_CAN_ENTER_PHONE_RVA,
            &TICK_CAN_ENTER_PHONE_PROLOGUE,
            Some(before_tick_phone),
            None,
            Some(&TICK_GATE),
        )
    } {
        tick_hooks += 1;
    }

    #[cfg(windows)]
    win_extender::spawn_vicehook_watcher();

    INSTALLED.store(true, Ordering::Release);
    crate::log(&format!(
        "gps: installed (start_route={route_ok}, pause_tick={frame_ok}, native_ticks={tick_hooks}/3, image_size={img_size:#x})"
    ));
    route_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_roundtrip_and_cycle() {
        assert_eq!(GpsPreset::from_flags(false, false, false), GpsPreset::Stock);
        assert_eq!(GpsPreset::from_flags(true, true, false), GpsPreset::Smart);
        assert_eq!(GpsPreset::from_flags(true, true, true), GpsPreset::Shortest);
        assert_eq!(GpsPreset::from_flags(true, false, false), GpsPreset::Legal);
        assert_eq!(GpsPreset::from_flags(false, true, false), GpsPreset::Custom);

        assert_eq!(GpsPreset::Stock.cycle(1), GpsPreset::Smart);
        assert_eq!(GpsPreset::Smart.cycle(1), GpsPreset::Shortest);
        assert_eq!(GpsPreset::Shortest.cycle(1), GpsPreset::Legal);
        assert_eq!(GpsPreset::Legal.cycle(1), GpsPreset::Stock);
        assert_eq!(GpsPreset::Stock.cycle(-1), GpsPreset::Legal);
        assert_eq!(GpsPreset::Custom.cycle(1), GpsPreset::Smart);
        assert_eq!(GpsPreset::Custom.cycle(-1), GpsPreset::Stock);
    }

    #[test]
    fn apply_rules_mutates_flags_and_respects_passenger_and_fallback() {
        let mut req = [0u8; REQUEST_BYTES];
        req[OFF_RULES..OFF_RULES + 4].copy_from_slice(&RULE_ONE_WAY.to_le_bytes());
        req[OFF_KINDS..OFF_KINDS + 4].copy_from_slice(&0b111u32.to_le_bytes());

        // Passenger / on-foot leaves request untouched.
        let mut passenger_req = req;
        apply_rules_to_request(
            &mut passenger_req,
            BIT_IGNORE_ONE_WAY | BIT_SHORTEST_DISTANCE | BIT_AVOID_HIGHWAYS,
            false,
            Wheel::Other,
        );
        assert_eq!(passenger_req, req);

        // Driver with Smart + Avoid Highways clears one-way and highway bit, keeps distance off.
        let mut smart_req = req;
        apply_rules_to_request(
            &mut smart_req,
            BIT_BEST_SIDE | BIT_IGNORE_ONE_WAY | BIT_AVOID_HIGHWAYS,
            false,
            Wheel::Player,
        );
        let rules = u32::from_le_bytes(smart_req[OFF_RULES..OFF_RULES + 4].try_into().unwrap());
        let kinds = u32::from_le_bytes(smart_req[OFF_KINDS..OFF_KINDS + 4].try_into().unwrap());
        assert_eq!(rules & RULE_ONE_WAY, 0);
        assert_eq!(rules & RULE_BY_DISTANCE, 0);
        assert_eq!(kinds & KIND_HIGHWAY, 0);
        assert_eq!(kinds, 0b110);

        // Shortest distance + highway fallback keeps highway bit intact and sets by-distance.
        let mut fallback_req = req;
        apply_rules_to_request(
            &mut fallback_req,
            BIT_SHORTEST_DISTANCE | BIT_AVOID_HIGHWAYS,
            true,
            Wheel::Player,
        );
        let rules = u32::from_le_bytes(fallback_req[OFF_RULES..OFF_RULES + 4].try_into().unwrap());
        let kinds = u32::from_le_bytes(fallback_req[OFF_KINDS..OFF_KINDS + 4].try_into().unwrap());
        assert_eq!(rules & RULE_ONE_WAY, RULE_ONE_WAY);
        assert_eq!(rules & RULE_BY_DISTANCE, RULE_BY_DISTANCE);
        assert_eq!(kinds & KIND_HIGHWAY, KIND_HIGHWAY);
    }

    #[test]
    fn trial_points_cover_two_rings_opposite_sides_first() {
        let pin = Point {
            x: 100.0,
            y: 200.0,
            z: 10.0,
        };
        let p0 = trial_point(pin, 0);
        let p1 = trial_point(pin, 1);
        assert!((p0.x - 114.0).abs() < 1e-4 && (p0.y - 200.0).abs() < 1e-4);
        assert!((p1.x - 86.0).abs() < 1e-4 && (p1.y - 200.0).abs() < 1e-4);
        let p8 = trial_point(pin, 8);
        assert!((p8.x - 128.0).abs() < 1e-4 && (p8.y - 200.0).abs() < 1e-4);
        assert_eq!(p8.z, 10.0);
    }

    #[test]
    fn reaim_threshold_requires_both_absolute_and_relative_gain() {
        assert!(!is_worth_reaiming(500.0, 0.0));
        assert!(!is_worth_reaiming(500.0, 450.0)); // 50m < 60m min gain
        assert!(!is_worth_reaiming(1000.0, 920.0)); // 80m < 10% of 1000m
        assert!(is_worth_reaiming(1000.0, 890.0)); // 110m >= 60m and >= 10%
        assert!(is_worth_reaiming(400.0, 330.0)); // 70m >= 60m and >= 10%
    }
}
