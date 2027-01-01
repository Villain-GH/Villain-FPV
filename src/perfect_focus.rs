//! Perfect focus: a sharp world whenever the title pulls its lens focus close (`perfect_focus = close`, the default),
//! or no depth-of-field blur anywhere (`always`).
//!
//! Collectible cards, books, magazines, the phone, speaker calls (also while driving) and any close-up pull the lens
//! focus distance to a few centimetres and blur the world. Fixing each case by pushing the focus distance
//! (`phone_focus`) races the game's own writes. This module takes the blur away at the source instead, and in `close`
//! leaves the game's normal depth of field alone the rest of the time.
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

use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use pengvin_mod::{Install, RegsEx};

use crate::config::{Config, FocusMode};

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

/// Process-lifetime gate: the host skips the hook while this is zero (mode `off`).
static GATE: AtomicU64 = AtomicU64::new(1);
/// 0 = off, 1 = close-ups, 2 = always.
static MODE: AtomicU8 = AtomicU8::new(1);

/// Focus distance, metres, under which the title is looking at something held close: a phone call (0.12, speaker 0.3
/// to 0.5, ringing 0.7), text (0.25), a card or a book.
const CLOSE_M: f32 = 1.0;
/// Stays sharp this long after the last close frame, so the picture does not flicker while the focus jitters.
const HOLD_MS: u64 = 400;
static LAST_CLOSE_MS: AtomicU64 = AtomicU64::new(0);
static LOGGED_CLOSE: AtomicU8 = AtomicU8::new(0);

pub fn apply_config(cfg: &Config) {
    MODE.store(
        match cfg.perfect_focus {
            FocusMode::Off => 0,
            FocusMode::Close => 1,
            FocusMode::Always => 2,
        },
        Ordering::Release,
    );
    GATE.store(
        u64::from(cfg.perfect_focus != FocusMode::Off),
        Ordering::Release,
    );
}

/// Whether a lens focus distance is a held-close one.
fn is_close(dist: f32) -> bool {
    dist.is_finite() && dist > 0.0 && dist < CLOSE_M
}

/// Whether the picture stays sharp at `now_ms`, given this frame's closeness and when it was last close.
fn stay_sharp(close_now: bool, now_ms: u64, last_close_ms: u64) -> bool {
    close_now || (last_close_ms != 0 && now_ms.saturating_sub(last_close_ms) < HOLD_MS)
}

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    // +1 so a frame in the first millisecond is not read as "never close".
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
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

/// The frame word that holds the lens focus distance (`phone_focus` patches the same word of the final frame).
const FOCUS_WORD: usize = 29;

unsafe extern "win64" fn before_frame_set(regs: *mut RegsEx) {
    let frame = unsafe { (*regs).rcx } as usize;
    let base = BASE.load(Ordering::Relaxed);
    let final_frame = if base != 0 { base + FINAL_RVA } else { 0 };
    if MODE.load(Ordering::Relaxed) == 1 {
        let dist = |f: usize| {
            if plausible(f) {
                crate::read_mem::<f32>(f + 4 * FOCUS_WORD).unwrap_or(0.0)
            } else {
                0.0
            }
        };
        let (on_stack, last) = (dist(frame), dist(final_frame));
        let close =
            is_close(on_stack) || ((on_stack.is_nan() || on_stack <= 0.0) && is_close(last));
        let now = now_ms();
        if close {
            LAST_CLOSE_MS.store(now, Ordering::Relaxed);
        }
        let sharp = stay_sharp(close, now, LAST_CLOSE_MS.load(Ordering::Relaxed));
        if LOGGED_CLOSE.swap(u8::from(sharp), Ordering::Relaxed) != u8::from(sharp) {
            crate::log(&format!(
                "perfect_focus: {} (focus {on_stack:.2} m in the new frame, {last:.2} m in the last)",
                if sharp {
                    "close focus, world kept sharp"
                } else {
                    "normal depth of field"
                }
            ));
        }
        if !sharp {
            return;
        }
    }
    write_words(frame);
    if final_frame != 0 {
        write_words(final_frame);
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
    fn a_focus_distance_under_a_metre_is_close() {
        for d in [0.12, 0.25, 0.4, 0.7, 0.99] {
            assert!(is_close(d), "{d}");
        }
        for d in [0.0, -1.0, 1.0, 3.0, 20.0, f32::NAN, f32::INFINITY] {
            assert!(!is_close(d), "{d}");
        }
    }

    #[test]
    fn the_picture_stays_sharp_briefly_after_the_focus_goes_far() {
        assert!(stay_sharp(true, 1000, 0));
        assert!(stay_sharp(false, 1300, 1000), "inside the hold");
        assert!(!stay_sharp(false, 1000 + HOLD_MS, 1000), "hold over");
        assert!(!stay_sharp(false, 5000, 0), "never close");
    }

    #[test]
    fn the_focus_word_is_the_one_phone_focus_patches() {
        assert_eq!(FINAL_RVA + 4 * FOCUS_WORD, 0xA02_CFB4);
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
