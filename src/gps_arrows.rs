//! 3D world GPS turn chevrons and destination pin for Villain-FPV (retail `1.0.2.1`, Linux + Windows).
//!
//! Adapted from evaildev/DriveHUD (GPL-3.0-or-later, https://github.com/evaildev/DriveHUD).
//! Chevron marker type/name originally discovered by garuspl (gta6-gps-hud).
//!
//! Draws a sweeping row of the game's own race chevron markers along the outer edge of the next
//! upcoming turn plus a tall light-beam pin at the destination, tinted in the map route's color.
//! Runs on the script-thread tick inside `gps::on_script_tick`, strictly opt-in (`gps_route_world`).

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::Config;

// ---- Build 1.0.2.1 RVAs & verified prologues -------------------------------

const SCRIPT_THREADS_GLOBAL: usize = 0x09DF_7858;
const SCRIPT_THREAD_COUNT_GLOBAL: usize = 0x09DF_7860;
const SCRIPT_LOCK_GLOBAL: usize = 0x0AAD_44E0;

const RVA_LOCK_ENTER: usize = 0x0000_4B40;
const RVA_LOCK_LEAVE: usize = 0x04D9_DAB0;
const RVA_JOB_CH_ENTER: usize = 0x0064_4B10;
const RVA_JOB_CH_LEAVE: usize = 0x0064_4920;
const RVA_PUSH_SCRIPT_CTX: usize = 0x0006_6080;
const RVA_POP_SCRIPT_CTX: usize = 0x0006_5FD0;
const RVA_GROUND_Z: usize = 0x019A_FE80;
const RVA_CREATE_MARKER: usize = 0x03C0_6A90;
const RVA_REMOVE_MARKER: usize = 0x03C1_10E0;

const PROLOGUE_JOB_CH_ENTER: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
const PROLOGUE_JOB_CH_LEAVE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57];
const PROLOGUE_PUSH_CTX: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57];
const PROLOGUE_POP_CTX: [u8; 8] = [0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83];
const PROLOGUE_GROUND_Z: [u8; 8] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0xC5, 0xF8];
const PROLOGUE_CREATE_MARKER: [u8; 8] = [0x56, 0x48, 0x83, 0xEC, 0x30, 0x83, 0x79, 0x10];
const PROLOGUE_REMOVE_MARKER: [u8; 8] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x83, 0x79];

const SCRIPT_JOB_CHANNEL: u32 = 2;
const SAVED_CTX_SIZE: usize = 0x70;
const SAVED_CTX_ACTIVE: usize = 0x60;

// GtaThread offsets (build 1.0.2.1)
const ST_PROGRAM: usize = 624;
const ST_STATICS: usize = 704;
const ST_STATE: usize = 836;
const ST_ID: usize = 840;
const ST_RESOURCES: usize = 0x378;
const PROG_STATICS_SIZE: usize = 280;
const MAX_THREADS: usize = 1024;

// GPS manager & waypoint offsets (build 1.0.2.1)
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

// Local player & vehicle velocity globals
const LOCAL_PLAYER: usize = 0x0AB5_6E38;
const ENTITY_TYPE_PED: u8 = 3;
const ENTITY_TYPE_VEHICLE: u8 = 2;
const ENT_POS_OFF: usize = 0x70;
const ENT_SEC_OFF: usize = 0x7C;
const SECTOR_SIZE_M: f32 = 32.0;
const SPEED_GLOBAL: usize = 0x09E2_A960;

// Marker constants (DriveHUD / garuspl)
const MODEL_MARKER_ID: u64 = 0x5BEA_AD65_474B_79D6;
const CHEVRON_HASH: u32 = 0x0C5B_4035;

// World arrow layout constants (DriveHUD)
const TICK_EVERY_MS: u64 = 100;
const HOLD_MS: u64 = 1200;
const OFF_ROUTE_M: f32 = 60.0;
const GOAL_SKIP_M: f32 = 35.0;
const SIGN_BASE_SIZE: f32 = 2.2;
const SIGN_FAST_BOOST: f32 = 0.4;
const SIGN_UP_RATIO: f32 = 0.91;
const SIGN_EYE_BACK: f32 = 35.0;
const SIGN_STEP: f32 = 2.8;
const SIGN_STEP_LONG: f32 = 5.0;
const SIGNS_MIN: usize = 3;
const SIGNS_MAX: usize = 9;
const SIGNS_IN_MAX: usize = 8;
const SIGNS_ON_MAX: usize = 6;
const SIGN_IN: f32 = 4.0;
const SIGN_OUT: f32 = 6.5;
const SIGN_FACES_DEG: f32 = 55.0;
const SIGN_TURNED_DEG: f32 = 35.0;
const EDGE_IN: f32 = 6.0;
const EDGE_FAR: f32 = 6.5;
const CORNER_TIGHT: f32 = 9.0;
const SIGN_WIDE: f32 = 0.55;
const SIGN_THICK: f32 = 0.20;
const SIGN_DEEPER: f32 = 1.30;
const SEEN_FRONT: f32 = 0.20;
const SEEN_NEAR: f32 = 8.0;
const SEEN_AGAIN_FRONT: f32 = 0.15;
const SEEN_AGAIN_NEAR: f32 = 3.0;

// Goal pin geometry (DriveHUD)
const BEAM_H: f32 = 55.0;
const PIN_FAR: f32 = 900.0;
const PIN_NEAR: f32 = 9.0;
const CHEV_HALF: f32 = 0.499;
const CHEV_THICK: f32 = 0.158;
const CHEV_BACK: f32 = 0.096;
const CHEV_ARM: f32 = 0.42;
const CHEV_SWEEP: f32 = 0.24;
const CHEV_START: f32 = 0.126;

// Route turn detection constants
const STEP: f32 = 5.0;
const CHORD: f32 = 15.0;
const TURN_LEAST: f32 = 40.0;
const BEND_SEEN: f32 = 25.0;
const BACK_DEG: f32 = 150.0;
const BACK_ASIDE: f32 = 1.5;
const BACK_SOON: i32 = 4;
const BEND_LEAST: f32 = 15.0;
const TURN_ALONE: f32 = 60.0;
const OTHER_WAY: f32 = 12.0;

// ---- Global config & state -------------------------------------------------

static CFG_ENABLED: AtomicBool = AtomicBool::new(false);
static HAS_ACTIVE_MARKERS: AtomicBool = AtomicBool::new(false);
static VERIFIED: AtomicBool = AtomicBool::new(false);
static UNSUPPORTED: AtomicBool = AtomicBool::new(false);

static STATE: Mutex<ArrowState> = Mutex::new(ArrowState::new());

pub fn apply_config(cfg: &Config) {
    let prev = CFG_ENABLED.swap(cfg.gps_route_world, Ordering::AcqRel);
    if cfg.gps_route_world || (prev && HAS_ACTIVE_MARKERS.load(Ordering::Acquire)) {
        crate::gps::wake_script_tick();
    }
}

/// True when world arrows are enabled OR still hold spawned markers that must be cleared.
pub fn needs_tick() -> bool {
    !UNSUPPORTED.load(Ordering::Acquire)
        && (CFG_ENABLED.load(Ordering::Acquire) || HAS_ACTIVE_MARKERS.load(Ordering::Acquire))
}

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

fn verify_prologues(base: usize) -> bool {
    if VERIFIED.load(Ordering::Acquire) {
        return true;
    }
    if UNSUPPORTED.load(Ordering::Acquire) {
        return false;
    }
    let checks: &[(&str, usize, [u8; 8])] = &[
        ("JOB_CH_ENTER", RVA_JOB_CH_ENTER, PROLOGUE_JOB_CH_ENTER),
        ("JOB_CH_LEAVE", RVA_JOB_CH_LEAVE, PROLOGUE_JOB_CH_LEAVE),
        ("PUSH_CTX", RVA_PUSH_SCRIPT_CTX, PROLOGUE_PUSH_CTX),
        ("POP_CTX", RVA_POP_SCRIPT_CTX, PROLOGUE_POP_CTX),
        ("GROUND_Z", RVA_GROUND_Z, PROLOGUE_GROUND_Z),
        ("CREATE_MARKER", RVA_CREATE_MARKER, PROLOGUE_CREATE_MARKER),
        ("REMOVE_MARKER", RVA_REMOVE_MARKER, PROLOGUE_REMOVE_MARKER),
    ];
    for &(name, rva, expected) in checks {
        if !crate::call_site_ok(base, rva, &expected) {
            UNSUPPORTED.store(true, Ordering::Release);
            crate::log(&format!(
                "gps_arrows: prologue mismatch for {name} at +{rva:#x}; world arrows disabled"
            ));
            return false;
        }
    }
    VERIFIED.store(true, Ordering::Release);
    crate::log("gps_arrows: verified 1.0.2.1 marker & script-context RVAs");
    true
}

// ---- Script thread owner & marker native calls -----------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
struct ScriptOwner {
    slot: u16,
    id: u32,
    ptr: usize,
}

fn owner_is_live(base: usize, owner: ScriptOwner) -> bool {
    let Some(n) = read_global::<u16>(base, SCRIPT_THREAD_COUNT_GLOBAL) else {
        return false;
    };
    let Some(table) = read_global::<usize>(base, SCRIPT_THREADS_GLOBAL) else {
        return false;
    };
    if (owner.slot as usize) >= (n as usize).min(MAX_THREADS) || !ptr_ok(table) {
        return false;
    }
    let Some(p) = read_at::<usize>(table + (owner.slot as usize) * 8) else {
        return false;
    };
    if p != owner.ptr || !ptr_ok(p) {
        return false;
    }
    let id = read_at::<u32>(p + ST_ID).unwrap_or(0);
    let state = read_at::<u8>(p + ST_STATE).unwrap_or(0);
    if id != owner.id || !(1..=3).contains(&state) {
        return false;
    }
    let statics = read_at::<usize>(p + ST_STATICS).unwrap_or(0);
    let prog = read_at::<usize>(p + ST_PROGRAM).unwrap_or(0);
    let res = read_at::<usize>(p + ST_RESOURCES).unwrap_or(0);
    if !ptr_ok(statics) || !ptr_ok(prog) || !ptr_ok(res) {
        return false;
    }
    let slen = read_at::<u32>(prog + PROG_STATICS_SIZE).unwrap_or(0);
    slen > 0 && slen < (64 << 20)
}

fn find_oldest_owner(base: usize) -> Option<ScriptOwner> {
    let n = read_global::<u16>(base, SCRIPT_THREAD_COUNT_GLOBAL)? as usize;
    let table = read_global::<usize>(base, SCRIPT_THREADS_GLOBAL)?;
    if !ptr_ok(table) {
        return None;
    }
    let mut best: Option<ScriptOwner> = None;
    for slot in 0..n.min(MAX_THREADS) {
        let Some(p) = read_at::<usize>(table + slot * 8) else {
            continue;
        };
        if !ptr_ok(p) {
            continue;
        }
        let id = read_at::<u32>(p + ST_ID).unwrap_or(0);
        if id == 0 {
            continue;
        }
        let cand = ScriptOwner {
            slot: slot as u16,
            id,
            ptr: p,
        };
        if owner_is_live(base, cand) && best.is_none_or(|b| cand.id < b.id) {
            best = Some(cand);
        }
    }
    best
}

/// Runs `f` while bound to `owner`'s script context under the script lock and script job channel.
unsafe fn run_as_owner<R>(base: usize, owner: ScriptOwner, f: impl FnOnce() -> R) -> Option<R> {
    let lock = base + SCRIPT_LOCK_GLOBAL;
    let enter: unsafe extern "win64" fn(usize) =
        unsafe { std::mem::transmute(base + RVA_LOCK_ENTER) };
    let leave: unsafe extern "win64" fn(usize) =
        unsafe { std::mem::transmute(base + RVA_LOCK_LEAVE) };
    let push: unsafe extern "win64" fn(usize, usize, *mut u8, bool, u32) =
        unsafe { std::mem::transmute(base + RVA_PUSH_SCRIPT_CTX) };
    let pop: unsafe extern "win64" fn(*mut u8) =
        unsafe { std::mem::transmute(base + RVA_POP_SCRIPT_CTX) };
    let ch_enter: unsafe extern "win64" fn(*mut u32, u32) -> *mut u32 =
        unsafe { std::mem::transmute(base + RVA_JOB_CH_ENTER) };
    let ch_leave: unsafe extern "win64" fn(*mut u32) =
        unsafe { std::mem::transmute(base + RVA_JOB_CH_LEAVE) };

    let mut guard = [0u32; 4];
    unsafe {
        ch_enter(guard.as_mut_ptr(), SCRIPT_JOB_CHANNEL);
        enter(lock);
    }
    if !owner_is_live(base, owner) {
        unsafe {
            leave(lock);
            ch_leave(guard.as_mut_ptr());
        }
        return None;
    }

    #[repr(C, align(16))]
    struct Saved([u8; SAVED_CTX_SIZE]);
    let mut saved = Saved([0u8; SAVED_CTX_SIZE]);
    saved.0[SAVED_CTX_ACTIVE] = 1;
    unsafe {
        push(owner.ptr, 0, saved.0.as_mut_ptr(), true, 0);
    }
    let res = f();
    unsafe {
        pop(saved.0.as_mut_ptr());
        leave(lock);
        ch_leave(guard.as_mut_ptr());
    }
    Some(res)
}

#[repr(C)]
struct NativeFrame {
    args: *mut u64,
    returns: *mut u64,
    count: i32,
    reserved: i32,
}

#[repr(C, align(32))]
struct NativeBuf([u64; 16]);

#[repr(C, align(16))]
struct MarkerType {
    unused: [u64; 2],
    id: u64,
    unused_too: u64,
}

static MODEL_MARKER_TYPE: MarkerType = MarkerType {
    unused: [0; 2],
    id: MODEL_MARKER_ID,
    unused_too: 0,
};

#[repr(C, align(16))]
struct MarkerDesc {
    before: u64,
    kind: *const MarkerType,
    marker: u32,
    unused: [u32; 3],
    at: [f32; 4],
    color: u32,
    unused_2: [u32; 3],
    turned: [f32; 4],
    scale: [f32; 4],
    opacity: f32,
    unused_3: [u32; 3],
}

const _: () = {
    assert!(core::mem::offset_of!(MarkerDesc, marker) == 8 + 0x08);
    assert!(core::mem::offset_of!(MarkerDesc, at) == 8 + 0x18);
    assert!(core::mem::offset_of!(MarkerDesc, color) == 8 + 0x28);
    assert!(core::mem::offset_of!(MarkerDesc, turned) == 8 + 0x38);
    assert!(core::mem::offset_of!(MarkerDesc, scale) == 8 + 0x48);
    assert!(core::mem::offset_of!(MarkerDesc, opacity) == 8 + 0x58);
};

unsafe fn create_chevron_raw(
    base: usize,
    at: [f32; 3],
    turned: [f32; 3],
    scale: [f32; 3],
    color_hash: u32,
) -> Option<i32> {
    let m = MarkerDesc {
        before: 0,
        kind: &MODEL_MARKER_TYPE,
        marker: CHEVRON_HASH,
        unused: [0; 3],
        at: [at[0], at[1], at[2], 0.0],
        color: color_hash,
        unused_2: [0; 3],
        turned: [turned[0], turned[1], turned[2], 0.0],
        scale: [scale[0], scale[1], scale[2], 1.0],
        opacity: 1.0,
        unused_3: [0; 3],
    };
    let mut args = NativeBuf([0; 16]);
    let mut rets = NativeBuf([0; 16]);
    args.0[0] = (&raw const m.kind) as usize as u64;
    let mut frame = NativeFrame {
        args: args.0.as_mut_ptr(),
        returns: rets.0.as_mut_ptr(),
        count: 1,
        reserved: 0,
    };
    let f: unsafe extern "win64" fn(*mut NativeFrame) =
        unsafe { std::mem::transmute(base + RVA_CREATE_MARKER) };
    unsafe { f(&mut frame) };
    let handle = rets.0[0] as i32;
    (handle != 0).then_some(handle)
}

unsafe fn remove_marker_raw(base: usize, marker: i32) {
    let mut args = NativeBuf([0; 16]);
    let mut rets = NativeBuf([0; 16]);
    args.0[0] = marker as u32 as u64;
    let mut frame = NativeFrame {
        args: args.0.as_mut_ptr(),
        returns: rets.0.as_mut_ptr(),
        count: 1,
        reserved: 0,
    };
    let f: unsafe extern "win64" fn(*mut NativeFrame) =
        unsafe { std::mem::transmute(base + RVA_REMOVE_MARKER) };
    unsafe { f(&mut frame) };
}

unsafe fn ground_z_below(base: usize, from: [f32; 3]) -> Option<f32> {
    #[repr(C, align(16))]
    struct Float4([f32; 4]);
    let pos = Float4([from[0], from[1], from[2], 0.0]);
    let mut z = 0.0f32;
    let mut normal = Float4([0.0; 4]);
    let f: unsafe extern "win64" fn(*const Float4, *mut f32, *mut Float4) -> bool =
        unsafe { std::mem::transmute(base + RVA_GROUND_Z) };
    let ok = unsafe { f(&pos, &mut z, &mut normal) };
    (ok && z.is_finite()).then_some(z)
}

// ---- Pure math & corner arrow geometry (DriveHUD) --------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
struct V3 {
    x: f32,
    y: f32,
    z: f32,
}

impl V3 {
    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
    fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    fn dist(self, o: Self) -> f32 {
        let d = self.sub(o);
        d.dot(d).sqrt()
    }
    fn len_xy(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }
    fn flat(self) -> Self {
        let l = self.len_xy().max(1e-6);
        Self::new(self.x / l, self.y / l, 0.0)
    }
    fn arr(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

#[inline]
fn heading_of(v: V3) -> f32 {
    (-v.x).atan2(v.y)
}

#[inline]
fn look_dir(yaw: f32) -> V3 {
    V3::new(-yaw.sin(), yaw.cos(), 0.0)
}

#[inline]
fn wrap_angle(mut a: f32) -> f32 {
    while a > PI {
        a -= 2.0 * PI;
    }
    while a <= -PI {
        a += 2.0 * PI;
    }
    a
}

fn reach(speed: f32) -> f32 {
    let v = speed.clamp(0.0, 90.0);
    (30.0 + 3.0 * v + 0.05 * v * v).min(500.0)
}

fn eased_speed(before: f32, speed: f32, seconds: f32) -> f32 {
    if speed >= before {
        speed
    } else {
        speed + (before - speed) * (1.0 - seconds.clamp(0.0, 3.0) / 3.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SignPlace {
    at: V3,
    heading: f32,
}

impl SignPlace {
    fn seen(&self, eye: V3, was_seen: bool) -> bool {
        let to = V3::new(self.at.x - eye.x, self.at.y - eye.y, 0.0);
        let away = to.len_xy().max(0.1);
        let face = look_dir(self.heading);
        let front = (to.x * face.x + to.y * face.y) / away;
        let (more, farther) = if was_seen {
            (0.0, 0.0)
        } else {
            (SEEN_AGAIN_FRONT, SEEN_AGAIN_NEAR)
        };
        front > SEEN_FRONT + more && away > SEEN_NEAR + farther
    }
}

fn spread_signs(signs: &[SignPlace], eye: V3, size: f32) -> Vec<SignPlace> {
    const FINE: usize = 4;
    if signs.is_empty() {
        return Vec::new();
    }
    let looks = |s: &SignPlace| {
        let to = V3::new(s.at.x - eye.x, s.at.y - eye.y, 0.0);
        let away = to.len_xy().max(1.0);
        let face = look_dir(s.heading);
        let front = (to.x * face.x + to.y * face.y) / away;
        let edge = (to.x * face.y - to.y * face.x) / away;
        (
            heading_of(to),
            away,
            (SIGN_WIDE * front.abs() + SIGN_THICK * edge.abs()) * size / away,
        )
    };
    let mut kept: Vec<SignPlace> = Vec::new();
    for i in 0..signs.len() * FINE {
        let a = signs[i / FINE];
        let part = (i % FINE) as f32 / FINE as f32;
        let b = match signs.get(i / FINE + 1) {
            Some(&b) => b,
            None if part > 0.0 => break,
            None => a,
        };
        let s = SignPlace {
            at: a.at.add(b.at.sub(a.at).mul(part)),
            heading: wrap_angle(a.heading + wrap_angle(b.heading - a.heading) * part),
        };
        if let Some(last) = kept.last() {
            let (l, m) = (looks(last), looks(&s));
            let apart = wrap_angle(m.0 - l.0).abs() >= (l.2 + m.2) * 0.5;
            let deeper = m.1 >= l.1 * SIGN_DEEPER || l.1 >= m.1 * SIGN_DEEPER;
            if last.at.dist(s.at) < a.at.dist(b.at).max(SIGN_STEP) - 0.1 || !(apart || deeper) {
                continue;
            }
        }
        kept.push(s);
    }
    kept
}

#[derive(Clone, Debug)]
struct CornerSpec {
    left: f32,
    at: V3,
    degrees: f32,
    signs: Vec<SignPlace>,
}

struct WorldRoute {
    points: Vec<V3>,
    left: Vec<f32>,
}

impl WorldRoute {
    fn new(points: Vec<V3>) -> Option<Self> {
        if points.len() < 2 {
            return None;
        }
        let mut left = vec![0.0f32; points.len()];
        for i in (0..points.len() - 1).rev() {
            left[i] = left[i + 1] + points[i].dist(points[i + 1]);
        }
        (left[0] > 1.0).then_some(Self { points, left })
    }

    fn length(&self) -> f32 {
        self.left[0]
    }

    fn place(&self, me: V3, near: Option<usize>) -> (f32, f32) {
        let last = self.points.len() - 1;
        let round = |from: usize, to: usize| {
            let mut best = (self.left[from], f32::INFINITY);
            for i in from..to {
                let (a, b) = (self.points[i], self.points[i + 1]);
                let ab = b.sub(a);
                let len2 = ab.dot(ab);
                let t = if len2 > 0.0 {
                    (me.sub(a).dot(ab) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let d = me.dist(a.add(ab.mul(t)));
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

    fn at(&self, left: f32) -> V3 {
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
        self.points[a].add(self.points[b].sub(self.points[a]).mul(t))
    }

    fn way(&self, from: f32, to: f32) -> Option<V3> {
        let d = self.at(to).sub(self.at(from));
        (d.x * d.x + d.y * d.y > 1.0).then_some(d)
    }

    fn bend(&self, left: f32, reach_m: f32) -> f32 {
        match (
            self.way(left + reach_m, left),
            self.way(left, left - reach_m),
        ) {
            (Some(a), Some(b)) => wrap_angle(heading_of(b) - heading_of(a)).to_degrees(),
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
            let h = heading_of(way);
            if let Some(before) = last {
                sum += wrap_angle(h - before).to_degrees();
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
        let turn = wrap_angle(heading_of(b) - heading_of(a)).to_degrees();
        if total.abs() <= BACK_DEG && (turn.abs() <= BACK_DEG || total.abs() > 90.0) {
            return total;
        }
        let fa = a.flat();
        let off = self.at(end).sub(self.at(start));
        let side_by = fa.x * off.y - fa.y * off.x;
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

    fn bend_middle(&self, from: f32, to: f32, left_turn: bool) -> f32 {
        let mut most = (0.0f32, (from + to) * 0.5);
        for i in 1..self.points.len() - 1 {
            if self.left[i] > from || self.left[i] < to {
                continue;
            }
            let a = self.points[i].sub(self.points[i - 1]);
            let b = self.points[i + 1].sub(self.points[i]);
            if a.x * a.x + a.y * a.y < 0.01 || b.x * b.x + b.y * b.y < 0.01 {
                continue;
            }
            let raw = wrap_angle(heading_of(b) - heading_of(a));
            let turn = if raw.to_degrees().abs() > BACK_DEG {
                raw.abs()
            } else if left_turn {
                raw
            } else {
                -raw
            };
            if turn > most.0 + 0.01 {
                most = (turn, self.left[i]);
            }
        }
        most.1
    }

    fn next_corner(&self, from: f32, ahead: f32) -> Option<CornerSpec> {
        let first = (from / STEP) as i32;
        let last = ((from - ahead).max(STEP) / STEP) as i32;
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
                let middle = self.bend_middle(start, end, total > 0.0);
                if middle < GOAL_SKIP_M || from - middle > ahead {
                    return None;
                }
                let signs = self
                    .street_corner_signs(start, end, total)
                    .or_else(|| self.round_signs(start, end, total))?;
                if signs.len() < SIGNS_MIN {
                    return None;
                }
                return Some(CornerSpec {
                    left: middle,
                    at: self.at(middle),
                    degrees: total,
                    signs,
                });
            }
            i -= 1;
        }
        None
    }

    fn street_corner_signs(&self, start: f32, end: f32, total: f32) -> Option<Vec<SignPlace>> {
        let top = self.length();
        let d_in = self
            .way((start + 10.0).min(top), start)
            .or_else(|| self.way(start, start - 6.0))?
            .flat();
        let d_out = self
            .way(end, end - 10.0)
            .or_else(|| self.way(end + 8.0, end))?
            .flat();
        let into = heading_of(d_in);
        let angle = wrap_angle(heading_of(d_out) - into).to_degrees();
        if angle * total <= 0.0 || !(35.0..=150.0).contains(&angle.abs()) {
            return None;
        }
        let cross = |a: V3, c: V3| a.x * c.y - a.y * c.x;
        let turn = cross(d_in, d_out);
        if turn.abs() < 1e-4 {
            return None;
        }
        let (a0, b0) = (self.at(start.min(top)), self.at(end.max(0.0)));
        let (s, u) = (
            cross(b0.sub(a0), d_out) / turn,
            cross(b0.sub(a0), d_in) / turn,
        );
        if !(0.0..=60.0).contains(&s) || !(-60.0..=0.0).contains(&u) {
            return None;
        }
        let mut p = a0.add(d_in.mul(s));
        let mut near = (f32::INFINITY, p.z);
        let mut l = start.min(top);
        while l >= end.max(0.0) {
            let q = self.at(l);
            let off = q.sub(p).len_xy();
            if off < near.0 {
                near = (off, q.z);
            }
            l -= 1.0;
        }
        if near.0 > CORNER_TIGHT {
            return None;
        }
        p.z = near.1;

        let side = if total < 0.0 { 1.0 } else { -1.0 };
        let outside = |d: V3| V3::new(-d.y, d.x, 0.0).mul(side);
        let (n_in, n_out) = (outside(d_in), outside(d_out));
        let (pe, po, pn) = (
            p.add(n_in.mul(EDGE_IN)),
            p.add(n_out.mul(EDGE_FAR)),
            p.add(n_out.mul(-EDGE_FAR)),
        );
        let begin = (cross(pn.sub(pe), d_out) / turn).clamp(-16.0, -4.0);
        let far = (cross(po.sub(pe), d_out) / turn).clamp(0.0, 16.0);
        let (s0, c0, t0) = (pe.add(d_in.mul(begin)), pe.add(d_in.mul(far)), po);

        let mut line: Vec<(V3, f32)> = Vec::with_capacity(49);
        for i in 0..=48 {
            let t = i as f32 / 48.0;
            let at = s0
                .mul((1.0 - t) * (1.0 - t))
                .add(c0.mul(2.0 * t * (1.0 - t)))
                .add(t0.mul(t * t));
            let long = line.last().map_or(0.0, |q| q.1 + at.dist(q.0));
            line.push((at, long));
        }
        let whole = line[48].1;
        let count = ((whole / SIGN_STEP + 0.5) as usize).clamp(3, SIGNS_IN_MAX);
        let step = whole / count as f32;
        let end_off = (90.0 - angle.abs()).clamp(-SIGN_FACES_DEG, SIGN_FACES_DEG);
        let facing = |off: f32| wrap_angle(into + side * off.clamp(-60.0, 60.0).to_radians());

        let mut signs = Vec::with_capacity(count + SIGNS_ON_MAX);
        for i in 0..count {
            let want = i as f32 * step;
            let k = line.iter().position(|q| q.1 >= want).unwrap_or(48).max(1);
            let (a, z) = (line[k - 1], line[k]);
            let t = if z.1 > a.1 {
                (want - a.1) / (z.1 - a.1)
            } else {
                0.0
            };
            let done = (wrap_angle(heading_of(z.0.sub(a.0)) - into)
                .to_degrees()
                .abs()
                / angle.abs())
            .clamp(0.0, 1.0);
            signs.push(SignPlace {
                at: a.0.add(z.0.sub(a.0).mul(t)),
                heading: facing(end_off + (1.0 - done) * SIGN_TURNED_DEG),
            });
        }
        for i in 0..SIGNS_ON_MAX {
            signs.push(SignPlace {
                at: t0.add(d_out.mul(i as f32 * SIGN_STEP)),
                heading: facing(end_off),
            });
        }
        Some(signs)
    }

    fn round_signs(&self, start: f32, end: f32, total: f32) -> Option<Vec<SignPlace>> {
        let top = self.length();
        let d_in = self
            .way((start + 10.0).min(top), start)
            .or_else(|| self.way(start, start - 6.0))?;
        let into = heading_of(d_in);
        let side = if total < 0.0 { 1.0 } else { -1.0 };

        let mut line: Vec<(V3, f32, f32)> = Vec::new();
        let mut got = 0.0f32;
        let mut last = into;
        let mut l = (start + 12.0).min(top);
        let last_place = (end - 30.0).max(0.0);
        while l >= last_place {
            if let Some(way) = self.way(l + 6.0, l - 6.0) {
                let h = heading_of(way);
                let by = -wrap_angle(h - last).to_degrees() * side;
                got += if by < -BACK_DEG { by + 360.0 } else { by };
                last = h;
                let part = (got / total.abs().max(1.0)).clamp(0.0, 1.0);
                let d = way.flat();
                let at = self.at(l).add(
                    V3::new(-d.y, d.x, 0.0).mul(side * (SIGN_IN + (SIGN_OUT - SIGN_IN) * part)),
                );
                let long = line.last().map_or(0.0, |p| p.1 + at.sub(p.0).len_xy());
                line.push((at, long, got));
            }
            l -= 1.0;
        }
        let whole = line.last()?.1;
        if whole < SIGN_STEP * 2.0 {
            return None;
        }
        let after = |part: f32| line.iter().find(|p| p.2 >= total.abs() * part).map(|p| p.1);
        let from = (after(0.10).unwrap_or(0.0) - SIGN_STEP * 2.0).max(0.0);
        let to = after(0.88)
            .map(|p| (p + SIGN_STEP * 3.0).min(whole))
            .unwrap_or(whole);
        let span = (to - from).max(SIGN_STEP * 2.0);
        let step = (span / (SIGNS_MAX as f32)).clamp(SIGN_STEP, SIGN_STEP_LONG);
        let count = ((span / step) as usize + 1).clamp(SIGNS_MIN, SIGNS_MAX);

        let mut signs = Vec::with_capacity(count);
        for i in 0..count {
            let want = (from + i as f32 * step).min(whole);
            let k = line
                .iter()
                .position(|p| p.1 >= want)
                .unwrap_or(line.len() - 1)
                .max(1);
            let (a, b) = (line[k - 1], line[k]);
            let t = if b.1 > a.1 {
                (want - a.1) / (b.1 - a.1)
            } else {
                0.0
            };
            let pos = a.0.add(b.0.sub(a.0).mul(t));
            let dir = b.0.sub(a.0);
            let h = if dir.len_xy() > 0.05 {
                let raw = heading_of(dir);
                let off = wrap_angle(raw - into)
                    .to_degrees()
                    .clamp(-SIGN_FACES_DEG, SIGN_FACES_DEG);
                wrap_angle(into + off.to_radians())
            } else {
                into
            };
            signs.push(SignPlace {
                at: pos,
                heading: h,
            });
        }
        Some(signs)
    }
}

// ---- Live marker management ------------------------------------------------

struct LiveSign {
    place: SignPlace,
    ground: Option<f32>,
    marker: Option<i32>,
    seen: bool,
}

struct LiveRow {
    corner_at: V3,
    degrees: f32,
    color: u32,
    size: f32,
    signs: Vec<LiveSign>,
}

struct LivePin {
    at: V3,
    color: u32,
    heading: f32,
    away: f32,
    markers: Vec<i32>,
}

struct ArrowState {
    owner: Option<ScriptOwner>,
    row: Option<LiveRow>,
    pin: Option<LivePin>,
    last_ms: u64,
    seen_ms: u64,
    wait_until_ms: u64,
    speed_eased: f32,
}

impl ArrowState {
    const fn new() -> Self {
        Self {
            owner: None,
            row: None,
            pin: None,
            last_ms: 0,
            seen_ms: 0,
            wait_until_ms: 0,
            speed_eased: 0.0,
        }
    }

    fn has_markers(&self) -> bool {
        self.row.is_some() || self.pin.is_some()
    }

    fn resolve_owner(&mut self, base: usize) -> Option<ScriptOwner> {
        if let Some(o) = self.owner
            && owner_is_live(base, o)
        {
            return Some(o);
        }
        // Previous owner ended; its markers were released with it.
        self.row = None;
        self.pin = None;
        self.owner = find_oldest_owner(base);
        HAS_ACTIVE_MARKERS.store(false, Ordering::Release);
        self.owner
    }

    unsafe fn clear_all(&mut self, base: usize) {
        if !self.has_markers() {
            HAS_ACTIVE_MARKERS.store(false, Ordering::Release);
            return;
        }
        let owner = self.owner.filter(|&o| owner_is_live(base, o));
        let mut to_remove = Vec::new();
        if let Some(row) = self.row.take() {
            to_remove.extend(row.signs.into_iter().filter_map(|s| s.marker));
        }
        if let Some(pin) = self.pin.take() {
            to_remove.extend(pin.markers);
        }
        if let Some(o) = owner
            && !to_remove.is_empty()
        {
            unsafe {
                let _ = run_as_owner(base, o, || {
                    for m in to_remove {
                        remove_marker_raw(base, m);
                    }
                });
            }
        }
        HAS_ACTIVE_MARKERS.store(false, Ordering::Release);
    }
}

fn read_entity_pos(ent: usize) -> Option<V3> {
    let pos = read_at::<[f32; 3]>(ent + ENT_POS_OFF)?;
    let sec = read_at::<[i16; 2]>(ent + ENT_SEC_OFF)?;
    if !pos[0].is_finite() || !pos[1].is_finite() || !pos[2].is_finite() {
        return None;
    }
    Some(V3::new(
        f32::from(sec[0]) * SECTOR_SIZE_M + pos[0],
        f32::from(sec[1]) * SECTOR_SIZE_M + pos[1],
        pos[2],
    ))
}

fn read_active_route(base: usize) -> Option<(usize, u32, Option<usize>, WorldRoute)> {
    let mgr = read_global::<usize>(base, GPS_MGR_GLOBAL)?;
    if !ptr_ok(mgr) {
        return None;
    }
    let slots = read_at::<usize>(mgr + GPS_SLOTS_OFF)?;
    if !ptr_ok(slots) {
        return None;
    }
    let mut found = None;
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
    let mut pts = Vec::with_capacity(count as usize);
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
        pts.push(V3::new(p[0], p[1], p[2]));
    }
    if read_at::<i32>(slot + GPS_COUNT_OFF) != Some(count)
        || read_at::<u8>(slot + GPS_IN_USE_OFF).unwrap_or(0) == 0
    {
        return None;
    }
    let near = read_at::<i32>(slot + GPS_PLAYER_AT_OFF)
        .filter(|&a| (0..count).contains(&a))
        .map(|a| a as usize);
    let color = read_at::<u32>(slot + GPS_COLOR_OFF).unwrap_or(0x2799_C363);
    let route = WorldRoute::new(pts)?;
    Some((slot_idx, color, near, route))
}

/// Called from `gps::on_script_tick(now_ms)` on the script thread.
pub fn tick_script_thread(base: usize, now_ms: u64) {
    if base == 0 || UNSUPPORTED.load(Ordering::Acquire) {
        return;
    }
    let enabled = CFG_ENABLED.load(Ordering::Acquire);
    let Ok(mut st) = STATE.try_lock() else {
        return;
    };
    if !enabled {
        if st.has_markers() {
            unsafe { st.clear_all(base) };
        }
        return;
    }
    if !verify_prologues(base) {
        return;
    }
    if now_ms < st.last_ms.saturating_add(TICK_EVERY_MS) {
        return;
    }
    let dt = (now_ms.saturating_sub(st.last_ms)).min(1000) as f32 / 1000.0;
    st.last_ms = now_ms;

    // Only show world arrows while in gameplay in a road vehicle (not on foot, boat, aircraft, or cutscene).
    let road_veh = crate::drivecam::gameplay_view(base)
        && crate::drivecam::current_vehicle_seat()
            .is_some_and(|(class, _)| !class.is_watercraft() && !class.is_aircraft());
    if !road_veh {
        unsafe { st.clear_all(base) };
        return;
    }

    let me = read_global::<usize>(base, LOCAL_PLAYER)
        .filter(|&p| ptr_ok(p) && read_at::<u8>(p + 0x30) == Some(ENTITY_TYPE_PED))
        .and_then(read_entity_pos)
        .or_else(|| {
            // Fallback: check vehicle entity if ped position unavailable.
            let p = read_global::<usize>(base, LOCAL_PLAYER)?;
            (read_at::<u8>(p + 0x30) == Some(ENTITY_TYPE_VEHICLE))
                .then(|| read_entity_pos(p))
                .flatten()
        });
    let Some(me) = me else {
        unsafe { st.clear_all(base) };
        return;
    };
    let speed = crate::read_mem::<f32>(base + SPEED_GLOBAL)
        .map(f32::abs)
        .filter(|v| v.is_finite() && *v <= 150.0)
        .unwrap_or(0.0);
    st.speed_eased = eased_speed(st.speed_eased, speed, dt);

    let route_opt = read_active_route(base);
    if route_opt.is_some() {
        st.seen_ms = now_ms;
    } else if st.has_markers() && now_ms < st.seen_ms.saturating_add(HOLD_MS) {
        return;
    }
    let Some((_slot, color, near, route)) = route_opt else {
        unsafe { st.clear_all(base) };
        return;
    };

    let (left, off) = route.place(me, near);
    if off > OFF_ROUTE_M {
        unsafe { st.clear_all(base) };
        return;
    }

    let Some(owner) = st.resolve_owner(base) else {
        return;
    };

    // ---- 1. Turn corner chevron row ----
    let reach_m = reach(st.speed_eased);
    let corner = route.next_corner(left, reach_m);
    let same_corner = match (&st.row, &corner) {
        (Some(r), Some(c)) => r.color == color && r.corner_at.dist(c.at) < 15.0,
        _ => false,
    };
    if !same_corner && let Some(old_row) = st.row.take() {
        let ids: Vec<i32> = old_row.signs.into_iter().filter_map(|s| s.marker).collect();
        if !ids.is_empty() {
            unsafe {
                let _ = run_as_owner(base, owner, || {
                    for m in ids {
                        remove_marker_raw(base, m);
                    }
                });
            }
        }
    }
    if st.row.is_none()
        && let Some(c) = corner
    {
        let size = SIGN_BASE_SIZE * (1.0 + SIGN_FAST_BOOST * (speed / 45.0).min(1.0));
        let eye_ref = route.at(c.left + SIGN_EYE_BACK);
        let spread = spread_signs(&c.signs, eye_ref, size);
        let signs = spread
            .into_iter()
            .map(|place| LiveSign {
                place,
                ground: None,
                marker: None,
                seen: false,
            })
            .collect();
        st.row = Some(LiveRow {
            corner_at: c.at,
            degrees: c.degrees,
            color,
            size,
            signs,
        });
    }

    let eye = V3::new(me.x, me.y, me.z + 1.2);
    let can_spawn = now_ms >= st.wait_until_ms;
    let mut row_pool_full = false;
    if let Some(ref mut row) = st.row {
        // Cull markers behind or too close to player.
        let mut cull = Vec::new();
        for s in &mut row.signs {
            s.seen = s.place.seen(eye, s.seen);
            if !s.seen
                && let Some(m) = s.marker.take()
            {
                cull.push(m);
                s.ground = None;
            }
        }
        if !cull.is_empty() {
            unsafe {
                let _ = run_as_owner(base, owner, || {
                    for m in cull {
                        remove_marker_raw(base, m);
                    }
                });
            }
        }

        // Spawn or re-ground visible markers.
        if can_spawn {
            let quarter = if row.degrees < 0.0 {
                FRAC_PI_2
            } else {
                -FRAC_PI_2
            };
            for s in row.signs.iter_mut().filter(|s| s.seen) {
                if s.ground.is_some() {
                    continue;
                }
                let g = unsafe {
                    ground_z_below(base, [s.place.at.x, s.place.at.y, s.place.at.z + 3.0])
                }
                .filter(|&z| (z - s.place.at.z).abs() < 4.0);
                if s.marker.is_some() {
                    let Some(z) = g else { continue };
                    s.ground = Some(z);
                    if (z - s.place.at.z).abs() < 0.2 {
                        continue;
                    }
                }
                let z_pos = g.unwrap_or(s.place.at.z) + row.size * SIGN_UP_RATIO;
                let at = [s.place.at.x, s.place.at.y, z_pos];
                let old = s.marker;
                let made = unsafe {
                    run_as_owner(base, owner, || {
                        let m = create_chevron_raw(
                            base,
                            at,
                            [0.0, quarter, s.place.heading],
                            [row.size; 3],
                            row.color,
                        );
                        if m.is_some()
                            && let Some(prev) = old
                        {
                            remove_marker_raw(base, prev);
                        }
                        m
                    })
                }
                .flatten();
                if let Some(m) = made {
                    s.marker = Some(m);
                    s.ground = g;
                } else {
                    row_pool_full = true;
                    break;
                }
            }
        }
    }
    if row_pool_full {
        st.wait_until_ms = now_ms + 2000;
    }

    // ---- 2. Destination Goal Pin ----
    let goal = route.at(0.0);
    let way = V3::new(goal.x - me.x, goal.y - me.y, 0.0);
    let away = way.len_xy();
    let (near_lim, far_lim) = if st.pin.is_some() {
        (PIN_NEAR, PIN_FAR + 30.0)
    } else {
        (PIN_NEAR + 4.0, PIN_FAR)
    };
    if !(near_lim..=far_lim).contains(&away) {
        if let Some(old_pin) = st.pin.take() {
            unsafe {
                let _ = run_as_owner(base, owner, || {
                    for m in old_pin.markers {
                        remove_marker_raw(base, m);
                    }
                });
            }
        }
    } else if now_ms >= st.wait_until_ms {
        let heading = heading_of(way);
        let ground = unsafe { ground_z_below(base, [goal.x, goal.y, goal.z + 4.0]) }
            .filter(|&z| (z - goal.z).abs() < 12.0);
        let at = V3::new(goal.x, goal.y, ground.unwrap_or(goal.z));
        let keep = st.pin.as_ref().is_some_and(|p| {
            p.color == color
                && p.at.dist(at) < 1.0
                && wrap_angle(heading - p.heading).abs() < 0.25
                && (0.8..1.25).contains(&(away / p.away.max(1.0)))
        });
        if !keep {
            let parts = pin_marker_parts(at, way, away);
            let old_ids = st.pin.take().map(|p| p.markers).unwrap_or_default();
            let mut made_ids = Vec::with_capacity(3);
            let mut ok = true;
            unsafe {
                let _ = run_as_owner(base, owner, || {
                    for (pos, roll, scale) in parts {
                        if let Some(m) =
                            create_chevron_raw(base, pos.arr(), [0.0, roll, heading], scale, color)
                        {
                            made_ids.push(m);
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        for m in made_ids.drain(..) {
                            remove_marker_raw(base, m);
                        }
                    }
                    for m in old_ids {
                        remove_marker_raw(base, m);
                    }
                });
            }
            if ok && !made_ids.is_empty() {
                st.pin = Some(LivePin {
                    at,
                    color,
                    heading,
                    away,
                    markers: made_ids,
                });
            } else if !ok {
                st.wait_until_ms = now_ms + 2000;
            }
        }
    }

    HAS_ACTIVE_MARKERS.store(st.has_markers(), Ordering::Release);
}

fn pin_marker_parts(at: V3, way: V3, away: f32) -> [(V3, f32, [f32; 3]); 3] {
    let inv = 1.0 / away.max(1.0);
    let toward = V3::new(way.x * inv, way.y * inv, 0.0);
    let right = V3::new(toward.y, -toward.x, 0.0);
    let wide = (away * 0.006).clamp(0.6, 3.0);
    let tall = BEAM_H / CHEV_HALF;
    let along = wide / CHEV_ARM;
    let thick = wide / CHEV_THICK;
    let lean = CHEV_SWEEP * along / BEAM_H;
    let mark = (away / 45.0).clamp(3.6, 8.0);
    let top = at.add(V3::new(0.0, 0.0, BEAM_H + mark * 0.35));
    [
        (
            at.add(toward.mul(CHEV_BACK * thick))
                .sub(right.mul(CHEV_START * along)),
            FRAC_PI_2 + lean,
            [tall, thick, along],
        ),
        (top.add(V3::new(0.0, 0.0, 0.137 * mark)), 0.0, [mark; 3]),
        (top.sub(V3::new(0.0, 0.0, 0.137 * mark)), PI, [mark; 3]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_and_eased_speed_scale_with_velocity() {
        assert_eq!(reach(0.0), 30.0);
        assert!(reach(30.0) > reach(10.0));
        assert!(reach(90.0) <= 500.0);
        assert_eq!(eased_speed(10.0, 30.0, 0.1), 30.0);
        assert!(eased_speed(30.0, 10.0, 0.5) > 25.0);
    }

    #[test]
    fn street_corner_generates_sweeping_arrows_and_spreads() {
        let mut pts = Vec::new();
        for i in 0..=20 {
            pts.push(V3::new(0.0, i as f32 * 5.0, 10.0));
        }
        for i in 1..=20 {
            pts.push(V3::new(i as f32 * 5.0, 100.0, 10.0));
        }
        let r = WorldRoute::new(pts).unwrap();
        let c = r.next_corner(r.length(), 200.0).expect("corner");
        assert!(c.degrees < -60.0, "right turn expected: {}", c.degrees);
        assert!(c.signs.len() >= 4, "got {} signs", c.signs.len());
        let spread = spread_signs(&c.signs, V3::new(0.0, 65.0, 10.0), 2.2);
        assert!(!spread.is_empty());
    }

    #[test]
    fn sign_seen_hides_behind_and_too_close_with_hysteresis() {
        let s = SignPlace {
            at: V3::new(0.0, 20.0, 0.0),
            heading: 0.0, // facing +Y (away from player at origin looking +Y)
        };
        assert!(s.seen(V3::new(0.0, 0.0, 0.0), false));
        assert!(!s.seen(V3::new(0.0, 40.0, 0.0), true)); // behind
        assert!(!s.seen(V3::new(0.0, 15.0, 0.0), true)); // too close (< 8 m)
    }

    #[test]
    fn addr_ok_allows_unaligned_byte_offsets() {
        let base: usize = 0x1_4000_0000;
        assert!(addr_ok(base + GPS_ON_MAP_OFF));
        assert!(addr_ok(base + 1));
        assert!(!ptr_ok(base + GPS_ON_MAP_OFF));
        assert!(!addr_ok(0x100));
    }
}
