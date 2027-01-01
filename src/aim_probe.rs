//! Log-only probe for the on-foot aim state and the HUD reticle (off unless `aim_probe = true`).
//!
//! Players report that the reticle disappears while aiming in first person without a sight, and the
//! sight aim (R3) flag is not known yet. With the probe on, the game's reticle property push and its
//! press-to-toggle input handlers are read, never changed, and every change is written to the log with
//! what the pad was doing at the time. Aim, click R3, let go, and send `villain_fpv.log`.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use pengvin_mod::{Install, RegsEx};

use crate::config::Config;

/// `HudReticle_SendProperties`: `push rsi; push rdi; sub rsp, 0x28; mov eax, [rcx+0x14c]; mov rsi, rdx; mov rdi, rcx`.
const RETICLE_RVA: usize = 0x1F6_9F10;
const RETICLE_HEAD: [u8; 18] = [
    0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x81, 0x4C, 0x01, 0x00, 0x00, 0x48, 0x89, 0xD6, 0x48,
    0x89, 0xCF,
];
/// Reticle object fields pushed to the HUD, as `(offset, width in bytes)`.
const RETICLE_FIELDS: [(usize, usize); 8] = [
    (0x14C, 4),
    (0x158, 4),
    (0x15C, 4),
    (0x17C, 4),
    (0x18C, 4),
    (0x191, 1),
    (0x194, 1),
    (0x197, 1),
];

/// Press-to-toggle input handlers: `push rsi; push rdi; push rbx; sub rsp, 0x20; mov byte [rcx+0x28], 0;
/// mov ebx, edx; mov rsi, rcx; mov rax, [rcx]`.
const TOGGLE_HEAD: [u8; 19] = [
    0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0xC6, 0x41, 0x28, 0x00, 0x89, 0xD3, 0x48, 0x89, 0xCE,
    0x48, 0x8B, 0x01,
];
const TOGGLES: [usize; 7] = [
    0x422_64D0, 0x422_6730, 0x422_6F40, 0x422_7440, 0x422_7670, 0x422_77F0, 0x422_6AE0,
];

/// Lines the probe may write in one session.
const LOG_BUDGET: u32 = 400;

/// Process-lifetime gate: the host skips every probe hook while this is zero.
static GATE: AtomicU64 = AtomicU64::new(0);
static LOGGED: AtomicU32 = AtomicU32::new(0);
/// What the pad is doing: bit 0 aim trigger held, bit 1 R3 held, bit 2 on foot in first person,
/// bit 3 armed.
static CONTEXT: AtomicU32 = AtomicU32::new(0);
static LAST_RETICLE: Mutex<Option<[u32; RETICLE_FIELDS.len() + 1]>> = Mutex::new(None);
static TOGGLE_STATES: Mutex<Vec<(u64, usize, u8)>> = Mutex::new(Vec::new());

pub fn apply_config(cfg: &Config) {
    GATE.store(u64::from(cfg.aim_probe), Ordering::Release);
}

pub fn enabled() -> bool {
    GATE.load(Ordering::Relaxed) != 0
}

pub fn note_context(aim: bool, r3: bool, on_foot_fp: bool, armed: bool) {
    CONTEXT.store(
        u32::from(aim) | u32::from(r3) << 1 | u32::from(on_foot_fp) << 2 | u32::from(armed) << 3,
        Ordering::Relaxed,
    );
}

/// The game's per-frame list of pressed actions, which `PressedActions_Contains` (0x14C9A0) searches:
/// an owner object behind the pointer at this RVA holds the entry count (`u32`, `+0xE94`) and an array
/// of entry pointers (`+0xE98`); each entry's action hash is the `i32` at `+0x24`.
const PRESSED_OWNER_RVA: usize = 0xA9B_3E18;
const PRESSED_MAX: u32 = 64;
/// Action hashes seen while idle that are not reported again while aiming.
const BASELINE_MAX: usize = 512;

fn pressed_hashes(
    owner: usize,
    read_usize: impl Fn(usize) -> Option<usize>,
    read_u32: impl Fn(usize) -> Option<u32>,
) -> Vec<u32> {
    if owner < 0x10000 {
        return Vec::new();
    }
    let count = read_u32(owner + 0xE94).unwrap_or(0);
    let array = read_usize(owner + 0xE98).unwrap_or(0);
    if count == 0 || count > PRESSED_MAX || array < 0x10000 {
        return Vec::new();
    }
    (0..count as usize)
        .filter_map(|i| {
            let entry = read_usize(array + i * 8).filter(|&e| e >= 0x10000)?;
            read_u32(entry + 0x24)
        })
        .collect()
}

/// What the trigger is doing, in the game's own first-person aim thresholds (0.10 and 0.78).
fn trigger_band(lt: f32) -> u8 {
    match lt {
        x if x >= 0.78 => 3,
        x if x >= 0.35 => 2,
        x if x >= 0.10 => 1,
        _ => 0,
    }
}

/// Logs the timeline of an aim: trigger bands, the player's and our R3 click, and the action hashes
/// that appear in the game's pressed list only while aiming (idle hashes are left out).
#[derive(Default)]
struct Tracker {
    start: Option<std::time::Instant>,
    baseline: Vec<u32>,
    last: Option<(Vec<u32>, u8, bool, bool)>,
}

impl Tracker {
    fn step(
        &mut self,
        hashes: &[u32],
        lt: f32,
        r3: bool,
        injected: bool,
        now: std::time::Instant,
    ) -> Option<String> {
        let start = *self.start.get_or_insert(now);
        let band = trigger_band(lt);
        if band == 0 && !r3 && !injected {
            for h in hashes {
                if self.baseline.len() < BASELINE_MAX && !self.baseline.contains(h) {
                    self.baseline.push(*h);
                }
            }
            self.last = None;
            return None;
        }
        let mut new: Vec<u32> = hashes
            .iter()
            .copied()
            .filter(|h| !self.baseline.contains(h))
            .collect();
        new.sort_unstable();
        new.dedup();
        let key = (new, band, r3, injected);
        if self.last.as_ref() == Some(&key) {
            return None;
        }
        let text = format!(
            "timeline t={}ms lt={lt:.2} band={band} r3={} injected={} new_actions=[{}]",
            now.saturating_duration_since(start).as_millis(),
            u8::from(r3),
            u8::from(injected),
            key.0
                .iter()
                .map(|h| format!("{h:#x}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        self.last = Some(key);
        Some(text)
    }
}

static TRACKER: Mutex<Option<Tracker>> = Mutex::new(None);

/// Called every pad frame while the probe is on: `r3` is the player's own click, `injected` ours.
pub fn observe(lt: f32, r3: bool, injected: bool) {
    let base = crate::drivecam::title_base();
    if base == 0 || !enabled() {
        return;
    }
    let owner = crate::read_mem::<usize>(base + PRESSED_OWNER_RVA).unwrap_or(0);
    let hashes = pressed_hashes(owner, crate::read_mem::<usize>, crate::read_mem::<u32>);
    let line = TRACKER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(Tracker::default)
        .step(&hashes, lt, r3, injected, std::time::Instant::now());
    if let Some(line) = line {
        say(&line);
    }
}

fn say(msg: &str) {
    let n = LOGGED.fetch_add(1, Ordering::Relaxed);
    if n < LOG_BUDGET {
        crate::log(&format!("aim probe: {msg}"));
    } else if n == LOG_BUDGET {
        crate::log("aim probe: line budget used up, no more lines this session");
    }
}

fn context_text() -> String {
    let c = CONTEXT.load(Ordering::Relaxed);
    format!(
        "aim={} r3={} foot_fp={} armed={}",
        c & 1,
        (c >> 1) & 1,
        (c >> 2) & 1,
        (c >> 3) & 1
    )
}

fn read_field(obj: usize, off: usize, width: usize) -> u32 {
    match width {
        1 => crate::read_mem::<u8>(obj + off).map_or(u32::MAX, u32::from),
        _ => crate::read_mem::<u32>(obj + off).unwrap_or(u32::MAX),
    }
}

unsafe extern "win64" fn before_reticle(regs: *mut RegsEx) {
    let obj = unsafe { (*regs).rcx } as usize;
    if obj < 0x10000 {
        return;
    }
    let mut now = [0u32; RETICLE_FIELDS.len() + 1];
    for (i, (off, width)) in RETICLE_FIELDS.iter().enumerate() {
        now[i] = read_field(obj, *off, *width);
    }
    now[RETICLE_FIELDS.len()] = CONTEXT.load(Ordering::Relaxed);
    let mut last = LAST_RETICLE.lock().unwrap_or_else(PoisonError::into_inner);
    // The dirty bits (first field) change every push; only the values and the pad context count.
    let same = last.is_some_and(|l| l[1..] == now[1..]);
    if same {
        return;
    }
    *last = Some(now);
    let mut text = format!("reticle {} dirty={:#x}", context_text(), now[0]);
    for (i, (off, _)) in RETICLE_FIELDS.iter().enumerate().skip(1) {
        let v = now[i];
        text.push_str(&format!(" +{off:#x}={v:#x}({})", f32::from_bits(v)));
    }
    say(&text);
}

fn toggle_seen(index: usize, regs: *mut RegsEx) {
    let obj = unsafe { (*regs).rcx };
    if obj < 0x10000 {
        return;
    }
    let state = crate::read_mem::<u8>(obj as usize + 0x27).unwrap_or(0xFF);
    let mut seen = TOGGLE_STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let slot = seen.iter().position(|e| e.0 == obj && e.1 == index);
    match slot {
        Some(i) if seen[i].2 == state => return,
        Some(i) => seen[i].2 = state,
        None if seen.len() < 64 => seen.push((obj, index, state)),
        None => return,
    }
    drop(seen);
    let action = crate::read_mem::<u64>(obj as usize + 8)
        .and_then(|p| crate::read_mem::<u32>(p as usize + 0x18))
        .unwrap_or(0);
    say(&format!(
        "toggle {:#x} obj={obj:#x} action={action:#x} state={state} {}",
        TOGGLES[index],
        context_text()
    ));
}

macro_rules! toggle_callbacks {
    ($($name:ident => $i:expr),*) => {
        $(unsafe extern "win64" fn $name(regs: *mut RegsEx) { toggle_seen($i, regs); })*
    };
}
toggle_callbacks!(t0 => 0, t1 => 1, t2 => 2, t3 => 3, t4 => 4, t5 => 5, t6 => 6);
const TOGGLE_CALLBACKS: [unsafe extern "win64" fn(*mut RegsEx); 7] = [t0, t1, t2, t3, t4, t5, t6];

fn head_ok(base: usize, rva: usize, head: &[u8]) -> bool {
    let mut live = vec![0u8; head.len()];
    live.iter_mut().enumerate().all(|(i, b)| {
        crate::read_mem::<u8>(base + rva + i).is_some_and(|v| {
            *b = v;
            true
        })
    }) && live == head
}

pub fn install(base: usize, inst: &mut Install) -> bool {
    let mut any = false;
    if head_ok(base, RETICLE_RVA, &RETICLE_HEAD) {
        any |= unsafe {
            inst.entry_ex(
                base + RETICLE_RVA,
                &RETICLE_HEAD,
                Some(before_reticle),
                None,
                Some(&GATE),
            )
        };
    } else {
        crate::log(
            "aim probe: reticle function not recognised (other build or another mod); skipped",
        );
    }
    let mut toggles = 0;
    for (i, rva) in TOGGLES.iter().enumerate() {
        if head_ok(base, *rva, &TOGGLE_HEAD)
            && unsafe {
                inst.entry_ex(
                    base + rva,
                    &TOGGLE_HEAD,
                    Some(TOGGLE_CALLBACKS[i]),
                    None,
                    Some(&GATE),
                )
            }
        {
            toggles += 1;
        }
    }
    any |= toggles > 0;
    crate::log(&format!(
        "aim probe: hooks ready (reticle={}, toggle handlers={toggles}/{}); logging stays off until aim_probe = true",
        head_ok(base, RETICLE_RVA, &RETICLE_HEAD),
        TOGGLES.len()
    ));
    any
}

/// Where the first-person camera object keeps the look controller and its pitch numbers: the window the look probe dumps
/// (`cam + 0x2A00 .. 0x2E00`, the look helper at `cam + 0x1080` plus `0x1C20` and around).
const LOOK_WINDOW: (usize, usize) = (0x2A00, 0x400);
/// Lines the look probe may write per session.
const LOOK_BUDGET: u32 = 160;
static LOOK_LOGGED: AtomicU32 = AtomicU32::new(0);
static LOOK_LAST: Mutex<Option<(bool, u64)>> = Mutex::new(None);

/// Keeps the floats of a window that are real numbers (finite, below 100 in size, not zero) as `offset=value`.
fn look_words(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (i, w) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let v = f32::from_le_bytes(*w);
        if v.is_finite() && v != 0.0 && v.abs() < 100.0 && v.abs() > 1e-4 {
            out.push_str(&format!(" {:x}={v:.3}", LOOK_WINDOW.0 + i * 4));
        }
    }
    out
}

/// Logs the look controller's numbers of the first-person camera `cam` while the phone is up or down, on every change of
/// that and every 1.5 s, to find the pitch limit the phone sets. Log only: off unless `aim_probe = true`.
pub fn note_look(cam: usize, phone: bool, now_ms: u64) {
    if !enabled() || LOOK_LOGGED.load(Ordering::Relaxed) >= LOOK_BUDGET {
        return;
    }
    let mut last = LOOK_LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let due = match *last {
        Some((was, at)) => was != phone || now_ms.saturating_sub(at) >= 1500,
        None => true,
    };
    if !due {
        return;
    }
    *last = Some((phone, now_ms));
    drop(last);
    let Some(bytes) = crate::read_mem::<[u8; LOOK_WINDOW.1]>(cam + LOOK_WINDOW.0) else {
        return;
    };
    LOOK_LOGGED.fetch_add(1, Ordering::Relaxed);
    crate::log(&format!(
        "aim probe: look phone={phone}{}",
        look_words(&bytes)
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_text_names_each_pad_state() {
        note_context(true, false, true, true);
        assert_eq!(context_text(), "aim=1 r3=0 foot_fp=1 armed=1");
        note_context(false, true, false, false);
        assert_eq!(context_text(), "aim=0 r3=1 foot_fp=0 armed=0");
    }

    #[test]
    fn the_reticle_and_toggle_heads_are_whole_instruction_prefixes_of_a_valid_size() {
        assert!((5..=19).contains(&RETICLE_HEAD.len()));
        assert!((5..=19).contains(&TOGGLE_HEAD.len()));
        assert_eq!(TOGGLE_CALLBACKS.len(), TOGGLES.len());
    }

    #[test]
    fn the_pressed_list_is_read_through_its_entry_pointers() {
        use std::collections::HashMap;
        let owner = 0x1_0000;
        let array = 0x2_0000;
        let mut ptrs: HashMap<usize, usize> = HashMap::new();
        let mut u32s: HashMap<usize, u32> = HashMap::new();
        u32s.insert(owner + 0xE94, 3);
        ptrs.insert(owner + 0xE98, array);
        for (i, (entry, hash)) in [(0x3_0000usize, 0xAAu32), (0, 0), (0x3_1000, 0xBB)]
            .into_iter()
            .enumerate()
        {
            ptrs.insert(array + i * 8, entry);
            u32s.insert(entry + 0x24, hash);
        }
        let got = pressed_hashes(owner, |a| ptrs.get(&a).copied(), |a| u32s.get(&a).copied());
        assert_eq!(got, vec![0xAA, 0xBB], "a null entry is skipped");
        u32s.insert(owner + 0xE94, 9999);
        assert!(
            pressed_hashes(owner, |a| ptrs.get(&a).copied(), |a| u32s.get(&a).copied()).is_empty(),
            "an absurd count is not trusted"
        );
        assert!(pressed_hashes(0, |_| Some(1), |_| Some(1)).is_empty());
    }

    #[test]
    fn the_timeline_reports_only_aim_time_changes_and_leaves_idle_actions_out() {
        let t0 = std::time::Instant::now();
        let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
        let mut t = Tracker::default();
        // Idle: walking presses 0x11; nothing is logged and it joins the baseline.
        assert!(t.step(&[0x11], 0.0, false, false, at(0)).is_none());
        // Trigger reaches the first band, then the second, with the same action list: two lines.
        let a = t.step(&[0x11], 0.2, false, false, at(100)).unwrap();
        assert!(a.contains("band=1") && a.contains("new_actions=[]"), "{a}");
        assert!(
            t.step(&[0x11], 0.25, false, false, at(110)).is_none(),
            "same band"
        );
        let b = t.step(&[0x11], 0.5, false, true, at(150)).unwrap();
        assert!(b.contains("band=2") && b.contains("injected=1"), "{b}");
        // The game registers a new action: it is named, the idle one is not.
        let c = t.step(&[0x11, 0xBEEF], 0.9, false, true, at(190)).unwrap();
        assert!(c.contains("0xbeef") && !c.contains("0x11 "), "{c}");
        assert!(c.contains("t=190ms"), "{c}");
        // Let go: a silent return to idle, and the next aim starts a fresh timeline.
        assert!(t.step(&[], 0.0, false, false, at(300)).is_none());
        assert!(t.step(&[], 0.2, false, false, at(400)).is_some());
    }

    #[test]
    fn the_gate_follows_the_setting() {
        apply_config(&Config {
            aim_probe: true,
            ..Config::default()
        });
        assert!(enabled());
        apply_config(&Config::default());
        assert!(!enabled());
    }

    #[test]
    fn the_look_dump_keeps_only_real_numbers() {
        let mut b = vec![0u8; 16];
        b[0..4].copy_from_slice(&0.5f32.to_le_bytes());
        b[4..8].copy_from_slice(&f32::NAN.to_le_bytes());
        b[8..12].copy_from_slice(&1.0e9f32.to_le_bytes());
        b[12..16].copy_from_slice(&(-0.25f32).to_le_bytes());
        assert_eq!(look_words(&b), " 2a00=0.500 2a0c=-0.250");
    }
}
