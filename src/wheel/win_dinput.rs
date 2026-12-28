//! Zero-dependency Windows DirectInput8 (`dinput8.dll`) wheel, pedals, H-shifter, and FFB backend.
//!
//! Dynamically loads `dinput8.dll` at runtime (`LoadLibraryA` + `GetProcAddress`) and talks to
//! `IDirectInput8W` / `IDirectInputDevice8W` / `IDirectInputEffect` via raw COM vtables.

#![allow(non_snake_case, dead_code)]

use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use super::types::{FfbCommand, RawDeviceState};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

const IID_IDIRECTINPUT8W: Guid = Guid {
    d1: 0xBF79_8031,
    d2: 0x483A,
    d3: 0x4DA2,
    d4: [0xAA, 0x99, 0x5D, 0x64, 0xED, 0x36, 0x97, 0x00],
};
const GUID_XAXIS: Guid = Guid {
    d1: 0xA36D_02E0,
    d2: 0xC9F3,
    d3: 0x11CF,
    d4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
};
const GUID_YAXIS: Guid = Guid {
    d1: 0xA36D_02E1,
    d2: 0xC9F3,
    d3: 0x11CF,
    d4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
};
const GUID_ZAXIS: Guid = Guid {
    d1: 0xA36D_02E2,
    d2: 0xC9F3,
    d3: 0x11CF,
    d4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
};
const GUID_RXAXIS: Guid = Guid {
    d1: 0xA36D_02F4,
    d2: 0xC9F3,
    d3: 0x11CF,
    d4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
};
const GUID_RYAXIS: Guid = Guid {
    d1: 0xA36D_02F5,
    d2: 0xC9F3,
    d3: 0x11CF,
    d4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
};
const GUID_RZAXIS: Guid = Guid {
    d1: 0xA36D_02E3,
    d2: 0xC9F3,
    d3: 0x11CF,
    d4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
};
const GUID_SLIDER: Guid = Guid {
    d1: 0xA36D_02E4,
    d2: 0xC9F3,
    d3: 0x11CF,
    d4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
};
const GUID_POV: Guid = Guid {
    d1: 0xA36D_02F2,
    d2: 0xC9F3,
    d3: 0x11CF,
    d4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
};
const GUID_CONSTANTFORCE: Guid = Guid {
    d1: 0x1354_1C20,
    d2: 0x8E33,
    d3: 0x11D0,
    d4: [0x9A, 0xD0, 0x00, 0xA0, 0xC9, 0xA0, 0x6E, 0x35],
};
const GUID_SPRING: Guid = Guid {
    d1: 0x1354_1C27,
    d2: 0x8E33,
    d3: 0x11D0,
    d4: [0x9A, 0xD0, 0x00, 0xA0, 0xC9, 0xA0, 0x6E, 0x35],
};
const GUID_DAMPER: Guid = Guid {
    d1: 0x1354_1C28,
    d2: 0x8E33,
    d3: 0x11D0,
    d4: [0x9A, 0xD0, 0x00, 0xA0, 0xC9, 0xA0, 0x6E, 0x35],
};

const DIRECTINPUT_VERSION: u32 = 0x0800;
const DI8DEVCLASS_GAMECTRL: u32 = 4;
const DIEDFL_ATTACHEDONLY: u32 = 0x0000_0001;
const DIEDFL_FORCEFEEDBACK: u32 = 0x0000_0100;
const DIENUM_CONTINUE: i32 = 1;
const DIDF_ABSAXIS: u32 = 0x0000_0001;
const DIDFT_AXIS: u32 = 0x0000_0003;
const DIDFT_BUTTON: u32 = 0x0000_000C;
const DIDFT_POV: u32 = 0x0000_0010;
const DIDFT_ANYINSTANCE: u32 = 0x00FF_FF00;
const DIDFT_OPTIONAL: u32 = 0x8000_0000;
const DIDOI_ASPECTPOSITION: u32 = 0x0000_0100;
const DIPH_DEVICE: u32 = 0;
const DIPH_BYOFFSET: u32 = 1;
const DIPROP_RANGE: usize = 4;
const DIPROP_AUTOCENTER: usize = 9;
const DISCL_EXCLUSIVE: u32 = 0x0000_0001;
const DISCL_NONEXCLUSIVE: u32 = 0x0000_0002;
const DISCL_FOREGROUND: u32 = 0x0000_0004;
const DISCL_BACKGROUND: u32 = 0x0000_0008;
const DIEFF_CARTESIAN: u32 = 0x0000_0010;
const DIEFF_OBJECTOFFSETS: u32 = 0x0000_0002;
const DIEB_NOTRIGGER: u32 = 0xFFFF_FFFF;
const DIEP_TYPESPECIFICPARAMS: u32 = 0x0000_0100;
const DIEP_START: u32 = 0x2000_0000;
const DIERR_INPUTLOST: i32 = 0x8007_001Eu32 as i32;
const DIERR_NOTACQUIRED: i32 = 0x8007_000Cu32 as i32;

#[repr(C)]
struct DiDeviceInstanceW {
    dwSize: u32,
    guidInstance: Guid,
    guidProduct: Guid,
    dwDevType: u32,
    tszInstanceName: [u16; 260],
    tszProductName: [u16; 260],
    guidFFDriver: Guid,
    wUsagePage: u16,
    wUsage: u16,
}

#[repr(C)]
struct DiObjectDataFormat {
    pguid: *const Guid,
    dwOfs: u32,
    dwType: u32,
    dwFlags: u32,
}

#[repr(C)]
struct DiDataFormat {
    dwSize: u32,
    dwObjSize: u32,
    dwFlags: u32,
    dwDataSize: u32,
    dwNumObjs: u32,
    rgodf: *const DiObjectDataFormat,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DiJoyState2 {
    lX: i32,
    lY: i32,
    lZ: i32,
    lRx: i32,
    lRy: i32,
    lRz: i32,
    rglSlider: [i32; 2],
    rgdwPOV: [u32; 4],
    rgbButtons: [u8; 128],
    lVX: i32,
    lVY: i32,
    lVZ: i32,
    lVRx: i32,
    lVRy: i32,
    lVRz: i32,
    rglVSlider: [i32; 2],
    lAX: i32,
    lAY: i32,
    lAZ: i32,
    lARx: i32,
    lARy: i32,
    lARz: i32,
    rglASlider: [i32; 2],
    lFX: i32,
    lFY: i32,
    lFZ: i32,
    lFRx: i32,
    lFRy: i32,
    lFRz: i32,
    rglFSlider: [i32; 2],
}

impl Default for DiJoyState2 {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
struct DiPropHeader {
    dwSize: u32,
    dwHeaderSize: u32,
    dwObj: u32,
    dwHow: u32,
}

#[repr(C)]
struct DiPropDword {
    diph: DiPropHeader,
    dwData: u32,
}

#[repr(C)]
struct DiPropRange {
    diph: DiPropHeader,
    lMin: i32,
    lMax: i32,
}

#[repr(C)]
struct DiEffect {
    dwSize: u32,
    dwFlags: u32,
    dwDuration: u32,
    dwSamplePeriod: u32,
    dwGain: u32,
    dwTriggerButton: u32,
    dwTriggerRepeatInterval: u32,
    cAxes: u32,
    rgdwAxes: *mut u32,
    rglDirection: *mut i32,
    lpEnvelope: *mut c_void,
    cbTypeSpecificParams: u32,
    lpvTypeSpecificParams: *mut c_void,
    dwStartDelay: u32,
}

#[repr(C)]
struct DiConstantForce {
    lMagnitude: i32,
}

#[repr(C)]
struct DiCondition {
    lOffset: i32,
    lPositiveCoefficient: i32,
    lNegativeCoefficient: i32,
    dwPositiveSaturation: u32,
    dwNegativeSaturation: u32,
    lDeadBand: i32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const u8) -> *mut c_void;
    fn GetProcAddress(hmod: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetCurrentProcessId() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
}

type DirectInput8CreateFn =
    unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void, *mut c_void) -> i32;

unsafe fn com_vtable_fn(obj: *mut c_void, slot: usize) -> usize {
    let vt = unsafe { *(obj as *const *const usize) };
    unsafe { *vt.add(slot) }
}

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { std::mem::transmute(com_vtable_fn(obj, 2)) };
        unsafe { f(obj) };
    }
}

fn wide_to_string(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end]).trim().to_owned()
}

fn is_xbox_pad(name: &str) -> bool {
    let lo = name.to_ascii_lowercase();
    lo.contains("xbox")
        || lo.contains("xinput")
        || lo.contains("dualsense")
        || lo.contains("dualshock")
        || lo.contains("wireless controller")
}

struct EnumItem {
    guid: Guid,
    name: String,
    ffb: bool,
}

unsafe extern "system" fn enum_cb(inst: *const DiDeviceInstanceW, ctx: *mut c_void) -> i32 {
    if !inst.is_null() && !ctx.is_null() {
        let inst = unsafe { &*inst };
        let list = unsafe { &mut *(ctx as *mut Vec<EnumItem>) };
        list.push(EnumItem {
            guid: inst.guidInstance,
            name: wide_to_string(&inst.tszProductName),
            ffb: false,
        });
    }
    DIENUM_CONTINUE
}

fn own_hwnd() -> *mut c_void {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_null() {
        return null_mut();
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, &mut pid) };
    if pid == unsafe { GetCurrentProcessId() } {
        fg
    } else {
        null_mut()
    }
}

struct DiDevice {
    dev: *mut c_void,
    name: String,
    ffb: bool,
    eff_const: *mut c_void,
    eff_spring: *mut c_void,
    eff_damper: *mut c_void,
    last_const: i32,
    last_spring: i32,
    last_damper: i32,
    playing: bool,
}

unsafe impl Send for DiDevice {}

impl DiDevice {
    unsafe fn create(di: *mut c_void, item: &EnumItem, want_ffb: bool) -> Option<Self> {
        let create_dev: unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            *mut *mut c_void,
            *mut c_void,
        ) -> i32 = unsafe { std::mem::transmute(com_vtable_fn(di, 3)) };
        let mut dev: *mut c_void = null_mut();
        if unsafe { create_dev(di, &item.guid, &mut dev, null_mut()) } < 0 || dev.is_null() {
            return None;
        }

        // Build DIJOYSTATE2 data format.
        let axis_guids = [
            GUID_XAXIS,
            GUID_YAXIS,
            GUID_ZAXIS,
            GUID_RXAXIS,
            GUID_RYAXIS,
            GUID_RZAXIS,
            GUID_SLIDER,
            GUID_SLIDER,
        ];
        let s_ofs = offset_of!(DiJoyState2, rglSlider);
        let axis_ofs = [
            offset_of!(DiJoyState2, lX),
            offset_of!(DiJoyState2, lY),
            offset_of!(DiJoyState2, lZ),
            offset_of!(DiJoyState2, lRx),
            offset_of!(DiJoyState2, lRy),
            offset_of!(DiJoyState2, lRz),
            s_ofs,
            s_ofs + 4,
        ];
        let mut objs = Vec::with_capacity(8 + 4 + 128);
        for (g, ofs) in axis_guids.iter().zip(axis_ofs) {
            objs.push(DiObjectDataFormat {
                pguid: g,
                dwOfs: ofs as u32,
                dwType: DIDFT_OPTIONAL | DIDFT_AXIS | DIDFT_ANYINSTANCE,
                dwFlags: DIDOI_ASPECTPOSITION,
            });
        }
        let pov_ofs = offset_of!(DiJoyState2, rgdwPOV);
        for i in 0..4 {
            objs.push(DiObjectDataFormat {
                pguid: &GUID_POV,
                dwOfs: (pov_ofs + 4 * i) as u32,
                dwType: DIDFT_OPTIONAL | DIDFT_POV | DIDFT_ANYINSTANCE,
                dwFlags: 0,
            });
        }
        let btn_ofs = offset_of!(DiJoyState2, rgbButtons);
        for i in 0..128 {
            objs.push(DiObjectDataFormat {
                pguid: null(),
                dwOfs: (btn_ofs + i) as u32,
                dwType: DIDFT_OPTIONAL | DIDFT_BUTTON | DIDFT_ANYINSTANCE,
                dwFlags: 0,
            });
        }
        let fmt = DiDataFormat {
            dwSize: size_of::<DiDataFormat>() as u32,
            dwObjSize: size_of::<DiObjectDataFormat>() as u32,
            dwFlags: DIDF_ABSAXIS,
            dwDataSize: size_of::<DiJoyState2>() as u32,
            dwNumObjs: objs.len() as u32,
            rgodf: objs.as_ptr(),
        };
        let set_fmt: unsafe extern "system" fn(*mut c_void, *const DiDataFormat) -> i32 =
            unsafe { std::mem::transmute(com_vtable_fn(dev, 11)) };
        if unsafe { set_fmt(dev, &fmt) } < 0 {
            unsafe { com_release(dev) };
            return None;
        }

        // Set cooperative level: EXCLUSIVE required for FFB; fallback to BACKGROUND|NONEXCLUSIVE.
        let set_coop: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) -> i32 =
            unsafe { std::mem::transmute(com_vtable_fn(dev, 13)) };
        let hwnd = own_hwnd();
        let mut ffb_ok = false;
        if want_ffb
            && item.ffb
            && !hwnd.is_null()
            && (unsafe { set_coop(dev, hwnd, DISCL_BACKGROUND | DISCL_EXCLUSIVE) } >= 0
                || unsafe { set_coop(dev, hwnd, DISCL_FOREGROUND | DISCL_EXCLUSIVE) } >= 0)
        {
            ffb_ok = true;
        }
        if !ffb_ok {
            let _ = unsafe { set_coop(dev, hwnd, DISCL_BACKGROUND | DISCL_NONEXCLUSIVE) };
        }

        // Normalize all axis ranges to 0..=65535.
        let set_prop: unsafe extern "system" fn(*mut c_void, usize, *const DiPropHeader) -> i32 =
            unsafe { std::mem::transmute(com_vtable_fn(dev, 6)) };
        for ofs in axis_ofs {
            let range = DiPropRange {
                diph: DiPropHeader {
                    dwSize: size_of::<DiPropRange>() as u32,
                    dwHeaderSize: size_of::<DiPropHeader>() as u32,
                    dwObj: ofs as u32,
                    dwHow: DIPH_BYOFFSET,
                },
                lMin: 0,
                lMax: 65535,
            };
            let _ = unsafe { set_prop(dev, DIPROP_RANGE, &range.diph) };
        }

        if ffb_ok {
            let ac = DiPropDword {
                diph: DiPropHeader {
                    dwSize: size_of::<DiPropDword>() as u32,
                    dwHeaderSize: size_of::<DiPropHeader>() as u32,
                    dwObj: 0,
                    dwHow: DIPH_DEVICE,
                },
                dwData: 0, // DIPROPAUTOCENTER_OFF
            };
            let _ = unsafe { set_prop(dev, DIPROP_AUTOCENTER, &ac.diph) };
        }

        let acquire: unsafe extern "system" fn(*mut c_void) -> i32 =
            unsafe { std::mem::transmute(com_vtable_fn(dev, 7)) };
        let _ = unsafe { acquire(dev) };

        let mut d = Self {
            dev,
            name: item.name.clone(),
            ffb: ffb_ok,
            eff_const: null_mut(),
            eff_spring: null_mut(),
            eff_damper: null_mut(),
            last_const: 0,
            last_spring: 0,
            last_damper: 0,
            playing: false,
        };
        if ffb_ok {
            unsafe { d.init_effects() };
        }
        Some(d)
    }

    unsafe fn init_effects(&mut self) {
        let create_eff: unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            *const DiEffect,
            *mut *mut c_void,
            *mut c_void,
        ) -> i32 = unsafe { std::mem::transmute(com_vtable_fn(self.dev, 18)) };

        let mut axis = offset_of!(DiJoyState2, lX) as u32;
        let mut dir = 0i32;

        let mut cf = DiConstantForce { lMagnitude: 0 };
        let eff_c = DiEffect {
            dwSize: size_of::<DiEffect>() as u32,
            dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
            dwDuration: u32::MAX,
            dwSamplePeriod: 0,
            dwGain: 10_000,
            dwTriggerButton: DIEB_NOTRIGGER,
            dwTriggerRepeatInterval: 0,
            cAxes: 1,
            rgdwAxes: &mut axis,
            rglDirection: &mut dir,
            lpEnvelope: null_mut(),
            cbTypeSpecificParams: size_of::<DiConstantForce>() as u32,
            lpvTypeSpecificParams: (&mut cf as *mut DiConstantForce).cast(),
            dwStartDelay: 0,
        };
        let _ = unsafe {
            create_eff(
                self.dev,
                &GUID_CONSTANTFORCE,
                &eff_c,
                &mut self.eff_const,
                null_mut(),
            )
        };

        let mut cond = DiCondition {
            lOffset: 0,
            lPositiveCoefficient: 0,
            lNegativeCoefficient: 0,
            dwPositiveSaturation: 10_000,
            dwNegativeSaturation: 10_000,
            lDeadBand: 0,
        };
        let eff_cond = DiEffect {
            dwSize: size_of::<DiEffect>() as u32,
            dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
            dwDuration: u32::MAX,
            dwSamplePeriod: 0,
            dwGain: 10_000,
            dwTriggerButton: DIEB_NOTRIGGER,
            dwTriggerRepeatInterval: 0,
            cAxes: 1,
            rgdwAxes: &mut axis,
            rglDirection: &mut dir,
            lpEnvelope: null_mut(),
            cbTypeSpecificParams: size_of::<DiCondition>() as u32,
            lpvTypeSpecificParams: (&mut cond as *mut DiCondition).cast(),
            dwStartDelay: 0,
        };
        let _ = unsafe {
            create_eff(
                self.dev,
                &GUID_SPRING,
                &eff_cond,
                &mut self.eff_spring,
                null_mut(),
            )
        };
        let _ = unsafe {
            create_eff(
                self.dev,
                &GUID_DAMPER,
                &eff_cond,
                &mut self.eff_damper,
                null_mut(),
            )
        };
        self.ffb = !self.eff_const.is_null();
    }

    fn poll_state(&mut self) -> Option<([f32; 8], [bool; 8], u128)> {
        let poll: unsafe extern "system" fn(*mut c_void) -> i32 =
            unsafe { std::mem::transmute(com_vtable_fn(self.dev, 25)) };
        let acquire: unsafe extern "system" fn(*mut c_void) -> i32 =
            unsafe { std::mem::transmute(com_vtable_fn(self.dev, 7)) };
        let get_state: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32 =
            unsafe { std::mem::transmute(com_vtable_fn(self.dev, 9)) };

        let mut hr = unsafe { poll(self.dev) };
        if hr == DIERR_INPUTLOST || hr == DIERR_NOTACQUIRED {
            let _ = unsafe { acquire(self.dev) };
            hr = unsafe { poll(self.dev) };
        }
        if hr < 0 && hr != 1 {
            return None;
        }
        let mut st = DiJoyState2::default();
        hr = unsafe {
            get_state(
                self.dev,
                size_of::<DiJoyState2>() as u32,
                (&mut st as *mut DiJoyState2).cast(),
            )
        };
        if hr == DIERR_INPUTLOST || hr == DIERR_NOTACQUIRED {
            let _ = unsafe { acquire(self.dev) };
            hr = unsafe {
                get_state(
                    self.dev,
                    size_of::<DiJoyState2>() as u32,
                    (&mut st as *mut DiJoyState2).cast(),
                )
            };
        }
        if hr < 0 {
            return None;
        }

        let raw_axes = [
            st.lX,
            st.lY,
            st.lZ,
            st.lRx,
            st.lRy,
            st.lRz,
            st.rglSlider[0],
            st.rglSlider[1],
        ];
        let mut axes = [0.5f32; 8];
        let present = [true; 8];
        for (dst, raw) in axes.iter_mut().zip(raw_axes) {
            *dst = (raw as f32 / 65535.0).clamp(0.0, 1.0);
        }
        let mut buttons = 0u128;
        for (i, &b) in st.rgbButtons.iter().enumerate() {
            if (b & 0x80) != 0 {
                buttons |= 1u128 << i;
            }
        }
        Some((axes, present, buttons))
    }

    fn apply_ffb(&mut self, cmd: FfbCommand) {
        if self.eff_const.is_null() {
            return;
        }
        let c_mag = (cmd.constant.clamp(-1.0, 1.0) * 10_000.0).round() as i32;
        let s_mag = (cmd.spring.clamp(0.0, 1.0) * 10_000.0).round() as i32;
        let d_mag = (cmd.damper.clamp(0.0, 1.0) * 10_000.0).round() as i32;
        let want_play = c_mag != 0 || s_mag != 0 || d_mag != 0;

        if !want_play {
            if self.playing {
                self.stop_ffb();
            }
            return;
        }

        let mut axis = offset_of!(DiJoyState2, lX) as u32;
        let mut dir = 0i32;

        if c_mag != self.last_const || !self.playing {
            let mut cf = DiConstantForce { lMagnitude: c_mag };
            let eff = DiEffect {
                dwSize: size_of::<DiEffect>() as u32,
                dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
                dwDuration: u32::MAX,
                dwSamplePeriod: 0,
                dwGain: 10_000,
                dwTriggerButton: DIEB_NOTRIGGER,
                dwTriggerRepeatInterval: 0,
                cAxes: 1,
                rgdwAxes: &mut axis,
                rglDirection: &mut dir,
                lpEnvelope: null_mut(),
                cbTypeSpecificParams: size_of::<DiConstantForce>() as u32,
                lpvTypeSpecificParams: (&mut cf as *mut DiConstantForce).cast(),
                dwStartDelay: 0,
            };
            let set_params: unsafe extern "system" fn(*mut c_void, *const DiEffect, u32) -> i32 =
                unsafe { std::mem::transmute(com_vtable_fn(self.eff_const, 6)) };
            let _ =
                unsafe { set_params(self.eff_const, &eff, DIEP_TYPESPECIFICPARAMS | DIEP_START) };
            self.last_const = c_mag;
        }

        for (eff_ptr, val, last) in [
            (self.eff_spring, s_mag, &mut self.last_spring),
            (self.eff_damper, d_mag, &mut self.last_damper),
        ] {
            if !eff_ptr.is_null() && (val != *last || !self.playing) {
                let mut cond = DiCondition {
                    lOffset: 0,
                    lPositiveCoefficient: val,
                    lNegativeCoefficient: val,
                    dwPositiveSaturation: 10_000,
                    dwNegativeSaturation: 10_000,
                    lDeadBand: 0,
                };
                let eff = DiEffect {
                    dwSize: size_of::<DiEffect>() as u32,
                    dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
                    dwDuration: u32::MAX,
                    dwSamplePeriod: 0,
                    dwGain: 10_000,
                    dwTriggerButton: DIEB_NOTRIGGER,
                    dwTriggerRepeatInterval: 0,
                    cAxes: 1,
                    rgdwAxes: &mut axis,
                    rglDirection: &mut dir,
                    lpEnvelope: null_mut(),
                    cbTypeSpecificParams: size_of::<DiCondition>() as u32,
                    lpvTypeSpecificParams: (&mut cond as *mut DiCondition).cast(),
                    dwStartDelay: 0,
                };
                let set_params: unsafe extern "system" fn(
                    *mut c_void,
                    *const DiEffect,
                    u32,
                ) -> i32 = unsafe { std::mem::transmute(com_vtable_fn(eff_ptr, 6)) };
                let _ = unsafe { set_params(eff_ptr, &eff, DIEP_TYPESPECIFICPARAMS | DIEP_START) };
                *last = val;
            }
        }
        self.playing = true;
    }

    fn stop_ffb(&mut self) {
        for eff in [self.eff_const, self.eff_spring, self.eff_damper] {
            if !eff.is_null() {
                let stop: unsafe extern "system" fn(*mut c_void) -> i32 =
                    unsafe { std::mem::transmute(com_vtable_fn(eff, 8)) };
                let _ = unsafe { stop(eff) };
            }
        }
        self.playing = false;
    }
}

impl Drop for DiDevice {
    fn drop(&mut self) {
        self.stop_ffb();
        unsafe {
            com_release(self.eff_const);
            com_release(self.eff_spring);
            com_release(self.eff_damper);
            let unacq: unsafe extern "system" fn(*mut c_void) -> i32 =
                std::mem::transmute(com_vtable_fn(self.dev, 8));
            let _ = unacq(self.dev);
            com_release(self.dev);
        }
    }
}

pub struct Backend {
    di: *mut c_void,
    primary: Option<DiDevice>,
    aux: Vec<DiDevice>,
    last_scan: Option<Instant>,
    wanted_name: String,
    init_tried: bool,
}

unsafe impl Send for Backend {}

impl Backend {
    pub fn new() -> Self {
        Self {
            di: null_mut(),
            primary: None,
            aux: Vec::new(),
            last_scan: None,
            wanted_name: String::new(),
            init_tried: false,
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

    fn ensure_di(&mut self) -> bool {
        if !self.di.is_null() {
            return true;
        }
        if self.init_tried {
            return false;
        }
        self.init_tried = true;
        let hmod = unsafe { LoadLibraryA(b"dinput8.dll\0".as_ptr()) };
        if hmod.is_null() {
            crate::log("wheel(dinput8): dinput8.dll unavailable");
            return false;
        }
        let proc = unsafe { GetProcAddress(hmod, b"DirectInput8Create\0".as_ptr()) };
        if proc.is_null() {
            return false;
        }
        let create_fn: DirectInput8CreateFn = unsafe { std::mem::transmute(proc) };
        let hinst = unsafe { GetModuleHandleW(null()) };
        let hr = unsafe {
            create_fn(
                hinst,
                DIRECTINPUT_VERSION,
                &IID_IDIRECTINPUT8W,
                &mut self.di,
                null_mut(),
            )
        };
        if hr < 0 || self.di.is_null() {
            crate::log(&format!(
                "wheel(dinput8): DirectInput8Create failed ({hr:#x})"
            ));
            self.di = null_mut();
            return false;
        }
        true
    }

    fn scan(&mut self) {
        if !self.ensure_di() {
            return;
        }
        let enum_fn: unsafe extern "system" fn(
            *mut c_void,
            u32,
            unsafe extern "system" fn(*const DiDeviceInstanceW, *mut c_void) -> i32,
            *mut c_void,
            u32,
        ) -> i32 = unsafe { std::mem::transmute(com_vtable_fn(self.di, 4)) };

        let mut all: Vec<EnumItem> = Vec::new();
        let mut ff: Vec<EnumItem> = Vec::new();
        unsafe {
            let _ = enum_fn(
                self.di,
                DI8DEVCLASS_GAMECTRL,
                enum_cb,
                (&mut all as *mut Vec<EnumItem>).cast(),
                DIEDFL_ATTACHEDONLY,
            );
            let _ = enum_fn(
                self.di,
                DI8DEVCLASS_GAMECTRL,
                enum_cb,
                (&mut ff as *mut Vec<EnumItem>).cast(),
                DIEDFL_ATTACHEDONLY | DIEDFL_FORCEFEEDBACK,
            );
        }
        for item in &mut all {
            item.ffb = ff.iter().any(|f| f.guid == item.guid);
        }
        let filter = self.wanted_name.trim().to_ascii_lowercase();
        let primary_idx = if !filter.is_empty() {
            all.iter()
                .position(|d| d.name.to_ascii_lowercase().contains(&filter))
        } else {
            all.iter()
                .position(|d| d.ffb && !is_xbox_pad(&d.name))
                .or_else(|| all.iter().position(|d| !is_xbox_pad(&d.name)))
        };

        if let Some(idx) = primary_idx {
            let item = all.remove(idx);
            if let Some(dev) = unsafe { DiDevice::create(self.di, &item, true) } {
                crate::log(&format!(
                    "wheel(dinput8): connected '{}' (ffb={})",
                    dev.name, dev.ffb
                ));
                self.primary = Some(dev);
                for other in all.into_iter().filter(|d| !is_xbox_pad(&d.name)).take(3) {
                    if let Some(aux_dev) = unsafe { DiDevice::create(self.di, &other, false) } {
                        crate::log(&format!(
                            "wheel(dinput8): auxiliary device '{}'",
                            aux_dev.name
                        ));
                        self.aux.push(aux_dev);
                    }
                }
            }
        }
    }

    pub fn stop_ffb(&mut self) {
        if let Some(p) = self.primary.as_mut() {
            p.stop_ffb();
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
        let Some(primary) = self.primary.as_mut() else {
            return RawDeviceState::default();
        };
        let Some((axes, present, buttons)) = primary.poll_state() else {
            crate::log(&format!("wheel(dinput8): disconnected '{}'", primary.name));
            self.primary = None;
            self.aux.clear();
            return RawDeviceState::default();
        };
        let mut aux_buttons = 0u128;
        let mut has_aux_buttons = false;
        let mut aux_names = Vec::new();
        self.aux.retain_mut(|dev| {
            if let Some((_, _, a_btns)) = dev.poll_state() {
                aux_names.push(dev.name.clone());
                aux_buttons |= a_btns;
                has_aux_buttons = true;
                true
            } else {
                false
            }
        });
        RawDeviceState {
            connected: true,
            ffb_capable: primary.ffb,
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

impl Drop for Backend {
    fn drop(&mut self) {
        self.primary = None;
        self.aux.clear();
        unsafe { com_release(self.di) };
        self.di = null_mut();
    }
}
