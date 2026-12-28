//! Zero-dependency Linux `evdev` + `EV_FF` wheel, pedals, H-shifter, and FFB backend.
//!
//! Scans `/dev/input/event*` for an FFB-capable steering wheel (ignoring standard Xbox/PlayStation
//! gamepads unless explicitly named) plus any auxiliary USB pedals/H-shifter/handbrake devices.

use std::ffi::{c_int, c_ulong, c_void};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

use super::types::{FfbCommand, RawDeviceState};

const O_NONBLOCK: i32 = 0x800;

const EV_KEY: usize = 0x01;
const EV_ABS: usize = 0x03;
const EV_FF: usize = 0x15;

const FF_CONSTANT: u16 = 0x52;
const FF_SPRING: u16 = 0x53;
const FF_DAMPER: u16 = 0x55;
const FF_AUTOCENTER: u16 = 0x61;

const ABS_X: u32 = 0x00;
const ABS_Y: u32 = 0x01;
const ABS_Z: u32 = 0x02;
const ABS_RX: u32 = 0x03;
const ABS_RY: u32 = 0x04;
const ABS_RZ: u32 = 0x05;
const ABS_THROTTLE: u32 = 0x06;
const ABS_RUDDER: u32 = 0x07;
const ABS_WHEEL: u32 = 0x08;
const ABS_GAS: u32 = 0x09;
const ABS_BRAKE: u32 = 0x0a;

const EVIOCSFF: c_ulong = 0x4030_4580;
const EVIOCRMFF: c_ulong = 0x4004_4581;
const EVIOCGEFFECTS: c_ulong = 0x8004_4584;

const fn ioc_read(nr: u32, size: u32) -> c_ulong {
    ((2u32 << 30) | (size << 16) | ((b'E' as u32) << 8) | nr) as c_ulong
}

const fn eviocgname(len: u32) -> c_ulong {
    ioc_read(0x06, len)
}

const fn eviocgkey(len: u32) -> c_ulong {
    ioc_read(0x18, len)
}

const fn eviocgbit(ev: u32, len: u32) -> c_ulong {
    ioc_read(0x20 + ev, len)
}

const fn eviocgabs(abs: u32) -> c_ulong {
    ioc_read(0x40 + abs, 24)
}

unsafe extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputAbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputEvent {
    tv_sec: i64,
    tv_usec: i64,
    ev_type: u16,
    code: u16,
    value: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FfEffect {
    ev_type: u16,
    id: i16,
    direction: u16,
    trigger_button: u16,
    trigger_interval: u16,
    replay_length: u16,
    replay_delay: u16,
    _pad: u16,
    u: [u8; 32],
}

impl FfEffect {
    fn constant(id: i16, level: i16) -> Self {
        let mut u = [0u8; 32];
        u[0..2].copy_from_slice(&level.to_le_bytes());
        Self {
            ev_type: FF_CONSTANT,
            id,
            direction: 0x4000, // 90 deg right
            trigger_button: 0,
            trigger_interval: 0,
            replay_length: 0, // infinite until stopped/updated
            replay_delay: 0,
            _pad: 0,
            u,
        }
    }

    fn condition(ev_type: u16, id: i16, coeff: i16) -> Self {
        // struct ff_condition_effect: right_sat(u16), left_sat(u16), right_coeff(i16), left_coeff(i16), deadband(u16), center(i16)
        let mut u = [0u8; 32];
        let sat = 0x7fffu16;
        u[0..2].copy_from_slice(&sat.to_le_bytes());
        u[2..4].copy_from_slice(&sat.to_le_bytes());
        u[4..6].copy_from_slice(&coeff.to_le_bytes());
        u[6..8].copy_from_slice(&coeff.to_le_bytes());
        Self {
            ev_type,
            id,
            direction: 0x4000,
            trigger_button: 0,
            trigger_interval: 0,
            replay_length: 0,
            replay_delay: 0,
            _pad: 0,
            u,
        }
    }
}

fn bit_set(bits: &[u8], bit: usize) -> bool {
    let idx = bit / 8;
    idx < bits.len() && (bits[idx] & (1u8 << (bit % 8))) != 0
}

fn is_standard_gamepad_name(name: &str) -> bool {
    let lo = name.to_ascii_lowercase();
    lo.contains("xbox")
        || lo.contains("xinput")
        || lo.contains("x-box")
        || lo.contains("dualsense")
        || lo.contains("dualshock")
        || lo.contains("wireless controller")
        || lo.contains("pro controller")
        || lo.contains("steam deck")
        || lo.contains("8bitdo")
}

fn looks_like_wheel_or_sim(name: &str) -> bool {
    let lo = name.to_ascii_lowercase();
    lo.contains("wheel")
        || lo.contains("steering")
        || lo.contains("pedal")
        || lo.contains("shifter")
        || lo.contains("handbrake")
        || lo.contains("g29")
        || lo.contains("g920")
        || lo.contains("g923")
        || lo.contains("g27")
        || lo.contains("g25")
        || lo.contains("dfgt")
        || lo.contains("t150")
        || lo.contains("t248")
        || lo.contains("t300")
        || lo.contains("t500")
        || lo.contains("ts-pc")
        || lo.contains("t-gt")
        || lo.contains("fanatec")
        || lo.contains("moza")
        || lo.contains("simagic")
        || lo.contains("simucube")
        || lo.contains("cammus")
        || lo.contains("vrs")
        || lo.contains("heusinkveld")
        || lo.contains("th8")
        || lo.contains("logitech")
        || lo.contains("thrustmaster")
}

/// Maps up to 8 Linux ABS codes onto our standard 0..8 axis slots.
const AXIS_SOURCES: [(usize, [u32; 2]); 8] = [
    (0, [ABS_X, ABS_WHEEL]),
    (1, [ABS_Y, ABS_GAS]),
    (2, [ABS_Z, u32::MAX]),
    (3, [ABS_RX, u32::MAX]),
    (4, [ABS_RY, u32::MAX]),
    (5, [ABS_RZ, ABS_BRAKE]),
    (6, [ABS_THROTTLE, u32::MAX]),
    (7, [ABS_RUDDER, u32::MAX]),
];

struct EvDevice {
    file: File,
    name: String,
    axis_codes: [Option<u32>; 8],
    button_codes: Vec<u16>,
    ffb_const: bool,
    ffb_spring: bool,
    ffb_damper: bool,
    eff_const: Option<i16>,
    eff_spring: Option<i16>,
    eff_damper: Option<i16>,
    last_const: i16,
    last_spring: i16,
    last_damper: i16,
    playing: bool,
}

impl EvDevice {
    fn open(path: &Path, writable: bool) -> Option<Self> {
        let mut opts = OpenOptions::new();
        opts.read(true).custom_flags(O_NONBLOCK);
        if writable {
            opts.write(true);
        }
        let file = opts.open(path).ok().or_else(|| {
            if writable {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(O_NONBLOCK)
                    .open(path)
                    .ok()
            } else {
                None
            }
        })?;
        let fd = file.as_raw_fd();

        let mut name_buf = [0u8; 128];
        let n = unsafe { ioctl(fd, eviocgname(name_buf.len() as u32), name_buf.as_mut_ptr()) };
        if n < 0 {
            return None;
        }
        let end = name_buf
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(name_buf.len());
        let name = String::from_utf8_lossy(&name_buf[..end]).trim().to_owned();
        if name.is_empty() {
            return None;
        }

        let mut ev_bits = [0u8; 4];
        if unsafe { ioctl(fd, eviocgbit(0, ev_bits.len() as u32), ev_bits.as_mut_ptr()) } < 0 {
            return None;
        }
        let has_abs = bit_set(&ev_bits, EV_ABS);
        let has_key = bit_set(&ev_bits, EV_KEY);
        if !has_abs && !has_key {
            return None;
        }

        let mut abs_bits = [0u8; 8];
        let mut axis_codes = [None; 8];
        if has_abs
            && unsafe {
                ioctl(
                    fd,
                    eviocgbit(EV_ABS as u32, abs_bits.len() as u32),
                    abs_bits.as_mut_ptr(),
                )
            } >= 0
        {
            for (slot, candidates) in AXIS_SOURCES {
                for code in candidates {
                    if code != u32::MAX && bit_set(&abs_bits, code as usize) {
                        axis_codes[slot] = Some(code);
                        break;
                    }
                }
            }
        }

        let mut key_bits = [0u8; 96]; // covers up to key code 767 (BTN_JOYSTICK..BTN_TRIGGER_HAPPY)
        let mut button_codes = Vec::new();
        if has_key
            && unsafe {
                ioctl(
                    fd,
                    eviocgbit(EV_KEY as u32, key_bits.len() as u32),
                    key_bits.as_mut_ptr(),
                )
            } >= 0
        {
            // Joystick / wheel / gamepad / trigger-happy buttons: 0x120..=0x15f and 0x2c0..=0x2e7
            for code in (0x120u16..=0x15f).chain(0x2c0u16..=0x2e7) {
                if bit_set(&key_bits, code as usize) && button_codes.len() < 128 {
                    button_codes.push(code);
                }
            }
        }

        if axis_codes.iter().all(Option::is_none) && button_codes.is_empty() {
            return None;
        }

        let mut ffb_const = false;
        let mut ffb_spring = false;
        let mut ffb_damper = false;
        if writable && bit_set(&ev_bits, EV_FF) {
            let mut max_effects: c_int = 0;
            let mut ff_bits = [0u8; 16];
            if unsafe { ioctl(fd, EVIOCGEFFECTS, &mut max_effects) } >= 0
                && max_effects > 0
                && unsafe {
                    ioctl(
                        fd,
                        eviocgbit(EV_FF as u32, ff_bits.len() as u32),
                        ff_bits.as_mut_ptr(),
                    )
                } >= 0
            {
                ffb_const = bit_set(&ff_bits, FF_CONSTANT as usize);
                ffb_spring = bit_set(&ff_bits, FF_SPRING as usize);
                ffb_damper = bit_set(&ff_bits, FF_DAMPER as usize);
            }
        }

        Some(Self {
            file,
            name,
            axis_codes,
            button_codes,
            ffb_const,
            ffb_spring,
            ffb_damper,
            eff_const: None,
            eff_spring: None,
            eff_damper: None,
            last_const: 0,
            last_spring: 0,
            last_damper: 0,
            playing: false,
        })
    }

    fn init_ffb(&mut self) {
        if !self.ffb_const {
            return;
        }
        // Turn off hardware auto-centering so our FFB engine owns steering feel.
        let autocenter = InputEvent {
            tv_sec: 0,
            tv_usec: 0,
            ev_type: EV_FF as u16,
            code: FF_AUTOCENTER,
            value: 0,
        };
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&autocenter as *const InputEvent).cast::<u8>(),
                size_of::<InputEvent>(),
            )
        };
        let _ = self.file.write_all(bytes);

        let fd = self.file.as_raw_fd();
        let mut eff = FfEffect::constant(-1, 0);
        if unsafe { ioctl(fd, EVIOCSFF, &mut eff) } >= 0 {
            self.eff_const = Some(eff.id);
        }
        if self.ffb_spring {
            let mut sp = FfEffect::condition(FF_SPRING, -1, 0);
            if unsafe { ioctl(fd, EVIOCSFF, &mut sp) } >= 0 {
                self.eff_spring = Some(sp.id);
            }
        }
        if self.ffb_damper {
            let mut dm = FfEffect::condition(FF_DAMPER, -1, 0);
            if unsafe { ioctl(fd, EVIOCSFF, &mut dm) } >= 0 {
                self.eff_damper = Some(dm.id);
            }
        }
    }

    fn write_play(&mut self, id: i16, play: bool) {
        let ev = InputEvent {
            tv_sec: 0,
            tv_usec: 0,
            ev_type: EV_FF as u16,
            code: id as u16,
            value: i32::from(play),
        };
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&ev as *const InputEvent).cast::<u8>(),
                size_of::<InputEvent>(),
            )
        };
        let _ = self.file.write_all(bytes);
    }

    fn apply_ffb(&mut self, cmd: FfbCommand) {
        let Some(cid) = self.eff_const else { return };
        let c_level = (cmd.constant.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let s_coeff = (cmd.spring.clamp(0.0, 1.0) * 32767.0).round() as i16;
        let d_coeff = (cmd.damper.clamp(0.0, 1.0) * 32767.0).round() as i16;
        let want_play = c_level != 0 || s_coeff != 0 || d_coeff != 0;

        let fd = self.file.as_raw_fd();
        if c_level != self.last_const {
            let mut eff = FfEffect::constant(cid, c_level);
            if unsafe { ioctl(fd, EVIOCSFF, &mut eff) } >= 0 {
                self.last_const = c_level;
            }
        }
        if let Some(sid) = self.eff_spring
            && s_coeff != self.last_spring
        {
            let mut eff = FfEffect::condition(FF_SPRING, sid, s_coeff);
            if unsafe { ioctl(fd, EVIOCSFF, &mut eff) } >= 0 {
                self.last_spring = s_coeff;
            }
        }
        if let Some(did) = self.eff_damper
            && d_coeff != self.last_damper
        {
            let mut eff = FfEffect::condition(FF_DAMPER, did, d_coeff);
            if unsafe { ioctl(fd, EVIOCSFF, &mut eff) } >= 0 {
                self.last_damper = d_coeff;
            }
        }
        if want_play && !self.playing {
            self.write_play(cid, true);
            if let Some(sid) = self.eff_spring {
                self.write_play(sid, true);
            }
            if let Some(did) = self.eff_damper {
                self.write_play(did, true);
            }
            self.playing = true;
        } else if !want_play && self.playing {
            self.stop_ffb();
        }
    }

    fn stop_ffb(&mut self) {
        if let Some(cid) = self.eff_const {
            self.write_play(cid, false);
        }
        if let Some(sid) = self.eff_spring {
            self.write_play(sid, false);
        }
        if let Some(did) = self.eff_damper {
            self.write_play(did, false);
        }
        self.playing = false;
    }

    fn poll_state(&self) -> Option<([f32; 8], [bool; 8], u128)> {
        let fd = self.file.as_raw_fd();
        // Drain pending kernel events so the ring buffer never overflows.
        let mut drain = [InputEvent::default(); 32];
        loop {
            let r = unsafe { read(fd, drain.as_mut_ptr().cast::<c_void>(), size_of_val(&drain)) };
            if r <= 0 {
                break;
            }
        }

        let mut axes = [0.5f32; 8];
        let mut present = [false; 8];
        let mut any_ok = false;
        for (slot, code_opt) in self.axis_codes.iter().enumerate() {
            let Some(code) = *code_opt else { continue };
            let mut info = InputAbsInfo::default();
            if unsafe { ioctl(fd, eviocgabs(code), &mut info) } < 0 {
                return None; // device unplugged
            }
            let span = (i64::from(info.maximum) - i64::from(info.minimum)).max(1) as f64;
            let norm = ((i64::from(info.value) - i64::from(info.minimum)) as f64 / span) as f32;
            axes[slot] = norm.clamp(0.0, 1.0);
            present[slot] = true;
            any_ok = true;
        }

        let mut buttons = 0u128;
        if !self.button_codes.is_empty() {
            let mut key_state = [0u8; 96];
            if unsafe {
                ioctl(
                    fd,
                    eviocgkey(key_state.len() as u32),
                    key_state.as_mut_ptr(),
                )
            } < 0
            {
                return None;
            }
            for (idx, &code) in self.button_codes.iter().enumerate() {
                if bit_set(&key_state, code as usize) {
                    buttons |= 1u128 << idx;
                }
            }
            any_ok = true;
        }
        any_ok.then_some((axes, present, buttons))
    }
}

impl Drop for EvDevice {
    fn drop(&mut self) {
        self.stop_ffb();
        let fd = self.file.as_raw_fd();
        for id in [self.eff_const, self.eff_spring, self.eff_damper]
            .into_iter()
            .flatten()
        {
            unsafe { ioctl(fd, EVIOCRMFF, c_int::from(id)) };
        }
    }
}

pub struct Backend {
    primary: Option<EvDevice>,
    aux: Vec<EvDevice>,
    last_scan: Option<Instant>,
    wanted_name: String,
}

impl Backend {
    pub fn new() -> Self {
        Self {
            primary: None,
            aux: Vec::new(),
            last_scan: None,
            wanted_name: String::new(),
        }
    }

    pub fn set_device_filter(&mut self, wanted: &str) {
        if self.wanted_name != wanted {
            self.wanted_name = wanted.to_owned();
            self.primary = None;
            self.aux.clear();
            self.last_scan = None;
        }
    }

    pub fn stop_ffb(&mut self) {
        if let Some(p) = self.primary.as_mut() {
            p.stop_ffb();
        }
    }

    fn scan(&mut self) {
        let Ok(entries) = std::fs::read_dir("/dev/input") else {
            return;
        };
        let mut paths: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("event"))
            })
            .collect();
        paths.sort();

        let filter = self.wanted_name.trim().to_ascii_lowercase();
        let mut candidates = Vec::new();
        for path in paths {
            if let Some(dev) = EvDevice::open(&path, true) {
                let is_pad = is_standard_gamepad_name(&dev.name);
                if filter.is_empty() && is_pad {
                    continue;
                }
                candidates.push(dev);
            }
        }

        // Choose primary wheel: explicit name match > FFB wheel > sim-named device.
        let primary_idx = if !filter.is_empty() {
            candidates
                .iter()
                .position(|d| d.name.to_ascii_lowercase().contains(&filter))
        } else {
            candidates.iter().position(|d| d.ffb_const).or_else(|| {
                candidates
                    .iter()
                    .position(|d| looks_like_wheel_or_sim(&d.name) && d.axis_codes[0].is_some())
            })
        };

        if let Some(idx) = primary_idx {
            let mut primary = candidates.remove(idx);
            primary.init_ffb();
            crate::log(&format!(
                "wheel(evdev): connected '{}' (ffb_const={}, ffb_spring={}, ffb_damper={})",
                primary.name, primary.ffb_const, primary.ffb_spring, primary.ffb_damper
            ));
            self.primary = Some(primary);
            self.aux = candidates
                .into_iter()
                .filter(|d| looks_like_wheel_or_sim(&d.name) || !is_standard_gamepad_name(&d.name))
                .take(3)
                .collect();
            for a in &self.aux {
                crate::log(&format!("wheel(evdev): auxiliary device '{}'", a.name));
            }
        }
    }

    pub fn poll(&mut self, enabled: bool) -> RawDeviceState {
        if !enabled {
            self.stop_ffb();
            return RawDeviceState::default();
        }
        if self.primary.is_none()
            && self
                .last_scan
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
        {
            self.last_scan = Some(Instant::now());
            self.scan();
        }
        let Some(primary) = self.primary.as_ref() else {
            return RawDeviceState::default();
        };
        let Some((mut axes, mut present, buttons)) = primary.poll_state() else {
            crate::log(&format!("wheel(evdev): disconnected '{}'", primary.name));
            self.primary = None;
            self.aux.clear();
            return RawDeviceState::default();
        };

        let mut aux_buttons = 0u128;
        let mut has_aux_buttons = false;
        let mut aux_names = Vec::new();
        self.aux.retain(|dev| {
            if let Some((a_axes, a_pres, a_btns)) = dev.poll_state() {
                aux_names.push(dev.name.clone());
                for i in 0..8 {
                    if a_pres[i] && !present[i] {
                        axes[i] = a_axes[i];
                        present[i] = true;
                    }
                }
                if !dev.button_codes.is_empty() {
                    aux_buttons |= a_btns;
                    has_aux_buttons = true;
                }
                true
            } else {
                false
            }
        });

        RawDeviceState {
            connected: true,
            ffb_capable: primary.ffb_const,
            name: primary.name.clone(),
            aux_names,
            axes,
            axis_present: present,
            buttons,
            aux_buttons,
            has_aux_buttons,
        }
    }

    pub fn apply_ffb(&mut self, cmd: FfbCommand) {
        if let Some(p) = self.primary.as_mut() {
            p.apply_ffb(cmd);
        }
    }
}
