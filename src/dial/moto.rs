//! Motorcycle style faces, each on its own wide panel:
//! - `Sport` (`speedometer_layout = sport`): a sport bike's TFT cluster. A segmented tach bar that
//!   grows taller to the right runs across the top, with a big gear box, a big slanted digital
//!   speed and the odometer and tank readouts under it. The bar and the border go red at the
//!   redline.
//! - `Retro` (`speedometer_layout = retro`): twin round clocks on chrome bezels, the speedometer
//!   on the left and the tachometer on the right, with the odometer in the speedometer and the
//!   gear in the tachometer.
//! - `Truck` (`speedometer_layout = truck`): a bus or truck cluster. A big speedometer with the
//!   digital speed in its face sits between a tachometer and a fuel gauge, with the gear in a
//!   box above the tachometer.

use super::*;

const SPORT_W: f32 = 300.0;
const SPORT_H: f32 = 124.0;
const RETRO_W: f32 = 272.0;
const RETRO_H: f32 = 154.0;
const TRUCK_W: f32 = 300.0;
const TRUCK_H: f32 = 146.0;

/// How big the panels are next to their design units: they are wider than the round dial, so they
/// are drawn a fifth smaller to take up about as much of the screen.
pub(super) const SCALE: f32 = 0.8;

/// The panel's size in the dial's design units, before scaling.
pub(super) fn logical(style: Style) -> (f32, f32) {
    match style {
        Style::Retro => (RETRO_W, RETRO_H),
        Style::Truck => (TRUCK_W, TRUCK_H),
        _ => (SPORT_W, SPORT_H),
    }
}

/// How far down the panel its face ends, in design units: the bottom of the sport panel, or of the
/// twin clocks.
pub(super) fn face_bottom(style: Style) -> f32 {
    match style {
        Style::Retro => CLOCK_Y + CLOCK_R,
        Style::Truck => TRUCK_BIG.1 + TRUCK_BIG.2,
        Style::Sport => SPORT_H,
        _ => SIZE,
    }
}

pub(super) fn face(
    c: &mut Canvas,
    origin: (f32, f32),
    unit: f32,
    dial: &Dial,
    layer: Layer,
    style: Style,
) {
    match style {
        Style::Retro => retro(c, origin, unit, dial, layer),
        Style::Truck => truck(c, origin, unit, dial, layer),
        _ => sport(c, origin, unit, dial, layer),
    }
}

// ---- Colours ----

/// A colour of the player's choosing, else the panel's own.
pub(super) fn panel_colour(dial: &Dial, default: Rgb) -> Rgb {
    rgb_or(dial.colors.panel, default)
}

pub(super) fn text_colour(dial: &Dial, default: Rgb) -> Rgb {
    rgb_or(dial.colors.text, default)
}

/// The big readout: the colour picked for the needle.
pub(super) fn readout_colour(dial: &Dial) -> Rgb {
    rgb_or(dial.colors.needle, WHITE)
}

/// A clock's face: the panel colour a shade darker when it is the player's.
pub(super) fn face_colour(dial: &Dial, default: Rgb) -> Rgb {
    match dial.colors.panel {
        Some(_) => mix(panel_colour(dial, default), [0.0; 3], 0.35),
        None => default,
    }
}

/// The light and the dark end of a bezel: `default`, or the trim colour.
pub(super) fn bezel(dial: &Dial, default: (Rgb, Rgb)) -> (Rgb, Rgb) {
    match dial.colors.trim {
        Some(_) => {
            let trim = rgb_or(dial.colors.trim, CHROME_HI);
            (mix(trim, WHITE, 0.35), mix(trim, [0.0; 3], 0.70))
        }
        None => default,
    }
}

/// A tick's colour at fraction `f` of a scale whose `band` is red: the redline colour in the band,
/// the mid colour just before it, the low colour elsewhere.
fn tick_colour(dial: &Dial, ink: Rgb, band: Option<(u16, u16)>, f: f32) -> Rgb {
    let low = rgb_or(dial.colors.low, ink);
    let Some((from, to)) = band else { return low };
    let (from, to) = (f32::from(from) / 1000.0, f32::from(to) / 1000.0);
    if (from..=to).contains(&f) {
        rgb_or(dial.colors.redline, TACH_RED)
    } else if from > 0.2 && f >= from * 0.82 && f < from {
        rgb_or(dial.colors.mid, low)
    } else {
        low
    }
}

// ---- Sport ----

const PANEL: Rgb = [0.030, 0.038, 0.052];
const SPORT_LOW: Rgb = [0.34, 0.86, 1.0];
const AMBER: Rgb = [1.00, 0.68, 0.14];
const REDLINE: Rgb = [0.96, 0.20, 0.24];
const SEGMENTS: usize = 28;
const BAR_LEFT: f32 = 14.0;
const BAR_RIGHT: f32 = 286.0;
const BAR_BASE: f32 = 40.0;
const SEGMENT_GAP: f32 = 2.4;
/// Where the readouts under the speed sit.
const ROW: f32 = 106.0;

/// Where the tach bar turns red, as a fraction of the bar.
fn redline(dial: &Dial) -> f32 {
    (f32::from(dial.scale.red) / 1000.0).clamp(0.05, 1.0)
}

/// Segment `i`'s fraction along the bar, at its middle.
fn along(i: usize) -> f32 {
    (i as f32 + 0.5) / SEGMENTS as f32
}

/// The colour of the bar at fraction `f`.
fn zone(dial: &Dial, f: f32) -> Rgb {
    let red = redline(dial);
    if f >= red {
        rgb_or(dial.colors.redline, REDLINE)
    } else if f >= red * 0.82 {
        rgb_or(dial.colors.mid, AMBER)
    } else {
        rgb_or(dial.colors.low, SPORT_LOW)
    }
}

/// Segment `i`'s corners: each is taller than the one before it.
fn segment((ox, oy): (f32, f32), unit: f32, i: usize) -> ((f32, f32), (f32, f32)) {
    let pitch = (BAR_RIGHT - BAR_LEFT) / SEGMENTS as f32;
    let x0 = BAR_LEFT + pitch * i as f32;
    let height = 9.0 + 17.0 * i as f32 / (SEGMENTS - 1) as f32;
    (
        (ox + x0 * unit, oy + (BAR_BASE - height) * unit),
        (ox + (x0 + pitch - SEGMENT_GAP) * unit, oy + BAR_BASE * unit),
    )
}

fn sport(c: &mut Canvas, o: (f32, f32), unit: f32, dial: &Dial, layer: Layer) {
    let at = |x: f32, y: f32| (o.0 + x * unit, o.1 + y * unit);
    let panel = panel_colour(dial, PANEL);
    let text = text_colour(dial, LABEL);
    if layer == Layer::Back {
        c.rrect(
            at(0.0, 0.0),
            at(SPORT_W, SPORT_H),
            10.0 * unit,
            panel,
            0.94,
            None,
        );
        for i in 0..SEGMENTS {
            let (from, to) = segment(o, unit, i);
            c.rrect(
                from,
                to,
                1.2 * unit,
                mix(zone(dial, along(i)), panel, 0.80),
                0.9,
                None,
            );
        }
        let step = u32::from(dial.scale.step.max(1));
        let steps = (u32::from(dial.scale.top.max(1)) / step).max(1);
        let every = if steps > 14 { 2 } else { 1 };
        let label = 0.45 * unit;
        for n in (0..=steps).step_by(every) {
            let value = n * step / u32::from(dial.scale.per.max(1));
            let x = BAR_LEFT + (BAR_RIGHT - BAR_LEFT - SEGMENT_GAP) * n as f32 / steps as f32;
            c.text(
                &[(&value.to_string(), text)],
                at(x, 0.0).0,
                at(0.0, 47.0).1 - 7.0 * label,
                label,
                0.0,
            );
        }
        c.text(
            &[(dial.unit, text)],
            at(240.0, 0.0).0,
            at(0.0, 70.0).1 - 7.0 * 0.55 * unit,
            0.55 * unit,
            SLANT,
        );
    } else {
        sport_front(c, o, unit, dial);
    }
    for (i, level) in dial.gauges.iter().enumerate() {
        readout(
            c,
            at(14.0 + 56.0 * i as f32, ROW),
            unit,
            *level,
            &dial.colors,
            layer,
        );
    }
    if layer == Layer::Front {
        drums::on_dial(c, at(256.0, ROW + 3.0), unit, dial.odometer.as_ref(), 0.0);
    }
}

/// What moves on the sport panel: the lit segments, the border, the gear and the speed.
fn sport_front(c: &mut Canvas, o: (f32, f32), unit: f32, dial: &Dial) {
    let at = |x: f32, y: f32| (o.0 + x * unit, o.1 + y * unit);
    let red = redline(dial);
    let t = f32::from(dial.needle.min(1000)) / 1000.0;
    let hit = t >= red;
    let gear_col = if dial.alert {
        rgb_or(dial.colors.redline, GEAR_ALERT)
    } else {
        rgb_or(dial.colors.gear, GEAR)
    };
    c.rrect(
        at(0.6, 0.6),
        at(SPORT_W - 0.6, SPORT_H - 0.6),
        9.5 * unit,
        if hit {
            zone(dial, 1.0)
        } else {
            rgb_or(dial.colors.trim, zone(dial, 0.0))
        },
        if hit { 0.95 } else { 0.40 },
        Some(1.4 * unit),
    );
    for i in 0..SEGMENTS {
        let f = along(i);
        if f <= t {
            let (from, to) = segment(o, unit, i);
            let lit = zone(dial, f);
            let lit = if hit && f >= red {
                mix(lit, WHITE, 0.25)
            } else {
                lit
            };
            c.rrect(from, to, 1.2 * unit, lit, 1.0, None);
        }
    }

    let (g0, g1) = (at(14.0, 58.0), at(72.0, 100.0));
    c.rrect(
        g0,
        g1,
        7.0 * unit,
        mix(gear_col, panel_colour(dial, PANEL), 0.84),
        1.0,
        None,
    );
    c.rrect(g0, g1, 7.0 * unit, gear_col, 0.95, Some(1.6 * unit));
    let size = 2.2 * unit;
    c.text(
        &[(&dial.gear, gear_col)],
        at(43.0, 0.0).0,
        at(0.0, 79.0).1 - 7.0 * size,
        size,
        SLANT,
    );
    let size = 2.6 * unit;

    let digits = format!("{:03}", dial.speed.min(999));
    let zeros = digits
        .bytes()
        .take(digits.len() - 1)
        .take_while(|&b| b == b'0')
        .count();
    let (zeros, rest) = digits.split_at(zeros);
    c.text(
        &[(zeros, ZEROS), (rest, readout_colour(dial))],
        at(150.0, 0.0).0,
        at(0.0, 80.0).1 - 7.0 * size,
        size,
        SLANT,
    );
    if let Some(manual) = dial.manual {
        let (text, colour) = if manual {
            ("MAN", MANUAL)
        } else {
            ("AUTO", text_colour(dial, LABEL))
        };
        c.text(
            &[(text, colour)],
            at(240.0, 0.0).0,
            at(0.0, 90.0).1 - 7.0 * 0.55 * unit,
            0.55 * unit,
            0.0,
        );
    }
}

// ---- Retro ----

const CLOCK_R: f32 = 64.0;
const CLOCK_Y: f32 = 68.0;
const CLOCK_X: [f32; 2] = [68.0, 204.0];

pub(super) const CREAM: Rgb = [0.94, 0.91, 0.80];
pub(super) const CHROME_HI: Rgb = [0.66, 0.67, 0.71];
pub(super) const CHROME_LO: Rgb = [0.13, 0.14, 0.16];
pub(super) const CLOCK_FACE: Rgb = [0.012, 0.013, 0.018];
const CLOCK_RING: Rgb = [0.035, 0.035, 0.04];
pub(super) const AMBER_NEEDLE: Rgb = [1.0, 0.50, 0.12];
pub(super) const TACH_RED: Rgb = [0.93, 0.22, 0.20];

/// The colours a clock draws with before the player picks any.
pub(super) struct Look {
    /// Ticks and numbers.
    pub(super) ink: Rgb,
    pub(super) face: Rgb,
    pub(super) needle: Rgb,
    /// The light and the dark end of the bezel.
    pub(super) bezel: (Rgb, Rgb),
    /// Four screws in the bezel.
    pub(super) screws: bool,
}

pub(super) const RETRO_LOOK: Look = Look {
    ink: CREAM,
    face: CLOCK_FACE,
    needle: AMBER_NEEDLE,
    bezel: (CHROME_HI, CHROME_LO),
    screws: false,
};

/// A stretch of a clock's scale drawn as an arc inside its ticks, as on an airspeed indicator.
pub(super) struct Arc {
    /// From and to, in thousandths of the scale.
    pub(super) span: (u16, u16),
    /// From and to, as fractions of the face's radius.
    pub(super) radii: (f32, f32),
    pub(super) colour: Rgb,
}

/// What one clock shows.
pub(super) struct Clock<'a> {
    pub(super) scale: Scale,
    /// The needle, in thousandths of the scale.
    pub(super) needle: u16,
    /// Whether the clock has a reading: a clock without one is drawn dim, its needle at rest.
    pub(super) live: bool,
    /// A stretch of the scale drawn red, in thousandths, from and to.
    pub(super) band: Option<(u16, u16)>,
    /// What stands at each major tick in place of its number.
    pub(super) labels: Option<&'a [&'a str]>,
    pub(super) caption: &'a str,
    /// The needle's colour, where the player has picked one.
    pub(super) needle_colour: Option<[u8; 3]>,
    pub(super) look: &'a Look,
    pub(super) arcs: &'a [Arc],
}

fn retro(c: &mut Canvas, o: (f32, f32), unit: f32, dial: &Dial, layer: Layer) {
    let at = |x: f32, y: f32| (o.0 + x * unit, o.1 + y * unit);
    let radius = CLOCK_R * unit;
    let speed_top = f32::from(dial.speed_scale.top.max(1));
    let speed = Clock {
        scale: dial.speed_scale,
        needle: if dial.revs {
            (dial.speed as f32 / speed_top * 1000.0)
                .round()
                .clamp(0.0, 1000.0) as u16
        } else {
            dial.needle
        },
        live: true,
        band: None,
        labels: None,
        caption: dial.unit,
        needle_colour: dial.colors.needle,
        look: &RETRO_LOOK,
        arcs: &[],
    };
    let tach = Clock {
        scale: dial.scale,
        needle: if dial.revs { dial.needle } else { 0 },
        live: dial.revs,
        band: Some((dial.scale.red, 1000)),
        labels: None,
        caption: if dial.scale.per >= 1000 {
            "x1000"
        } else {
            "RPM"
        },
        needle_colour: dial.colors.needle,
        look: &RETRO_LOOK,
        arcs: &[],
    };
    let (left, right) = (at(CLOCK_X[0], CLOCK_Y), at(CLOCK_X[1], CLOCK_Y));
    clock(c, left, radius, &speed, dial, layer);
    clock(c, right, radius, &tach, dial, layer);

    let strip = CLOCK_Y + CLOCK_R + 4.0;
    for (i, level) in dial.gauges.iter().enumerate() {
        readout(
            c,
            at(40.0 + 56.0 * i as f32, strip),
            unit,
            *level,
            &dial.colors,
            layer,
        );
    }
    if layer == Layer::Back {
        return;
    }
    if let Some(manual) = dial.manual {
        let (text, colour) = if manual {
            ("MAN", MANUAL)
        } else {
            ("AUTO", text_colour(dial, LABEL))
        };
        c.text(
            &[(text, colour)],
            at(CLOCK_X[1], 0.0).0,
            at(0.0, strip + 8.0).1 - 7.0 * 0.55 * unit,
            0.55 * unit,
            0.0,
        );
    }

    // The odometer in the speedometer's lower gap.
    let u = radius / RADIUS;
    drums::on_dial(c, left, u, dial.odometer.as_ref(), 0.62 * RADIUS);

    // The gear in the tachometer's.
    let gear_col = if dial.alert {
        rgb_or(dial.colors.redline, GEAR_ALERT)
    } else {
        rgb_or(dial.colors.gear, GEAR)
    };
    let (g0, g1) = (
        (right.0 - 0.22 * radius, right.1 + 0.44 * radius),
        (right.0 + 0.22 * radius, right.1 + 0.80 * radius),
    );
    c.rrect(
        g0,
        g1,
        0.08 * radius,
        mix(gear_col, face_colour(dial, CLOCK_FACE), 0.84),
        1.0,
        None,
    );
    c.rrect(g0, g1, 0.08 * radius, gear_col, 0.95, Some(0.025 * radius));
    let size = 0.28 * radius / 14.0;
    c.text(
        &[(&dial.gear, gear_col)],
        right.0,
        right.1 + 0.62 * radius - 7.0 * size,
        size,
        SLANT,
    );
}

pub(super) fn clock(
    c: &mut Canvas,
    centre: (f32, f32),
    radius: f32,
    spec: &Clock,
    dial: &Dial,
    layer: Layer,
) {
    let u = radius / RADIUS;
    let live = if spec.live { 1.0 } else { 0.35 };
    let look = spec.look;
    let (bezel_hi, bezel_lo) = bezel(dial, look.bezel);
    let face = face_colour(dial, look.face);
    let text = text_colour(dial, look.ink);
    let face_r = radius * 0.90;
    let top = f32::from(spec.scale.top.max(1));
    let step = f32::from(spec.scale.step.max(1));
    let steps = (top / step).round().max(1.0) as u32;
    let angle = |f: f32| START + SWEEP * f;

    if layer == Layer::Back {
        c.disc(centre, radius, |c, x, y, _, dy, r| {
            let shade = (dy / radius * 0.5 + 0.5).clamp(0.0, 1.0);
            c.over(x, y, mix(bezel_hi, bezel_lo, shade), inside(r, radius));
        });
        let ring = radius * 0.945;
        let ring_col = if dial.colors.panel.is_some() {
            mix(face, [0.0; 3], 0.4)
        } else {
            CLOCK_RING
        };
        c.disc(centre, ring, |c, x, y, _, _, r| {
            c.over(x, y, ring_col, inside(r, ring));
        });
        c.disc(centre, face_r, |c, x, y, _, _, r| {
            c.over(x, y, face, inside(r, face_r));
        });

        if let Some((from, to)) = spec.band {
            let (from, to) = (f32::from(from) / 1000.0, f32::from(to) / 1000.0);
            let (inner, outer) = (face_r * 0.945, face_r * 0.985);
            c.ring(
                centre,
                inner - 1.0,
                outer + 1.0,
                None,
                |c, x, y, dx, dy, r| {
                    let f = along_sweep(dx, dy, START, SWEEP);
                    if (from..=to).contains(&f) {
                        let cover = smooth(inner - 0.75, inner + 0.75, r)
                            * (1.0 - smooth(outer - 0.75, outer + 0.75, r));
                        c.over(x, y, rgb_or(dial.colors.redline, TACH_RED), cover * live);
                    }
                },
            );
        }

        for arc in spec.arcs {
            let (from, to) = (
                f32::from(arc.span.0) / 1000.0,
                f32::from(arc.span.1) / 1000.0,
            );
            let (inner, outer) = (face_r * arc.radii.0, face_r * arc.radii.1);
            c.ring(
                centre,
                inner - 1.0,
                outer + 1.0,
                None,
                |c, x, y, dx, dy, r| {
                    let f = along_sweep(dx, dy, START, SWEEP);
                    if (from..=to).contains(&f) {
                        let cover = smooth(inner - 0.75, inner + 0.75, r)
                            * (1.0 - smooth(outer - 0.75, outer + 0.75, r));
                        c.over(x, y, arc.colour, cover * live);
                    }
                },
            );
        }
        if look.screws {
            for corner in 0..4 {
                let a = std::f32::consts::FRAC_PI_4 + corner as f32 * std::f32::consts::FRAC_PI_2;
                let at = (
                    centre.0 + a.cos() * radius * 0.965,
                    centre.1 + a.sin() * radius * 0.965,
                );
                let screw = radius * 0.028;
                c.disc(at, screw, |c, x, y, _, _, r| {
                    c.over(x, y, mix(bezel_hi, [0.0; 3], 0.55), inside(r, screw));
                });
            }
        }

        let tick = |c: &mut Canvas, f: f32, major: bool| {
            let a = angle(f);
            let tick = tick_colour(dial, look.ink, spec.band, f);
            let (length, half) = if major {
                (0.15 * radius, 0.024 * radius)
            } else {
                (0.075 * radius, 0.013 * radius)
            };
            let to = face_r * 0.935;
            let from = to - length;
            c.strip(
                centre,
                (a.cos(), a.sin()),
                (from, to),
                half + 1.5,
                |c, x, y, along, across| {
                    let ends = smooth(from - 0.75, from + 0.75, along)
                        * (1.0 - smooth(to - 0.75, to + 0.75, along));
                    c.over(x, y, tick, inside(across, half) * ends * live);
                },
            );
        };
        for n in 0..=steps {
            let f = n as f32 / steps as f32;
            tick(c, f, true);
            if n < steps {
                for sub in 1..5 {
                    tick(c, f + sub as f32 / 5.0 / steps as f32, false);
                }
            }
        }

        let every = if steps > 6 && spec.labels.is_none() {
            2
        } else {
            1
        };
        let label = 0.70 * u;
        for n in (0..=steps).step_by(every) {
            let a = angle(n as f32 / steps as f32);
            let value = n * u32::from(spec.scale.step) / u32::from(spec.scale.per.max(1));
            let label_text = match spec.labels {
                Some(labels) => labels.get(n as usize).copied().unwrap_or("").to_owned(),
                None => value.to_string(),
            };
            c.text(
                &[(&label_text, text)],
                centre.0 + a.cos() * face_r * 0.52,
                centre.1 + a.sin() * face_r * 0.52 - 7.0 * label,
                label,
                0.0,
            );
        }
        c.text(
            &[(spec.caption, mix(text, face, 0.35))],
            centre.0,
            centre.1 + 0.25 * radius - 7.0 * 0.6 * u,
            0.6 * u,
            0.0,
        );
        return;
    }

    if !spec.live {
        let hub = radius * 0.10;
        c.disc(centre, hub, |c, x, y, _, _, r| {
            c.over(x, y, mix(bezel_hi, bezel_lo, 0.6), inside(r, hub));
        });
        return;
    }
    let needle_col = rgb_or(spec.needle_colour, look.needle);
    let a = angle(f32::from(spec.needle.min(1000)) / 1000.0);
    let (from, to) = (-radius * 0.18, face_r * 0.90);
    c.strip(
        centre,
        (a.cos(), a.sin()),
        (from, to),
        radius * 0.09,
        |c, x, y, along, across| {
            let t = ((along - from) / (to - from)).clamp(0.0, 1.0);
            let half = radius * (0.034 - 0.020 * t);
            let ends = smooth(from - 0.75, from + 0.75, along)
                * (1.0 - smooth(to - 0.75, to + 0.75, along));
            c.over(
                x,
                y,
                [0.0; 3],
                inside(across, half + radius * 0.035) * ends * 0.30,
            );
            c.over(x, y, needle_col, inside(across, half) * ends);
        },
    );
    let hub = radius * 0.11;
    c.disc(centre, hub, |c, x, y, _, dy, r| {
        let shade = (dy / hub * 0.5 + 0.5).clamp(0.0, 1.0);
        c.over(x, y, mix(bezel_hi, bezel_lo, shade), inside(r, hub));
        c.over(x, y, face, inside(r, hub * 0.45));
    });
}

// ---- Truck ----

/// A clock's centre and radius, in design units.
const TRUCK_BIG: (f32, f32, f32) = (150.0, 76.0, 62.0);
const TRUCK_TACH: (f32, f32, f32) = (48.0, 94.0, 44.0);
const TRUCK_FUEL: (f32, f32, f32) = (252.0, 94.0, 44.0);
const TRUCK_PANEL: Rgb = [0.045, 0.050, 0.060];

fn truck(c: &mut Canvas, o: (f32, f32), unit: f32, dial: &Dial, layer: Layer) {
    let at = |x: f32, y: f32| (o.0 + x * unit, o.1 + y * unit);
    let clock_at = |(x, y, r): (f32, f32, f32)| (at(x, y), r * unit);
    if layer == Layer::Back {
        let (hi, lo) = bezel(dial, (CHROME_HI, CHROME_LO));
        c.rrect(
            at(0.0, 0.0),
            at(TRUCK_W, TRUCK_H),
            10.0 * unit,
            panel_colour(dial, TRUCK_PANEL),
            0.94,
            None,
        );
        c.rrect(
            at(0.6, 0.6),
            at(TRUCK_W - 0.6, TRUCK_H - 0.6),
            9.5 * unit,
            mix(hi, lo, 0.45),
            0.55,
            Some(1.2 * unit),
        );
    }
    let speed_top = f32::from(dial.speed_scale.top.max(1));
    let speed = Clock {
        scale: dial.speed_scale,
        needle: if dial.revs {
            (dial.speed as f32 / speed_top * 1000.0)
                .round()
                .clamp(0.0, 1000.0) as u16
        } else {
            dial.needle
        },
        live: true,
        band: None,
        labels: None,
        caption: "",
        needle_colour: dial.colors.needle,
        look: &RETRO_LOOK,
        arcs: &[],
    };
    let tach = Clock {
        scale: dial.scale,
        needle: if dial.revs { dial.needle } else { 0 },
        live: dial.revs,
        band: Some((dial.scale.red, 1000)),
        labels: None,
        caption: if dial.scale.per >= 1000 {
            "x1000"
        } else {
            "RPM"
        },
        needle_colour: dial.colors.needle,
        look: &RETRO_LOOK,
        arcs: &[],
    };
    let tank = dial
        .gauges
        .iter()
        .find(|g| matches!(g.kind, Kind::Fuel | Kind::Charge));
    let fuel = Clock {
        scale: Scale {
            top: 4,
            step: 1,
            per: 1,
            red: 0,
        },
        needle: tank.map_or(0, |g| u16::from(g.percent.min(100)) * 10),
        live: tank.is_some(),
        band: Some((0, 150)),
        labels: Some(&["E", "", "", "", "F"]),
        caption: if tank.is_some_and(|g| g.kind == Kind::Charge) {
            "CHG"
        } else {
            "FUEL"
        },
        needle_colour: dial.colors.fuel,
        look: &RETRO_LOOK,
        arcs: &[],
    };
    let (big, r_big) = clock_at(TRUCK_BIG);
    clock(c, big, r_big, &speed, dial, layer);
    let (left, r_side) = clock_at(TRUCK_TACH);
    clock(c, left, r_side, &tach, dial, layer);
    let (right, _) = clock_at(TRUCK_FUEL);
    clock(c, right, r_side, &fuel, dial, layer);

    // The digital speed's box, top right, with the nitrous level in it when there is one.
    let (d0, d1) = (at(216.0, 8.0), at(292.0, 52.0));
    if layer == Layer::Back {
        let text = text_colour(dial, LABEL);
        c.rrect(
            d0,
            d1,
            6.0 * unit,
            mix(text, panel_colour(dial, TRUCK_PANEL), 0.90),
            1.0,
            None,
        );
        c.rrect(
            d0,
            d1,
            6.0 * unit,
            rgb_or(dial.colors.trim, text),
            0.45,
            Some(1.2 * unit),
        );
        c.text(
            &[(dial.unit, text)],
            at(232.0, 0.0).0,
            at(0.0, 45.0).1 - 7.0 * 0.45 * unit,
            0.45 * unit,
            SLANT,
        );
    }
    if let Some(level) = dial
        .gauges
        .iter()
        .find(|g| !matches!(g.kind, Kind::Fuel | Kind::Charge))
    {
        readout(c, at(246.0, 38.0), unit, *level, &dial.colors, layer);
    }
    if layer == Layer::Back {
        return;
    }

    // The digital speed, and the odometer in the big clock's lower gap.
    let digits = format!("{:03}", dial.speed.min(999));
    let zeros = digits
        .bytes()
        .take(digits.len() - 1)
        .take_while(|&b| b == b'0')
        .count();
    let (zeros, rest) = digits.split_at(zeros);
    let size = 1.55 * unit;
    c.text(
        &[(zeros, ZEROS), (rest, readout_colour(dial))],
        at(254.0, 0.0).0,
        at(0.0, 24.0).1 - 7.0 * size,
        size,
        SLANT,
    );
    drums::on_dial(
        c,
        big,
        r_big / RADIUS,
        dial.odometer.as_ref(),
        0.64 * RADIUS,
    );

    // The gear above the tachometer, with the shift mode under it.
    let gear_col = if dial.alert {
        rgb_or(dial.colors.redline, GEAR_ALERT)
    } else {
        rgb_or(dial.colors.gear, GEAR)
    };
    let (g0, g1) = (at(10.0, 8.0), at(80.0, 48.0));
    c.rrect(
        g0,
        g1,
        6.0 * unit,
        mix(gear_col, panel_colour(dial, TRUCK_PANEL), 0.84),
        1.0,
        None,
    );
    c.rrect(g0, g1, 6.0 * unit, gear_col, 0.95, Some(1.5 * unit));
    let size = 1.7 * unit;
    c.text(
        &[(&dial.gear, gear_col)],
        at(45.0, 0.0).0,
        at(0.0, 23.0).1 - 7.0 * size,
        size,
        SLANT,
    );
    if let Some(manual) = dial.manual {
        let (text, colour) = if manual {
            ("MAN", MANUAL)
        } else {
            ("AUTO", text_colour(dial, LABEL))
        };
        c.text(
            &[(text, colour)],
            at(45.0, 0.0).0,
            at(0.0, 42.0).1 - 7.0 * 0.45 * unit,
            0.45 * unit,
            0.0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dial(revs: bool) -> Dial {
        Dial {
            scale: Scale {
                top: 12000,
                step: 1000,
                per: 1000,
                red: 830,
            },
            needle: 560,
            gear: "4".to_owned(),
            manual: Some(true),
            speed: 87,
            unit: "MPH",
            odometer: Some(Odometer {
                steps: 4_321 * 64,
                unit: "MI",
            }),
            alert: false,
            gauges: vec![Level {
                kind: Kind::Fuel,
                percent: 64,
            }],
            colors: Colors::default(),
            revs,
            speed_scale: Scale {
                top: 160,
                step: 20,
                per: 1,
                red: 720,
            },
        }
    }

    fn lit(rgba: &[u8]) -> usize {
        rgba.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 200)
            .count()
    }

    #[test]
    fn both_panels_render_at_their_own_size() {
        for style in [Style::Sport, Style::Retro, Style::Truck] {
            let (rgba, w, h) = render_rgba(style, &dial(true), 1.0);
            let (lw, lh) = logical(style);
            assert_eq!(
                w,
                (lw * ZOOM * SCALE + 12.0).ceil() as u32,
                "{style:?} width"
            );
            assert_eq!(
                h,
                (lh * ZOOM * SCALE + 12.0).ceil() as u32,
                "{style:?} height"
            );
            assert!(lit(&rgba) > 3000, "{style:?} drew only {}", lit(&rgba));
        }
    }

    #[test]
    fn the_needle_moves_the_pixels_of_both_panels() {
        for style in [Style::Sport, Style::Retro, Style::Truck] {
            let mut a = dial(true);
            let (low, ..) = render_rgba(style, &a, 1.0);
            a.needle = 900;
            let (high, ..) = render_rgba(style, &a, 1.0);
            assert_ne!(low, high, "{style:?} ignores the needle");
        }
    }

    #[test]
    fn the_retro_speedometer_follows_the_speed_when_the_needle_is_revs() {
        let mut a = dial(true);
        a.speed = 20;
        let (slow, ..) = render_rgba(Style::Retro, &a, 1.0);
        a.speed = 120;
        let (fast, ..) = render_rgba(Style::Retro, &a, 1.0);
        assert_ne!(slow, fast);
    }

    #[test]
    fn the_retro_tachometer_rests_without_revs() {
        let mut a = dial(false);
        a.needle = 500;
        let (rgba, ..) = render_rgba(Style::Retro, &a, 1.0);
        a.needle = 900;
        let (moved, ..) = render_rgba(Style::Retro, &a, 1.0);
        // With no revs the one needle is the speedometer's, so only the left clock changes.
        assert_ne!(rgba, moved);
    }

    #[test]
    fn every_colour_zone_changes_every_panel_it_names() {
        type Set = fn(&mut Colors, Option<[u8; 3]>);
        let zones: [(&str, Set); 9] = [
            ("low", |c, v| c.low = v),
            ("mid", |c, v| c.mid = v),
            ("redline", |c, v| c.redline = v),
            ("needle", |c, v| c.needle = v),
            ("gear", |c, v| c.gear = v),
            ("fuel", |c, v| c.fuel = v),
            ("panel", |c, v| c.panel = v),
            ("trim", |c, v| c.trim = v),
            ("text", |c, v| c.text = v),
        ];
        for style in [Style::Sport, Style::Retro, Style::Truck] {
            let (plain, ..) = render_rgba(style, &dial(true), 1.0);
            for (name, set) in zones {
                let mut d = dial(true);
                set(&mut d.colors, Some([0x12, 0x34, 0x56]));
                let (painted, ..) = render_rgba(style, &d, 1.0);
                assert!(plain != painted, "{style:?} ignores the {name} colour");
            }
        }
    }

    #[test]
    fn the_faces_end_inside_their_panels() {
        for style in [Style::Sport, Style::Retro, Style::Truck] {
            assert!(face_bottom(style) < logical(style).1 + 0.1);
        }
    }

    #[test]
    #[ignore = "writes preview images as raw RGBA when VILLAIN_FPV_DOCS_OUT is set"]
    fn render_moto_previews() {
        let Ok(dir) = std::env::var("VILLAIN_FPV_DOCS_OUT") else {
            return;
        };
        for (name, style) in [
            ("sport", Style::Sport),
            ("retro", Style::Retro),
            ("truck", Style::Truck),
        ] {
            for (case, revs, needle, speed) in [
                ("cruise", true, 420, 68),
                ("redline", true, 930, 142),
                ("nogears", false, 380, 61),
            ] {
                let mut d = dial(revs);
                d.needle = needle;
                d.speed = speed;
                let (rgba, w, h) = render_rgba(style, &d, 2.0);
                std::fs::write(format!("{dir}/moto-{name}-{case}-{w}x{h}.rgba"), rgba).unwrap();
            }
            for (case, c) in [
                (
                    "amber",
                    [
                        0xF2D9A0, 0xFFB040, 0xE53B2F, 0xFF8A1E, 0xFFB040, 0xFFD080, 0xFFB040,
                        0x140E07, 0xB0884A, 0xF2D9A0,
                    ],
                ),
                (
                    "blue",
                    [
                        0x4FC3F7, 0x7C9CFF, 0xFF5A6E, 0xE8F1FF, 0x6BE0FF, 0x8AB4FF, 0x7FE0C8,
                        0x070D1C, 0x3A5A9C, 0x9FB8E6,
                    ],
                ),
            ] {
                let rgb = |v: u32| Some([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
                let mut d = dial(true);
                d.needle = 450;
                d.speed = 74;
                d.colors = Colors {
                    low: rgb(c[0]),
                    mid: rgb(c[1]),
                    redline: rgb(c[2]),
                    needle: rgb(c[3]),
                    gear: rgb(c[4]),
                    nos: rgb(c[5]),
                    fuel: rgb(c[6]),
                    panel: rgb(c[7]),
                    trim: rgb(c[8]),
                    text: rgb(c[9]),
                };
                let (rgba, w, h) = render_rgba(style, &d, 2.0);
                std::fs::write(format!("{dir}/moto-{name}-{case}-{w}x{h}.rgba"), rgba).unwrap();
            }
        }
    }
}
