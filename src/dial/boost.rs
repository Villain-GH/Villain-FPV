//! The boost gauge: a small round gauge beside the speedometer, after an aftermarket turbo gauge.
//! A black face with ice-blue ticks and numerals, vacuum (inHg) from the bottom to the left, boost
//! (psi) from the left over the top to the right, a red bar needle and a seven-segment readout
//! in the empty lower right.
//!
//! The needle is the game's turbo level, `-1` (vacuum) to `+1` (full boost). The game has no
//! pressure unit, so the face is a calibration: `-1` is the face's `-30 inHg` and `+1` is
//! `full_psi` of the face's psi.

use super::*;

/// The gauge's width and height in dial units: a little over half the dial's.
pub const GAUGE: f32 = SIZE * 0.56;
/// The transparent border of the gauge's canvas, as the dial's, in canvas pixels per scale step.
const PAD: f32 = 6.0;

/// Where the scale starts (the bottom of the face) and how far it runs, clockwise.
const FROM: f32 = std::f32::consts::FRAC_PI_2;
const RUN: f32 = 270.0 * std::f32::consts::PI / 180.0;
/// The face's vacuum end, in inHg, and its boost end, in psi. Vacuum takes the first third of the
/// scale, boost the rest.
const VACUUM_END: f32 = 30.0;
const BOOST_END: f32 = 30.0;
const VACUUM_SHARE: f32 = 1.0 / 3.0;

/// Highest full-boost calibration, in psi: the face's own end.
pub const FULL_PSI_MAX: f32 = BOOST_END;
/// Lowest full-boost calibration, in psi.
pub const FULL_PSI_MIN: f32 = 5.0;

const FACE: Rgb = [0.015, 0.018, 0.025];
const BEZEL: Rgb = [0.075, 0.08, 0.095];
const ICE: Rgb = [0.30, 0.80, 1.0];
const NEEDLE_RED: Rgb = [0.96, 0.13, 0.11];
const LCD_BACK: Rgb = [0.02, 0.04, 0.13];
const LCD_LIT: Rgb = [0.38, 0.68, 1.0];
const LCD_GHOST: Rgb = [0.10, 0.17, 0.36];

/// What the gauge shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boost {
    /// The needle, in thousandths of the scale.
    pub needle: u16,
    /// The readout: psi when `0` or more, inHg (as a negative number) below.
    pub value: i16,
}

impl Boost {
    /// The gauge for the game's turbo `level` (`-1.0..=1.0`), `full_psi` being the psi the face
    /// shows at full boost.
    pub fn from_level(level: f32, full_psi: f32) -> Self {
        let full = full_psi.clamp(FULL_PSI_MIN, FULL_PSI_MAX);
        let level = if level.is_finite() {
            level.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let value = if level < 0.0 {
            level * VACUUM_END
        } else {
            level * full
        };
        Self {
            needle: (position(value) * 1000.0).round() as u16,
            value: value.round() as i16,
        }
    }
}

/// How far along the scale `0..=1` a reading is (negative: inHg of vacuum, else psi).
fn position(value: f32) -> f32 {
    if value < 0.0 {
        (value.max(-VACUUM_END) + VACUUM_END) / VACUUM_END * VACUUM_SHARE
    } else {
        VACUUM_SHARE + value.min(BOOST_END) / BOOST_END * (1.0 - VACUUM_SHARE)
    }
}

fn angle(position: f32) -> f32 {
    FROM + RUN * position
}

/// The side of the gauge's square canvas in pixels at scale `k`.
pub fn side(k: f32) -> u32 {
    let k = k.clamp(0.4, 3.0);
    (GAUGE * k * ZOOM + PAD * 2.0 * k).ceil().max(8.0) as u32
}

/// How far below the gauge canvas's top its face ends, in pixels at scale `k`, so the face's
/// bottom edge can be lined up with the speedometer face's.
pub fn face_bottom(k: f32) -> f32 {
    let k = k.clamp(0.4, 3.0);
    PAD * k + GAUGE * k * ZOOM
}

/// Seven segments, `a` (top) to `g` (middle), as bits `0..=6`.
const DIGITS: [u8; 10] = [
    0b011_1111, 0b000_0110, 0b101_1011, 0b100_1111, 0b110_0110, 0b110_1101, 0b111_1101, 0b000_0111,
    0b111_1111, 0b110_1111,
];
const MINUS: u8 = 0b100_0000;

/// The three cells of the readout: a sign, then two digits, right-aligned.
fn cells(value: i16) -> [u8; 3] {
    let magnitude = value.unsigned_abs().min(99);
    let tens = (magnitude >= 10).then(|| DIGITS[usize::from(magnitude / 10)]);
    [
        if value < 0 { MINUS } else { 0 },
        tens.unwrap_or(0),
        DIGITS[usize::from(magnitude % 10)],
    ]
}

/// Renders the gauge into `rgba`, a straight-RGBA8 buffer of `side(k)` squared, cleared first.
pub fn render(rgba: &mut Vec<u8>, boost: Boost, k: f32) -> (u32, u32) {
    let k = k.clamp(0.4, 3.0);
    let side = side(k);
    rgba.clear();
    rgba.resize((side * side * 4) as usize, 0);
    let mut c = Canvas::new(rgba, side as i32, side as i32);
    let unit = k * ZOOM;
    let centre = (side as f32 / 2.0, side as f32 / 2.0);
    let radius = GAUGE * unit / 2.0;
    paint(&mut c, centre, radius, unit, boost);
    (side, side)
}

fn paint(c: &mut Canvas, centre: (f32, f32), radius: f32, unit: f32, boost: Boost) {
    // Bezel and face.
    c.disc(centre, radius, |c, x, y, _, _, r| {
        c.over(x, y, BEZEL, inside(r, radius) * 0.96);
    });
    let face = radius * 0.90;
    c.disc(centre, face, |c, x, y, _, _, r| {
        c.over(x, y, FACE, inside(r, face) * 0.94);
    });

    // Ticks: vacuum every 2.5 inHg (major every 10), boost every psi (major every 5).
    let tick = |c: &mut Canvas, at: f32, major: bool| {
        let a = angle(at);
        let (length, half) = if major {
            (0.17 * radius, 0.030 * radius)
        } else {
            (0.085 * radius, 0.018 * radius)
        };
        let to = face * 0.97;
        let from = to - length;
        c.strip(
            centre,
            (a.cos(), a.sin()),
            (from, to),
            half + 1.5,
            |c, x, y, along, across| {
                let ends = smooth(from - 0.75, from + 0.75, along)
                    * (1.0 - smooth(to - 0.75, to + 0.75, along));
                c.over(
                    x,
                    y,
                    ICE,
                    inside(across, half) * ends * if major { 1.0 } else { 0.8 },
                );
            },
        );
    };
    for n in 0..=12 {
        tick(c, position(-VACUUM_END + n as f32 * 2.5), n % 4 == 0);
    }
    for n in 1..=30 {
        tick(c, position(n as f32), n % 5 == 0);
    }

    // Numerals.
    let label = 0.34 * unit;
    let at = radius * 0.62;
    for value in [-30, -20, -10, 0, 5, 10, 15, 20, 25, 30] {
        let a = angle(position(value as f32));
        c.text(
            &[(&value.to_string(), ICE)],
            centre.0 + a.cos() * at,
            centre.1 + a.sin() * at - 9.0 * label,
            label,
            0.0,
        );
    }

    // Unit captions: the unit of the reading is lit.
    let small = 0.27 * unit;
    let (psi, hg) = if boost.value >= 0 {
        (ICE, mix(ICE, FACE, 0.65))
    } else {
        (mix(ICE, FACE, 0.65), ICE)
    };
    c.text(
        &[("PSI", psi)],
        centre.0 - radius * 0.27,
        centre.1 - radius * 0.25 - 9.0 * small,
        small,
        0.0,
    );
    c.text(
        &[("IN.HG", hg)],
        centre.0 - radius * 0.27,
        centre.1 + radius * 0.13 - 9.0 * small,
        small,
        0.0,
    );
    c.text(
        &[("BOOST", ICE)],
        centre.0 + radius * 0.40,
        centre.1 + radius * 0.13 - 9.0 * small,
        small * 1.15,
        0.0,
    );

    readout(c, centre, radius, boost.value);

    // The bar needle, with a short tail, over a dark hub.
    let a = angle(f32::from(boost.needle.min(1000)) / 1000.0);
    let (from, to) = (-radius * 0.17, face * 0.90);
    c.strip(
        centre,
        (a.cos(), a.sin()),
        (from, to),
        radius * 0.08,
        |c, x, y, along, across| {
            let t = ((along - from) / (to - from)).clamp(0.0, 1.0);
            let half = radius * (0.040 - 0.020 * t);
            let ends = smooth(from - 0.75, from + 0.75, along)
                * (1.0 - smooth(to - 0.75, to + 0.75, along));
            c.over(
                x,
                y,
                NEEDLE_RED,
                inside(across, half + radius * 0.03) * ends * 0.22,
            );
            c.over(x, y, NEEDLE_RED, inside(across, half) * ends);
        },
    );
    let hub = radius * 0.10;
    c.disc(centre, hub, |c, x, y, _, _, r| {
        c.over(x, y, BEZEL, inside(r, hub));
        c.over(x, y, FACE, inside(r, hub * 0.55));
    });
}

/// The seven-segment readout, three cells in the lower right.
fn readout(c: &mut Canvas, centre: (f32, f32), radius: f32, value: i16) {
    let (cell_w, cell_h) = (radius * 0.17, radius * 0.27);
    let gap = radius * 0.035;
    let left = centre.0 + radius * 0.10;
    let top = centre.1 + radius * 0.245;
    let width = 3.0 * cell_w + 4.0 * gap;
    c.rrect(
        (left - gap, top - gap),
        (left - gap + width, top + cell_h + gap),
        radius * 0.04,
        LCD_BACK,
        0.92,
        None,
    );
    let t = cell_w * 0.20;
    for (i, bits) in cells(value).into_iter().enumerate() {
        let x0 = left + gap + i as f32 * (cell_w + gap);
        let (x1, y0) = (x0 + cell_w, top);
        let (ym, y1) = (top + cell_h / 2.0, top + cell_h);
        // a, b, c, d, e, f, g
        let segments: [((f32, f32), (f32, f32)); 7] = [
            ((x0 + t, y0), (x1 - t, y0 + t)),
            ((x1 - t, y0 + t), (x1, ym - t / 2.0)),
            ((x1 - t, ym + t / 2.0), (x1, y1 - t)),
            ((x0 + t, y1 - t), (x1 - t, y1)),
            ((x0, ym + t / 2.0), (x0 + t, y1 - t)),
            ((x0, y0 + t), (x0 + t, ym - t / 2.0)),
            ((x0 + t, ym - t / 2.0), (x1 - t, ym + t / 2.0)),
        ];
        for (n, (from, to)) in segments.into_iter().enumerate() {
            let lit = bits >> n & 1 != 0;
            c.rect(
                from,
                to,
                if lit { LCD_LIT } else { LCD_GHOST },
                if lit { 1.0 } else { 0.45 },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_runs_vacuum_then_boost() {
        assert_eq!(position(-30.0), 0.0);
        assert!((position(0.0) - VACUUM_SHARE).abs() < 1e-6);
        assert_eq!(position(30.0), 1.0);
        // past the ends keeps to them
        assert_eq!(position(-45.0), 0.0);
        assert_eq!(position(45.0), 1.0);
        // 0 is at 9 o'clock, the top of the face is 15 psi
        assert!((angle(position(0.0)) - std::f32::consts::PI).abs() < 1e-5);
        assert!((angle(position(15.0)) - 1.5 * std::f32::consts::PI).abs() < 1e-5);
    }

    #[test]
    fn the_level_maps_to_inhg_below_zero_and_to_the_calibrated_psi_above() {
        let idle = Boost::from_level(-0.9, 20.0);
        assert_eq!(idle.value, -27);
        let off = Boost::from_level(0.0, 20.0);
        assert_eq!((off.value, off.needle), (0, 333));
        let full = Boost::from_level(1.0, 20.0);
        assert_eq!(full.value, 20);
        let more = Boost::from_level(1.0, 30.0);
        assert_eq!((more.value, more.needle), (30, 1000));
        // a calibration outside the face is kept to it; a level that is not a number reads 0
        assert_eq!(Boost::from_level(1.0, 99.0).value, 30);
        assert_eq!(Boost::from_level(1.0, 1.0).value, 5);
        assert_eq!(Boost::from_level(f32::NAN, 20.0).value, 0);
        assert!(idle.needle < off.needle && off.needle < full.needle);
    }

    #[test]
    fn the_readout_is_right_aligned_with_a_sign_cell() {
        assert_eq!(cells(0), [0, 0, DIGITS[0]]);
        assert_eq!(cells(7), [0, 0, DIGITS[7]]);
        assert_eq!(cells(30), [0, DIGITS[3], DIGITS[0]]);
        assert_eq!(cells(-27), [MINUS, DIGITS[2], DIGITS[7]]);
        assert_eq!(cells(-5), [MINUS, 0, DIGITS[5]]);
        assert_eq!(cells(-300), [MINUS, DIGITS[9], DIGITS[9]]);
    }

    #[test]
    fn the_gauge_draws_a_needle_where_the_level_says() {
        let k = 1.0;
        let red = |rgba: &[u8], from: (f32, f32), to: (f32, f32)| -> usize {
            // red pixels in the box between two points
            let side = side(k) as usize;
            let (x0, x1) = (from.0.min(to.0) as usize, from.0.max(to.0) as usize);
            let (y0, y1) = (from.1.min(to.1) as usize, from.1.max(to.1) as usize);
            (y0..=y1.min(side - 1))
                .flat_map(|y| (x0..=x1.min(side - 1)).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let p = &rgba[(y * side + x) * 4..][..4];
                    p[3] > 200 && p[0] > 200 && p[1] < 90 && p[2] < 90
                })
                .count()
        };
        let mut buf = Vec::new();
        let s = side(k) as f32;
        let (cx, cy) = (s / 2.0, s / 2.0);
        // zero boost points left, full boost (30 psi) right
        render(&mut buf, Boost::from_level(0.0, 20.0), k);
        let left = red(&buf, (cx - s * 0.4, cy - 3.0), (cx - s * 0.12, cy + 3.0));
        let right = red(&buf, (cx + s * 0.12, cy - 3.0), (cx + s * 0.4, cy + 3.0));
        assert!(left > 20, "no needle at 9 o'clock ({left})");
        assert!(left > right * 3, "needle also on the right ({right})");
        render(&mut buf, Boost::from_level(1.0, 30.0), k);
        let left = red(&buf, (cx - s * 0.4, cy - 3.0), (cx - s * 0.12, cy + 3.0));
        let right = red(&buf, (cx + s * 0.12, cy - 3.0), (cx + s * 0.4, cy + 3.0));
        assert!(right > 20, "no needle at 3 o'clock ({right})");
        assert!(right > left * 3, "needle also on the left ({left})");
    }

    #[test]
    #[ignore = "writes preview images as raw RGBA when VILLAIN_FPV_DOCS_OUT is set"]
    fn render_boost_previews() {
        let Ok(dir) = std::env::var("VILLAIN_FPV_DOCS_OUT") else {
            return;
        };
        let mut buf = Vec::new();
        for (name, level) in [
            ("idle", -0.9),
            ("cruise", -0.35),
            ("part", 0.45),
            ("full", 1.0),
        ] {
            let (w, h) = render(&mut buf, Boost::from_level(level, 20.0), 3.0);
            std::fs::write(format!("{dir}/boost-{name}-{w}x{h}.rgba"), &buf).unwrap();
        }
    }

    #[test]
    fn the_canvas_is_square_and_the_corners_stay_clear() {
        let mut buf = Vec::new();
        let (w, h) = render(&mut buf, Boost::from_level(0.5, 20.0), 1.0);
        assert_eq!((w, h), (side(1.0), side(1.0)));
        assert_eq!(buf.len(), (w * h * 4) as usize);
        assert_eq!(buf[3], 0, "top-left corner should stay transparent");
        let lit = buf.as_chunks::<4>().0.iter().filter(|p| p[3] > 200).count();
        assert!(lit > 2000, "drew only {lit} opaque pixels");
    }
}
