//! Cross-platform Steering Wheel, Pedals, H-Shifter, Physics Assists, SimHub UDP, and FFB runtime.
//!
//! - Linux: zero-dependency `/dev/input/event*` + `EV_FF` (`linux_evdev.rs`)
//! - Windows: zero-dependency `dinput8.dll` COM vtables (`win_dinput.rs`)
//! - Direct 1:1 steering (`0x05135ca0`) + cabin steering wheel animation (`steering.rs`)
//! - Physics hooks (`physics.rs`): real tyre force (`0x4ea9610`), brake-pass ABS/TCS/ESP/LSD/AWD
//!   (`0x5192470`), and physics-substep throttle shaping (`0x519da80`)
//! - Direct per-wheel contact surface classification (`surface.rs`, `[base+0xa9b33c0]`)
//! - Custom `.lut` curve support (`lut.rs`) and SimHub Codemasters UDP (`telemetry_udp.rs`)

pub mod ffb;
#[cfg(unix)]
mod linux_evdev;
pub mod lut;
pub mod physics;
pub mod shifter;
pub mod steering;
pub mod surface;
pub mod telemetry_udp;
pub mod types;
#[cfg(windows)]
mod win_dinput;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use pengvin_mod::Install;

use crate::config::Config;
use crate::drivecam::PlayerVehInfo;

pub use physics::{PhysicsAssistConfig, TcsMode};
pub use shifter::{CapturedBind, WheelBindCapture};
pub use surface::SurfaceKind;
pub use types::{
    WheelBindTarget, WheelConfig, WheelDriveOut, WheelFfbModel, WheelGearMode, WheelTelemetry,
    axis_name, parse_axis,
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
    pub surface: SurfaceKind,
    pub max_tyre_temp_c: f32,
    pub tyre_model_live: bool,
    pub lut_loaded: bool,
}

struct Shared {
    cfg: WheelConfig,
    device_filter: String,
    lut_path: String,
    lut_dirty: bool,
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
            lut_path: String::new(),
            lut_dirty: false,
            telemetry: WheelTelemetry::default(),
            drive_out: WheelDriveOut::default(),
            status: WheelStatus::default(),
            processor: shifter::WheelProcessor::new(),
            bind_capture: WheelBindCapture::default(),
            captured: None,
        }
    }
}

/// Telemetry tracker living on the main game thread (velocity/yaw/impact/tyre/rest-load/SimHub).
struct TelemetryTracker {
    veh_ptr: u64,
    prev_vel: Option<[f32; 3]>,
    prev_fwd: Option<[f32; 3]>,
    prev_comp: [f32; 4],
    steered_rest_load: f32,
    start: Option<Instant>,
    simhub: telemetry_udp::SimHubSender,
}

impl TelemetryTracker {
    fn new() -> Self {
        Self {
            veh_ptr: 0,
            prev_vel: None,
            prev_fwd: None,
            prev_comp: [0.0; 4],
            steered_rest_load: 0.0,
            start: None,
            simhub: telemetry_udp::SimHubSender::default(),
        }
    }

    fn reset(&mut self) {
        self.veh_ptr = 0;
        self.prev_vel = None;
        self.prev_fwd = None;
        self.prev_comp = [0.0; 4];
        self.steered_rest_load = 0.0;
    }
}

static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
static TRACKER: OnceLock<Mutex<TelemetryTracker>> = OnceLock::new();
static THREAD_STARTED: AtomicBool = AtomicBool::new(false);

fn shared() -> &'static Mutex<Shared> {
    SHARED.get_or_init(|| Mutex::new(Shared::new()))
}

fn tracker() -> &'static Mutex<TelemetryTracker> {
    TRACKER.get_or_init(|| Mutex::new(TelemetryTracker::new()))
}

/// Installs the 1:1 direct steering, cabin wheel animation, and physics-rate tyre/assist/throttle
/// hooks, and spawns the wheel thread when wheel support is enabled.
pub fn install(base: usize, inst: &mut Install) -> (bool, usize) {
    let hooks = steering::install(base, inst);
    let (tyre_ok, brake_ok, thr_ok) = physics::install(base, inst);
    crate::log(&format!(
        "physics hooks: tyre_force={} brake_pass={} throttle={}",
        if tyre_ok { "on" } else { "off" },
        if brake_ok { "on" } else { "off" },
        if thr_ok { "on" } else { "off" },
    ));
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

pub fn set_lut_path(path: &str) {
    let mut s = shared().lock().unwrap_or_else(PoisonError::into_inner);
    if s.lut_path != path {
        s.lut_path = path.to_owned();
        s.lut_dirty = true;
    }
}

pub fn lut_path() -> String {
    shared()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .lut_path
        .clone()
}

pub fn apply_config(cfg: &Config) {
    steering::set_options(cfg.wheel.steer_direct, cfg.wheel.cabin_wheel_anim);
    physics::apply_config(cfg.physics_assists);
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
    if !cfg.wheel.simhub_udp
        && let Ok(mut tr) = tracker().try_lock()
    {
        tr.simhub.close();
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

fn load_lut_if_set(path_str: &str) -> lut::FfbLut {
    let trimmed = path_str.trim();
    if trimmed.is_empty() {
        return lut::FfbLut::default();
    }
    let p = Path::new(trimmed);
    match lut::FfbLut::load_file(p) {
        Ok(l) => {
            crate::log(&format!(
                "wheel: loaded FFB LUT {} ({} points)",
                trimmed,
                l.len()
            ));
            l
        }
        Err(e) => {
            crate::log(&format!("wheel: {e}"));
            lut::FfbLut::default()
        }
    }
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

        let (cfg, filter, tel, overlay_open, new_lut) = {
            let mut s = shared().lock().unwrap_or_else(PoisonError::into_inner);
            let new_lut = if s.lut_dirty {
                s.lut_dirty = false;
                Some(s.lut_path.clone())
            } else {
                None
            };
            (
                s.cfg,
                s.device_filter.clone(),
                s.telemetry,
                crate::overlay_menu::is_open(),
                new_lut,
            )
        };

        if let Some(path) = new_lut {
            ffb.set_lut(load_lut_if_set(&path));
        }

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
                surface: tel.surface,
                max_tyre_temp_c: tel.max_tyre_temp_c,
                tyre_model_live: tel.tyre_valid,
                lut_loaded: ffb.lut_active(),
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

// ---- Main-thread telemetry publisher (reads drivetrain sim `S`, tyres, surface, SimHub) ------

const SIM_WHEELS_OFF: u64 = 0x2f8;
const SIM_Y_OFF: u64 = 0x2e30;
const Y_ON_OFF: u64 = 0x1428;
const W_DEPTH_OFF: u64 = 0x84;
const W_OFFROAD_OFF: u64 = 0x13c;
const W_INTEGRITY_OFF: u64 = 0x12d0;
const VELOCITY_RVA: usize = 0x9e2_a954;
const VEH_TYPE_BOAT: u32 = 13;
const VEH_TYPE_KAYAK: u32 = 14;

/// Publishes one frame of vehicle telemetry for FFB, direct steering, physics assists, and
/// optional SimHub UDP output from the main thread.
#[allow(clippy::too_many_arguments)]
pub unsafe fn publish_telemetry(
    base: usize,
    veh: Option<&PlayerVehInfo>,
    dt: f32,
    speed_ms: f32,
    rpm: f32,
    top_rpm: f32,
    gear: i32,
    top_gear: i32,
    throttle: f32,
    brake: f32,
    clutch_held: bool,
    handbrake_held: bool,
    stalled: bool,
    paused: bool,
) {
    let (wheel_enabled, simhub_on, simhub_port, steer_now) = {
        let s = shared().lock().unwrap_or_else(PoisonError::into_inner);
        (
            s.cfg.enabled,
            s.cfg.simhub_udp,
            s.cfg.simhub_port,
            s.drive_out.steer,
        )
    };

    let Some(v) = veh.filter(|v| v.is_driver) else {
        steering::publish_vehicle(0, 0);
        physics::publish_player_vehicle(false, 0, 0, &[], false);
        physics::update_stability_verdict(false, 0, &[], 0.0, 0.0, 0.0, 0.0);
        if let Ok(mut tr) = tracker().try_lock() {
            tr.reset();
        }
        if let Ok(mut s) = shared().try_lock() {
            s.telemetry = WheelTelemetry::default();
        }
        return;
    };

    let is_boat = matches!(v.veh_type, VEH_TYPE_BOAT | VEH_TYPE_KAYAK);
    if !v.is_land_geared && !is_boat {
        steering::publish_vehicle(0, 0);
        physics::publish_player_vehicle(false, 0, 0, &[], false);
        physics::update_stability_verdict(false, 0, &[], 0.0, 0.0, 0.0, 0.0);
        if let Ok(mut s) = shared().try_lock() {
            s.telemetry = WheelTelemetry::default();
        }
        return;
    }

    if wheel_enabled && v.is_land_geared {
        steering::publish_vehicle(v.ptr, v.drivetrain_comp);
    } else {
        steering::publish_vehicle(0, 0);
    }

    // Collect wheel pointers from drivetrain sim `S` (needed for physics assists even without a wheel).
    let mut wheel_ptrs = [0u64; 6];
    let mut nw = 0usize;
    if v.is_land_geared && v.drivetrain_sim != 0 && v.wheel_count >= 2 {
        let n = v.wheel_count.min(6) as usize;
        for i in 0..n {
            if let Some(w) =
                crate::read_mem::<u64>((v.drivetrain_sim + SIM_WHEELS_OFF + 8 * i as u64) as usize)
                    .filter(|&p| p >= 0x1_0000 && (p >> 47) == 0)
            {
                wheel_ptrs[nw] = w;
                nw += 1;
            }
        }
    }

    physics::publish_player_vehicle(
        !paused && v.is_land_geared && nw > 0,
        v.gearbox,
        v.drivetrain_sim,
        &wheel_ptrs[..nw],
        handbrake_held,
    );

    let lamps = physics::active_lamps();
    let mut tel = WheelTelemetry {
        active: !paused,
        paused,
        speed_ms,
        signed_speed_ms: speed_ms,
        rpm,
        top_rpm,
        gear,
        stalled,
        engine_running: v.engine_running,
        is_electric: v.is_electric,
        is_motorcycle: v.is_motorcycle,
        is_boat,
        tyre_grip: 1.0,
        abs_active: lamps.abs,
        ..Default::default()
    };

    let pose = unsafe { crate::drivecam::read_entity_pose(v.ptr) };
    let vel = crate::read_mem::<[f32; 3]>(base + VELOCITY_RVA)
        .filter(|arr| arr.iter().all(|x| x.is_finite() && x.abs() < 300.0));

    let mut wheel_samples = [physics::WheelTyreSample::default(); 6];
    let mut corner_susp_pos = [0.0f32; 4];
    let mut corner_susp_vel = [0.0f32; 4];
    let mut corner_wheel_spd = [0.0f32; 4];
    let mut corner_temp = [0.0f32; 4];

    if let (Some(pose), Some(vel)) = (pose, vel) {
        let fwd = [pose.fwd.x, pose.fwd.y, pose.fwd.z];
        let right = [pose.right.x, pose.right.y, pose.right.z];
        let up = [pose.up.x, pose.up.y, pose.up.z];
        tel.signed_speed_ms = vel[0] * fwd[0] + vel[1] * fwd[1] + vel[2] * fwd[2];
        tel.vel_right = vel[0] * right[0] + vel[1] * right[1] + vel[2] * right[2];

        if let Ok(mut tr) = tracker().try_lock() {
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

                let cross_z = pf[0] * fwd[1] - pf[1] * fwd[0];
                let dot_xy = pf[0] * fwd[0] + pf[1] * fwd[1];
                tel.yaw_rate = (cross_z.atan2(dot_xy) / dt).clamp(-8.0, 8.0);
            }
            tr.prev_vel = Some(vel);
            tr.prev_fwd = Some(fwd);

            if v.is_land_geared && nw >= 2 {
                let y = v.drivetrain_sim + SIM_Y_OFF;
                let mut grounded_any = false;
                let mut offroad_any = false;
                let mut max_bump = 0.0f32;
                let mut flat_mask = 0u8;
                let mut surfaces = [SurfaceKind::Asphalt; 6];
                let mut surf_n = 0usize;

                let mut front_slip_sum = 0.0f32;
                let mut front_peak_sum = 0.0f32;
                let mut front_force_sum = 0.0f32;
                let mut front_grip_sum = 0.0f32;
                let mut front_load_sum = 0.0f32;
                let mut front_load_max = 0.0f32;
                let mut front_valid_n = 0usize;
                let mut front_steered_n = 0usize;
                let mut max_temp = 0.0f32;

                for i in 0..nw {
                    let w = wheel_ptrs[i];
                    let sample = physics::read_wheel_tyre(w, i);
                    wheel_samples[i] = sample;

                    let grounded = sample.down
                        || crate::read_mem::<u8>((y + Y_ON_OFF + i as u64) as usize).unwrap_or(1)
                            != 0;
                    if grounded {
                        grounded_any = true;
                    }
                    if crate::read_mem::<u32>((w + W_OFFROAD_OFF) as usize) == Some(1) {
                        offroad_any = true;
                    }
                    if let Some(sk) = surface::read_wheel_surface(base, w) {
                        surfaces[surf_n] = sk;
                        surf_n += 1;
                        if sk.is_offroad() {
                            offroad_any = true;
                        }
                    }

                    let c = (sample.corner as usize).min(3);
                    let comp = if sample.compression > 0.0 {
                        sample.compression
                    } else {
                        crate::read_mem::<f32>((w + W_DEPTH_OFF) as usize)
                            .filter(|v| v.is_finite())
                            .unwrap_or(0.0)
                    };
                    if i < 4 {
                        let prev_c = tr.prev_comp[c];
                        let vel_c = if dt > 0.002 && (comp - prev_c).abs() < 0.6 {
                            (comp - prev_c) / dt
                        } else {
                            0.0
                        };
                        max_bump = max_bump.max(vel_c.abs() * 0.25);
                        tr.prev_comp[c] = comp;
                        corner_susp_pos[c] = comp;
                        corner_susp_vel[c] = vel_c;
                        corner_wheel_spd[c] = sample.tyre_speed;
                        corner_temp[c] = sample.temp_c;
                    }

                    if sample.temp_c > max_temp {
                        max_temp = sample.temp_c;
                    }

                    if sample.steered {
                        front_steered_n += 1;
                        front_load_sum += sample.load;
                        if sample.load > front_load_max {
                            front_load_max = sample.load;
                        }
                        if sample.valid {
                            front_slip_sum += sample.game_slip;
                            front_peak_sum += sample.peak_slip;
                            front_force_sum += sample.force_lat;
                            front_grip_sum += sample.grip;
                            front_valid_n += 1;
                        }
                    }

                    if let Some(intg) = crate::read_mem::<f32>((w + W_INTEGRITY_OFF) as usize)
                        && intg.is_finite()
                        && intg < 0.5
                    {
                        flat_mask |= 1u8 << (c as u8);
                    }
                }

                // Learn steered-wheel rest load at low speed / steady driving.
                if front_steered_n > 0 && front_load_sum > 200.0 && grounded_any && speed_ms < 4.0 {
                    let mean_load = front_load_sum / front_steered_n as f32;
                    if tr.steered_rest_load <= 10.0 {
                        tr.steered_rest_load = mean_load;
                    } else {
                        tr.steered_rest_load += (mean_load - tr.steered_rest_load) * 0.05;
                    }
                }

                tel.airborne = !grounded_any;
                tel.offroad = offroad_any;
                tel.surface = surface::combine_surfaces(&surfaces[..surf_n]);
                tel.road_bump = max_bump.clamp(0.0, 2.0);
                tel.front_comp_speed_diff =
                    (corner_susp_vel[1] - corner_susp_vel[0]).clamp(-4.0, 4.0);
                tel.max_tyre_temp_c = max_temp;

                if front_valid_n > 0 {
                    let nf = front_valid_n as f32;
                    tel.tyre_valid = true;
                    tel.front_slip_rad = front_slip_sum / nf;
                    tel.front_peak_slip_rad = front_peak_sum / nf;
                    tel.front_force_lat = front_force_sum / nf;
                    tel.tyre_grip = (front_grip_sum / nf).clamp(0.1, 2.0);
                }
                tel.front_load_max = front_load_max;
                tel.steered_rest_load = if tr.steered_rest_load > 100.0 {
                    tr.steered_rest_load
                } else {
                    front_load_max.max(3500.0)
                };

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

            // Update ESP & AWD verdicts for brake-pass hook.
            physics::update_stability_verdict(
                !paused && v.is_land_geared,
                nw,
                &wheel_samples[..nw],
                tel.vel_right,
                tel.signed_speed_ms,
                speed_ms,
                tel.yaw_rate,
            );

            // Emit optional SimHub / Codemasters UDP telemetry (`127.0.0.1:20777`).
            if simhub_on && !paused {
                let start = *tr.start.get_or_insert_with(Instant::now);
                let fuel_frac = crate::fuel::current().map_or(1.0, |t| t.level);
                let pitch_deg = fwd[2].clamp(-1.0, 1.0).asin().to_degrees();
                let roll_deg = (-right[2]).atan2(up[2]).to_degrees();
                let yaw_deg = (-fwd[0]).atan2(fwd[1]).to_degrees();
                let snap = telemetry_udp::SimHubSnapshot {
                    time_sec: start.elapsed().as_secs_f32(),
                    pos: [pose.pos[0] as f32, pose.pos[1] as f32, pose.pos[2] as f32],
                    speed_ms: tel.signed_speed_ms,
                    world_vel: vel,
                    pitch_deg,
                    roll_deg,
                    yaw_deg,
                    susp_pos: corner_susp_pos,
                    susp_vel: corner_susp_vel,
                    wheel_speed: corner_wheel_spd,
                    tyre_temp: corner_temp,
                    throttle,
                    steer: steer_now,
                    brake,
                    clutch: if clutch_held { 1.0 } else { 0.0 },
                    gear,
                    lat_g: tel.lateral_g,
                    long_g: tel.long_g,
                    rpm,
                    idle_rpm: (top_rpm * 0.12).max(750.0),
                    max_rpm: top_rpm,
                    max_gears: top_gear,
                    tcs_active: lamps.tcs,
                    abs_active: lamps.abs,
                    fuel_frac,
                };
                tr.simhub.send(true, simhub_port, &snap);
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
