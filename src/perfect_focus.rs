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
//! Where: the game writes its final camera frame in one place, a routine at `FRAME_SET_RVA` that copies the frame it
//! is given (`rcx`) into the final frame. A hook there sets the words on that frame just before the copy, so every
//! picture the title draws carries them.
//!
//! Credit: the ramp words and the lens fallback come from the Villain Wear studio camera autofocus
//! (`autofocus_logic`, same author), which found that the ramps override the lens.

use std::sync::atomic::{AtomicU64, Ordering};

use pengvin_mod::{Install, RegsEx};

use crate::config::Config;

/// Routine that copies a camera frame (`rcx`) into the final frame then tail-jumps to the copy:
/// `mov rdx, rcx; lea rcx, [rip+final]`. Only these two instructions are hooked; the `jmp` stays in place.
const FRAME_SET_RVA: usize = 0x5DB_2BD0;
const FRAME_SET_HEAD: [u8; 10] = [0x48, 0x89, 0xCA, 0x48, 0x8D, 0x0D, 0x66, 0xA3, 0x27, 0x04];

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

unsafe extern "win64" fn before_frame_set(regs: *mut RegsEx) {
    let frame = unsafe { (*regs).rcx } as usize;
    if !plausible(frame) {
        return;
    }
    crate::write_mem::<f32>(frame + 4 * FNUM_WORD, PINHOLE_FNUM);
    crate::write_mem::<[f32; 6]>(frame + 4 * RAMP_WORD, planes());
}

fn head_ok(base: usize) -> bool {
    crate::read_mem::<[u8; FRAME_SET_HEAD.len()]>(base + FRAME_SET_RVA) == Some(FRAME_SET_HEAD)
}

pub fn install(base: usize, inst: &mut Install) -> bool {
    if !head_ok(base) {
        crate::log(
            "perfect_focus: camera frame routine not recognised (other build or another mod); skipped",
        );
        return false;
    }
    let ok = unsafe {
        inst.entry_ex(
            base + FRAME_SET_RVA,
            &FRAME_SET_HEAD,
            Some(before_frame_set),
            None,
            Some(&GATE),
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
        assert_eq!(0xA02_CF40 + 4 * (FNUM_WORD + 1), 0xA02_CFB4);
    }

    #[test]
    fn only_word_aligned_pointers_are_written_through() {
        assert!(!plausible(0) && !plausible(0x20) && !plausible(0x1_0002));
        assert!(plausible(0x1_0010) && plausible(0x1_0004));
    }

    #[test]
    fn the_hook_head_is_two_whole_instructions() {
        // mov rdx, rcx (3 bytes) then lea rcx, [rip+disp32] (7 bytes), with no branch inside.
        assert_eq!(FRAME_SET_HEAD[..3], [0x48, 0x89, 0xCA]);
        assert_eq!(FRAME_SET_HEAD[3..6], [0x48, 0x8D, 0x0D]);
    }
}
