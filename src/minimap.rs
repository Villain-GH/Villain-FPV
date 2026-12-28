//! Minimap zoom level multiplier (build 1.0.2.1).
//!
//! Hooks the single per-frame call to the game's radar zoom calculator at `+0x022c6355`
//! (`call +0x008b7e10`), which returns the minimap zoom scale in `xmm0` before `+0x00b8458b`
//! multiplies the radar camera height and clamps it between the map's min and max heights.
//!
//! Separate multipliers for driving (`minimap_zoom_driving`) and on foot (`minimap_zoom_on_foot`):
//! - `1.00x` = stock game zoom (no change)
//! - `< 1.00x` = zoomed out (wider road/city view, down to `0.20x`)
//! - `> 1.00x` = zoomed in (closer street view, up to `1.25x`)
//!
//! Leaves expanded radar (`[radar_mgr + 0x501] == 1`) untouched.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use pengvin_mod::{Install, RegsEx};

use crate::config::Config;

/// Call site in the minimap frame update (`0x1422c6355`: `call 0x1408b7e10`).
const RADAR_ZOOM_SITE: usize = 0x022c_6355;
const RADAR_ZOOM_TARGET: usize = 0x008b_7e10;
/// `u8` flag on `radar_mgr` (`rdi` across the call): `1` when expanded radar is active.
const RADAR_EXPANDED_AT: usize = 0x501;
/// `u8` global: non-zero while the player is aboard a vehicle.
const ABOARD: usize = 0x856_87f7;

pub const ZOOM_MIN: f32 = 0.20;
pub const ZOOM_MAX: f32 = 1.25;

static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static DRIVING_ZOOM_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static ON_FOOT_ZOOM_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

pub fn apply_config(cfg: &Config) {
    DRIVING_ZOOM_BITS.store(
        cfg.minimap_zoom_driving.clamp(ZOOM_MIN, ZOOM_MAX).to_bits(),
        Ordering::Relaxed,
    );
    ON_FOOT_ZOOM_BITS.store(
        cfg.minimap_zoom_on_foot.clamp(ZOOM_MIN, ZOOM_MAX).to_bits(),
        Ordering::Relaxed,
    );
}

fn xmm0_f32(regs: &RegsEx) -> f32 {
    f32::from_le_bytes([
        regs.xmm[0][0],
        regs.xmm[0][1],
        regs.xmm[0][2],
        regs.xmm[0][3],
    ])
}

fn set_xmm0_f32(regs: &mut RegsEx, v: f32) {
    regs.xmm[0][0..4].copy_from_slice(&v.to_le_bytes());
}

fn scale_zoom(cur: f32, driving: f32, on_foot: f32, aboard: bool, expanded: bool) -> f32 {
    if expanded || !cur.is_finite() || cur <= 0.0 {
        return cur;
    }
    let mult = if aboard { driving } else { on_foot };
    if !mult.is_finite() || (mult - 1.0).abs() < 1e-4 {
        return cur;
    }
    (cur * mult.clamp(ZOOM_MIN, ZOOM_MAX)).clamp(0.05, 10.0)
}

unsafe extern "win64" fn after_radar_zoom(regs_ptr: *mut RegsEx) {
    let base = TITLE_BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    let driving = f32::from_bits(DRIVING_ZOOM_BITS.load(Ordering::Relaxed));
    let on_foot = f32::from_bits(ON_FOOT_ZOOM_BITS.load(Ordering::Relaxed));
    if (driving - 1.0).abs() < 1e-4 && (on_foot - 1.0).abs() < 1e-4 {
        return;
    }

    let regs = unsafe { &mut *regs_ptr };
    let mgr = regs.rdi as usize;
    let expanded =
        mgr >= 0x10000 && crate::read_mem::<u8>(mgr + RADAR_EXPANDED_AT).is_some_and(|v| v == 1);
    let aboard = crate::read_mem::<u8>(base + ABOARD).is_some_and(|v| v != 0);

    let cur = xmm0_f32(regs);
    let next = scale_zoom(cur, driving, on_foot, aboard, expanded);
    if (next - cur).abs() > 1e-6 {
        set_xmm0_f32(regs, next);
    }
}

pub fn install(base: usize, inst: &mut Install) -> bool {
    let site = base + RADAR_ZOOM_SITE;
    let target = base + RADAR_ZOOM_TARGET;
    let ok = unsafe { inst.call_ex(site, target, None, Some(after_radar_zoom), None, false) };
    if ok {
        TITLE_BASE.store(base, Ordering::Release);
        crate::log(&format!(
            "minimap: hooked radar zoom calculator at {site:#x}"
        ));
    } else {
        crate::log(&format!(
            "minimap: failed to hook radar zoom calculator at {site:#x}"
        ));
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_and_expanded_pass_through_unchanged() {
        assert_eq!(scale_zoom(1.25, 1.0, 1.0, true, false), 1.25);
        assert_eq!(scale_zoom(1.25, 1.0, 1.0, false, false), 1.25);
        assert_eq!(scale_zoom(2.0, 1.8, 1.5, true, true), 2.0);
        assert_eq!(scale_zoom(0.0, 1.8, 1.5, true, false), 0.0);
        assert!(scale_zoom(f32::NAN, 1.8, 1.5, true, false).is_nan());
    }

    #[test]
    fn scales_driving_and_on_foot_independently() {
        assert!((scale_zoom(1.0, 0.55, 0.85, true, false) - 0.55).abs() < 1e-6);
        assert!((scale_zoom(1.0, 0.55, 0.85, false, false) - 0.85).abs() < 1e-6);
        // Respects multiplier clamp bounds
        assert!((scale_zoom(1.0, 10.0, 0.05, true, false) - ZOOM_MAX).abs() < 1e-6);
        assert!((scale_zoom(1.0, 10.0, 0.05, false, false) - ZOOM_MIN).abs() < 1e-6);
    }
}
