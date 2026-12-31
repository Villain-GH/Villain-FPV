//! Cross-platform keyboard hook via `IGameInputReading::GetKeyState` (vtable +0x78).
//! Runs on both Windows (VODKA/LARP) and Linux (PengVIn) without Win32 polling:
//! - Live settings overlay toggle (`F7`) and navigation keys when open
//! - NativeTransmission keyboard shifting (`[`, `]`, `-`, `=`, `0`)
//! - DriveCam `V` long-press toggle

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[cfg(not(windows))]
const GAMEINPUT_SINGLETON_RVA: usize = 0x09ab_15e8;
const KIND_KEYBOARD: u32 = 0x10;
const KIND_GAMEPAD: u32 = 0x4_0000;
const GI_GET_CURRENT_READING_SLOT: usize = 4;
const READING_RELEASE_SLOT: usize = 2;
const READING_GET_INPUT_KIND_SLOT: usize = 3;
const READING_SEQ_SLOT: usize = 4;
const READING_GET_KEY_COUNT_SLOT: usize = 14;
const READING_GET_KEY_STATE_SLOT: usize = 15;
const CACHE_DEDUP_WINDOW: Duration = Duration::from_millis(4);
const MAX_CACHED_KEYS: usize = 32;

const VK_V: u8 = b'V';
const SCAN_V: u32 = 0x2f;
#[cfg(not(unix))]
const VK_CONTROL: u8 = 0x11;
#[cfg(not(unix))]
const VK_MENU: u8 = 0x12;
#[cfg(not(unix))]
const VK_LCONTROL: u8 = 0xA2;
#[cfg(not(unix))]
const VK_RCONTROL: u8 = 0xA3;
#[cfg(not(unix))]
const VK_LMENU: u8 = 0xA4;
#[cfg(not(unix))]
const VK_RMENU: u8 = 0xA5;

/// `GameInputKeyState`.
#[repr(C)]
#[derive(Clone, Copy)]
struct KeyState {
    scan_code: u32,
    code_point: u32,
    virtual_key: u8,
    dead_key: bool,
}

type GetCurrentReadingFn =
    unsafe extern "win64" fn(*mut c_void, u32, *mut c_void, *mut *mut c_void) -> i32;
type ReleaseFn = unsafe extern "win64" fn(*mut c_void) -> u32;
type GetInputKindFn = unsafe extern "win64" fn(*mut c_void) -> u32;
type ReadingSeqFn = unsafe extern "win64" fn(*mut c_void) -> u64;
type GetKeyCountFn = unsafe extern "win64" fn(*mut c_void) -> u32;
type GetKeyStateFn = unsafe extern "win64" fn(*mut c_void, u32, *mut KeyState) -> u32;

#[derive(Clone, Copy)]
struct LastKeyReading {
    reading: usize,
    seq: u64,
    cached_at: Instant,
    len: usize,
    keys: [KeyState; MAX_CACHED_KEYS],
}

/// How long the title may go without a keyboard reading through our hooks before the polled
/// fallback takes over. Loaders that run the title's own GameInput keep it far below this.
#[cfg_attr(not(windows), allow(dead_code))]
const HOOK_QUIET_MS: u64 = 1500;

/// Milliseconds (plus one, so that zero means never) at which the title last took a keyboard
/// reading through `hk_get_key_state` or `hk_get_key_count`.
static LAST_HOOK_MS: AtomicU64 = AtomicU64::new(0);
/// Why `try_hook` has not hooked yet; logged when it changes so a log shows where it stopped.
static HOOK_STAGE: AtomicU8 = AtomicU8::new(0);

fn ms_now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

fn note_hook_activity() {
    LAST_HOOK_MS.store(ms_now(), Ordering::Relaxed);
}

/// Whether the title has stopped (or never began) reading the keyboard through our hooks.
#[cfg_attr(not(windows), allow(dead_code))]
fn hook_is_quiet(last_ms: u64, now_ms: u64) -> bool {
    last_ms == 0 || now_ms.saturating_sub(last_ms) > HOOK_QUIET_MS
}

fn hook_stage(stage: u8, why: impl FnOnce() -> String) {
    if HOOK_STAGE.swap(stage, Ordering::Relaxed) != stage {
        crate::log(&format!("view key: not hooked yet: {}", why()));
    }
}

static HOOKED: AtomicBool = AtomicBool::new(false);
static COUNT_HOOKED: AtomicBool = AtomicBool::new(false);
static ORIG: AtomicUsize = AtomicUsize::new(0);
static ORIG_COUNT: AtomicUsize = AtomicUsize::new(0);
static LAST_KEY_READING: Mutex<Option<LastKeyReading>> = Mutex::new(None);

/// Runs key-release edge tracking when `IGameInputReading::GetKeyCount` returns `0` on a keyboard
/// reading. Without this, the title skips `GetKeyState` whenever zero keys are held, leaving
/// edge-triggered latches (`kb_toggle_held`, `kb_visor_held`, manual shift keys, and DriveCam `V`
/// tap replay) stuck until some other key is pressed.
fn handle_empty_key_count(now: Instant) -> u32 {
    #[cfg(not(unix))]
    {
        let (overlay_open, _) = crate::overlay_menu::filter_keyboard(&[], false, now);
        if overlay_open {
            if !crate::overlay_menu::is_aiming() {
                return 0;
            }
        } else {
            let _ = crate::manual_gearbox::filter_keyboard(&[], false, now);
        }
    }
    #[cfg(unix)]
    {
        if (crate::overlay_menu::is_open() && !crate::overlay_menu::is_aiming())
            || crate::register_vehicle::is_dialog_open()
        {
            return 0;
        }
    }
    u32::from(crate::drivecam::KEY_VIEW.step(false, now))
}

unsafe extern "win64" fn hk_get_key_count(this: *mut c_void) -> u32 {
    let orig: GetKeyCountFn = unsafe { std::mem::transmute(ORIG_COUNT.load(Ordering::Acquire)) };
    let n = unsafe { orig(this) };
    if n != 0 {
        note_hook_activity();
    }
    if n != 0 || this.is_null() {
        return n;
    }
    let is_keyboard = crate::read_mem::<usize>(this as usize)
        .filter(|&v| v >= 0x10000)
        .and_then(|vt| {
            crate::read_mem::<usize>(vt + READING_GET_INPUT_KIND_SLOT * size_of::<usize>())
        })
        .filter(|&f| f >= 0x10000)
        .is_some_and(|f| {
            let get_kind: GetInputKindFn = unsafe { std::mem::transmute(f) };
            (unsafe { get_kind(this) } & KIND_KEYBOARD) != 0
        });
    if !is_keyboard {
        return 0;
    }
    note_hook_activity();
    handle_empty_key_count(Instant::now())
}

/// Deduplicates repeated `GetKeyState` calls on the same `(reading, seq)` within `CACHE_DEDUP_WINDOW`.
/// When another mod's `GetKeyCount` hook (such as Kerosene's `pads.cpp` `kGicStub`) chains into our
/// `hk_get_key_state` and the title immediately calls `GetKeyState` on the same reading, replaying
/// the cached filtered output avoids double-stepping edge triggers (hotkey latches, shift edges, `V` tap).
fn dedup_filter_keys(
    cache: &Mutex<Option<LastKeyReading>>,
    reading: usize,
    seq: u64,
    keys: &mut [KeyState],
    n: usize,
    now: Instant,
    filter: impl FnOnce(&mut [KeyState], usize, Instant) -> usize,
) -> usize {
    if seq != 0
        && let Ok(mut guard) = cache.lock()
    {
        if let Some(prev) = *guard
            && prev.reading == reading
            && prev.seq == seq
            && now.saturating_duration_since(prev.cached_at) < CACHE_DEDUP_WINDOW
        {
            let kept = prev.len.min(keys.len());
            keys[..kept].copy_from_slice(&prev.keys[..kept]);
            return kept;
        }
        let kept = filter(keys, n, now);
        let stored_len = kept.min(MAX_CACHED_KEYS);
        let mut stored = [KeyState {
            scan_code: 0,
            code_point: 0,
            virtual_key: 0,
            dead_key: false,
        }; MAX_CACHED_KEYS];
        stored[..stored_len].copy_from_slice(&keys[..stored_len]);
        *guard = Some(LastKeyReading {
            reading,
            seq,
            cached_at: now,
            len: stored_len,
            keys: stored,
        });
        return kept;
    }
    filter(keys, n, now)
}

unsafe extern "win64" fn hk_get_key_state(this: *mut c_void, max: u32, out: *mut KeyState) -> u32 {
    let orig: GetKeyStateFn = unsafe { std::mem::transmute(ORIG.load(Ordering::Acquire)) };
    let n = unsafe { orig(this, max, out) };
    note_hook_activity();
    if out.is_null() {
        return n;
    }
    let seq = if !this.is_null() {
        crate::read_mem::<usize>(this as usize)
            .filter(|&v| v >= 0x10000)
            .and_then(|vt| crate::read_mem::<usize>(vt + READING_SEQ_SLOT * size_of::<usize>()))
            .filter(|&f| f >= 0x10000)
            .map_or(0, |f| {
                let get_seq: ReadingSeqFn = unsafe { std::mem::transmute(f) };
                unsafe { get_seq(this) }
            })
    } else {
        0
    };
    // SAFETY: the title passes room for `max` keys and the original filled `n` of them.
    let keys = unsafe { std::slice::from_raw_parts_mut(out, max as usize) };
    let n = (n as usize).min(keys.len());
    dedup_filter_keys(
        &LAST_KEY_READING,
        this as usize,
        seq,
        keys,
        n,
        Instant::now(),
        filter_keys,
    ) as u32
}

/// Applies overlay menu, transmission keyboard bindings, and View long press to one keyboard reading.
#[allow(unused_mut)]
fn filter_keys(keys: &mut [KeyState], mut n: usize, now: Instant) -> usize {
    // On Linux/PengVIn, `listeners.input.keys` + `captures` + `session.focus(true)` already
    // processes overlay & transmission keyboard bindings directly. Here we strip all GameInput
    // keys while the overlay is open (belt-and-suspenders) and keep `V` long-press active.
    #[cfg(unix)]
    {
        if crate::overlay_menu::is_aiming() {
            n = remove_pred(keys, n, crate::overlay_menu::is_aim_vk);
        } else if crate::overlay_menu::is_open() || crate::register_vehicle::is_dialog_open() {
            return 0;
        }
    }

    #[cfg(not(unix))]
    {
        let mut vks = [0u8; 32];
        let vk_count = n.min(vks.len());
        let mut modifier_held = false;
        for i in 0..vk_count {
            let vk = keys[i].virtual_key;
            vks[i] = vk;
            if matches!(
                vk,
                VK_CONTROL | VK_MENU | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU
            ) {
                modifier_held = true;
            }
        }
        let held = &vks[..vk_count];

        let (overlay_open, overlay_strip) =
            crate::overlay_menu::filter_keyboard(held, modifier_held, now);
        if overlay_open {
            if crate::overlay_menu::is_aiming() {
                n = remove_pred(keys, n, crate::overlay_menu::is_aim_vk);
                n = remove_vks(keys, n, &overlay_strip);
            } else {
                // While overlay menu is open, strip all GameInput keys so WASD/Q/E/arrows never leak.
                return 0;
            }
        } else {
            n = remove_vks(keys, n, &overlay_strip);

            let gb_strip = crate::manual_gearbox::filter_keyboard(held, modifier_held, now);
            n = remove_vks(keys, n, &gb_strip);
        }
    }

    // DriveCam View long press (`V`).
    let down = keys[..n].iter().any(|k| k.virtual_key == VK_V);
    let pass = crate::drivecam::KEY_VIEW.step(down, now);
    if down && !pass {
        return remove_vk(keys, n, VK_V);
    }
    if pass && !down && n < keys.len() {
        keys[n] = KeyState {
            scan_code: SCAN_V,
            code_point: u32::from(b'v'),
            virtual_key: VK_V,
            dead_key: false,
        };
        return n + 1;
    }
    n
}

fn remove_vk(keys: &mut [KeyState], n: usize, vk: u8) -> usize {
    if vk == 0 {
        return n;
    }
    remove_pred(keys, n, |k| k == vk)
}

fn remove_pred(keys: &mut [KeyState], n: usize, pred: impl Fn(u8) -> bool) -> usize {
    let mut kept = 0;
    for i in 0..n {
        let vk = keys[i].virtual_key;
        if vk == 0 || !pred(vk) {
            keys[kept] = keys[i];
            kept += 1;
        }
    }
    kept
}

#[cfg(not(unix))]
fn remove_vks(keys: &mut [KeyState], n: usize, strip: &[u8]) -> usize {
    if !strip.iter().any(|&v| v != 0) {
        return n;
    }
    let mut kept = 0;
    for i in 0..n {
        let vk = keys[i].virtual_key;
        if vk == 0 || !strip.contains(&vk) {
            keys[kept] = keys[i];
            kept += 1;
        }
    }
    kept
}

/// The title's `IGameInput*`, or what is missing. On Windows a loader that runs the title's input
/// itself leaves the title's own singleton empty, and its answer to the `GameInput.dll` import is
/// used instead.
#[cfg(windows)]
unsafe fn game_input_object(base: usize) -> Result<usize, String> {
    unsafe { crate::win::pad::game_input_object(base) }
}

#[cfg(not(windows))]
unsafe fn game_input_object(base: usize) -> Result<usize, String> {
    let singleton = crate::read_mem::<usize>(base + GAMEINPUT_SINGLETON_RVA);
    singleton
        .filter(|&p| p >= 0x10000)
        .ok_or_else(|| format!("the title has no GameInput object yet (slot holds {singleton:x?})"))
}

/// Hooks the keyboard reading's `GetKeyState` once the title's GameInput has a reading.
/// Safe to call repeatedly (once a second) until it returns true.
pub unsafe fn try_hook(base: usize) -> bool {
    if base == 0 || (HOOKED.load(Ordering::Acquire) && COUNT_HOOKED.load(Ordering::Acquire)) {
        return true;
    }
    let gi = match unsafe { game_input_object(base) } {
        Ok(gi) => gi,
        Err(why) => {
            hook_stage(1, || why);
            return false;
        }
    };
    let Some(get_current) = crate::read_mem::<usize>(gi)
        .filter(|&v| v >= 0x10000)
        .and_then(|vt| {
            crate::read_mem::<usize>(vt + GI_GET_CURRENT_READING_SLOT * size_of::<usize>())
        })
        .filter(|&f| f >= 0x10000)
    else {
        hook_stage(2, || {
            format!("GameInput object at {gi:#x} has no readable GetCurrentReading")
        });
        return false;
    };
    let get_current: GetCurrentReadingFn = unsafe { std::mem::transmute(get_current) };
    // Keyboard and gamepad readings share one vtable in PengVIn; prefer the keyboard's own.
    for kind in [KIND_KEYBOARD, KIND_GAMEPAD] {
        let mut reading: *mut c_void = null_mut();
        let hr = unsafe { get_current(gi as *mut c_void, kind, null_mut(), &mut reading) };
        if hr < 0 || reading.is_null() {
            if kind == KIND_KEYBOARD {
                hook_stage(3, || {
                    format!("no keyboard reading from GameInput (hr {hr:#x})")
                });
            }
            continue;
        }
        let vt = crate::read_mem::<usize>(reading as usize).filter(|&v| v >= 0x10000);
        if let Some(vt) = vt {
            let slot_state = vt + READING_GET_KEY_STATE_SLOT * size_of::<usize>();
            let hook_state = hk_get_key_state as *const () as usize;
            let state_ok = HOOKED.load(Ordering::Acquire)
                || crate::read_mem::<usize>(slot_state) == Some(hook_state)
                || unsafe {
                    crate::fov::patch_vtable_slot_chain(
                        "view key",
                        vt,
                        READING_GET_KEY_STATE_SLOT,
                        hook_state,
                        &ORIG,
                    )
                };
            if state_ok && !HOOKED.swap(true, Ordering::Release) {
                crate::log(&format!(
                    "view key: hooked IGameInputReading::GetKeyState at {slot_state:#x} (kind {kind:#x})"
                ));
            }

            let slot_count = vt + READING_GET_KEY_COUNT_SLOT * size_of::<usize>();
            let hook_count = hk_get_key_count as *const () as usize;
            let count_ok = COUNT_HOOKED.load(Ordering::Acquire)
                || crate::read_mem::<usize>(slot_count) == Some(hook_count)
                || unsafe {
                    crate::fov::patch_vtable_slot_chain(
                        "view key count",
                        vt,
                        READING_GET_KEY_COUNT_SLOT,
                        hook_count,
                        &ORIG_COUNT,
                    )
                };
            if count_ok && !COUNT_HOOKED.swap(true, Ordering::Release) {
                crate::log(&format!(
                    "view key: hooked IGameInputReading::GetKeyCount at {slot_count:#x} (kind {kind:#x})"
                ));
            }

            if let Some(release) =
                crate::read_mem::<usize>(vt + READING_RELEASE_SLOT * size_of::<usize>())
                    .filter(|&f| f >= 0x10000)
            {
                let release: ReleaseFn = unsafe { std::mem::transmute(release) };
                unsafe { release(reading) };
            }
            if state_ok && count_ok {
                return true;
            }
        }
    }
    false
}

/// Virtual keys the polled fallback reads: everything a binding can be (no mouse buttons).
#[cfg_attr(not(windows), allow(dead_code))]
fn polled_vks() -> impl Iterator<Item = u8> {
    [
        0x08..=0x09,
        0x0D..=0x0D,
        0x10..=0x14,
        0x1B..=0x1B,
        0x20..=0x28,
        0x2D..=0x2E,
    ]
    .into_iter()
    .chain([
        0x30..=0x39,
        0x41..=0x5A,
        0x60..=0x87,
        0x90..=0x91,
        0xA0..=0xA5,
    ])
    .chain([0xBA..=0xC0, 0xDB..=0xDF])
    .flatten()
}

/// Keyboard fallback for when the title's keyboard readings do not reach our hooks.
///
/// Our hooks sit on the title's `IGameInputReading`. On a loader that runs the title's input above
/// GameInput the readings come from the loader's own `GameInput` object (see
/// `win::pad::game_input_from_import`), and until that is hooked, or on a loader that does not
/// read through it, the menu key, the Manual/Auto toggle and every other key binding would go
/// unheard. While the title is not taking keyboard readings through our hooks, the keys are read
/// here instead, once per drawn frame, with the game window in front, and fed to the same filters.
/// The only thing missing is stripping the keys from the game, which needs the hook.
#[cfg(windows)]
pub fn poll_fallback() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(vkey: i32) -> i16;
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }
    static ANNOUNCED: AtomicBool = AtomicBool::new(false);

    if !hook_is_quiet(LAST_HOOK_MS.load(Ordering::Relaxed), ms_now()) {
        return;
    }
    let now = Instant::now();
    let in_front = {
        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid = 0u32;
        !hwnd.is_null()
            && unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } != 0
            && pid == unsafe { GetCurrentProcessId() }
    };
    let mut held = [0u8; 32];
    let mut n = 0usize;
    if in_front {
        for vk in polled_vks() {
            if n < held.len() && unsafe { GetAsyncKeyState(i32::from(vk)) } < 0 {
                held[n] = vk;
                n += 1;
            }
        }
    }
    if n > 0 && !ANNOUNCED.swap(true, Ordering::Relaxed) {
        crate::log(
            "view key: the title takes no keyboard readings through GameInput here; \
             reading keys from the window instead (menu, Manual/Auto and the other key bindings)",
        );
    }
    let held = &held[..n];
    let modifier_held = held.iter().any(|&vk| {
        matches!(
            vk,
            VK_CONTROL | VK_MENU | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU
        )
    });
    let (overlay_open, _) = crate::overlay_menu::filter_keyboard(held, modifier_held, now);
    if !overlay_open || crate::overlay_menu::is_aiming() {
        let _ = crate::manual_gearbox::filter_keyboard(held, modifier_held, now);
    }
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn poll_fallback() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u8) -> KeyState {
        KeyState {
            scan_code: 0,
            code_point: 0,
            virtual_key: vk,
            dead_key: false,
        }
    }

    #[test]
    fn removing_v_keeps_the_other_keys_in_order() {
        let mut keys = [key(b'W'), key(VK_V), key(b'A'), key(0)];
        assert_eq!(remove_vk(&mut keys, 3, VK_V), 2);
        assert_eq!((keys[0].virtual_key, keys[1].virtual_key), (b'W', b'A'));
    }

    #[test]
    fn outside_first_person_v_reaches_the_game() {
        let _guard = crate::overlay_menu::TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut keys = [key(b'W'), key(VK_V), key(0)];
        assert_eq!(filter_keys(&mut keys, 2, Instant::now()), 2);
        assert_eq!(keys[1].virtual_key, VK_V);
    }

    #[test]
    fn aim_mode_strips_only_aim_keys_and_passes_others() {
        let _guard = crate::overlay_menu::TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut keys = [key(b'W'), key(b'H'), key(b'D'), key(b'C')];
        let kept = remove_pred(&mut keys, 4, crate::overlay_menu::is_aim_vk);
        assert_eq!(kept, 2);
        assert_eq!((keys[0].virtual_key, keys[1].virtual_key), (b'H', b'C'));
    }

    #[test]
    fn empty_key_count_clears_hotkey_latch_for_consecutive_toggles() {
        let _guard = crate::overlay_menu::TEST_OVERLAY_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::overlay_menu::close_if_open();
        let now = Instant::now();
        let menu_vk = crate::config::Config::default().menu_key;

        // Clear any prior latch.
        let _ = crate::overlay_menu::filter_keyboard(&[], false, now);
        assert!(!crate::overlay_menu::is_open());

        // Press menu hotkey -> opens menu and latches `kb_toggle_held`.
        let (open1, _) = crate::overlay_menu::filter_keyboard(&[menu_vk], false, now);
        assert!(open1);
        assert!(crate::overlay_menu::is_open());

        // Release hotkey (GetKeyCount == 0; GetKeyState is not called by the title).
        // Simulate the GetKeyCount==0 empty poll that clears the latch.
        #[cfg(not(unix))]
        assert_eq!(handle_empty_key_count(now), 0);
        #[cfg(unix)]
        {
            let _ = handle_empty_key_count(now);
            let _ = crate::overlay_menu::filter_keyboard(&[], false, now);
        }

        // Pressing the SAME hotkey again immediately closes the menu without another key in between.
        let (open2, _) = crate::overlay_menu::filter_keyboard(&[menu_vk], false, now);
        assert!(!open2);
        assert!(!crate::overlay_menu::is_open());

        // Release again, then reopen with the same hotkey.
        #[cfg(not(unix))]
        assert_eq!(handle_empty_key_count(now), 0);
        #[cfg(unix)]
        {
            let _ = crate::overlay_menu::filter_keyboard(&[], false, now);
        }
        let (open3, _) = crate::overlay_menu::filter_keyboard(&[menu_vk], false, now);
        assert!(open3);
        assert!(crate::overlay_menu::is_open());
        crate::overlay_menu::close_if_open();
    }

    #[test]
    fn dedup_filter_keys_runs_once_per_reading_sequence() {
        let cache = Mutex::new(None);
        let t0 = Instant::now();
        let mut calls = 0usize;

        // First call (e.g. Kerosene's GetKeyCount stub calling into hk_get_key_state) strips 'V'.
        let mut buf1 = [key(b'W'), key(b'V'), key(b'D')];
        let n1 = dedup_filter_keys(&cache, 0x1234_0000, 42, &mut buf1, 3, t0, |ks, n, _| {
            calls += 1;
            remove_vk(ks, n, b'V')
        });
        assert_eq!(calls, 1);
        assert_eq!(n1, 2);
        assert_eq!((buf1[0].virtual_key, buf1[1].virtual_key), (b'W', b'D'));

        // Immediate second call from the title on the same (reading, seq) replays cached result.
        let mut buf2 = [key(b'W'), key(b'V'), key(b'D')];
        let n2 = dedup_filter_keys(
            &cache,
            0x1234_0000,
            42,
            &mut buf2,
            3,
            t0 + Duration::from_millis(1),
            |ks, n, _| {
                calls += 1;
                remove_vk(ks, n, b'V')
            },
        );
        assert_eq!(calls, 1);
        assert_eq!(n2, 2);
        assert_eq!((buf2[0].virtual_key, buf2[1].virtual_key), (b'W', b'D'));

        // New sequence number runs filter again.
        let mut buf3 = [key(b'W'), key(b'A')];
        let n3 = dedup_filter_keys(
            &cache,
            0x1234_0000,
            43,
            &mut buf3,
            2,
            t0 + Duration::from_millis(1),
            |_, n, _| {
                calls += 1;
                n
            },
        );
        assert_eq!(calls, 2);
        assert_eq!(n3, 2);

        // Same sequence after CACHE_DEDUP_WINDOW expires runs filter again.
        let mut buf4 = [key(b'W')];
        let _ = dedup_filter_keys(
            &cache,
            0x1234_0000,
            43,
            &mut buf4,
            1,
            t0 + Duration::from_millis(10),
            |_, n, _| {
                calls += 1;
                n
            },
        );
        assert_eq!(calls, 3);
    }

    #[test]
    fn the_polled_set_covers_every_default_key_binding() {
        let polled: Vec<u8> = polled_vks().collect();
        let mut seen = std::collections::HashSet::new();
        assert!(
            polled.iter().all(|vk| seen.insert(*vk)),
            "a key is polled twice"
        );
        assert!(
            !polled.iter().any(|vk| (0x01..=0x06).contains(vk)),
            "mouse buttons are not keys"
        );
        let c = crate::config::Config::default();
        for (name, vk) in [
            ("menu", c.menu_key),
            ("up", c.manual_key_up),
            ("down", c.manual_key_down),
            ("clutch", c.manual_key_clutch),
            ("toggle", c.manual_key_toggle),
            ("hud cycle", c.manual_key_hud_cycle),
            ("park", c.manual_key_park),
            ("signal left", c.signal_left_key),
            ("signal right", c.signal_right_key),
            ("cruise", c.cruise_key),
            ("repair", c.repair_key),
            ("clear wanted", c.clear_wanted_key),
            ("fuel", c.fuel_key),
            ("register", c.register_vehicle_key),
            ("visor", c.visor_key),
            ("hazards", c.hazards_key),
            ("windows", c.windows_key),
        ] {
            assert!(
                vk == 0 || polled.contains(&vk),
                "default {name} key {vk:#x} is not polled"
            );
        }
        for vk in [
            b'W', b'A', b'S', b'D', b'Q', b'E', 0x26, 0x28, 0x0D, 0x1B, 0x08, 0x20, 0x09,
        ] {
            assert!(
                polled.contains(&vk),
                "menu navigation key {vk:#x} is not polled"
            );
        }
    }

    #[test]
    fn the_fallback_takes_over_only_when_the_hooks_go_quiet() {
        assert!(hook_is_quiet(0, 10), "never read: quiet");
        assert!(!hook_is_quiet(1000, 1500), "a reading half a second ago");
        assert!(
            hook_is_quiet(1000, 1000 + HOOK_QUIET_MS + 1),
            "no reading for too long"
        );
        assert!(
            !hook_is_quiet(5000, 4000),
            "clock never runs backwards into quiet"
        );
    }
}
