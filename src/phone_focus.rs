//! Eliminates first-person phone call depth-of-field blur.
//!
//! With the phone at the face (a call answered in first person) the title pulls the DOF focus
//! distance to ~0.12 m (or 0.3..0.5 m on speaker), blurring the whole world. Watching the seven
//! focus-distance copies in the title image's writable data and pushing those call bands to 20 m
//! keeps the world sharp during calls while leaving normal gameplay, phone ringing (~0.7 m),
//! text reading (0.25 m), and Photo Studio (0.20..20 m) untouched.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const COPIES: [usize; 7] = [
    0x919_9b00, 0x919_9c00, 0x91a_b950, 0x91a_ba50, 0xa02_cfb4, 0xa94_d8e4, 0xa94_d994,
];
// Build 1.0.2.1 fingerprint (manual_gearbox::UPDATE prologue).
const GAME_CHECK_RVA: usize = 0x0519_9c60;
const GAME_CHECK_BYTES: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
const NEAR: f32 = 0.19;
const SPEAKER: std::ops::Range<f32> = 0.3..0.5;
const FAR: f32 = 20.0;

static ENABLED: AtomicBool = AtomicBool::new(true);
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

fn made(now: f32) -> Option<f32> {
    ((now > 0.0 && now < NEAR) || SPEAKER.contains(&now)).then_some(FAR)
}

/// Starts the background watcher once over the mapped title image at `base`.
pub fn start(base: usize) -> Result<(), String> {
    if base == 0 {
        return Err("null base".into());
    }
    // UNDO-NOTE (2026-12-29, commit 7782ef6, added unprompted from a Windows tester log; owner kept it):
    // this check used to be the exact-bytes read
    //   `crate::read_mem::<[u8; 8]>(base + GAME_CHECK_RVA) != Some(GAME_CHECK_BYTES)`
    // which made phone focus switch itself off on Windows. To undo: restore that line or `git revert 7782ef6`.
    // Build fingerprint only. The transmission hook patches this same routine entry first on
    // Windows, so accept our own (or another mod's) detour as well as the stock prologue; the
    // transmission install does the exact byte check before it hooks.
    if !crate::call_site_ok(base, GAME_CHECK_RVA, &GAME_CHECK_BYTES) {
        crate::log("phone_focus: 1.0.2.1 prologue mismatch (disabled)");
        return Err("prologue mismatch".into());
    }
    if STARTED.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let copies = COPIES.map(|at| base + at);
    let watch = move || {
        // UNDO-NOTE (2026-12-29, beta.6, diagnostic for the collectible-card focus question): the `seen`
        // list and the "pushed ... m" log below only record values; deleting them changes no behaviour.
        // Each distinct original distance (0.01 m steps) is logged once, so a held card's or
        // other prop's real focus distance can be read from the log; capped to keep it short.
        let mut seen: Vec<i32> = Vec::with_capacity(32);
        loop {
            if ENABLED.load(Ordering::Relaxed) {
                for at in copies {
                    if let Some(cur) = crate::read_mem::<f32>(at)
                        && let Some(far) = made(cur)
                    {
                        let bucket = (cur * 100.0).round() as i32;
                        if seen.len() < 32 && !seen.contains(&bucket) {
                            seen.push(bucket);
                            crate::log(&format!(
                                "phone_focus: pushed {cur:.4} m to {far} m (copy +{:#x})",
                                at - base
                            ));
                        }
                        crate::write_mem(at, far);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    std::thread::Builder::new()
        .name("villain-fpv-phone-focus".into())
        .spawn(watch)
        .map(|_| ())
        .map_err(|e| {
            STARTED.store(false, Ordering::Release);
            e.to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_calls_close_focus_is_made_far() {
        assert_eq!(made(0.12), Some(FAR));
        assert_eq!(made(0.1175), Some(FAR));
        assert_eq!(made(0.319), Some(FAR));
        assert_eq!(made(0.389), Some(FAR));
        assert_eq!(made(0.25), None);
        for now in [0.25, 0.73, 0.84, 0.20, 0.5, 20.0, 1000.0] {
            assert_eq!(made(now), None, "{now}");
        }
        assert_eq!(made(0.0), None);
        assert_eq!(made(f32::NAN), None);
        assert_eq!(made(-1.0), None);
    }
}
