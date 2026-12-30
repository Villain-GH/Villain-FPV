//! Honest races: removes the catch-up ("rubber-banding") the game gives race opponents.
//!
//! Every frame, for each car it paces, the title reads a catch-up percent `x` from the car's
//! driving data and sets the car's pace factor to `1 + 0.01 * x`. In a race `x` runs from about +65
//! (a car far behind the player, 1.65x) down to about -49 (a car far ahead, 0.51x); outside a race it
//! is 0. The percent comes back from one call (`CATCHUP_PICK`, which keeps the first of two floats
//! unless it is near zero) at `CATCHUP_CALL` in the 1.0.2.1 title. Returning 0 there gives every car
//! a pace factor of exactly 1.0, so a gap is only what the drivers made.
//!
//! Only this one call is hooked, and only its return value is changed. The call site is checked by
//! the host: it has to be a direct call to `CATCHUP_PICK`, so another build leaves the title alone.
//! The race rubber-band parameter native, opponents' speed multipliers and top-speed caps are not
//! touched.

use std::sync::atomic::{AtomicU64, Ordering};

use pengvin_mod::{Install, RegsEx};

/// The call that picks the catch-up percent, inside the per-car pace update.
const CATCHUP_CALL: usize = 0x2C_4952;
/// The routine it calls: returns its first float unless that is near zero, else its second.
const CATCHUP_PICK: usize = 0x515_D890;

/// Process-lifetime gate: the host skips the hook while this is zero.
static GATE: AtomicU64 = AtomicU64::new(0);

pub fn set_enabled(on: bool) {
    GATE.store(u64::from(on), Ordering::Release);
}

unsafe extern "win64" fn after_catchup_pick(regs_ptr: *mut RegsEx) {
    let regs = unsafe { &mut *regs_ptr };
    zero_catchup(regs);
}

/// Sets the returned percent (low float of `xmm0`) to 0; the rest of the register is kept.
fn zero_catchup(regs: &mut RegsEx) {
    regs.xmm[0][0..4].copy_from_slice(&0.0f32.to_le_bytes());
}

pub fn install(base: usize, inst: &mut Install) -> bool {
    let site = base + CATCHUP_CALL;
    let ok = unsafe {
        inst.call_ex(
            site,
            base + CATCHUP_PICK,
            None,
            Some(after_catchup_pick),
            Some(&GATE),
            false,
        )
    };
    if ok {
        crate::log(&format!(
            "honest_races: hooked race catch-up pick at {site:#x}"
        ));
    } else {
        crate::log(&format!(
            "honest_races: failed to hook race catch-up pick at {site:#x} (wrong build or already hooked)"
        ));
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regs_with_xmm0(bytes: [u8; 16]) -> RegsEx {
        // SAFETY: RegsEx is plain integers and byte arrays; all zeros is valid.
        let mut regs: RegsEx = unsafe { std::mem::zeroed() };
        regs.xmm[0] = bytes;
        regs
    }

    #[test]
    fn catchup_is_zeroed_for_boost_and_slowdown_and_the_rest_of_xmm0_is_kept() {
        for x in [65.0f32, -49.0, 0.4, 0.0] {
            let mut bytes = [0xAB; 16];
            bytes[0..4].copy_from_slice(&x.to_le_bytes());
            let mut regs = regs_with_xmm0(bytes);
            zero_catchup(&mut regs);
            assert_eq!(
                f32::from_le_bytes(regs.xmm[0][0..4].try_into().unwrap()),
                0.0
            );
            assert_eq!(regs.xmm[0][4..], bytes[4..]);
        }
    }

    #[test]
    fn gate_follows_the_setting() {
        set_enabled(true);
        assert_eq!(GATE.load(Ordering::Acquire), 1);
        set_enabled(false);
        assert_eq!(GATE.load(Ordering::Acquire), 0);
    }
}
