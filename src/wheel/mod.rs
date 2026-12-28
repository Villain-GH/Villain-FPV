//! Cross-platform Steering Wheel, Pedals, H-Shifter, and Force Feedback (FFB) runtime.
//!
//! - Linux: zero-dependency `/dev/input/event*` + `EV_FF` (`linux_evdev.rs`)
//! - Windows: zero-dependency `dinput8.dll` COM vtables (`win_dinput.rs`)
//! - Direct 1:1 steering hook (`0x05135ca0`) + cabin steering wheel animation (`steering.rs`)
//! - Physical FFB synthesis (`ffb.rs`) combining aligning torque, pneumatic trail, slide/understeer
//!   feel, speed damping, road/offroad/flat-tyre bumps, RPM hum, shift kick, ABS, landing thump,
//!   and directional crash impacts.

pub mod ffb;
#[cfg(unix)]
mod linux_evdev;
pub mod shifter;
pub mod steering;
pub mod types;
#[cfg(windows)]
mod win_dinput;

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use pengvin_mod::Install;

use crate::config::Config;
use crate::drivecam::PlayerVehInfo;

pub use shifter::{CapturedBind, WheelBindCapture};
pub use types::{
    WheelBindTarget, WheelConfig, WheelDriveOut, WheelGearMode, WheelTelemetry, axis_name,
    parse_axis,
};

#[derive(Clone, Debug, Default)]
pub struct WheelStatus {
    pub connected: bool,
    pub ffb_capable: bool,
    pub device_name: String,
    pub aux_count: usize,
    pub steer: f32,
    pub gas: f32,
    pub brake: f32,
    pub clutch: f32,
}

struct Shared {
    cfg: WheelConfig,
    device_filter: String,
    telemetry: WheelTelemetry,
    drive_out: WheelDriveOut,
    status: WheelStatus,
    processor: shifter::WheelProcessor,
    bind_capture: WheelBindCapture,
    captured: Option<(WheelBindTarget, CapturedBind)>,
}

impl Shared {
    fn new() -> Self {
        Self {
            cfg: WheelConfig::default(),
            device_filter: String::new(),
            telemetry: WheelTelemetry::default(),
            drive_out: WheelDriveOut::default(),
            status: WheelStatus::default(),
            processor: shifter::WheelProcessor::new(),
            bind_capture: WheelBindCapture::default(),
            captured: None,
        }
    }
}

/// Telemetry tracker living on the main game thread (computes velocity/yaw/impact/wheel deltas).
struct TelemetryTracker {
    veh_ptr: u64,
    prev_vel: Option<[f32; 3]>,
    prev_fwd: Option<[f32; 3]>,
    prev_comp: [f32; 4],
}

impl TelemetryTracker {
    const fn new() -> Self {
        Self {
            veh_ptr: 0,
            prev_vel: None,
            prev_fwd: None,
            prev_comp: [0.0; 4],
        }
    }

    fn reset(&mut self) {
        self.veh_ptr = 0;
        self.prev_vel = None;
        self.prev_fwd = None;
        self.prev_comp = [0.0; 4];
    }
}

static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
static TRACKER: Mutex<TelemetryTracker> = Mutex::new(TelemetryTracker::new());
static THREAD_STARTED: AtomicBool = AtomicBool::new(false);

fn shared() -> &'static Mutex<Shared> {
    SHARED.get_or_init(|| Mutex::new(Shared::new()))
}

/// Installs the 1:1 direct steering and cabin wheel animation hooks and spawns the wheel thread
/// when wheel support is enabled (or starts it lazily on live config enable).
pub fn install(base: usize, inst: &mut Install) -> (bool, usize) {
    let hooks = steering::install(base, inst);
    let enabled = shared()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .cfg
        .enabled;
    if enabled {
        ensure_thread();
    }
    hooks
}

pub fn apply_config(cfg: &Config) {
    steering::set_options(cfg.wheel.steer_direct, cfg.wheel.cabin_wheel_anim);
    {
        let mut s = shared().lock().unwrap_or_else(PoisonError::into_inner);
        s.cfg = cfg.wheel;
        s.device_filter.clear();
        if !cfg.wheel.enabled {
            s.drive_out = WheelDriveOut::default();
            s.processor.reset_takeover();
            steering::publish_wheel_target(None);
        }
    }
    if cfg.wheel.enabled {
        ensure_thread();
    }
}

fn ensure_thread() {
    if THREAD_STARTED.swap(true, Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("villain-fpv-wheel".to_owned())
        .spawn(wheel_thread_main);
}

fn wheel_thread_main() {
    #[cfg(unix)]
    let mut backend = linux_evdev::Backend::new();
    #[cfg(windows)]
    let mut backend = win_dinput::Backend::new();

    let mut ffb = ffb::FfbEngine::default();
    let mut last_tick = Instant::now();

    loop {
        let now = Instant::now();
        let dt = now
            .duration_since(last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        last_tick = now;

        let (cfg, filter, tel, overlay_open) = {
            let s = shared().lock().unwrap_or_else(PoisonError::into_inner);
            (
                s.cfg,
                s.device_filter.clone(),
                s.telemetry,
                crate::overlay_menu::is_open(),
            )
        };

        if !cfg.enabled {
            #[cfg(any(unix, windows))]
            backend.stop_ffb();
            ffb.reset();
            steering::publish_wheel_target(None);
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }

        #[cfg(any(unix, windows))]
        let raw = {
            backend.set_device_filter(&filter);
            backend.poll(true)
        };
        #[cfg(not(any(unix, windows)))]
        let raw = RawDeviceState::default();

        let (out, ffb_cmd) = {
            let mut s = shared().lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(hit) = s.bind_capture.poll(&raw) {
                s.captured = Some(hit);
            }
            let out = if overlay_open {
                WheelDriveOut::default()
            } else {
                s.processor.process(&raw, &cfg, now)
            };
            s.drive_out = out;
            s.status = WheelStatus {
                connected: raw.connected,
                ffb_capable: raw.ffb_capable,
                device_name: raw.name.clone(),
                aux_count: raw.aux_names.len(),
                steer: out.steer,
                gas: out.gas,
                brake: out.brake,
                clutch: out.clutch,
            };
            let mut eff_tel = tel;
            if overlay_open || !out.active {
                eff_tel.active = false;
            }
            let cmd = ffb.tick(&cfg, &eff_tel, out.steer, out.gas, out.brake, dt);
            (out, cmd)
        };

        if out.active && tel.active && !tel.paused && !overlay_open {
            steering::publish_wheel_target(Some((out.steer, out.angle_deg)));
        } else {
            steering::publish_wheel_target(None);
        }

        #[cfg(any(unix, windows))]
        backend.apply_ffb(ffb_cmd);

        std::thread::sleep(Duration::from_millis(4));
    }
}

// ---- Main-thread telemetry publisher (reads drivetrain sim `S` + pose) -------

const SIM_WHEELS_OFF: u64 = 0x2f8;
const SIM_Y_OFF: u64 = 0x2e30;
const Y_ON_OFF: u64 = 0x1428;
const W_DEPTH_OFF: u64 = 0x84;
const W_OFFROAD_OFF: u64 = 0x13c;
const W_INTEGRITY_OFF: u64 = 0x12d0;
const VELOCITY_RVA: usize = 0x9e2_a954;

/// Publishes one frame of vehicle telemetry for FFB & direct steering from the main thread.
#[allow(clippy::too_many_arguments)]
pub unsafe fn publish_telemetry(
    base: usize,
    veh: Option<&PlayerVehInfo>,
    dt: f32,
    speed_ms: f32,
    rpm: f32,
    top_rpm: f32,
    gear: i32,
    stalled: bool,
    paused: bool,
) {
    let enabled = shared()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .cfg
        .enabled;
    if !enabled {
        steering::publish_vehicle(0, 0);
        return;
    }
    let Some(v) = veh.filter(|v| v.is_driver && v.is_land_geared) else {
        steering::publish_vehicle(0, 0);
        if let Ok(mut tr) = TRACKER.try_lock() {
            tr.reset();
        }
        if let Ok(mut s) = shared().try_lock() {
            s.telemetry = WheelTelemetry::default();
        }
        return;
    };

    steering::publish_vehicle(v.ptr, v.drivetrain_comp);

    let mut tel = WheelTelemetry {
        active: !paused,
        paused,
        speed_ms,
        signed_speed_ms: speed_ms,
        rpm,
        top_rpm,
        gear,
        stalled,
        is_electric: v.is_electric,
        ..Default::default()
    };

    // Derive lateral/longitudinal/vertical G, yaw rate, and crash velocity impulse from pose + velocity.
    let pose = unsafe { crate::drivecam::read_entity_pose(v.ptr) };
    let vel = crate::read_mem::<[f32; 3]>(base + VELOCITY_RVA)
        .filter(|arr| arr.iter().all(|x| x.is_finite() && x.abs() < 300.0));

    if let (Some(pose), Some(vel)) = (pose, vel) {
        let fwd = [pose.fwd.x, pose.fwd.y, pose.fwd.z];
        let right = [pose.right.x, pose.right.y, pose.right.z];
        let up = [pose.up.x, pose.up.y, pose.up.z];
        tel.signed_speed_ms = vel[0] * fwd[0] + vel[1] * fwd[1] + vel[2] * fwd[2];

        if let Ok(mut tr) = TRACKER.try_lock() {
            if tr.veh_ptr != v.ptr {
                tr.reset();
                tr.veh_ptr = v.ptr;
            }
            if dt > 0.002
                && dt < 0.15
                && let (Some(pv), Some(pf)) = (tr.prev_vel, tr.prev_fwd)
            {
                let dv = [vel[0] - pv[0], vel[1] - pv[1], vel[2] - pv[2]];
                let inv_g = 1.0 / (9.81 * dt);
                tel.long_g =
                    ((dv[0] * fwd[0] + dv[1] * fwd[1] + dv[2] * fwd[2]) * inv_g).clamp(-8.0, 8.0);
                tel.lateral_g = ((dv[0] * right[0] + dv[1] * right[1] + dv[2] * right[2]) * inv_g)
                    .clamp(-8.0, 8.0);
                tel.vert_g =
                    ((dv[0] * up[0] + dv[1] * up[1] + dv[2] * up[2]) * inv_g).clamp(-8.0, 8.0);

                let delta_xy = (dv[0] * dv[0] + dv[1] * dv[1]).sqrt();
                let side_dv = dv[0] * right[0] + dv[1] * right[1];
                if delta_xy > 1.2 && delta_xy / dt > 22.0 && delta_xy < 30.0 {
                    tel.impact_delta = delta_xy;
                    tel.impact_side = (side_dv / delta_xy).clamp(-1.0, 1.0);
                }

                // Planar yaw rate from previous forward vector.
                let cross_z = pf[0] * fwd[1] - pf[1] * fwd[0];
                let dot_xy = pf[0] * fwd[0] + pf[1] * fwd[1];
                tel.yaw_rate = (cross_z.atan2(dot_xy) / dt).clamp(-8.0, 8.0);
            }
            tr.prev_vel = Some(vel);
            tr.prev_fwd = Some(fwd);

            // Read road wheel telemetry from drivetrain sim `S` (contact, suspension bump, offroad, burst tyres).
            if v.drivetrain_sim != 0 && v.wheel_count >= 2 {
                let n = v.wheel_count.min(4) as usize;
                let y = v.drivetrain_sim + SIM_Y_OFF;
                let mut grounded_any = false;
                let mut read_any = false;
                let mut offroad_any = false;
                let mut max_bump = 0.0f32;
                let mut flat_mask = 0u8;
                for (i, prev_c) in tr.prev_comp.iter_mut().enumerate().take(n) {
                    let Some(w) = crate::read_mem::<u64>(
                        (v.drivetrain_sim + SIM_WHEELS_OFF + 8 * i as u64) as usize,
                    )
                    .filter(|&p| p >= 0x1_0000 && (p >> 47) == 0) else {
                        continue;
                    };
                    read_any = true;
                    if crate::read_mem::<u8>((y + Y_ON_OFF + i as u64) as usize).unwrap_or(1) != 0 {
                        grounded_any = true;
                    }
                    if crate::read_mem::<u32>((w + W_OFFROAD_OFF) as usize) == Some(1) {
                        offroad_any = true;
                    }
                    if let Some(depth) = crate::read_mem::<f32>((w + W_DEPTH_OFF) as usize)
                        && depth.is_finite()
                    {
                        let d = (depth - *prev_c).abs();
                        if dt > 0.002 && d < 0.6 {
                            max_bump = max_bump.max((d / dt) * 0.25);
                        }
                        *prev_c = depth;
                    }
                    if let Some(intg) = crate::read_mem::<f32>((w + W_INTEGRITY_OFF) as usize)
                        && intg.is_finite()
                        && intg < 0.5
                    {
                        flat_mask |= 1u8 << i;
                    }
                }
                tel.airborne = read_any && !grounded_any;
                tel.offroad = offroad_any;
                tel.road_bump = max_bump.clamp(0.0, 2.0);
                let front = flat_mask & 3;
                let rear = flat_mask >> 2;
                tel.flat_front_bias = match front {
                    1 => -0.055,
                    2 => 0.055,
                    _ => 0.0,
                };
                tel.flat_tyre_level =
                    if front != 0 { 0.035 } else { 0.0 } + if rear != 0 { 0.015 } else { 0.0 };
            }
        }
    }

    if let Ok(mut s) = shared().try_lock() {
        s.telemetry = tel;
    }
}

/// Returns the latest wheel driving output (draining one-shot button edges) and lets the pad
/// reclaim control if the user moves the gamepad while the wheel is idle.
pub fn consume_drive_out(pad_moved: bool, now: Instant) -> WheelDriveOut {
    let Ok(mut s) = shared().try_lock() else {
        return WheelDriveOut::default();
    };
    if !s.cfg.enabled {
        return WheelDriveOut::default();
    }
    s.processor.note_pad_activity(pad_moved, now);
    let out = s.drive_out;
    // Clear one-shot edges so each press fires once.
    s.drive_out.paddle_delta = 0;
    s.drive_out.signal_left_edge = false;
    s.drive_out.signal_right_edge = false;
    s.drive_out.hazards_edge = false;
    s.drive_out.cruise_edge = false;
    out
}

pub fn status() -> WheelStatus {
    shared()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .status
        .clone()
}

pub fn start_bind_capture(target: WheelBindTarget) {
    let mut s = shared().lock().unwrap_or_else(PoisonError::into_inner);
    s.captured = None;
    s.bind_capture.start(target);
}

pub fn cancel_bind_capture() {
    let mut s = shared().lock().unwrap_or_else(PoisonError::into_inner);
    s.captured = None;
    s.bind_capture.cancel();
}

pub fn active_bind_target() -> Option<WheelBindTarget> {
    shared()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .bind_capture
        .target
}

pub fn take_captured_bind() -> Option<(WheelBindTarget, CapturedBind)> {
    shared()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .captured
        .take()
}
