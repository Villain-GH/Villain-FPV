//! Force Feedback (FFB) synthesis engine for Villain-FPV.
//!
//! Supports two selectable SAT models:
//! - **Real Tyre (`WheelFfbModel::TyreIkt`, default)**: uses GTA VI `1.0.2.1`'s real per-wheel
//!   tyre slip (`+0xb60`), peak slip (`+0xb70`), normal load (`+0xbbc`), road/off-road grip
//!   (`+0xae0`/`+0xae8`), FL-vs-FR suspension compression speed (`+0x80`), and live lateral tyre
//!   force (`0x4ea9610`) × pneumatic trail — adapted from `Relys/GTAMOZA-VI` (MIT) / ikt.
//! - **Classic Road (`WheelFfbModel::ClassicRoad`)**: pneumatic-trail + mechanical caster model
//!   from steering demand and chassis G-forces (also used as automatic fallback when live tyre
//!   data is unavailable or at standstill/reverse).
//!
//! Both models include: soft-lock endstop wall (car/bike/boat), highway wobble viscous damper,
//! engine-off heavy steering (`2x` damper), boat water FFB, per-surface procedural texture
//! (`Asphalt`, `Kerb`, `Gravel`, `Dirt`, `Grass`, `Sand`, `SnowIce`), RPM hum, gear-shift kick,
//! real ABS pulse, jump landing thump, directional crash jolts, custom `.lut` curve support,
//! and dual-lane slew/fade-in safety limiting.

use std::f32::consts::TAU;

use super::lut::FfbLut;
use super::surface::SurfaceKind;
use super::types::{FfbCommand, WheelConfig, WheelFfbModel, WheelTelemetry};

const FADE_IN_SECS: f32 = 1.0;
const SHIFT_KICK_SECS: f32 = 0.12;
const IMPACT_SECS: f32 = 0.24;
const LANDING_SECS: f32 = 0.18;
const BUMP_SECS: f32 = 0.10;
const AIR_AFTER_SECS: f32 = 0.15;

#[derive(Debug, Default)]
pub struct FfbEngine {
    active_secs: f32,
    prev_steer: f32,
    steer_rate: f32,
    prev_gear: Option<i32>,
    shift_age: f32,
    shift_strength: f32,
    engine_phase: f32,
    tyre_phase: f32,
    abs_phase: f32,
    surface_phase: f32,
    impact_age: f32,
    impact_peak: f32,
    bump_age: f32,
    bump_peak: f32,
    vert_mean: f32,
    air_secs: f32,
    was_airborne: bool,
    landing_age: f32,
    landing_peak: f32,
    last_main: f32,
    last_detail: f32,
    lut: FfbLut,
}

/// ikt's smooth profiled response curve (`profile 0`: rises quickly then eases into 1.0).
#[inline]
fn ikt_profiled(x: f32, gamma: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x + (1.0 - x) * (x.powf(gamma) * (gamma + 1.0 - gamma * x))
}

/// ikt's SAT slip curve: rises `0..peak -> 0..1`, drops smoothly `peak..2.5*peak -> 1..0`
/// (gives genuine understeer lightening past peak tyre grip).
#[inline]
fn ikt_slip_curve(slip: f32, peak: f32) -> f32 {
    let peak = peak.max(0.03);
    let a = slip.abs();
    let r = if a <= peak {
        a / peak
    } else if a <= 2.5 * peak {
        1.0 - (a - peak) / (1.5 * peak)
    } else {
        0.0
    };
    ikt_profiled(r, 1.0) * slip.signum()
}

impl FfbEngine {
    pub fn set_lut(&mut self, lut: FfbLut) {
        self.lut = lut;
    }

    pub fn lut_active(&self) -> bool {
        self.lut.is_active()
    }

    pub fn reset(&mut self) {
        let lut = std::mem::take(&mut self.lut);
        *self = Self::default();
        self.lut = lut;
    }

    /// Evaluates one FFB tick at `dt` seconds (`~4 ms` on the wheel thread).
    /// Returns zero immediately when disabled, paused, on foot, or passenger.
    pub fn tick(
        &mut self,
        cfg: &WheelConfig,
        tel: &WheelTelemetry,
        steer: f32,
        gas: f32,
        brake: f32,
        dt: f32,
    ) -> FfbCommand {
        if !cfg.enabled || !cfg.ffb_enabled || !tel.active || tel.paused || cfg.ffb_gain <= 0.001 {
            self.reset();
            return FfbCommand::default();
        }
        let dt = dt.clamp(0.0005, 0.05);
        self.active_secs = (self.active_secs + dt).min(FADE_IN_SECS);
        let fade = (self.active_secs / FADE_IN_SECS).clamp(0.0, 1.0);
        // Smoothstep fade-in so wheel never snaps violently on car entry or unpause.
        let fade = fade * fade * (3.0 - 2.0 * fade);

        let steer = steer.clamp(-1.0, 1.0);
        let raw_rate = ((steer - self.prev_steer) / dt).clamp(-12.0, 12.0);
        self.prev_steer = steer;
        let rate_alpha = 1.0 - (-dt / 0.025).exp();
        self.steer_rate += (raw_rate - self.steer_rate) * rate_alpha;

        let engine_off = tel.stalled || !tel.engine_running;
        let engine_damper_mult = if engine_off { 2.0 } else { 1.0 };

        // Boat water FFB model (ikt PlayFFBWater).
        if tel.is_boat {
            return self.tick_boat(cfg, tel, steer, dt, fade, engine_damper_mult);
        }

        let v = tel.speed_ms.clamp(0.0, 75.0);
        let v2 = v * v;
        let rolling = v2 / (v2 + 9.0);
        let high = ((v * 3.6 - 30.0) / 80.0).clamp(0.0, 1.0);
        let high = high * high * (3.0 - 2.0 * high);

        // 1. Self-aligning torque (Real Tyre-Model ikt SAT or Classic Road fallback).
        let use_tyre_sat = cfg.ffb_model == WheelFfbModel::TyreIkt
            && tel.tyre_valid
            && tel.front_peak_slip_rad > 0.02
            && v > 1.2
            && tel.signed_speed_ms > 0.5;

        let mut center = if use_tyre_sat {
            // Game lateral force × pneumatic trail (1 at 0 slip -> 0 at 2.5 * peak slip),
            // capped at 1.25× ikt's smooth slip curve to avoid on-center spring oscillation.
            let grip = tel.tyre_grip.clamp(0.15, 1.8);
            let curve_r = ikt_slip_curve(tel.front_slip_rad, tel.front_peak_slip_rad) * grip;
            let slip_sat = if tel.front_force_lat.abs() > 1.0 && tel.steered_rest_load > 100.0 {
                let trail = (1.0 - tel.front_slip_rad.abs() / (2.5 * tel.front_peak_slip_rad))
                    .clamp(0.0, 1.0);
                let force_r =
                    (tel.front_force_lat * trail * 1.5 / tel.steered_rest_load).clamp(-1.5, 1.5);
                let cap = curve_r.abs() * 1.25;
                force_r.signum() * force_r.abs().min(cap)
            } else {
                // Weight transfer (heavier under braking, lighter on front unload).
                let mut wf = if tel.steered_rest_load > 100.0 {
                    (tel.front_load_max / tel.steered_rest_load).clamp(0.0, 2.0)
                } else {
                    1.0
                };
                if wf < 1.0 {
                    wf = wf.powf(2.5);
                }
                curve_r * wf
            };
            // Fade SAT in cleanly from 0.5..2.5 m/s and soften slightly at highway speeds
            // (speed-sensitive power steering avoids hands-off weave).
            let vel_fade = ((v - 0.5) / 2.0).clamp(0.0, 1.0);
            let hwy_scale = (1.0 - 0.35 * ((v - 20.0) / 15.0).clamp(0.0, 1.0)).clamp(0.65, 1.0);
            let snow_mult = if tel.surface == SurfaceKind::SnowIce {
                0.55
            } else {
                1.0
            };
            // Align steering frame: positive steer right expects negative restoring force left.
            // Use steer/slip relation: when front_force_lat/slip is already aligned to steering
            // direction, pull back toward zero slip; add gentle mechanical caster near center.
            let caster = 0.045 * rolling * (2.2 * steer).tanh();
            let sat_val = -slip_sat * vel_fade * hwy_scale * snow_mult * 0.92;
            (sat_val - caster).clamp(-1.15, 1.15)
        } else {
            // Classic pneumatic-trail + mechanical caster model (and crawl/reverse fallback).
            let travel = (steer.abs() - 0.015).max(0.0) / 0.985;
            let demand =
                v2 * (travel * std::f32::consts::FRAC_PI_6).tan() / (9.81 * (2.7 + 0.006 * v2));
            let load = 1.0 - 0.11 * (tel.long_g / 0.7).clamp(-1.0, 1.0);
            let excess = ((demand - 0.65) / 0.95).clamp(0.0, 1.0);
            let trail = 1.0 - 0.40 * excess * excess * (3.0 - 2.0 * excess);
            let response = 1.35 / (1.0 + 0.85 * v2 / (v2 + 450.0));
            let lateral = if demand <= 1.0 {
                demand
            } else {
                1.0 + 0.35 * ((demand - 1.0) / 0.35).tanh()
            };
            let tire = 0.76 * (response * lateral).tanh() * trail * load;
            let caster = 0.025 + rolling * (0.105 + 0.18 / (1.0 + v2 / 75.0));
            let mechanical = caster * (2.4 * travel).tanh();
            let mut align = tire + mechanical;
            align += (0.12 * rolling + high * 0.45) * align * (1.0 - align).max(0.0);
            let grip_scale = if tel.surface == SurfaceKind::SnowIce {
                0.55
            } else if tel.tyre_valid {
                tel.tyre_grip.clamp(0.4, 1.2)
            } else {
                1.0
            };
            let mut c = -steer.signum() * align * grip_scale;
            if v > 4.0 {
                let measured_lat = tel.lateral_g.abs();
                if demand > 0.35 && measured_lat < demand * 0.55 {
                    let push = ((demand * 0.55 - measured_lat) / 0.55).clamp(0.0, 1.0);
                    c *= 1.0 - 0.32 * push;
                }
                let slide_cue = (tel.yaw_rate * 0.18).clamp(-0.35, 0.35);
                if steer.abs() < 0.85 && tel.yaw_rate.abs() > 0.45 {
                    c += slide_cue * rolling * 0.35;
                }
            }
            c
        };

        // Flat front tyre steering pull.
        let moving = ((v - 1.0) / 5.0).clamp(0.0, 1.0);
        center += tel.flat_front_bias.clamp(-0.08, 0.08) * moving * cfg.ffb_road;

        // Airborne detection -> lighten wheel to 25%, trigger landing thump on touchdown.
        if tel.airborne && v > 4.0 {
            self.air_secs += dt;
            if self.air_secs >= AIR_AFTER_SECS {
                self.was_airborne = true;
            }
        } else {
            if self.was_airborne {
                let dur_factor = (self.air_secs / 1.0).clamp(0.25, 1.0);
                self.landing_age = 0.0001;
                self.landing_peak = 0.24 * dur_factor * cfg.ffb_engine.max(cfg.ffb_road);
                self.was_airborne = false;
            }
            self.air_secs = 0.0;
        }
        let airborne_light = self.was_airborne;
        if airborne_light {
            center *= 0.25;
        }

        // 2. Speed-progressive damping, engine-off heavy steering, and highway wobble viscous damper.
        let base_damp = -((0.14 + 0.15 * high) * (0.55 * self.steer_rate).tanh()
            + 0.075 * (1.0 - rolling) * (4.0 * self.steer_rate).tanh())
            * engine_damper_mult;
        // Highway wobble viscous damper (suppresses hands-off 1 Hz weave at highway speeds).
        let wobble_speed = ((v - 12.0) / 18.0).clamp(0.0, 1.0);
        let wobble_damp =
            -(cfg.ffb_wobble_damper.clamp(0.0, 1.0) * 0.42 * wobble_speed * self.steer_rate)
                .clamp(-0.45, 0.45);

        let mut main_target = center * cfg.ffb_spring + base_damp * cfg.ffb_damper + wobble_damp;

        // 2b. Soft-lock endstop wall (when physical wheel range exceeds vehicle lock angle).
        let soft_lock_deg = if tel.is_motorcycle {
            cfg.soft_lock_bike_deg
        } else {
            cfg.soft_lock_car_deg
        };
        let (lock_force, lock_extra_damper) =
            compute_soft_lock(steer, self.steer_rate, cfg.wheel_range_deg, soft_lock_deg);
        main_target += lock_force;

        // 3. Road bumps, real FL-vs-FR suspension kerb detail, surface textures, flat tyre & impacts.
        let rough = tel.vert_g - self.vert_mean;
        self.vert_mean +=
            (tel.vert_g.clamp(-1.5, 1.5) - self.vert_mean) * (1.0 - (-dt / 0.13).exp());
        let bump_in = rough.abs().max(tel.road_bump.abs());
        if !airborne_light
            && v > 1.5
            && bump_in > 0.12
            && (self.bump_age == 0.0 || self.bump_age >= BUMP_SECS)
        {
            let energy = ((bump_in - 0.12) / 0.50).clamp(0.0, 1.0);
            let sign = if rough != 0.0 { -rough.signum() } else { 1.0 };
            self.bump_peak = sign * 0.14 * energy.sqrt() * moving * cfg.ffb_road;
            self.bump_age = 0.0001;
        }

        if tel.impact_delta > 0.8 && (self.impact_age == 0.0 || self.impact_age > 0.14) {
            let dir = if tel.impact_side.abs() > 0.2 {
                tel.impact_side.signum()
            } else {
                1.0
            };
            let sev = ((tel.impact_delta - 0.5) / 8.0).clamp(0.0, 1.0);
            self.impact_peak = dir * (0.14 + 0.38 * sev.sqrt()) * cfg.ffb_impact;
            self.impact_age = 0.0001;
        }

        let mut detail = 0.0f32;
        // Direct FL-vs-FR suspension velocity differential (ikt calculateDetail: right-front
        // compression pushes the rim left).
        if !airborne_light && cfg.ffb_road > 0.01 && tel.front_comp_speed_diff.abs() > 0.02 {
            detail += (-tel.front_comp_speed_diff * 0.24 * cfg.ffb_road).clamp(-0.32, 0.32);
        }
        if self.impact_age > 0.0 {
            if self.impact_age < IMPACT_SECS {
                detail += self.impact_peak
                    * (TAU * self.impact_age / 0.16).sin()
                    * (-self.impact_age / 0.105).exp();
                self.impact_age += dt;
            } else {
                self.impact_age = 0.0;
            }
        }
        if self.bump_age > 0.0 {
            if self.bump_age < BUMP_SECS {
                detail += self.bump_peak * (TAU * self.bump_age / BUMP_SECS).sin();
                self.bump_age += dt;
            } else {
                self.bump_age = 0.0;
            }
        }
        if self.landing_age > 0.0 {
            if self.landing_age < LANDING_SECS {
                detail += self.landing_peak
                    * (TAU * self.landing_age / 0.085).sin()
                    * (-self.landing_age / 0.09).exp();
                self.landing_age += dt;
            } else {
                self.landing_age = 0.0;
            }
        }

        // Surface-specific road texture (from live wheel contact material table).
        if !airborne_light && v > 1.5 && cfg.ffb_road > 0.01 {
            let surf = if tel.surface == SurfaceKind::Asphalt && tel.offroad {
                SurfaceKind::Dirt
            } else {
                tel.surface
            };
            let (hz, amp, harmonic) = match surf {
                SurfaceKind::Asphalt => (0.0, 0.0, 0.0),
                SurfaceKind::Kerb => ((14.0 + v * 1.4).clamp(14.0, 42.0), 0.115, 0.45),
                SurfaceKind::Gravel => ((12.0 + v * 1.1).clamp(12.0, 38.0), 0.075, 0.35),
                SurfaceKind::Dirt => ((9.5 + v * 0.85).clamp(9.5, 32.0), 0.060, 0.20),
                SurfaceKind::Grass => ((7.5 + v * 0.65).clamp(7.5, 24.0), 0.040, 0.10),
                SurfaceKind::Sand => ((6.5 + v * 0.55).clamp(6.5, 20.0), 0.055, 0.15),
                SurfaceKind::SnowIce => ((8.0 + v * 0.60).clamp(8.0, 22.0), 0.025, 0.05),
            };
            if amp > 0.0 {
                self.surface_phase = (self.surface_phase + dt * hz) % 1.0;
                let wave = (TAU * self.surface_phase).sin()
                    + harmonic * (TAU * 2.0 * self.surface_phase).sin();
                detail += amp * moving * cfg.ffb_road * wave;
            }
        }

        if !airborne_light && tel.flat_tyre_level > 0.01 && v > 1.0 && cfg.ffb_road > 0.01 {
            self.tyre_phase = (self.tyre_phase + dt * (v / 2.1).min(18.0)) % 1.0;
            detail += tel.flat_tyre_level.clamp(0.0, 0.08)
                * moving
                * cfg.ffb_road
                * (TAU * self.tyre_phase).sin();
        }

        // 4. Engine RPM hum, gear-shift kick, and real/threshold ABS pulse.
        if cfg.ffb_engine > 0.01 && !tel.stalled {
            if let Some(prev_g) = self.prev_gear
                && prev_g != tel.gear
                && tel.gear != 0
            {
                self.shift_age = 0.0001;
                self.shift_strength = (0.06 + 0.07 * gas.clamp(0.0, 1.0)) * cfg.ffb_engine;
            }
            if tel.gear != 0 {
                self.prev_gear = Some(tel.gear);
            }
            if self.shift_age > 0.0 {
                if self.shift_age < SHIFT_KICK_SECS {
                    detail += self.shift_strength * (TAU * self.shift_age / SHIFT_KICK_SECS).sin();
                    self.shift_age += dt;
                } else {
                    self.shift_age = 0.0;
                }
            }
            if !tel.is_electric && tel.top_rpm > 1000.0 && tel.rpm > 300.0 {
                let r = ((tel.rpm - 700.0) / (tel.top_rpm - 700.0).max(1000.0)).clamp(0.0, 1.0);
                let hz = 24.0 + 48.0 * r;
                self.engine_phase = (self.engine_phase + dt * hz) % 1.0;
                let amp = (0.018 + 0.024 * r + 0.014 * gas.clamp(0.0, 1.0)) * cfg.ffb_engine;
                detail += amp * (TAU * self.engine_phase).sin();
            }
            let abs_pulsing = tel.abs_active || (brake >= 0.85 && v >= 8.0);
            if abs_pulsing && !airborne_light {
                self.abs_phase = (self.abs_phase + dt * 15.0) % 1.0;
                let abs_amp = if tel.abs_active { 0.11 } else { 0.08 };
                detail += abs_amp * cfg.ffb_engine * (TAU * self.abs_phase).sin();
            }
        }

        // 5. Dual-lane slew limiter + soft saturation + optional custom `.lut` curve.
        let main_step = if lock_force.abs() > 0.05 {
            16.0 * dt
        } else {
            3.6 * dt
        };
        self.last_main += (main_target - self.last_main).clamp(-main_step, main_step);
        let detail_clamped = detail.clamp(-0.45, 0.45);
        let detail_step = 18.0 * dt;
        self.last_detail += (detail_clamped - self.last_detail).clamp(-detail_step, detail_step);

        let sign = if cfg.ffb_invert { -1.0 } else { 1.0 };
        let raw_total = (self.last_main + self.last_detail) * cfg.ffb_gain.clamp(0.0, 1.0) * fade;
        let saturated = raw_total.tanh().clamp(-1.0, 1.0);
        let mapped = if self.lut.is_active() {
            self.lut.apply_signed(saturated)
        } else {
            saturated
        };
        let constant = (mapped * sign).clamp(-1.0, 1.0);

        let hw_spring = if airborne_light {
            0.05
        } else {
            (0.08 + 0.14 * high) * cfg.ffb_spring * cfg.ffb_gain * fade
        };
        let hw_damper = ((0.12 + 0.18 * (1.0 - rolling))
            * engine_damper_mult
            * cfg.ffb_damper
            * cfg.ffb_gain
            * fade
            + lock_extra_damper)
            .clamp(0.0, 0.85);

        FfbCommand {
            constant,
            spring: hw_spring.clamp(0.0, 0.6),
            damper: hw_damper,
        }
    }

    /// Boat / watercraft FFB model (ikt PlayFFBWater: yaw-rate vs lateral drift SAT + water damper).
    fn tick_boat(
        &mut self,
        cfg: &WheelConfig,
        tel: &WheelTelemetry,
        steer: f32,
        dt: f32,
        fade: f32,
        engine_damper_mult: f32,
    ) -> FfbCommand {
        let v = tel.speed_ms.clamp(0.0, 80.0);
        const MAX_SPEED: f32 = 80.0;
        const GAMMA: f32 = 0.75;
        const SAT_FACTOR: f32 = 0.8;

        let spd_map = (v.min(2.0 * MAX_SPEED) / (2.0 * MAX_SPEED)).powf(GAMMA) * MAX_SPEED;
        let spd_ratio = if v > 0.1 { spd_map / v } else { 1.0 };
        let expected_lat = spd_map * (-tel.yaw_rate).sin();
        let err = tel.vel_right * spd_ratio * SAT_FACTOR - expected_lat;
        let low_fade = (v / 0.5).clamp(0.0, 1.0);
        let sat = (err * 0.075 * low_fade * cfg.ffb_spring).clamp(-0.9, 0.9);
        let (lock_force, lock_damp) =
            compute_soft_lock(steer, self.steer_rate, cfg.wheel_range_deg, 360.0);

        let target = sat + lock_force;
        let step = 4.0 * dt;
        self.last_main += (target - self.last_main).clamp(-step, step);

        let sign = if cfg.ffb_invert { -1.0 } else { 1.0 };
        let raw = (self.last_main * cfg.ffb_gain.clamp(0.0, 1.0) * fade)
            .tanh()
            .clamp(-1.0, 1.0);
        let mapped = if self.lut.is_active() {
            self.lut.apply_signed(raw)
        } else {
            raw
        };
        let hw_damper = (0.22 * engine_damper_mult * cfg.ffb_damper * cfg.ffb_gain * fade
            + lock_damp)
            .clamp(0.0, 0.85);
        FfbCommand {
            constant: (mapped * sign).clamp(-1.0, 1.0),
            spring: (0.10 * cfg.ffb_spring * cfg.ffb_gain * fade).clamp(0.0, 0.5),
            damper: hw_damper,
        }
    }
}

/// Computes soft-lock endstop counter-force and directional extra damper when `wheel_range_deg`
/// exceeds `soft_lock_deg > 0`.
pub fn compute_soft_lock(
    steer: f32,
    steer_rate: f32,
    wheel_range_deg: f32,
    soft_lock_deg: f32,
) -> (f32, f32) {
    if soft_lock_deg <= 10.0 || wheel_range_deg <= soft_lock_deg + 1.0 {
        return (0.0, 0.0);
    }
    let lock_mult = wheel_range_deg / soft_lock_deg;
    let eff = steer * lock_mult;
    if eff > 1.0 {
        let over = ((eff - 1.0) / (lock_mult - 1.0).max(0.05)).clamp(0.0, 1.0);
        let force = -(0.35 + 1.45 * over);
        let damp = if steer_rate > 0.0 { 0.45 } else { 0.0 };
        (force, damp)
    } else if eff < -1.0 {
        let over = ((-eff - 1.0) / (lock_mult - 1.0).max(0.05)).clamp(0.0, 1.0);
        let force = 0.35 + 1.45 * over;
        let damp = if steer_rate < 0.0 { 0.45 } else { 0.0 };
        (force, damp)
    } else {
        (0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn driving_tel(speed_ms: f32) -> WheelTelemetry {
        WheelTelemetry {
            active: true,
            paused: false,
            speed_ms,
            signed_speed_ms: speed_ms,
            rpm: 3500.0,
            top_rpm: 7000.0,
            gear: 3,
            engine_running: true,
            tyre_grip: 1.0,
            ..Default::default()
        }
    }

    #[test]
    fn paused_or_disabled_zeros_output_immediately() {
        let mut eng = FfbEngine::default();
        let cfg = WheelConfig {
            enabled: true,
            ..Default::default()
        };
        let tel = driving_tel(25.0);
        let mut cmd = FfbCommand::default();
        for _ in 0..300 {
            cmd = eng.tick(&cfg, &tel, 0.5, 0.4, 0.0, 0.004);
        }
        assert!(cmd.constant.abs() > 0.05);

        let mut paused = tel;
        paused.paused = true;
        let zero = eng.tick(&cfg, &paused, 0.5, 0.4, 0.0, 0.004);
        assert_eq!(zero, FfbCommand::default());
    }

    #[test]
    fn aligning_torque_opposes_steering_direction() {
        let mut eng = FfbEngine::default();
        let cfg = WheelConfig {
            enabled: true,
            ffb_model: WheelFfbModel::ClassicRoad,
            ..Default::default()
        };
        let tel = driving_tel(22.0);
        let mut cmd = FfbCommand::default();
        for _ in 0..300 {
            cmd = eng.tick(&cfg, &tel, 0.4, 0.2, 0.0, 0.004);
        }
        assert!(
            cmd.constant < -0.05,
            "right steer should pull back left, got {}",
            cmd.constant
        );
    }

    #[test]
    fn real_tyre_sat_lightens_past_peak_slip_understeer() {
        let peak = 7.0f32.to_radians();
        let at_peak = ikt_slip_curve(peak, peak);
        let sliding = ikt_slip_curve(peak * 2.1, peak);
        let deep_slide = ikt_slip_curve(peak * 2.4, peak);
        assert!(at_peak > 0.95);
        assert!(
            sliding < at_peak * 0.65 && deep_slide < at_peak * 0.25,
            "understeer past peak should lighten SAT: peak={at_peak}, sliding={sliding}, deep={deep_slide}"
        );

        let mut eng = FfbEngine::default();
        let cfg = WheelConfig {
            enabled: true,
            ffb_model: WheelFfbModel::TyreIkt,
            ffb_engine: 0.0,
            ffb_road: 0.0,
            ..Default::default()
        };
        let mut tel = driving_tel(25.0);
        tel.tyre_valid = true;
        tel.front_peak_slip_rad = peak;
        tel.front_slip_rad = peak;
        tel.front_force_lat = 3600.0;
        tel.steered_rest_load = 4000.0;
        let mut grip_cmd = FfbCommand::default();
        for _ in 0..300 {
            grip_cmd = eng.tick(&cfg, &tel, 0.35, 0.2, 0.0, 0.004);
        }
        assert!(grip_cmd.constant < -0.20, "got {}", grip_cmd.constant);
    }

    #[test]
    fn soft_lock_walls_off_past_vehicle_lock() {
        let (f_in, d_in) = compute_soft_lock(0.5, 1.0, 900.0, 540.0);
        assert_eq!(f_in, 0.0);
        assert_eq!(d_in, 0.0);
        let (f_out, d_out) = compute_soft_lock(0.8, 1.0, 900.0, 540.0);
        assert!(f_out < -0.5, "soft lock must oppose right over-travel");
        assert!(d_out > 0.2, "turning deeper into soft lock adds damper");
        let (_, d_back) = compute_soft_lock(0.8, -1.0, 900.0, 540.0);
        assert_eq!(
            d_back, 0.0,
            "turning back out of soft lock has zero extra damper"
        );
    }

    #[test]
    fn engine_off_doubles_damper_and_lut_maps_output() {
        let mut eng = FfbEngine::default();
        let cfg = WheelConfig {
            enabled: true,
            ffb_engine: 0.0,
            ffb_road: 0.0,
            ..Default::default()
        };
        let mut tel = driving_tel(2.0);
        tel.engine_running = true;
        let mut on_cmd = FfbCommand::default();
        for _ in 0..300 {
            on_cmd = eng.tick(&cfg, &tel, 0.0, 0.0, 0.0, 0.004);
        }
        tel.engine_running = false;
        let off_cmd = eng.tick(&cfg, &tel, 0.0, 0.0, 0.0, 0.004);
        assert!(
            off_cmd.damper > on_cmd.damper * 1.5,
            "engine off damper {} should exceed running {}",
            off_cmd.damper,
            on_cmd.damper
        );

        let lut = FfbLut::parse("0|0\n0.5|0.8\n1|1\n").unwrap();
        eng.set_lut(lut);
        assert!(eng.lut_active());
    }

    #[test]
    fn crash_impact_triggers_jolt() {
        let mut eng = FfbEngine::default();
        let cfg = WheelConfig {
            enabled: true,
            ffb_spring: 0.0,
            ffb_damper: 0.0,
            ffb_engine: 0.0,
            ..Default::default()
        };
        let mut tel = driving_tel(20.0);
        for _ in 0..300 {
            eng.tick(&cfg, &tel, 0.0, 0.0, 0.0, 0.004);
        }
        tel.impact_delta = 5.0;
        tel.impact_side = 1.0;
        let mut peak = 0.0f32;
        for _ in 0..25 {
            let c = eng.tick(&cfg, &tel, 0.0, 0.0, 0.0, 0.004);
            tel.impact_delta = 0.0;
            peak = peak.max(c.constant.abs());
        }
        assert!(peak > 0.08, "expected impact jolt, peak={peak}");
    }
}
