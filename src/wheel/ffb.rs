//! Force Feedback (FFB) synthesis engine for Villain-FPV.
//!
//! Combines physical aligning-torque & pneumatic-trail feel (inspired by `benzobak83/GTA6Wheel`
//! and `kipavy/gta6-wheel`), speed-progressive damping, slide counter-pull & understeer
//! lightening, road bumps / offroad / flat tyre wobble, engine RPM hum, gear-shift kick,
//! ABS pulse, jump landing thump, directional crash jolts, and slew/safety fade-in limiting.

use std::f32::consts::TAU;

use super::types::{FfbCommand, WheelConfig, WheelTelemetry};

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
    offroad_phase: f32,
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
}

impl FfbEngine {
    pub fn reset(&mut self) {
        *self = Self::default();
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

        let v = tel.speed_ms.clamp(0.0, 75.0);
        let v2 = v * v;
        let rolling = v2 / (v2 + 9.0);
        let high = ((v * 3.6 - 30.0) / 80.0).clamp(0.0, 1.0);
        let high = high * high * (3.0 - 2.0 * high);

        // 1. Self-aligning torque + pneumatic trail + mechanical caster (benzobak83 RoadFeedback model).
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

        // Understeer lightening & oversteer slide counter-pull using measured lateral/yaw dynamics.
        let mut center = -steer.signum() * align;
        if v > 4.0 {
            let measured_lat = tel.lateral_g.abs();
            // Front-end push (demanding turn but lateral G isn't building) -> lighten rack slightly.
            if demand > 0.35 && measured_lat < demand * 0.55 {
                let push = ((demand * 0.55 - measured_lat) / 0.55).clamp(0.0, 1.0);
                center *= 1.0 - 0.32 * push;
            }
            // Rear slide: yaw rate exceeding steering direction adds gentle counter-steer cue.
            let slide_cue = (tel.yaw_rate * 0.18).clamp(-0.35, 0.35);
            if steer.abs() < 0.85 && tel.yaw_rate.abs() > 0.45 {
                center += slide_cue * rolling * 0.35;
            }
        }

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

        // 2. Speed-progressive damping & standstill parking scrub.
        let damping = -((0.14 + 0.15 * high) * (0.55 * self.steer_rate).tanh()
            + 0.075 * (1.0 - rolling) * (4.0 * self.steer_rate).tanh());

        let main_target = center * cfg.ffb_spring + damping * cfg.ffb_damper;

        // 3. Road bumps, offroad rumble, flat tyre wobble, and directional crash impacts.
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
        if !airborne_light && tel.offroad && v > 1.5 && cfg.ffb_road > 0.01 {
            let hz = (10.0 + v * 0.9).clamp(10.0, 34.0);
            self.offroad_phase = (self.offroad_phase + dt * hz) % 1.0;
            detail += 0.055 * moving * cfg.ffb_road * (TAU * self.offroad_phase).sin();
        }
        if !airborne_light && tel.flat_tyre_level > 0.01 && v > 1.0 && cfg.ffb_road > 0.01 {
            self.tyre_phase = (self.tyre_phase + dt * (v / 2.1).min(18.0)) % 1.0;
            detail += tel.flat_tyre_level.clamp(0.0, 0.08)
                * moving
                * cfg.ffb_road
                * (TAU * self.tyre_phase).sin();
        }

        // 4. Engine RPM hum, gear-shift kick, and ABS pulse.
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
            if brake >= 0.85 && v >= 8.0 && !airborne_light {
                self.abs_phase = (self.abs_phase + dt * 15.0) % 1.0;
                detail += 0.09 * cfg.ffb_engine * (TAU * self.abs_phase).sin();
            }
        }

        // 5. Dual-lane slew limiter (smooth main lane, crisp capped detail lane) + soft clip.
        let main_step = 3.2 * dt;
        self.last_main += (main_target - self.last_main).clamp(-main_step, main_step);
        let detail_clamped = detail.clamp(-0.45, 0.45);
        let detail_step = 18.0 * dt;
        self.last_detail += (detail_clamped - self.last_detail).clamp(-detail_step, detail_step);

        let sign = if cfg.ffb_invert { -1.0 } else { 1.0 };
        let raw_total = (self.last_main + self.last_detail) * cfg.ffb_gain.clamp(0.0, 1.0) * fade;
        // Soft saturation so high forces compress gracefully instead of flat-clipping.
        let constant = (raw_total.tanh() * sign).clamp(-1.0, 1.0);
        let hw_spring = if airborne_light {
            0.05
        } else {
            (0.08 + 0.14 * high) * cfg.ffb_spring * cfg.ffb_gain * fade
        };
        let hw_damper = (0.12 + 0.18 * (1.0 - rolling)) * cfg.ffb_damper * cfg.ffb_gain * fade;

        FfbCommand {
            constant,
            spring: hw_spring.clamp(0.0, 0.6),
            damper: hw_damper.clamp(0.0, 0.6),
        }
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
        for _ in 0..100 {
            cmd = eng.tick(&cfg, &tel, 0.4, 0.5, 0.0, 0.01);
        }
        assert!(cmd.constant.abs() > 0.05);
        // Pause zeroes immediately.
        let paused = WheelTelemetry {
            paused: true,
            ..tel
        };
        assert_eq!(
            eng.tick(&cfg, &paused, 0.4, 0.5, 0.0, 0.01),
            FfbCommand::default()
        );
    }

    #[test]
    fn steering_right_produces_left_centering_force_and_inverts_when_requested() {
        let mut eng = FfbEngine::default();
        let cfg = WheelConfig {
            enabled: true,
            ffb_engine: 0.0,
            ffb_road: 0.0,
            ..Default::default()
        };
        let tel = driving_tel(25.0);
        let mut cmd = FfbCommand::default();
        for _ in 0..200 {
            cmd = eng.tick(&cfg, &tel, 0.5, 0.3, 0.0, 0.01);
        }
        assert!(
            cmd.constant < -0.1,
            "steering right should push back left: {}",
            cmd.constant
        );

        let mut eng_inv = FfbEngine::default();
        let cfg_inv = WheelConfig {
            ffb_invert: true,
            ..cfg
        };
        let mut cmd_inv = FfbCommand::default();
        for _ in 0..200 {
            cmd_inv = eng_inv.tick(&cfg_inv, &tel, 0.5, 0.3, 0.0, 0.01);
        }
        assert!(cmd_inv.constant > 0.1);
    }

    #[test]
    fn crash_impact_generates_directional_jolt() {
        let mut eng = FfbEngine::default();
        let cfg = WheelConfig {
            enabled: true,
            ffb_spring: 0.0,
            ffb_damper: 0.0,
            ffb_engine: 0.0,
            ffb_road: 0.0,
            ffb_impact: 1.0,
            ..Default::default()
        };
        let mut tel = driving_tel(20.0);
        // Warm up fade-in.
        for _ in 0..120 {
            eng.tick(&cfg, &tel, 0.0, 0.0, 0.0, 0.01);
        }
        tel.impact_delta = 6.0;
        tel.impact_side = 1.0;
        let _ = eng.tick(&cfg, &tel, 0.0, 0.0, 0.0, 0.01);
        tel.impact_delta = 0.0;
        let cmd = eng.tick(&cfg, &tel, 0.0, 0.0, 0.0, 0.02);
        assert!(
            cmd.constant.abs() > 0.05,
            "impact should create a jolt: {}",
            cmd.constant
        );
    }
}
