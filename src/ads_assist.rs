//! Aim down sights by default in first person on foot.
//!
//! The game's sight aim is the R3 click while the aim trigger is held. With the setting on, one R3
//! press is added to the pad once the aim trigger has been held for a moment, on foot, in first
//! person, unless the player clicks R3 themselves while aiming (then they are in charge).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::manual_gearbox::{PadOut, pad};

/// Aim trigger level that counts as aiming.
const AIM_TRIGGER: f32 = 0.35;
/// How long the trigger is held before the press, so a quick tap (talk, lock-on) does not click.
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
    crate::aim_probe::note_context(aim, out.buttons & pad::RS != 0, live, armed);
    if assist {
        out.buttons |= extra_buttons(armed, out.buttons, out.left_trigger, now);
    }
}

struct Assist {
    held_since: Option<Instant>,
    done: bool,
    press_until: Option<Instant>,
}

impl Assist {
    const fn new() -> Self {
        Self {
            held_since: None,
            done: false,
            press_until: None,
        }
    }

    /// Whether the extra click is down this frame.
    fn step(&mut self, on: bool, buttons: u32, aim_trigger: f32, now: Instant) -> bool {
        if !on || aim_trigger < AIM_TRIGGER {
            *self = Self::new();
            return false;
        }
        if buttons & pad::RS != 0 {
            // The player clicked it: leave the sight to them until they let go of the trigger.
            self.done = true;
            self.press_until = None;
            return false;
        }
        let since = *self.held_since.get_or_insert(now);
        if !self.done && now.saturating_duration_since(since) >= HOLD {
            self.done = true;
            self.press_until = Some(now + PRESS);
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

    #[test]
    fn one_click_after_the_hold_then_nothing_until_the_trigger_is_let_go() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        assert!(!a.step(true, 0, 1.0, ms(t0, 0)), "not yet");
        assert!(!a.step(true, 0, 1.0, ms(t0, 100)), "still holding off");
        assert!(a.step(true, 0, 1.0, ms(t0, 160)), "click down");
        assert!(a.step(true, 0, 1.0, ms(t0, 240)), "click still down");
        assert!(!a.step(true, 0, 1.0, ms(t0, 270)), "click released");
        assert!(!a.step(true, 0, 1.0, ms(t0, 2000)), "only once per hold");
        assert!(!a.step(true, 0, 0.0, ms(t0, 2100)), "trigger let go");
        assert!(!a.step(true, 0, 1.0, ms(t0, 2200)), "new hold, not yet");
        assert!(a.step(true, 0, 1.0, ms(t0, 2360)), "clicks again");
    }

    #[test]
    fn a_tap_of_the_trigger_never_clicks() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        for n in (0..140).step_by(10) {
            assert!(!a.step(true, 0, 1.0, ms(t0, n)));
        }
        assert!(!a.step(true, 0, 0.0, ms(t0, 150)));
        assert!(!a.step(true, 0, 1.0, ms(t0, 160)));
    }

    #[test]
    fn the_players_own_click_is_left_alone() {
        let t0 = Instant::now();
        let mut a = Assist::new();
        assert!(!a.step(true, 0, 1.0, ms(t0, 0)));
        assert!(!a.step(true, pad::RS, 1.0, ms(t0, 100)));
        assert!(
            !a.step(true, 0, 1.0, ms(t0, 400)),
            "no click on top of theirs"
        );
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
