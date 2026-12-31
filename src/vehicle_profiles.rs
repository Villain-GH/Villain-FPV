//! Settings a vehicle model keeps of its own: `car.<8 hex digits of the model hash>.<setting> =
//! <value>` lines in `villain_fpv.ini`, each one a setting of the main file with this model's
//! value. A model's lines are laid over the global settings while the player is in it.
//!
//! Only the settings that make sense for one car can be set this way (see `eligible`): the
//! assists, the exhaust, the shifting, the field of view and the lamps, not the keys, the wheel,
//! the colours or the map.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::config::ini_key_val;

const PREFIX: &str = "car.";

/// A model's own settings, by the name each has in the settings file.
pub type Settings = BTreeMap<String, String>;

static MAP: Mutex<BTreeMap<u32, Settings>> = Mutex::new(BTreeMap::new());

fn lock() -> std::sync::MutexGuard<'static, BTreeMap<u32, Settings>> {
    MAP.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a setting can differ from car to car.
pub fn eligible(key: &str) -> bool {
    matches!(
        key,
        "manual_enabled"
            | "manual_start_on"
            | "launch_control"
            | "exhaust_pops"
            | "jake_brake"
            | "jake_brake_strength"
            | "kb_soft_throttle"
            | "kb_soft_throttle_cap"
            | "pad_soft_throttle"
            | "pad_soft_throttle_cap"
            | "assist_abs"
            | "assist_abs_filter_native"
            | "assist_tcs"
            | "assist_esp"
            | "assist_lsd"
            | "assist_awd"
            | "physics_throttle_hook"
            | "manual_idle_creep"
            | "manual_creep_strength"
            | "manual_shift_throttle_cut"
            | "manual_shift_throttle_cut_ms"
            | "manual_auto_clutch_when_armed"
            | "manual_over_rev_limit"
            | "manual_engine_damage"
            | "manual_engine_damage_scale"
            | "manual_stall_engine"
            | "manual_brake_reverses"
            | "third_person_vehicle"
            | "first_person_vehicle"
            | "fp_vehicle_exposure_ev"
            | "fp_vehicle_speed_exposure_ev"
            | "speedometer_lamps"
            | "speedometer_boost"
            | "speedometer_boost_all"
            | "speedometer_boost_psi"
    )
}

/// The setting `key` of the model `model_hash`, as it is named in the settings file.
fn line_key(model_hash: u32, key: &str) -> String {
    format!("{PREFIX}{model_hash:08x}.{key}")
}

/// `(model hash, setting)` from the name of one line, when it is one of these.
fn split_key(line_key: &str) -> Option<(u32, String)> {
    let lo = line_key.to_ascii_lowercase();
    let rest = lo.strip_prefix(PREFIX)?;
    let (hex, key) = rest.split_once('.')?;
    if hex.len() != 8 || !eligible(key) {
        return None;
    }
    Some((u32::from_str_radix(hex, 16).ok()?, key.to_owned()))
}

/// Every model's own settings in the settings `text`.
pub fn parse(text: &str) -> BTreeMap<u32, Settings> {
    let mut out: BTreeMap<u32, Settings> = BTreeMap::new();
    for (k, v) in text.lines().filter_map(ini_key_val) {
        if let Some((hash, key)) = split_key(k) {
            out.entry(hash).or_default().insert(key, v.to_owned());
        }
    }
    out
}

/// `text` with its models' settings replaced by `profiles`, the rest of it untouched.
pub fn rewrite(text: &str, profiles: &BTreeMap<u32, Settings>) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = text
        .lines()
        .filter(|l| !ini_key_val(l).is_some_and(|(k, _)| split_key(k).is_some()))
        .map(str::to_owned)
        .collect();
    for (&hash, settings) in profiles {
        out.extend(
            settings
                .iter()
                .map(|(key, value)| format!("{} = {value}", line_key(hash, key))),
        );
    }
    let mut text = out.join(eol);
    text.push_str(eol);
    text
}

/// A model's own settings.
pub fn get(model_hash: u32) -> Settings {
    if model_hash == 0 {
        return Settings::new();
    }
    lock().get(&model_hash).cloned().unwrap_or_default()
}

/// Replaces a model's own settings, and everything else when `model_hash` is `0` and `settings` is
/// empty.
pub fn set(model_hash: u32, settings: Settings) {
    if model_hash == 0 {
        return;
    }
    let mut map = lock();
    if settings.is_empty() {
        map.remove(&model_hash);
    } else {
        map.insert(model_hash, settings);
    }
}

/// Every model's own settings.
pub fn all() -> BTreeMap<u32, Settings> {
    lock().clone()
}

/// Replaces what is held with the settings in the settings `text`.
pub fn load(text: &str) {
    *lock() = parse(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_models_lines_parse_and_rewrite_round_trip() {
        let text = "exhaust_pops = off\r\ncar.1A2B3C4D.exhaust_pops = on\r\ncar.1a2b3c4d.assist_abs = true\r\ncar.1a2b3c4d.menu_key = F9\r\ncar.0000abcd.assist_tcs = full\r\n";
        let found = parse(text);
        // The menu key is not a setting a car can have of its own.
        assert_eq!(found[&0x1a2b_3c4d].len(), 2);
        assert_eq!(found[&0x1a2b_3c4d]["exhaust_pops"], "on");
        assert_eq!(found[&0xabcd]["assist_tcs"], "full");
        let mut changed = found.clone();
        changed.remove(&0xabcd);
        let out = rewrite(text, &changed);
        assert!(out.starts_with("exhaust_pops = off\r\n"));
        assert_eq!(parse(&out), changed);
        // A line that is not a setting a car can have is not ours to rewrite.
        assert!(out.contains("car.1a2b3c4d.menu_key = F9"));
    }

    #[test]
    fn only_settings_that_make_sense_for_a_car_are_eligible() {
        for yes in [
            "assist_abs",
            "exhaust_pops",
            "launch_control",
            "first_person_vehicle",
        ] {
            assert!(eligible(yes), "{yes}");
        }
        for no in [
            "menu_key",
            "wheel_enabled",
            "dial_color_low",
            "gps_route_hud",
            "manual_input",
        ] {
            assert!(!eligible(no), "{no}");
        }
    }

    #[test]
    fn the_settings_file_keeps_a_models_lines_when_condensed() {
        let text = "car.0000abcd.exhaust_pops = on\nexhaust_pops = off\n";
        let kept = crate::config::Config::condense(text, true);
        assert_eq!(parse(&kept).get(&0xabcd).map(|s| s.len()), Some(1));
    }
}
