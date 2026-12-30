//! Compact faces made for one kind of vehicle each, drawn on their own small panels:
//! - `Cruiser` (`speedometer_layout = cruiser`): one big round speedometer in a chrome bezel, cream
//!   numbers on black, the gear in a small box and the odometer in its face. For motorcycles.
//! - `Marine` (`speedometer_layout = marine`): a boat gauge, white numbers on navy in a dark bezel
//!   with four screws, the speed also in digits. Its scale is the boat's knots.
//! - `Aviation` (`speedometer_layout = aviation`): an airspeed indicator, white numbers on black
//!   with the white, green and yellow arcs and the red line of one, on a scale three times the
//!   speedometer's so a plane does not pin the needle.
//! - `Tape` (`speedometer_layout = tape`): a glass cockpit speed tape, a slim panel whose numbers
//!   slide past a box that shows the speed.

use super::moto::{
    Arc, CHROME_HI, CHROME_LO, CLOCK_FACE, Clock, Look, RETRO_LOOK, bezel, clock, panel_colour,
    readout_colour, text_colour,
};
use super::*;

/// How the panels' design units scale to the dial's: these are no wider than the dial.
pub(super) const SCALE: f32 = 1.0;

const SOLO_W: f32 = 136.0;
const SOLO_H: f32 = 152.0;
/// The clock's centre and radius in design units.
const CLOCK: (f32, f32, f32) = (68.0, 68.0, 64.0);
const TAPE_W: f32 = 64.0;
const TAPE_H: f32 = 182.0;

const MARINE_LOOK: Look = Look {
    ink: [0.93, 0.96, 1.0],
    face: [0.015, 0.035, 0.075],
    needle: [1.0, 0.55, 0.12],
    bezel: ([0.42, 0.45, 0.50], [0.08, 0.09, 0.10]),
    screws: true,
};

const AVIATION_LOOK: Look = Look {
    ink: [0.95, 0.95, 0.95],
    face: [0.010, 0.010, 0.013],
    needle: [0.97, 0.97, 0.97],
    bezel: ([0.34, 0.34, 0.36], [0.06, 0.06, 0.07]),
    screws: true,
};

const TAPE_PANEL: Rgb = [0.030, 0.038, 0.052];
const TAPE_WINDOW: Rgb = [0.012, 0.016, 0.024];
const TAPE_INK: Rgb = [0.90, 0.93, 0.98];

/// The panel's size in the dial's design units, before scaling.
pub(super) fn logical(style: Style) -> (f32, f32) {
    match style {
        Style::Tape => (TAPE_W, TAPE_H),
        _ => (SOLO_W, SOLO_H),
    }
}

/// How far down the panel its face ends, in design units.
pub(super) fn face_bottom(style: Style) -> f32 {
    match style {
        Style::Tape => TAPE_H,
        _ => CLOCK.1 + CLOCK.2,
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
        Style::Tape => tape(c, origin, unit, dial, layer),
        _ => solo(c, origin, unit, dial, layer, style),
    }
}

/// The needle on the speed scale `scale`, in thousandths, from the speed in digits.
fn speed_needle(dial: &Dial, scale: Scale) -> u16 {
    (dial.speed as f32 / f32::from(scale.top.max(1)) * 1000.0)
        .round()
        .clamp(0.0, 1000.0) as u16
}

fn solo(c: &mut Canvas, o: (f32, f32), unit: f32, dial: &Dial, layer: Layer, style: Style) {
    let at = |x: f32, y: f32| (o.0 + x * unit, o.1 + y * unit);
    let centre = at(CLOCK.0, CLOCK.1);
    let radius = CLOCK.2 * unit;
    let air = Scale {
        top: dial.speed_scale.top.saturating_mul(3),
        step: dial.speed_scale.step.saturating_mul(3),
        per: 1,
        red: 0,
    };
    let (look, scale, needle) = match style {
        Style::Marine => (
            &MARINE_LOOK,
            dial.speed_scale,
            if dial.revs {
                speed_needle(dial, dial.speed_scale)
            } else {
                dial.needle
            },
        ),
        Style::Aviation => (&AVIATION_LOOK, air, speed_needle(dial, air)),
        _ => (
            &RETRO_LOOK,
            dial.speed_scale,
            if dial.revs {
                speed_needle(dial, dial.speed_scale)
            } else {
                dial.needle
            },
        ),
    };
    let white = rgb_or(dial.colors.text, [0.96, 0.96, 0.96]);
    let arcs = if style == Style::Aviation {
        vec![
            Arc {
                span: (300, 700),
                radii: (0.955, 0.99),
                colour: rgb_or(dial.colors.low, [0.20, 0.85, 0.35]),
            },
            Arc {
                span: (200, 500),
                radii: (0.925, 0.945),
                colour: white,
            },
            Arc {
                span: (700, 880),
                radii: (0.955, 0.99),
                colour: rgb_or(dial.colors.mid, [1.0, 0.85, 0.20]),
            },
            Arc {
                span: (880, 900),
                radii: (0.93, 0.99),
                colour: rgb_or(dial.colors.redline, [0.95, 0.20, 0.20]),
            },
        ]
    } else {
        Vec::new()
    };
    let spec = Clock {
        scale,
        needle,
        live: true,
        band: None,
        labels: None,
        caption: dial.unit,
        needle_colour: dial.colors.needle,
        look,
        arcs: &arcs,
    };
    clock(c, centre, radius, &spec, dial, layer);

    let strip = CLOCK.1 + CLOCK.2 + 4.0;
    for (i, level) in dial.gauges.iter().enumerate() {
        readout(
            c,
            at(8.0 + 56.0 * i as f32, strip),
            unit,
            *level,
            &dial.colors,
            layer,
        );
    }
    if layer == Layer::Back {
        return;
    }

    let face = super::moto::face_colour(dial, look.face);
    match style {
        Style::Cruiser => {
            let gear_col = if dial.alert {
                rgb_or(dial.colors.redline, GEAR_ALERT)
            } else {
                rgb_or(dial.colors.gear, GEAR)
            };
            let (g0, g1) = (
                (centre.0 - 0.15 * radius, centre.1 + 0.35 * radius),
                (centre.0 + 0.15 * radius, centre.1 + 0.59 * radius),
            );
            c.rrect(g0, g1, 0.06 * radius, mix(gear_col, face, 0.84), 1.0, None);
            c.rrect(g0, g1, 0.06 * radius, gear_col, 0.95, Some(0.022 * radius));
            let size = 0.17 * radius / 14.0 * 1.2;
            c.text(
                &[(&dial.gear, gear_col)],
                centre.0,
                centre.1 + 0.47 * radius - 7.0 * size,
                size,
                SLANT,
            );
            drums::on_dial(
                c,
                centre,
                radius / RADIUS,
                dial.odometer.as_ref(),
                0.68 * RADIUS,
            );
            if let Some(manual) = dial.manual {
                let (text, colour) = if manual {
                    ("MAN", MANUAL)
                } else {
                    ("AUTO", text_colour(dial, LABEL))
                };
                c.text(
                    &[(text, colour)],
                    at(104.0, 0.0).0,
                    at(0.0, strip + 8.0).1 - 7.0 * 0.55 * unit,
                    0.55 * unit,
                    0.0,
                );
            }
        }
        Style::Marine | Style::Aviation => {
            let digits = format!("{:03}", dial.speed.min(999));
            let zeros = digits
                .bytes()
                .take(digits.len() - 1)
                .take_while(|&b| b == b'0')
                .count();
            let (zeros, rest) = digits.split_at(zeros);
            let size = 0.0125 * radius;
            c.text(
                &[(zeros, ZEROS), (rest, readout_colour(dial))],
                centre.0,
                centre.1 + 0.50 * radius - 7.0 * size,
                size,
                SLANT,
            );
            if style == Style::Marine {
                drums::on_dial(
                    c,
                    centre,
                    radius / RADIUS,
                    dial.odometer.as_ref(),
                    0.68 * RADIUS,
                );
            }
        }
        _ => {}
    }
}

/// The speed tape: its numbers slide past the box that shows the speed.
fn tape(c: &mut Canvas, o: (f32, f32), unit: f32, dial: &Dial, layer: Layer) {
    let at = |x: f32, y: f32| (o.0 + x * unit, o.1 + y * unit);
    let panel = panel_colour(dial, TAPE_PANEL);
    let ink = text_colour(dial, TAPE_INK);
    let (hi, lo) = bezel(
        dial,
        ((0.50, 0.55, 0.65).into_rgb(), (0.20, 0.23, 0.30).into_rgb()),
    );
    // The window the numbers show in, and the centre of it.
    let (win_top, win_bottom, centre_y) = (18.0, 130.0, 74.0);

    let readouts = |c: &mut Canvas| {
        for (i, level) in dial.gauges.iter().enumerate() {
            readout(
                c,
                at(6.0 + 46.0 * i as f32, 162.0),
                unit,
                *level,
                &dial.colors,
                layer,
            );
        }
    };

    if layer == Layer::Back {
        c.rrect(
            at(0.0, 0.0),
            at(TAPE_W, TAPE_H),
            8.0 * unit,
            panel,
            0.94,
            None,
        );
        c.rrect(
            at(0.6, 0.6),
            at(TAPE_W - 0.6, TAPE_H - 0.6),
            7.5 * unit,
            mix(hi, lo, 0.4),
            0.55,
            Some(1.2 * unit),
        );
        c.rrect(
            at(6.0, win_top),
            at(58.0, win_bottom),
            3.0 * unit,
            mix(TAPE_WINDOW, panel, 0.3),
            1.0,
            None,
        );
        c.text(
            &[(dial.unit, ink)],
            at(32.0, 0.0).0,
            at(0.0, 9.0).1 - 7.0 * 0.5 * unit,
            0.5 * unit,
            0.0,
        );
        readouts(c);
        return;
    }
    readouts(c);

    let step = f32::from(dial.speed_scale.step.max(1));
    let half = step / 2.0;
    let shown = dial.speed as f32;
    // Three steps of the scale fill the window.
    let per_unit = (win_bottom - win_top) / (3.0 * step);
    let (y0, y1) = (at(0.0, win_top).1, at(0.0, win_bottom).1);
    c.rows = (y0.round() as i32, y1.round() as i32);
    let from = ((shown - 1.5 * step) / half).floor() * half;
    let mut t = from;
    while t <= shown + 1.5 * step + half {
        if t >= 0.0 {
            let y = centre_y + (shown - t) * per_unit;
            let major = (t / step).fract().abs() < 1e-3 || (t / step).fract() > 0.999;
            let (x0, x1) = if major { (44.0, 56.0) } else { (50.0, 56.0) };
            c.rect(
                at(x0, y - 0.6),
                at(x1, y + 0.6),
                ink,
                if major { 1.0 } else { 0.6 },
            );
            if major {
                let n = (t.round() as u32).to_string();
                c.text(
                    &[(&n, ink)],
                    at(26.0, 0.0).0,
                    at(0.0, y).1 - 7.0 * 0.62 * unit,
                    0.62 * unit,
                    0.0,
                );
            }
        }
        t += half;
    }
    c.rows = (0, c.height);

    // The box with the speed, over the numbers, and its pointer.
    let accent = rgb_or(dial.colors.low, [0.34, 0.86, 1.0]);
    c.rrect(
        at(6.0, centre_y - 12.0),
        at(46.0, centre_y + 12.0),
        3.0 * unit,
        mix(accent, panel, 0.88),
        1.0,
        None,
    );
    c.rrect(
        at(6.0, centre_y - 12.0),
        at(46.0, centre_y + 12.0),
        3.0 * unit,
        accent,
        0.9,
        Some(1.2 * unit),
    );
    c.polygon(
        &[
            at(46.0, centre_y - 4.0),
            at(52.0, centre_y),
            at(46.0, centre_y + 4.0),
        ],
        accent,
    );
    let digits = format!("{:03}", dial.speed.min(999));
    let zeros = digits
        .bytes()
        .take(digits.len() - 1)
        .take_while(|&b| b == b'0')
        .count();
    let (zeros, rest) = digits.split_at(zeros);
    let size = 1.0 * unit;
    c.text(
        &[(zeros, ZEROS), (rest, readout_colour(dial))],
        at(26.0, 0.0).0,
        at(0.0, centre_y).1 - 7.0 * size,
        size,
        SLANT,
    );

    // The gear.
    let gear_col = if dial.alert {
        rgb_or(dial.colors.redline, GEAR_ALERT)
    } else {
        rgb_or(dial.colors.gear, GEAR)
    };
    let (g0, g1) = (at(6.0, 136.0), at(58.0, 154.0));
    c.rrect(g0, g1, 4.0 * unit, mix(gear_col, panel, 0.84), 1.0, None);
    c.rrect(g0, g1, 4.0 * unit, gear_col, 0.95, Some(1.2 * unit));
    let size = 0.9 * unit;
    c.text(
        &[(&dial.gear, gear_col)],
        at(20.0, 0.0).0,
        at(0.0, 145.0).1 - 7.0 * size,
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
            at(43.0, 0.0).0,
            at(0.0, 145.0).1 - 7.0 * 0.5 * unit,
            0.5 * unit,
            0.0,
        );
    }
    let _ = (CHROME_HI, CHROME_LO, CLOCK_FACE);
}

/// `(r, g, b)` as a colour.
trait IntoRgb {
    fn into_rgb(self) -> Rgb;
}

impl IntoRgb for (f32, f32, f32) {
    fn into_rgb(self) -> Rgb {
        [self.0, self.1, self.2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dial() -> Dial {
        Dial {
            scale: Scale {
                top: 9000,
                step: 1000,
                per: 1000,
                red: 800,
            },
            needle: 400,
            gear: "3".to_owned(),
            manual: Some(true),
            speed: 64,
            unit: "MPH",
            odometer: Some(Odometer {
                steps: 321 * 64,
                unit: "MI",
            }),
            alert: false,
            gauges: vec![Level {
                kind: Kind::Fuel,
                percent: 55,
            }],
            colors: Colors::default(),
            revs: false,
            speed_scale: Scale {
                top: 160,
                step: 20,
                per: 1,
                red: 720,
            },
        }
    }

    #[test]
    fn the_four_faces_draw_at_their_size() {
        for style in [Style::Cruiser, Style::Marine, Style::Aviation, Style::Tape] {
            let (rgba, w, h) = render_rgba(style, &dial(), 1.0);
            let (lw, lh) = logical(style);
            assert_eq!(w, (lw * ZOOM * SCALE + 12.0).ceil() as u32);
            assert_eq!(h, (lh * ZOOM * SCALE + 12.0).ceil() as u32);
            let lit = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] > 200)
                .count();
            assert!(lit > 1500, "{style:?} drew only {lit} pixels");
        }
    }

    #[test]
    fn the_speed_moves_every_face() {
        for style in [Style::Cruiser, Style::Marine, Style::Aviation, Style::Tape] {
            let mut d = dial();
            d.speed = 30;
            d.needle = 200;
            let (slow, ..) = render_rgba(style, &d, 1.0);
            d.speed = 120;
            d.needle = 700;
            let (fast, ..) = render_rgba(style, &d, 1.0);
            assert!(slow != fast, "{style:?} ignores the speed");
        }
    }

    #[test]
    fn the_aviation_scale_is_three_times_the_speedometers() {
        // 160 mph is a third of the way along an airspeed indicator on a 480 mph scale, and the
        // needle stops at the end of the scale.
        let mut d = dial();
        let air = Scale {
            top: d.speed_scale.top * 3,
            step: d.speed_scale.step * 3,
            per: 1,
            red: 0,
        };
        d.speed = 160;
        assert_eq!(speed_needle(&d, air), 333);
        d.speed = 480;
        assert_eq!(speed_needle(&d, air), 1000);
        d.speed = 900;
        assert_eq!(speed_needle(&d, air), 1000);
    }

    #[test]
    fn the_colour_zones_each_face_names_change_it() {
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
        // What a face has no part for: no red or yellow on the clocks without arcs, no gear on a
        // boat or plane.
        let none: [(Style, &[&str]); 4] = [
            (Style::Cruiser, &["mid", "redline"]),
            (Style::Marine, &["mid", "redline", "gear"]),
            (Style::Aviation, &["gear"]),
            (Style::Tape, &["mid", "redline"]),
        ];
        for (style, skip) in none {
            let (plain, ..) = render_rgba(style, &dial(), 1.0);
            for (name, set) in zones {
                if skip.contains(&name) {
                    continue;
                }
                let mut d = dial();
                set(&mut d.colors, Some([0x12, 0x34, 0x56]));
                let (painted, ..) = render_rgba(style, &d, 1.0);
                assert!(plain != painted, "{style:?} ignores the {name} colour");
            }
        }
    }

    #[test]
    #[ignore = "writes preview images as raw RGBA when VILLAIN_FPV_DOCS_OUT is set"]
    fn render_solo_previews() {
        let Ok(dir) = std::env::var("VILLAIN_FPV_DOCS_OUT") else {
            return;
        };
        for (name, style) in [
            ("cruiser", Style::Cruiser),
            ("marine", Style::Marine),
            ("aviation", Style::Aviation),
            ("tape", Style::Tape),
        ] {
            let mut d = dial();
            d.speed = if style == Style::Aviation { 188 } else { 64 };
            if style == Style::Marine {
                d.unit = "KTS";
                d.speed_scale = Scale {
                    top: 100,
                    step: 10,
                    per: 1,
                    red: 720,
                };
                d.speed = 37;
                d.needle = 370;
            }
            let (rgba, w, h) = render_rgba(style, &d, 2.0);
            std::fs::write(format!("{dir}/solo-{name}-{w}x{h}.rgba"), rgba).unwrap();
        }
    }

    #[test]
    fn the_faces_end_inside_their_panels() {
        for style in [Style::Cruiser, Style::Marine, Style::Aviation, Style::Tape] {
            assert!(face_bottom(style) <= logical(style).1);
        }
    }
}
