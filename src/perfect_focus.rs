//! Perfect focus: the camera has no depth-of-field blur, near or far, in any situation (`perfect_focus`).
//!
//! Collectible cards, books, magazines, the phone, speaker calls and any close-up all pull the title's lens focus
//! distance to a few centimetres and blur the world. Fixing each case by pushing the focus distance (`phone_focus`)
//! races the game's own writes. This module takes the blur away at the source instead.
//!
//! The title draws depth of field from a lens (focus distance, focal length, f-number) or, when any of camera frame
//! words 34 to 39 is above zero, from two blur ramps on view depth, and then ignores the lens (1.0.2.1: the routines
//! at 983960 and 9836b0 copy the words into the post block; shader 1_423 reads the ramps). The ramps say directly
//! what stays sharp: nothing in front is blurred and everything up to `far0` is. So the words are set to "sharp to
//! 500 m, no blur radius anywhere" and the f-number to a pinhole, and no focus distance can blur anything.
//!
//! Where: the title builds a camera frame on the stack and hands it to a 15-byte routine (`FRAME_SET_RVA`) that copies
//! it into the final frame (`FINAL_RVA`); that routine has one caller, `CALL_SITE_RVA`, and the hook is on that call.
//! The other branch of the same function reuses the final frame as it is, so the words are written there too.
//!
//! Villain Wear: its studio camera places a stub in the routine for the whole run and, only while its menu or a shop is
//! open, writes its own picture over the final frame after the copy. This hook runs before the routine, so the two meet
//! in the frame in the right order: Wear's words win while it is drawing, ours everywhere else.
//!
//! Credit: the ramp words and the lens fallback come from the Villain Wear studio camera autofocus
//! (`autofocus_logic`, same author), which found that the ramps override the lens.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use pengvin_mod::{Install, RegsEx};

use crate::config::Config;

/// The one call of the frame routine, `lea rcx, [rsp+30h]` then `call FRAME_SET_RVA`: `rcx` is the frame.
const CALL_SITE_RVA: usize = 0xA81_BEE;
const FRAME_SET_RVA: usize = 0x5DB_2BD0;
/// The final frame the title draws from; `phone_focus` patches the focus word of this same frame.
const FINAL_RVA: usize = 0xA02_CF40;
const CALL_BYTES: [u8; 5] = [0xE8, 0xDD, 0x0F, 0x33, 0x05];
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Camera frame word indexes (4-byte floats): the lens f-number and the six blur-ramp words
/// (near0, near1, far0, far1, near blur px, far blur px).
const FNUM_WORD: usize = 28;
const RAMP_WORD: usize = 34;
/// f-number at which the lens itself blurs nothing, the fallback if the ramps were ignored.
pub const PINHOLE_FNUM: f32 = 3000.0;
/// Depth, metres, up to which the ramps keep everything sharp.
const SHARP_TO_M: f32 = 500.0;

/// Process-lifetime gate: the host skips the hook while this is zero.
static GATE: AtomicU64 = AtomicU64::new(1);

pub fn apply_config(cfg: &Config) {
    GATE.store(u64::from(cfg.perfect_focus), Ordering::Release);
}

/// Frame words 34 to 39 for a picture with no blur: the ramps stay selected (far0 above zero, so the title's own
/// ramps do not apply), nothing in front is blurred, everything to `SHARP_TO_M` is sharp, and the blur radii are zero.
pub const fn planes() -> [f32; 6] {
    [0.0, 0.0, SHARP_TO_M, 2.0 * SHARP_TO_M, 0.0, 0.0]
}

/// Whether `frame` is a plausible camera frame pointer to write through.
fn plausible(frame: usize) -> bool {
    frame >= 0x10000 && frame.is_multiple_of(4)
}

/// Writes the no-blur words into the camera frame at `frame`.
fn write_words(frame: usize) {
    if plausible(frame) {
        crate::write_mem::<f32>(frame + 4 * FNUM_WORD, PINHOLE_FNUM);
        crate::write_mem::<[f32; 6]>(frame + 4 * RAMP_WORD, planes());
    }
}

unsafe extern "win64" fn before_frame_set(regs: *mut RegsEx) {
    write_words(unsafe { (*regs).rcx } as usize);
    let base = BASE.load(Ordering::Relaxed);
    if base != 0 {
        write_words(base + FINAL_RVA);
    }
}

fn sites_ok(base: usize) -> bool {
    crate::read_mem::<[u8; CALL_BYTES.len()]>(base + CALL_SITE_RVA) == Some(CALL_BYTES)
}

pub fn install(base: usize, inst: &mut Install) -> bool {
    if !sites_ok(base) {
        crate::log(
            "perfect_focus: camera frame call not recognised (other build or another mod); skipped",
        );
        return false;
    }
    BASE.store(base, Ordering::Release);
    let ok = unsafe {
        inst.call_ex(
            base + CALL_SITE_RVA,
            base + FRAME_SET_RVA,
            Some(before_frame_set),
            None,
            Some(&GATE),
            false,
        )
    };
    crate::log(&format!(
        "perfect_focus: camera frame hook {}",
        if ok { "ready" } else { "refused" }
    ));
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ramps_blur_nothing_yet_stay_selected() {
        let [near0, near1, far0, far1, near_px, far_px] = planes();
        assert_eq!(
            (near0, near1, near_px, far_px),
            (0.0, 0.0, 0.0, 0.0),
            "no blur radius anywhere"
        );
        assert!(
            far0 > 0.0 && far1 > far0,
            "a word above zero keeps the ramps selected over the lens"
        );
    }

    #[test]
    fn the_words_sit_where_the_title_reads_them() {
        assert_eq!(4 * FNUM_WORD, 0x70);
        assert_eq!(4 * RAMP_WORD, 0x88);
        // phone_focus patches the focus word, frame + 0x74, so both modules edit the same frame.
        assert_eq!(FINAL_RVA + 4 * (FNUM_WORD + 1), 0xA02_CFB4);
    }

    #[test]
    fn only_word_aligned_pointers_are_written_through() {
        assert!(!plausible(0) && !plausible(0x20) && !plausible(0x1_0002));
        assert!(plausible(0x1_0010) && plausible(0x1_0004));
    }

    #[test]
    fn the_call_reaches_the_frame_routine() {
        let rel = i32::from_le_bytes(CALL_BYTES[1..].try_into().unwrap());
        assert_eq!(
            (CALL_SITE_RVA as i64 + 5 + i64::from(rel)) as usize,
            FRAME_SET_RVA
        );
    }
}
