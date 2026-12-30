//! Fair races: removes the catch-up ("rubber-banding") the game gives race opponents.
//!
//! The 1.0.2.1 title applies catch-up to race opponents in four places. This module neutralises
//! all of them while the gate is on:
//!
//! 1. **Pace percent.** Every frame, for each car it paces, the title reads a percent `x` from the
//!    car's driving data and sets the pace factor to `1 + 0.01 * x`. `CATCHUP_PICK`, called at
//!    `CATCHUP_CALL`, returns the script top-speed modifier (`[car + 0x460]`) when that is not near
//!    zero, else the race catch-up slot (`[car + 0x464]`, about +65 for a car far behind the player
//!    down to about -49 far ahead). Only the second argument is zeroed before the call, so catch-up
//!    never reaches the pace factor and a script's own top-speed modifier still does.
//! 2. **Gap-faded power.** `race_update_rubber_banding` (`UPDATE_RVA`) walks the racer table every
//!    frame. Each racer has a 96-byte parameter block. While the block-1 enable byte is 1 the
//!    update gives a car behind the player extra engine power. When that byte is not 1 the update
//!    skips the fade and uses the base power as it is, so the base power is zeroed as well.
//! 3. **Ahead speed cap.** While the block-2 enable byte is 1 the same update caps the cruise speed
//!    of a car well ahead of the player (50 down to 25 m/s by default). Clearing the byte removes it.
//! 4. **Pack bunching.** `is_racer_global_rb` (`GLOBAL_RB_RVA`) says whether a racer is under the
//!    global race rubber-band switch, which holds the cruise speed of leaders. It is made to answer no.
//!
//! The parameter blocks are patched just before the update and put back right after it, so turning
//! the setting off in a race leaves what the race scripts set. A block is put back only if it still
//! holds the patched bytes, so a write from a script during the update is kept. Nothing is changed
//! outside a race (no player racer, or no racers).
//!
//! If another mod already hooks the update routine, nothing here is installed (two mods rewriting
//! the same blocks would fight over the result), and the reason is logged. Each hook is also checked
//! by the host against the expected bytes at its address, so another build, or a site another mod
//! hooked, is left alone and logged.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use pengvin_mod::{Install, RegsEx};

/// The call that picks the catch-up percent, inside the per-car pace update.
const CATCHUP_CALL: usize = 0x2C_4952;
/// The routine it calls: returns its first float (script modifier) unless that is near zero, else
/// its second (race catch-up slot).
const CATCHUP_PICK: usize = 0x515_D890;

/// `race_update_rubber_banding`: `push r15; push r14; push r13; push r12; push rsi; push rdi;
/// push rbp; push rbx; sub rsp, 0xf8`.
const UPDATE_RVA: usize = 0x175_1B20;
const UPDATE_HEAD: [u8; 19] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xF8,
    0x00, 0x00, 0x00,
];
/// `is_racer_global_rb`: `push rsi; push rdi; sub rsp, 0x28; mov rdi, rcx`.
const GLOBAL_RB_RVA: usize = 0x180_7B00;
const GLOBAL_RB_HEAD: [u8; 9] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCF];

/// Race manager globals (`.data`): the racer table, the number of racers and the player's index.
const RACER_TABLE: usize = 0xA4B_9C58;
const RACER_COUNT: usize = 0xA4B_9C6C;
const PLAYER_INDEX: usize = 0xA4B_BF7C;
const MAX_RACERS: usize = 64;
const RACER_STRIDE: usize = 0x88;
/// Where a racer's parameter block starts inside its table entry, and its size.
const PARAMS_OFFSET: usize = 0x2C;
const PARAMS_SIZE: usize = 0x60;
/// Inside the block: block-1 enable byte, block-1 base power (f32), block-2 enable byte.
const BLOCK1_ENABLE: usize = 0x00;
const BLOCK1_BASE_POWER: usize = 0x10;
const BLOCK2_ENABLE: usize = 0x14;

type Params = [u8; PARAMS_SIZE];

/// Process-lifetime gate: the host skips every hook here while this is zero.
static GATE: AtomicU64 = AtomicU64::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);
static TOLD_PATCH: AtomicBool = AtomicBool::new(false);
static TOLD_GLOBAL: AtomicBool = AtomicBool::new(false);

struct Saved {
    at: usize,
    original: Params,
    patched: Params,
}

/// Blocks patched before the current update, to be put back after it.
static SAVED: Mutex<Vec<Saved>> = Mutex::new(Vec::new());

pub fn set_enabled(on: bool) {
    GATE.store(u64::from(on), Ordering::Release);
}

unsafe extern "win64" fn before_catchup_pick(regs_ptr: *mut RegsEx) {
    let regs = unsafe { &mut *regs_ptr };
    zero_catchup_slot(regs);
}

/// Sets the second argument (low float of `xmm1`, the catch-up slot) to 0; the rest is kept.
fn zero_catchup_slot(regs: &mut RegsEx) {
    regs.xmm[1][0..4].copy_from_slice(&0.0f32.to_le_bytes());
}

/// The parameter block with the gap-faded power and the ahead speed cap switched off.
fn without_catchup(mut p: Params) -> Params {
    p[BLOCK1_ENABLE] = 0;
    p[BLOCK1_BASE_POWER..BLOCK1_BASE_POWER + 4].copy_from_slice(&0.0f32.to_le_bytes());
    p[BLOCK2_ENABLE] = 0;
    p
}

fn params_addr(base: usize, index: usize) -> usize {
    base + RACER_TABLE + index * RACER_STRIDE + PARAMS_OFFSET
}

/// Number of racers to treat, or `None` outside a race (no racers, or no valid player racer).
fn racers_in_race(count: u32, player: i32) -> Option<usize> {
    let n = (count as usize).min(MAX_RACERS);
    (n > 0 && player >= 0 && (player as usize) < n).then_some(n)
}

unsafe extern "win64" fn before_update(_: *mut RegsEx) {
    let base = BASE.load(Ordering::Acquire);
    let mut saved = SAVED.lock().unwrap_or_else(PoisonError::into_inner);
    saved.clear();
    let (Some(count), Some(player)) = (
        crate::read_mem::<u32>(base + RACER_COUNT),
        crate::read_mem::<i32>(base + PLAYER_INDEX),
    ) else {
        return;
    };
    let Some(n) = racers_in_race(count, player) else {
        return;
    };
    for i in 0..n {
        let at = params_addr(base, i);
        let Some(original) = crate::read_mem::<Params>(at) else {
            continue;
        };
        let patched = without_catchup(original);
        if patched != original && crate::write_mem(at, patched) {
            saved.push(Saved {
                at,
                original,
                patched,
            });
        }
    }
    if !saved.is_empty() && !TOLD_PATCH.swap(true, Ordering::Relaxed) {
        crate::log(&format!(
            "fair_races: race catch-up switched off for {} racer(s)",
            saved.len()
        ));
    }
}

unsafe extern "win64" fn after_update(_: *mut RegsEx) {
    let mut saved = SAVED.lock().unwrap_or_else(PoisonError::into_inner);
    for s in saved.drain(..) {
        if crate::read_mem::<Params>(s.at) == Some(s.patched) {
            crate::write_mem(s.at, s.original);
        }
    }
}

unsafe extern "win64" fn after_global_rb(regs_ptr: *mut RegsEx) {
    let regs = unsafe { &mut *regs_ptr };
    if regs.rax & 0xFF != 0 && !TOLD_GLOBAL.swap(true, Ordering::Relaxed) {
        crate::log("fair_races: global race pack bunching switched off");
    }
    regs.rax = 0;
}

/// Who holds the race update routine's entry.
#[derive(Debug, PartialEq)]
enum Entry {
    /// The stock 1.0.2.1 prologue: free to hook.
    Stock,
    /// A detour written by another mod or loader.
    OtherMod,
    /// Neither (another build, or unreadable).
    Unknown,
}

fn who_holds_the_update(live: Option<[u8; UPDATE_HEAD.len()]>) -> Entry {
    match live {
        Some(h) if h == UPDATE_HEAD => Entry::Stock,
        Some(h) if crate::is_foreign_detour(&h) => Entry::OtherMod,
        _ => Entry::Unknown,
    }
}

/// Installs the hooks unless another mod already handles race rubber-banding at the update routine,
/// in which case this module stays out of its way entirely (two mods rewriting the same blocks and
/// percents would fight over the result).
pub fn install(base: usize, inst: &mut Install) -> bool {
    match who_holds_the_update(crate::read_mem(base + UPDATE_RVA)) {
        Entry::Stock => {}
        Entry::OtherMod => {
            crate::log(
                "fair_races: another mod already hooks the race rubber-band update; Fair Races stays out of its way",
            );
            return false;
        }
        Entry::Unknown => {
            crate::log(
                "fair_races: race rubber-band update not recognised (wrong build); not installed",
            );
            return false;
        }
    }
    BASE.store(base, Ordering::Release);
    let pick = unsafe {
        inst.call_ex(
            base + CATCHUP_CALL,
            base + CATCHUP_PICK,
            Some(before_catchup_pick),
            None,
            Some(&GATE),
            false,
        )
    };
    let update = unsafe {
        inst.entry_ex(
            base + UPDATE_RVA,
            &UPDATE_HEAD,
            Some(before_update),
            Some(after_update),
            Some(&GATE),
        )
    };
    let global = unsafe {
        inst.entry_ex(
            base + GLOBAL_RB_RVA,
            &GLOBAL_RB_HEAD,
            None,
            Some(after_global_rb),
            Some(&GATE),
        )
    };
    for (name, ok) in [
        ("pace percent", pick),
        ("racer parameters", update),
        ("pack bunching", global),
    ] {
        if ok {
            crate::log(&format!("fair_races: hooked {name}"));
        } else {
            crate::log(&format!(
                "fair_races: failed to hook {name} (wrong build or already hooked)"
            ));
        }
    }
    pick || update || global
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regs_with_xmm1(bytes: [u8; 16]) -> RegsEx {
        // SAFETY: RegsEx is plain integers and byte arrays; all zeros is valid.
        let mut regs: RegsEx = unsafe { std::mem::zeroed() };
        regs.xmm[1] = bytes;
        regs.xmm[0] = [0xCD; 16];
        regs
    }

    #[test]
    fn only_the_catchup_slot_is_zeroed_and_the_script_modifier_is_kept() {
        for x in [65.0f32, -49.0, 0.4, 0.0] {
            let mut bytes = [0xAB; 16];
            bytes[0..4].copy_from_slice(&x.to_le_bytes());
            let mut regs = regs_with_xmm1(bytes);
            zero_catchup_slot(&mut regs);
            assert_eq!(
                f32::from_le_bytes(regs.xmm[1][0..4].try_into().unwrap()),
                0.0
            );
            assert_eq!(regs.xmm[1][4..], bytes[4..]);
            assert_eq!(regs.xmm[0], [0xCD; 16]);
        }
    }

    #[test]
    fn gate_follows_the_setting() {
        set_enabled(true);
        assert_eq!(GATE.load(Ordering::Acquire), 1);
        set_enabled(false);
        assert_eq!(GATE.load(Ordering::Acquire), 0);
    }

    #[test]
    fn only_block_one_enable_and_power_and_block_two_enable_are_cleared() {
        let mut block = [0x11u8; PARAMS_SIZE];
        block[BLOCK1_ENABLE] = 1;
        block[BLOCK2_ENABLE] = 1;
        block[BLOCK1_BASE_POWER..BLOCK1_BASE_POWER + 4].copy_from_slice(&1.5f32.to_le_bytes());
        let out = without_catchup(block);
        assert_eq!(out[BLOCK1_ENABLE], 0);
        assert_eq!(out[BLOCK2_ENABLE], 0);
        assert_eq!(out[BLOCK1_BASE_POWER..BLOCK1_BASE_POWER + 4], [0; 4]);
        for (i, (a, b)) in block.iter().zip(out.iter()).enumerate() {
            let touched = i == BLOCK1_ENABLE
                || i == BLOCK2_ENABLE
                || (BLOCK1_BASE_POWER..BLOCK1_BASE_POWER + 4).contains(&i);
            if !touched {
                assert_eq!(a, b, "byte {i:#x}");
            }
        }
    }

    #[test]
    fn nothing_is_patched_outside_a_race() {
        assert_eq!(racers_in_race(0, 0), None);
        assert_eq!(racers_in_race(5, -1), None);
        assert_eq!(racers_in_race(5, 5), None);
        assert_eq!(racers_in_race(5, 0), Some(5));
        assert_eq!(racers_in_race(500, 3), Some(MAX_RACERS));
    }

    #[test]
    fn the_update_entry_is_left_alone_when_another_mod_holds_it() {
        assert_eq!(who_holds_the_update(Some(UPDATE_HEAD)), Entry::Stock);
        let mut jmp = UPDATE_HEAD;
        jmp[0] = 0xE9;
        assert_eq!(who_holds_the_update(Some(jmp)), Entry::OtherMod);
        let mut other_build = UPDATE_HEAD;
        other_build[0] = 0x55;
        assert_eq!(who_holds_the_update(Some(other_build)), Entry::Unknown);
        assert_eq!(who_holds_the_update(None), Entry::Unknown);
    }

    #[test]
    fn params_sit_one_stride_apart() {
        assert_eq!(params_addr(0, 1) - params_addr(0, 0), RACER_STRIDE);
        assert_eq!(params_addr(0, 0), RACER_TABLE + PARAMS_OFFSET);
    }
}
