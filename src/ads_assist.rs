//! Remembers the aiming mode (hip or down the sights) in first person on foot.
//!
//! The game's sight aim is the R3 click while the aim trigger is held, and every aim starts at the
//! hip. With the setting on, the last mode the player ended an aim in is remembered: when the
//! trigger has been held for a moment, on foot, in first person, with a weapon in hand, and the last
//! aim was down the sights, one R3 press is added. The player's own R3 clicks while aiming change
//! what is remembered. The first aim after a launch goes down the sights.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::manual_gearbox::{PadOut, pad};

/// Aim trigger level that counts as aiming.
const AIM_TRIGGER: f32 = 0.35;
/// How long the trigger is held before the press, so a quick tap (talk, lock-on) does not click.
/// This is also the time spent in the game's middle aim before the sights. 50 ms was too short for the game to take
/// the click reliably (tester report on beta.2), so it is back at the 150 ms that worked.
const HOLD: Duration = Duration::from_millis(150);
/// How long the added click is held.
const PRESS: Duration = Duration::from_millis(100);

static ENABLED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Assist> = Mutex::new(Assist::new());

pub fn apply_config(cfg: &Config) {
    ENABLED.store(cfg.on_foot_auto_ads, Relaxed);
}

/// Buttons to add this frame. `on_foot_fp` is true on foot, in first person, with the game running.
pub fn extra_buttons(on_foot_fp: bool, buttons: u32, aim_trigger: f32, now: Instant) -> u32 {
    let on = ENABLED.load(Relaxed) && on_foot_fp;
    let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    if st.step(on, buttons, aim_trigger, now) {
        pad::RS
    } else {
        0
    }
}

/// Applies the assist to the pad the title is about to read, and tells the probe what the pad is doing.
pub fn on_pad(out: &mut PadOut, now: Instant) {
    let assist = ENABLED.load(Relaxed);
    if !assist && !crate::aim_probe::enabled() {
        return;
    }
    let aim = out.left_trigger >= AIM_TRIGGER;
    // Only look into the game's memory while aiming: it is the only time the answer matters.
    let live = aim
        && crate::manual_gearbox::on_foot()
        && crate::exposure::first_person_active()
        && crate::drivecam::unpaused()
        && !crate::overlay_menu::is_open();
    let armed = live && crate::drivecam::local_player_armed();
    let own_r3 = out.buttons & pad::RS != 0;
    crate::aim_probe::note_context(aim, own_r3, live, armed);
    let extra = if assist {
        extra_buttons(armed, out.buttons, out.left_trigger, now)
    } else {
        0
    };
    out.buttons |= extra;
    crate::aim_probe::observe(out.left_trigger, own_r3, extra != 0);
}

struct Assist {
    held_since: Option<Instant>,
    /// The sights were last used: the mode the next aim starts in.
    remembered_ads: bool,
    /// Our best model of the game's state in this aim (every aim starts at the hip).
    in_ads: bool,
    /// The hold is over, so the decision (click or not) has been made for this aim.
    decided: bool,
    r3_was_down: bool,
    press_until: Option<Instant>,
}

impl Assist {
    const fn new() -> Self {
        Self {
            held_since: None,
            remembered_ads: true,
            in_ads: false,
            decided: false,
            r3_was_down: false,
            press_until: None,
        }
    }

    /// Back to between aims. What is remembered stays.
    fn let_go(&mut self) {
        *self = Self {
            remembered_ads: self.remembered_ads,
            ..Self::new()
        };
    }

    /// Whether the extra click is down this frame.
    fn step(&mut self, on: bool, buttons: u32, aim_trigger: f32, now: Instant) -> bool {
        if !on || aim_trigger < AIM_TRIGGER {
            self.let_go();
            return false;
        }
        let r3_down = buttons & pad::RS != 0;
        if r3_down && !self.r3_was_down {
            // The player's own click flips the sights, and the mode they leave it in is kept.
            self.in_ads = !self.in_ads;
            self.remembered_ads = self.in_ads;
            self.decided = true;
            self.press_until = None;
        }
        self.r3_was_down = r3_down;
        let since = *self.held_since.get_or_insert(now);
        if !self.decided && now.saturating_duration_since(since) >= HOLD {
            self.decided = true;
            if self.remembered_ads {
                self.in_ads = true;
                self.press_until = Some(now + PRESS);
            }
        }
        self.press_until.is_some_and(|until| now < until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(t0: Instant, n: u64) -> Instant {
        t0 + Duration::from_millis(n)
    }

    /// Holds aim for `len` ms from `from`, stepping every 10 ms; returns whether a click was seen.
    fn hold(a: &mut Assist, t0: Instant, from: u64, len: u64) -> bool {
        let mut clicked = false;
        for n in (from..from + len).step_by(10) {
            clicked |= a.step(true, 0, 1.0, ms(t0, n));
        }
        clicked
    }

    #[test]
    fn the_first_aim_goes_down_the_sights_after_the_hold_with_one_click() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        assert!(!a.step(true, 0, 1.0, ms(t0, 0)), "not yet");
        assert!(!a.step(true, 0, 1.0, ms(t0, 100)), "still holding off");
        assert!(a.step(true, 0, 1.0, ms(t0, 160)), "click down");
        assert!(a.step(true, 0, 1.0, ms(t0, 240)), "click still down");
        assert!(!a.step(true, 0, 1.0, ms(t0, 270)), "click released");
        assert!(!a.step(true, 0, 1.0, ms(t0, 2000)), "only once per aim");
    }

    #[test]
    fn leaving_the_sights_with_your_own_click_is_remembered() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        assert!(hold(&mut a, t0, 0, 400), "first aim: sights");
        // The player clicks R3 to drop to the hip, then lets go of aim.
        assert!(!a.step(true, pad::RS, 1.0, ms(t0, 500)));
        assert!(!a.step(true, 0, 1.0, ms(t0, 520)));
        assert!(!a.step(true, 0, 0.0, ms(t0, 600)), "aim released");
        assert!(!hold(&mut a, t0, 700, 600), "next aim stays at the hip");
        assert!(!a.step(true, 0, 0.0, ms(t0, 1400)));
        assert!(!hold(&mut a, t0, 1500, 600), "and the one after");
    }

    #[test]
    fn going_down_the_sights_yourself_is_remembered_too() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        // Drop to hip first so the memory says hip.
        assert!(hold(&mut a, t0, 0, 400));
        assert!(!a.step(true, pad::RS, 1.0, ms(t0, 500)));
        assert!(!a.step(true, 0, 1.0, ms(t0, 520)));
        assert!(!a.step(true, 0, 0.0, ms(t0, 600)));
        // This aim the player clicks into the sights at once, before the hold is over.
        assert!(!a.step(true, 0, 1.0, ms(t0, 700)));
        assert!(!a.step(true, pad::RS, 1.0, ms(t0, 730)));
        assert!(!a.step(true, 0, 1.0, ms(t0, 760)));
        assert!(
            !a.step(true, 0, 1.0, ms(t0, 900)),
            "no click on top of theirs"
        );
        assert!(!a.step(true, 0, 0.0, ms(t0, 1000)));
        assert!(
            hold(&mut a, t0, 1100, 400),
            "the next aim starts in the sights"
        );
    }

    #[test]
    fn a_held_r3_counts_as_one_click() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        assert!(hold(&mut a, t0, 0, 400));
        for n in (500..800).step_by(10) {
            let _ = a.step(true, pad::RS, 1.0, ms(t0, n));
        }
        assert!(!a.step(true, 0, 0.0, ms(t0, 900)));
        assert!(
            !hold(&mut a, t0, 1000, 600),
            "one click left the sights, once"
        );
    }

    #[test]
    fn a_tap_of_the_trigger_never_clicks_and_changes_nothing() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        for n in (0..40).step_by(10) {
            assert!(!a.step(true, 0, 1.0, ms(t0, n)));
        }
        assert!(!a.step(true, 0, 0.0, ms(t0, 45)));
        assert!(hold(&mut a, t0, 200, 400), "the memory is still the sights");
    }

    #[test]
    fn nothing_when_off_the_foot_or_in_the_wrong_view() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        assert!(!a.step(false, 0, 1.0, ms(t0, 0)));
        assert!(!a.step(false, 0, 1.0, ms(t0, 500)));
    }

    #[test]
    fn the_setting_gates_the_extra_button() {
        let t0 = Instant::now();
        ENABLED.store(false, Relaxed);
        assert_eq!(extra_buttons(true, 0, 1.0, ms(t0, 0)), 0);
        assert_eq!(extra_buttons(true, 0, 1.0, ms(t0, 500)), 0);
        ENABLED.store(true, Relaxed);
        let _ = extra_buttons(true, 0, 0.0, ms(t0, 600));
        let _ = extra_buttons(true, 0, 1.0, ms(t0, 610));
        assert_eq!(extra_buttons(true, 0, 1.0, ms(t0, 770)), pad::RS);
        ENABLED.store(false, Relaxed);
        let _ = extra_buttons(true, 0, 0.0, ms(t0, 800));
    }
}
