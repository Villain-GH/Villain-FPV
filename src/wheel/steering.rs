//! Cross-platform 1:1 Direct Steering (`0x05135ca0`) and Cabin Steering Wheel Animation
//! (`0x03d6cad3`, `0x03d00c4e`, `0x03d00ca0`) hooks for GTA VI build `1.0.2.1`.
//!
//! Adapted from `kipavy/gta6-wheel` (GPL-3.0-or-later) to Villain-FPV's cross-platform
//! `pengvin_mod::Install` (`entry_ex` + `call_ex`), running identically on PengVIn Linux (`.so`)
//! and Windows (`.dll`).

use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release,
};

use pengvin_mod::{Install, RegsEx};

const STEER_SET_RVA: usize = 0x0513_5ca0;
const STEER_SET_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];

const CABIN_DRIVER_CALL: usize = 0x03d6_cad3;
const CABIN_DRIVER_TARGET: usize = 0x0528_a840;
const CABIN_VEHICLE_CALL: usize = 0x03d0_0c4e;
const CABIN_VEHICLE_TARGET: usize = 0x0528_a820;
const CABIN_MAILBOX_CALL: usize = 0x03d0_0ca0;
const CABIN_MAILBOX_TARGET: usize = 0x0528_a820;

const VEH_MODEL_OFF: u64 = 0x20;
const MODEL_WHEEL_SCALE_OFF: u64 = 0x218;
const FRESH_MS: u64 = 120;
const ANGLE_MAX: f32 = 6.0 * std::f32::consts::PI;

static DIRECT_ENABLED: AtomicBool = AtomicBool::new(true);
static ANIM_ENABLED: AtomicBool = AtomicBool::new(true);
static PLAYER_O: AtomicU64 = AtomicU64::new(0);
static PLAYER_V: AtomicU64 = AtomicU64::new(0);
/// Target steering in game convention (`-wheel_steer`, positive = left).
static STEER_TARGET: AtomicU32 = AtomicU32::new(0);
static STEER_AT_MS: AtomicU64 = AtomicU64::new(0);
/// Physical wheel angle in radians (positive = right).
static ANGLE_RAD: AtomicU32 = AtomicU32::new(0);
static ANGLE_AT_MS: AtomicU64 = AtomicU64::new(0);

pub fn set_options(direct: bool, cabin_anim: bool) {
    DIRECT_ENABLED.store(direct, Relaxed);
    ANIM_ENABLED.store(cabin_anim, Relaxed);
    if !direct {
        PLAYER_O.store(0, Release);
    }
    if !cabin_anim {
        PLAYER_V.store(0, Release);
    }
}

/// Publishes the active driver vehicle's component `0x32` (`O`) and `CVehicle*` (`V`).
pub fn publish_vehicle(veh_ptr: u64, drivetrain_comp: u64) {
    if DIRECT_ENABLED.load(Relaxed) && drivetrain_comp != 0 {
        PLAYER_O.store(drivetrain_comp, Release);
    } else {
        PLAYER_O.store(0, Release);
    }
    if ANIM_ENABLED.load(Relaxed) && veh_ptr != 0 {
        PLAYER_V.store(veh_ptr, Release);
    } else {
        PLAYER_V.store(0, Release);
    }
}

/// Publishes the current wheel steering (`-1..=1`, positive = right) and physical wheel angle
/// in degrees, or `None` when the wheel is inactive / on foot / paused.
pub fn publish_wheel_target(steer_and_deg: Option<(f32, f32)>) {
    match steer_and_deg {
        Some((s, deg)) if s.is_finite() && deg.is_finite() => {
            // Game steering is positive-left; wheel convention is positive-right.
            STEER_TARGET.store((-s.clamp(-1.0, 1.0)).to_bits(), Relaxed);
            ANGLE_RAD.store(deg.to_radians().to_bits(), Relaxed);
            let now = crate::manual_gearbox::ms().max(1);
            STEER_AT_MS.store(now, Release);
            ANGLE_AT_MS.store(now, Release);
        }
        _ => {
            STEER_AT_MS.store(0, Release);
            ANGLE_AT_MS.store(0, Release);
        }
    }
}

fn set_xmm_f32(regs: &mut RegsEx, idx: usize, v: f32) {
    regs.xmm[idx][0..4].copy_from_slice(&v.to_le_bytes());
}

unsafe extern "win64" fn before_set_steer(regs_ptr: *mut RegsEx) {
    let regs = unsafe { &mut *regs_ptr };
    let o = PLAYER_O.load(Acquire);
    if o == 0 || regs.rcx != o {
        return;
    }
    let at = STEER_AT_MS.load(Acquire);
    if at == 0 || crate::manual_gearbox::ms().saturating_sub(at) >= FRESH_MS {
        return;
    }
    // 5th Win64 argument (`mode`) sits at entry `rsp + 0x28`: only override modes 1 and 2.
    let mode = crate::read_mem::<u32>((regs.rsp + 0x28) as usize).unwrap_or(0);
    if mode != 1 && mode != 2 {
        return;
    }
    let target = f32::from_bits(STEER_TARGET.load(Relaxed));
    if !target.is_finite() {
        return;
    }
    set_xmm_f32(regs, 1, target.clamp(-1.0, 1.0));
    set_xmm_f32(regs, 3, 0.0);
}

#[inline]
unsafe fn apply_cabin_angle(regs: &mut RegsEx, sign: f32, scaled: bool) {
    let v = PLAYER_V.load(Acquire);
    if v == 0 || regs.rcx != v {
        return;
    }
    let at = ANGLE_AT_MS.load(Acquire);
    if at == 0 || crate::manual_gearbox::ms().saturating_sub(at) >= FRESH_MS {
        return;
    }
    let angle = f32::from_bits(ANGLE_RAD.load(Relaxed));
    if !angle.is_finite() {
        return;
    }
    let scale_sign = if scaled {
        let Some(model) = crate::read_mem::<u64>((v + VEH_MODEL_OFF) as usize) else {
            return;
        };
        let Some(scale) = crate::read_mem::<f32>((model + MODEL_WHEEL_SCALE_OFF) as usize) else {
            return;
        };
        if !scale.is_finite() || scale == 0.0 || scale.abs() > 20.0 {
            return;
        }
        scale.signum()
    } else {
        1.0
    };
    let out = (-angle * sign.signum() * scale_sign).clamp(-ANGLE_MAX, ANGLE_MAX);
    set_xmm_f32(regs, 3, out);
}

unsafe extern "win64" fn before_cabin_driver(regs_ptr: *mut RegsEx) {
    unsafe { apply_cabin_angle(&mut *regs_ptr, -1.0, true) };
}

unsafe extern "win64" fn before_cabin_vehicle(regs_ptr: *mut RegsEx) {
    unsafe { apply_cabin_angle(&mut *regs_ptr, 1.0, true) };
}

unsafe extern "win64" fn before_cabin_mailbox(regs_ptr: *mut RegsEx) {
    unsafe { apply_cabin_angle(&mut *regs_ptr, -1.0, false) };
}

/// Installs the 1:1 direct steering and cabin wheel animation hooks.
/// Hooks are pass-through (`PLAYER_O == 0`, `PLAYER_V == 0`) unless a wheel is actively driving.
pub fn install(base: usize, inst: &mut Install) -> (bool, usize) {
    let direct_ok = unsafe {
        inst.entry_ex(
            base + STEER_SET_RVA,
            &STEER_SET_PROLOGUE,
            Some(before_set_steer),
            None,
            None,
        )
    };
    let mut anim_sites = 0usize;
    unsafe {
        if inst.call_ex(
            base + CABIN_DRIVER_CALL,
            base + CABIN_DRIVER_TARGET,
            Some(before_cabin_driver),
            None,
            None,
            false,
        ) {
            anim_sites += 1;
        }
        if inst.call_ex(
            base + CABIN_VEHICLE_CALL,
            base + CABIN_VEHICLE_TARGET,
            Some(before_cabin_vehicle),
            None,
            None,
            false,
        ) {
            anim_sites += 1;
        }
        if inst.call_ex(
            base + CABIN_MAILBOX_CALL,
            base + CABIN_MAILBOX_TARGET,
            Some(before_cabin_mailbox),
            None,
            None,
            false,
        ) {
            anim_sites += 1;
        }
    }
    crate::log(&format!(
        "wheel: hooked SetSteerAngles={direct_ok}, cabin_wheel_anim={anim_sites}/3"
    ));
    (direct_ok, anim_sites)
}
