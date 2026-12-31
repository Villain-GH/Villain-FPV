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
    fn the_gate_follows_the_setting() {
        apply_config(&Config {
            aim_probe: true,
            ..Config::default()
        });
        assert!(enabled());
        apply_config(&Config::default());
        assert!(!enabled());
    }
}
