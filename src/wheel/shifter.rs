//! Axis shaping, H-pattern shifter & paddle decoder, auto-takeover, and live bind capture.

use std::time::{Duration, Instant};

use super::types::{RawDeviceState, WheelBindTarget, WheelConfig, WheelDriveOut, WheelGearMode};

fn btn_mask(n: u8) -> u128 {
    n.checked_sub(1)
        .and_then(|b| 1u128.checked_shl(u32::from(b)))
        .unwrap_or(0)
}

fn axis_val(raw: &RawDeviceState, idx: i8) -> Option<f32> {
    if idx < 0 {
        return None;
    }
    let i = idx as usize;
    if i < 8 && raw.axis_present[i] {
        Some(raw.axes[i].clamp(0.0, 1.0))
    } else {
        None
    }
}

/// Maps normalized `0..=1` steering axis to `-1..=1` with deadzone, invert, and linearity.
pub fn shape_steer(raw01: f32, deadzone: f32, linearity: f32, invert: bool) -> f32 {
    let mut s = (raw01.clamp(0.0, 1.0) * 2.0 - 1.0).clamp(-1.0, 1.0);
    if invert {
        s = -s;
    }
    let dz = deadzone.clamp(0.0, 0.25);
    let mag = s.abs();
    if mag <= dz {
        return 0.0;
    }
    let n = ((mag - dz) / (1.0 - dz).max(1e-4)).clamp(0.0, 1.0);
    let exp = linearity.clamp(0.5, 2.0);
    s.signum() * n.powf(exp)
}

/// Maps normalized `0..=1` pedal axis to `0..=1` with invert and deadzone.
pub fn shape_pedal(raw01: f32, deadzone: f32, invert: bool) -> f32 {
    let mut v = raw01.clamp(0.0, 1.0);
    if invert {
        v = 1.0 - v;
    }
    let dz = deadzone.clamp(0.0, 0.25);
    if v <= dz {
        0.0
    } else {
        ((v - dz) / (1.0 - dz).max(1e-4)).clamp(0.0, 1.0)
    }
}

const PAD_RECLAIM_MS: u64 = 600;

#[derive(Debug)]
pub struct WheelProcessor {
    prev_buttons: u128,
    h_pos: i8,
    h_engaged: i8,
    h_pending: bool,
    wheel_owns: bool,
    last_wheel_move: Option<Instant>,
    prev_steer: f32,
    prev_gas: f32,
    prev_brake: f32,
}

impl Default for WheelProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl WheelProcessor {
    pub const fn new() -> Self {
        Self {
            prev_buttons: 0,
            h_pos: 0,
            h_engaged: 0,
            h_pending: false,
            wheel_owns: false,
            last_wheel_move: None,
            prev_steer: 0.0,
            prev_gas: 0.0,
            prev_brake: 0.0,
        }
    }

    pub fn reset_takeover(&mut self) {
        self.wheel_owns = false;
        self.last_wheel_move = None;
    }

    /// Notifies the processor when the gamepad was actively moved so pad can smoothly reclaim
    /// control if the wheel has been idle.
    pub fn note_pad_activity(&mut self, pad_moved: bool, now: Instant) {
        if !pad_moved || !self.wheel_owns {
            return;
        }
        let idle = self.last_wheel_move.is_none_or(|t| {
            now.saturating_duration_since(t) >= Duration::from_millis(PAD_RECLAIM_MS)
        });
        if idle {
            self.wheel_owns = false;
        }
    }

    /// Processes a raw device snapshot into normalized driving & shifter commands.
    pub fn process(
        &mut self,
        raw: &RawDeviceState,
        cfg: &WheelConfig,
        now: Instant,
    ) -> WheelDriveOut {
        if !cfg.enabled || !raw.connected {
            self.prev_buttons = 0;
            self.wheel_owns = false;
            return WheelDriveOut::default();
        }

        let steer = axis_val(raw, cfg.axis_steer)
            .map(|v| shape_steer(v, cfg.steer_deadzone, cfg.steer_linearity, cfg.invert_steer))
            .unwrap_or(0.0);
        let gas = axis_val(raw, cfg.axis_gas)
            .map(|v| shape_pedal(v, cfg.pedal_deadzone, cfg.invert_gas))
            .unwrap_or(0.0);
        let brake = axis_val(raw, cfg.axis_brake)
            .map(|v| shape_pedal(v, cfg.pedal_deadzone, cfg.invert_brake))
            .unwrap_or(0.0);
        let clutch = axis_val(raw, cfg.axis_clutch)
            .map(|v| shape_pedal(v, cfg.pedal_deadzone, cfg.invert_clutch))
            .unwrap_or(0.0);
        let mut handbrake = axis_val(raw, cfg.axis_handbrake)
            .map(|v| shape_pedal(v, cfg.pedal_deadzone, cfg.invert_handbrake))
            .unwrap_or(0.0);

        let b = raw.buttons;
        let held = |n: u8| {
            let m = btn_mask(n);
            m != 0 && (b & m) != 0
        };
        let rose = |n: u8| {
            let m = btn_mask(n);
            m != 0 && (b & m) != 0 && (self.prev_buttons & m) == 0
        };

        if held(cfg.btn_handbrake) {
            handbrake = 1.0;
        }

        // Auto-takeover: any real movement on steering, pedals, or wheel buttons claims driving.
        let moved = (steer - self.prev_steer).abs() > 0.025
            || (gas - self.prev_gas).abs() > 0.04
            || (brake - self.prev_brake).abs() > 0.04
            || steer.abs() > 0.04
            || gas > 0.05
            || brake > 0.05
            || b != self.prev_buttons;
        self.prev_steer = steer;
        self.prev_gas = gas;
        self.prev_brake = brake;
        if moved {
            self.wheel_owns = true;
            self.last_wheel_move = Some(now);
        }

        // H-shifter reads auxiliary USB shifter buttons when present, otherwise wheel buttons.
        let lever_bits = if raw.has_aux_buttons {
            raw.aux_buttons
        } else {
            b
        };
        let clutch_in = clutch >= cfg.clutch_threshold.clamp(0.15, 0.95);
        let new_pos = cfg
            .shifter_btns
            .iter()
            .position(|&n| {
                let m = btn_mask(n);
                m != 0 && (lever_bits & m) != 0
            })
            .map(|i| if i == 0 { -1i8 } else { i as i8 })
            .unwrap_or(0);
        if new_pos != self.h_pos {
            self.h_pos = new_pos;
            if new_pos == 0 {
                self.h_engaged = 0;
                self.h_pending = false;
            } else if !cfg.require_clutch || clutch_in {
                self.h_engaged = new_pos;
                self.h_pending = false;
            } else {
                self.h_engaged = 0;
                self.h_pending = true;
            }
        } else if self.h_pending && self.h_pos != 0 && clutch_in {
            self.h_engaged = self.h_pos;
            self.h_pending = false;
        }

        let mut paddle_delta = 0;
        if rose(cfg.btn_paddle_up) {
            paddle_delta += 1;
        }
        if rose(cfg.btn_paddle_down) {
            paddle_delta -= 1;
        }

        let out = WheelDriveOut {
            active: self.wheel_owns,
            steer,
            angle_deg: steer * (cfg.wheel_range_deg.clamp(180.0, 1080.0) * 0.5),
            gas,
            brake,
            clutch,
            handbrake,
            h_gear: (cfg.gear_mode == WheelGearMode::HPattern).then_some(self.h_engaged),
            clutch_disengaged: cfg.gear_mode != WheelGearMode::Automatic && clutch_in,
            paddle_delta,
            signal_left_edge: rose(cfg.btn_signal_left),
            signal_right_edge: rose(cfg.btn_signal_right),
            hazards_edge: rose(cfg.btn_hazards),
            cruise_edge: rose(cfg.btn_cruise),
            horn_held: held(cfg.btn_horn),
            look_back_held: held(cfg.btn_look_back),
        };
        self.prev_buttons = b;
        out
    }
}

/// Live press/move-to-bind capture state for wheel axes, buttons, and H-shifter gates.
#[derive(Debug, Default)]
pub struct WheelBindCapture {
    pub target: Option<WheelBindTarget>,
    baseline_axes: [f32; 8],
    baseline_buttons: u128,
    baseline_aux: u128,
    primed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapturedBind {
    Axis(i8),
    Button(u8),
}

impl WheelBindCapture {
    pub fn start(&mut self, target: WheelBindTarget) {
        self.target = Some(target);
        self.primed = false;
    }

    pub fn cancel(&mut self) {
        self.target = None;
        self.primed = false;
    }

    /// Polls raw wheel state and returns the first axis moved `> 0.25` or button pressed.
    pub fn poll(&mut self, raw: &RawDeviceState) -> Option<(WheelBindTarget, CapturedBind)> {
        let target = self.target?;
        if !raw.connected {
            return None;
        }
        if !self.primed {
            self.baseline_axes = raw.axes;
            self.baseline_buttons = raw.buttons;
            self.baseline_aux = raw.aux_buttons;
            self.primed = true;
            return None;
        }
        if target.is_axis() {
            let mut best: Option<(usize, f32)> = None;
            for i in 0..8 {
                if !raw.axis_present[i] {
                    continue;
                }
                let d = (raw.axes[i] - self.baseline_axes[i]).abs();
                if d > 0.22 && best.is_none_or(|(_, bd)| d > bd) {
                    best = Some((i, d));
                }
            }
            if let Some((idx, _)) = best {
                self.target = None;
                self.primed = false;
                return Some((target, CapturedBind::Axis(idx as i8)));
            }
        } else {
            let (cur, base) = if target.is_shifter() && raw.has_aux_buttons {
                (raw.aux_buttons, self.baseline_aux)
            } else {
                (raw.buttons, self.baseline_buttons)
            };
            let rising = cur & !base;
            if rising != 0 {
                let bit = rising.trailing_zeros() as u8;
                self.target = None;
                self.primed = false;
                return Some((target, CapturedBind::Button(bit + 1)));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steering_and_pedal_shaping_handle_deadzone_and_invert() {
        assert_eq!(shape_steer(0.5, 0.02, 1.0, false), 0.0);
        assert!((shape_steer(1.0, 0.02, 1.0, false) - 1.0).abs() < 1e-4);
        assert!((shape_steer(1.0, 0.02, 1.0, true) + 1.0).abs() < 1e-4);
        assert_eq!(shape_pedal(1.0, 0.02, true), 0.0);
        assert!((shape_pedal(0.0, 0.02, true) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn h_shifter_decodes_gates_and_respects_require_clutch() {
        let mut cfg = WheelConfig {
            enabled: true,
            gear_mode: WheelGearMode::HPattern,
            require_clutch: true,
            shifter_btns: [13, 8, 9, 10, 11, 12, 14],
            axis_clutch: 6,
            invert_clutch: true,
            ..Default::default()
        };
        let mut raw = RawDeviceState {
            connected: true,
            axis_present: [true; 8],
            axes: [0.5, 1.0, 1.0, 0.5, 0.5, 1.0, 1.0, 1.0], // clutch unpressed (inverted)
            ..Default::default()
        };
        let mut proc = WheelProcessor::new();
        let t0 = Instant::now();

        // Engage 2nd gate (btn 9) without clutch -> stays in neutral (0).
        raw.buttons = 1u128 << 8;
        assert_eq!(proc.process(&raw, &cfg, t0).h_gear, Some(0));

        // Press clutch -> engages 2nd!
        raw.axes[6] = 0.0;
        assert_eq!(proc.process(&raw, &cfg, t0).h_gear, Some(2));

        // Release clutch -> stays in 2nd.
        raw.axes[6] = 1.0;
        assert_eq!(proc.process(&raw, &cfg, t0).h_gear, Some(2));

        // Move to neutral -> drops to 0 even without clutch.
        raw.buttons = 0;
        assert_eq!(proc.process(&raw, &cfg, t0).h_gear, Some(0));

        // Separate USB shifter aux_buttons takes priority over wheel buttons.
        cfg.require_clutch = false;
        raw.has_aux_buttons = true;
        raw.aux_buttons = 1u128 << 12; // btn 13 = R
        assert_eq!(proc.process(&raw, &cfg, t0).h_gear, Some(-1));
    }

    #[test]
    fn bind_capture_detects_moved_axis_and_pressed_button() {
        let mut cap = WheelBindCapture::default();
        let mut raw = RawDeviceState {
            connected: true,
            axis_present: [true; 8],
            axes: [0.5; 8],
            ..Default::default()
        };
        cap.start(WheelBindTarget::AxisGas);
        assert_eq!(cap.poll(&raw), None);
        raw.axes[1] = 0.1;
        assert_eq!(
            cap.poll(&raw),
            Some((WheelBindTarget::AxisGas, CapturedBind::Axis(1)))
        );

        cap.start(WheelBindTarget::BtnPaddleUp);
        assert_eq!(cap.poll(&raw), None);
        raw.buttons = 1u128 << 4; // button 5
        assert_eq!(
            cap.poll(&raw),
            Some((WheelBindTarget::BtnPaddleUp, CapturedBind::Button(5)))
        );
    }
}
