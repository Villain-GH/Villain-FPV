//! The speedometer layout a vehicle model has of its own: `speedo_layout_<8 hex digits of the
//! model hash> = <layout>` in `villain_fpv.ini`. It is kept here and not in `Config` because the
//! list grows with the vehicles the player sets one for.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::config::{SpeedoLayout, ini_key_val};

const PREFIX: &str = "speedo_layout_";

static MAP: Mutex<BTreeMap<u32, SpeedoLayout>> = Mutex::new(BTreeMap::new());

fn key(model_hash: u32) -> String {
    format!("{PREFIX}{model_hash:08x}")
}

/// `(model hash, layout)` from one `speedo_layout_<hash> = <layout>` setting.
fn entry(key: &str, val: &str) -> Option<(u32, SpeedoLayout)> {
    let lo = key.to_ascii_lowercase();
    let hex = lo.strip_prefix(PREFIX)?;
    if hex.len() != 8 {
        return None;
    }
    Some((
        u32::from_str_radix(hex, 16).ok()?,
        SpeedoLayout::parse(val)?,
    ))
}

/// Every vehicle layout in the settings `text`.
pub fn parse(text: &str) -> BTreeMap<u32, SpeedoLayout> {
    text.lines()
        .filter_map(ini_key_val)
        .filter_map(|(k, v)| entry(k, v))
        .collect()
}

/// `text` with its vehicle layouts replaced by `layouts`, the rest of it untouched.
fn rewrite(text: &str, layouts: &BTreeMap<u32, SpeedoLayout>) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = text
        .lines()
        .filter(|l| !ini_key_val(l).is_some_and(|(k, v)| entry(k, v).is_some()))
        .map(str::to_owned)
        .collect();
    out.extend(
        layouts
            .iter()
            .map(|(&hash, layout)| format!("{} = {}", key(hash), layout.as_ini())),
    );
    let mut text = out.join(eol);
    text.push_str(eol);
    text
}

fn lock() -> std::sync::MutexGuard<'static, BTreeMap<u32, SpeedoLayout>> {
    MAP.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The layout `model_hash` has of its own.
pub fn get(model_hash: u32) -> Option<SpeedoLayout> {
    if model_hash == 0 {
        return None;
    }
    lock().get(&model_hash).copied()
}

/// How many vehicle models have a layout of their own.
pub fn count() -> usize {
    lock().len()
}

/// Replaces what is held with the layouts in the settings `text`.
pub fn load(text: &str) {
    *lock() = parse(text);
}

/// Sets, or with `None` clears, a model's own layout, and returns the settings text to save with
/// it changed.
pub fn set(model_hash: u32, layout: Option<SpeedoLayout>) -> impl FnOnce(&str) -> String {
    let snapshot = {
        let mut map = lock();
        match layout {
            Some(l) if model_hash != 0 => {
                map.insert(model_hash, l);
            }
            _ => {
                map.remove(&model_hash);
            }
        }
        map.clone()
    };
    move |text| rewrite(text, &snapshot)
}

/// Clears every model's own layout, and returns the settings text to save with that done.
pub fn clear() -> impl FnOnce(&str) -> String {
    lock().clear();
    |text| rewrite(text, &BTreeMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vehicle_layout_parses_from_its_key() {
        let text = "speedometer_layout = dial\nspeedo_layout_1a2B3c4d = truck\nspeedo_layout_12 = sport\nspeedo_layout_0000abcd = nonsense\n";
        let found = parse(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[&0x1a2b_3c4d], SpeedoLayout::Truck);
    }

    #[test]
    fn rewriting_keeps_other_lines_and_replaces_the_old_entries() {
        let text = "speedometer_layout = forza\r\nspeedo_layout_00000001 = retro\r\nmanual_input = auto\r\n";
        let layouts = BTreeMap::from([(2u32, SpeedoLayout::Sport)]);
        let out = rewrite(text, &layouts);
        assert_eq!(
            out,
            "speedometer_layout = forza\r\nmanual_input = auto\r\nspeedo_layout_00000002 = sport\r\n"
        );
        assert_eq!(parse(&out), layouts);
    }

    #[test]
    fn the_settings_file_keeps_its_vehicle_layouts_when_condensed() {
        let text = "speedo_layout_0000abcd = truck\nspeedometer_layout = dial\n";
        let kept = crate::config::Config::condense(text, true);
        assert_eq!(parse(&kept).get(&0xabcd), Some(&SpeedoLayout::Truck));
    }
}
