//! Vehicle speedometer overlay for PengVIn (`Listeners::overlay`):
//! - Round dial layout (default): RPM/speed arc, redline band, ticks & numbers, eased needle,
//!   center gear ring, MAN/AUTO tag, big speed readout, and curved NOS + Fuel/Charge side arcs.
//! - Compact `man6` layout: gear, mode, RPM, speed, segmented rev bar, NOS & Fuel/Charge bars.

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use pengvin_mod::hud::{Overlay, Utf8};

use crate::config::{Config, SpeedoLayout, SpeedoPopupMode, SpeedoUnits};
use crate::dial::{
    self, Colors as DialColors, Dial, Kind as GaugeKind, Level as GaugeLevel, Style as DialStyle,
};
use crate::fuel::Tank;
use crate::hud_telemetry::{
    DistUnit, GpsDirections, GpsRouteReader, HudDodge, LampReader, LandingGear, VehicleKind,
    VehicleLamps, format_distance,
};
use crate::manual_gearbox::{self, GEAR_PARK, GEAR_REVERSE, GearboxShown};

const ABOARD: usize = 0x856_87f7;
const SPEED: usize = 0x9e2_a960;
const VELOCITY: usize = 0x9e2_a954;
const HEADING: usize = 0x856_8800;
const NOS: usize = 0x74d_fc8c;

const MAX_SPEED: f32 = 150.0;
const MOVING: f32 = 0.1;
const EVERY: Duration = Duration::from_millis(33);
const NEEDLE_EASE: f32 = 0.35;

#[derive(Clone, Copy)]
struct Scale {
    top: u16,
    step: u16,
    per: u16,
    red_frac: f32,
}

#[derive(Clone, Copy)]
struct Reading {
    speed: f32,
    forward: Option<f32>,
    gearbox: Option<GearboxShown>,
    reversing: bool,
    in_watercraft: bool,
    nos: Option<f32>,
    fuel: Option<Tank>,
    /// The game's turbo level, `-1.0` (vacuum) to `1.0` (full boost); `None` without a turbo.
    boost: Option<f32>,
    /// What kind of vehicle the player is in, for the layout of its kind.
    kind: LayoutKind,
    /// The vehicle's model hash, `0` when not known.
    model: u32,
}

const DEMO: Reading = Reading {
    speed: 42.5,
    forward: Some(42.5),
    gearbox: Some(GearboxShown {
        gear: 3,
        manual: true,
        rpm: 7100,
        redline_rpm: 7000,
        refused: false,
        stalled: false,
    }),
    reversing: false,
    in_watercraft: false,
    nos: Some(0.64),
    fuel: Some(Tank {
        level: 0.38,
        electric: false,
    }),
    boost: Some(0.45),
    kind: LayoutKind::Other,
    model: 0,
};

/// The odometer as the Manual 6 layout draws it.
#[derive(Clone, Copy)]
struct OdoStrip {
    id: u32,
    w: u32,
    h: u32,
    shown: dial::Odometer,
}

struct BoostCache {
    id: u32,
    side: u32,
    shown: dial::boost::Boost,
    k_bits: u32,
}

struct CanvasCache {
    id: u32,
    w: u32,
    h: u32,
    style: DialStyle,
    dial: Dial,
    k_bits: u32,
}

struct State {
    units: SpeedoUnits,
    boat_knots: bool,
    lamps_enabled: bool,
    strip_enabled: bool,
    boost_enabled: bool,
    boost_psi: f32,
    boost_all: bool,
    popup_avoid: SpeedoPopupMode,
    gps_route_hud: bool,
    layout: SpeedoLayout,
    layout_bike: Option<SpeedoLayout>,
    layout_boat: Option<SpeedoLayout>,
    layout_air: Option<SpeedoLayout>,
    scale: f32,
    opacity: f32,
    pos_x: f32,
    pos_y: f32,
    demo: bool,
    odometer: bool,
    odometer_per_vehicle: bool,
    odometer_realism: bool,
    colors: DialColors,
    origin_time: Option<Instant>,
    last: Option<Instant>,
    last_draw: Option<Instant>,
    needle: f32,
    needle_revs: bool,
    gearbox: Option<GearboxShown>,
    reading: Option<Reading>,
    veh_lamps: VehicleLamps,
    gps_dir: Option<GpsDirections>,
    lamp_reader: LampReader,
    hud_dodge: HudDodge,
    gps_reader: GpsRouteReader,
    dodge_dx: f32,
    dodge_dy: f32,
    nos_seen: bool,
    canvas: Option<CanvasCache>,
    boost_canvas: Option<BoostCache>,
    boost_pixels: Vec<u8>,
    odo_strip: Option<OdoStrip>,
    painter: dial::Painter,
}

static STATE: Mutex<State> = Mutex::new(State {
    units: SpeedoUnits::Mph,
    boat_knots: false,
    lamps_enabled: true,
    strip_enabled: true,
    boost_enabled: true,
    boost_psi: 20.0,
    boost_all: false,
    popup_avoid: SpeedoPopupMode::MoveAway,
    gps_route_hud: true,
    layout: SpeedoLayout::Dial,
    layout_bike: None,
    layout_boat: None,
    layout_air: None,
    scale: 1.0,
    opacity: 0.80,
    pos_x: 98.0,
    pos_y: 84.0,
    demo: false,
    odometer: true,
    odometer_per_vehicle: false,
    odometer_realism: false,
    colors: DialColors {
        low: None,
        mid: None,
        redline: None,
        needle: None,
        gear: None,
        nos: None,
        fuel: None,
        panel: None,
        trim: None,
        text: None,
    },
    origin_time: None,
    last: None,
    last_draw: None,
    needle: 0.0,
    needle_revs: false,
    gearbox: None,
    reading: None,
    veh_lamps: VehicleLamps {
        kind: VehicleKind::Road,
        left_ind: false,
        right_ind: false,
        low_beam: false,
        high_beam: false,
        has_underglow: false,
        underglow: false,
        anchored: false,
        landing_gear: LandingGear::None,
        engine_warn: false,
        engine_critical: false,
        wheelspin: false,
        nitrous_active: false,
    },
    gps_dir: None,
    lamp_reader: LampReader::new(),
    hud_dodge: HudDodge::new(),
    gps_reader: GpsRouteReader::new(),
    dodge_dx: 0.0,
    dodge_dy: 0.0,
    nos_seen: false,
    canvas: None,
    boost_canvas: None,
    boost_pixels: Vec::new(),
    odo_strip: None,
    painter: dial::Painter::new(),
});

pub fn apply_config(cfg: &Config) {
    let mut s = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    s.units = cfg.speedometer;
    s.boat_knots = cfg.speedometer_boat_knots;
    s.lamps_enabled = cfg.speedometer_lamps;
    s.strip_enabled = cfg.speedometer_strip;
    s.boost_enabled = cfg.speedometer_boost;
    s.boost_psi = cfg.speedometer_boost_psi;
    s.boost_all = cfg.speedometer_boost_all;
    s.popup_avoid = cfg.speedometer_popup_avoid;
    s.gps_route_hud = cfg.gps_route_hud;
    s.layout = cfg.speedometer_layout;
    s.layout_bike = cfg.speedometer_layout_bike;
    s.layout_boat = cfg.speedometer_layout_boat;
    s.layout_air = cfg.speedometer_layout_air;
    s.scale = cfg.speedometer_scale;
    s.opacity = cfg.speedometer_opacity;
    s.pos_x = cfg.speedometer_x;
    s.pos_y = cfg.speedometer_y;
    s.demo = cfg.speedometer_demo;
    s.odometer = cfg.speedometer_odometer;
    s.odometer_per_vehicle = cfg.speedometer_odometer_per_vehicle;
    s.odometer_realism = cfg.speedometer_odometer_realism;
    s.colors = cfg.dial_colors;
}

/// Computes the top-left `(x, y)` of a `w x h` speedometer on a `screen_w x screen_h` canvas
/// for percentage position `(pos_x, pos_y)` in `0..=100`.
pub fn position_rect(
    screen_w: f32,
    screen_h: f32,
    w: f32,
    h: f32,
    ui_scale: f32,
    pos_x: f32,
    pos_y: f32,
) -> (f32, f32) {
    let margin = 20.0 * ui_scale;
    let span_x = (screen_w - 2.0 * margin - w).max(0.0);
    let span_y = (screen_h - 2.0 * margin - h).max(0.0);
    let x =
        (margin + span_x * (pos_x.clamp(0.0, 100.0) / 100.0)).clamp(0.0, (screen_w - w).max(0.0));
    let y =
        (margin + span_y * (pos_y.clamp(0.0, 100.0) / 100.0)).clamp(0.0, (screen_h - h).max(0.0));
    (x, y)
}

#[allow(clippy::too_many_arguments)]
fn placed_rect(
    screen_w: f32,
    screen_h: f32,
    w: f32,
    h: f32,
    ui_scale: f32,
    pos_x: f32,
    pos_y: f32,
    dodge: (f32, f32),
) -> (f32, f32) {
    let (bx, by) = position_rect(screen_w, screen_h, w, h, ui_scale, pos_x, pos_y);
    (
        (bx + dodge.0).clamp(0.0, (screen_w - w).max(0.0)),
        (by + dodge.1).clamp(0.0, (screen_h - h).max(0.0)),
    )
}

/// Computes the top-left `(ox, oy)` for a `buf_w x buf_h` sub-region canvas (Windows DX12 overlay)
/// so the configured `(speedometer_x, speedometer_y)` always falls inside the sub-region.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn canvas_origin(screen_w: u32, screen_h: u32, buf_w: u32, buf_h: u32) -> (u32, u32) {
    let (pos_x, pos_y, dx, dy) = {
        let s = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        (s.pos_x, s.pos_y, s.dodge_dx, s.dodge_dy)
    };
    let max_ox = screen_w.saturating_sub(buf_w);
    let max_oy = screen_h.saturating_sub(buf_h);
    let ox = ((max_ox as f32) * (pos_x.clamp(0.0, 100.0) / 100.0) + dx)
        .round()
        .clamp(0.0, max_ox as f32) as u32;
    let oy = ((max_oy as f32) * (pos_y.clamp(0.0, 100.0) / 100.0) + dy)
        .round()
        .clamp(0.0, max_oy as f32) as u32;
    (ox.min(max_ox), oy.min(max_oy))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisplayUnits {
    Off,
    Mph,
    Kmh,
    Knots,
}

impl DisplayUnits {
    fn resolve(units: SpeedoUnits, boat_knots: bool, in_watercraft: bool) -> Self {
        match units {
            SpeedoUnits::Off => Self::Off,
            _ if boat_knots && in_watercraft => Self::Knots,
            SpeedoUnits::Mph => Self::Mph,
            SpeedoUnits::Kmh => Self::Kmh,
        }
    }

    fn is_knots(self) -> bool {
        matches!(self, Self::Knots)
    }

    fn per_mps(self) -> f32 {
        match self {
            Self::Mph => 2.236_936,
            Self::Kmh => 3.6,
            Self::Knots => 3600.0 / 1852.0,
            Self::Off => 0.0,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Mph => "MPH",
            Self::Kmh => "KM/H",
            Self::Knots => "KTS",
            Self::Off => "",
        }
    }

    fn speed_scale(self) -> Scale {
        let (top, step) = match self {
            Self::Mph => (160, 20),
            Self::Kmh => (260, 20),
            Self::Knots => (100, 10),
            Self::Off => (160, 20),
        };
        Scale {
            top,
            step,
            per: 1,
            red_frac: 0.72,
        }
    }
}

fn rpm_scale(redline: u32) -> Scale {
    let thousands = redline.div_ceil(1000).max(3) + 1;
    let (top, step) = if thousands > 9 {
        (thousands.next_multiple_of(2) * 1000, 2000)
    } else {
        (thousands * 1000, 1000)
    };
    let top = top.min(u32::from(u16::MAX)) as u16;
    Scale {
        top,
        step: step as u16,
        per: 1000,
        red_frac: (redline as f32 / f32::from(top)).clamp(0.5, 0.96),
    }
}

/// The kinds of vehicle that can have a layout of their own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LayoutKind {
    Other = 0,
    Bike = 1,
    Boat = 2,
    Air = 3,
}

impl LayoutKind {
    fn of(class: crate::drivecam::VehicleClass) -> Self {
        use crate::drivecam::VehicleClass;
        match class {
            VehicleClass::Motorbike => Self::Bike,
            c if c.is_watercraft() => Self::Boat,
            c if c.is_aircraft() => Self::Air,
            _ => Self::Other,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Bike,
            2 => Self::Boat,
            3 => Self::Air,
            _ => Self::Other,
        }
    }

    /// The layout of this kind in `c`, where it has one.
    fn slot(self, c: &mut Config) -> Option<&mut Option<SpeedoLayout>> {
        match self {
            Self::Bike => Some(&mut c.speedometer_layout_bike),
            Self::Boat => Some(&mut c.speedometer_layout_boat),
            Self::Air => Some(&mut c.speedometer_layout_air),
            Self::Other => None,
        }
    }
}

/// The kind and the model of the vehicle the player is in, so the cycle key changes the layout
/// that applies.
static ON_KIND: AtomicU8 = AtomicU8::new(0);
static ON_MODEL: AtomicU32 = AtomicU32::new(0);

/// Cycles speedometer layout in-game (`dial -> forza -> nfs -> sport -> retro -> truck -> man6 ->
/// gear -> off`) and persists the choice to `villain_fpv.ini`. It cycles the layout that applies
/// to the vehicle: its own if it has one, else the one for its kind (motorcycle, boat, aircraft)
/// if that has one, else the main one.
pub fn cycle_layout() {
    let model = ON_MODEL.load(Ordering::Relaxed);
    if let Some(own) = crate::vehicle_layouts::get(model) {
        let next = own.next_cycle();
        crate::config::save_vehicle_layouts(crate::vehicle_layouts::set(model, Some(next)));
        crate::log(&format!("speedometer: cycled layout -> {}", next.as_ini()));
        return;
    }
    let kind = LayoutKind::from_code(ON_KIND.load(Ordering::Relaxed));
    let mut shown = SpeedoLayout::Dial;
    crate::config::update_live(
        |c| {
            if let Some(slot) = kind.slot(c)
                && let Some(l) = *slot
            {
                *slot = Some(l.next_cycle());
                shown = l.next_cycle();
            } else {
                c.speedometer_layout = c.speedometer_layout.next_cycle();
                shown = c.speedometer_layout;
            }
        },
        true,
    );
    crate::log(&format!("speedometer: cycled layout -> {}", shown.as_ini()));
}

fn gear_text(r: &Reading) -> String {
    match r.gearbox {
        Some(g) if g.gear == GEAR_PARK => "P".to_owned(),
        Some(g) if g.gear == GEAR_REVERSE => "R".to_owned(),
        Some(g) if g.gear == 0 => "N".to_owned(),
        Some(g) if !g.manual && r.speed <= MOVING => "P".to_owned(),
        Some(g) => g.gear.to_string(),
        None => match r.forward {
            Some(f) if f < -MOVING && r.reversing => "R".to_owned(),
            Some(f) if f.abs() > MOVING => "D".to_owned(),
            Some(_) => "P".to_owned(),
            None if r.speed > MOVING => "D".to_owned(),
            None => "P".to_owned(),
        },
    }
}

impl State {
    fn odometer(&self, knots: bool) -> Option<dial::Odometer> {
        self.odometer.then(|| {
            crate::odometer::reading(
                self.units,
                knots,
                self.odometer_per_vehicle,
                self.odometer_realism,
            )
        })
    }

    /// Brings the odometer's canvas up to date, or returns `None` when it is off.
    fn odometer_strip(&mut self, ov: &Overlay, ui_scale: f32, knots: bool) -> Option<OdoStrip> {
        let shown = self.odometer(knots)?;
        let h = (15.0 * ui_scale).round().max(8.0) as u32;
        let old = self.odo_strip.take();
        if let Some(strip) = old.filter(|o| o.shown == shown && o.h == h) {
            self.odo_strip = Some(strip);
            return self.odo_strip;
        }
        let (rgba, w) = dial::drums::strip(&shown, h);
        let id = match old {
            Some(o) if (o.w, o.h) == (w, h) => o.id,
            _ => {
                if let Some(o) = old {
                    unsafe { (ov.canvas_destroy)(ov.ctx, o.id) };
                }
                unsafe { (ov.canvas_create)(ov.ctx, w, h) }
            }
        };
        if id == 0 {
            return None;
        }
        if unsafe { (ov.canvas_update)(ov.ctx, id, rgba.as_ptr(), rgba.len(), w * 4) } == 0 {
            unsafe { (ov.canvas_destroy)(ov.ctx, id) };
            return None;
        }
        self.odo_strip = Some(OdoStrip { id, w, h, shown });
        self.odo_strip
    }

    fn sample(&mut self, base: usize, menu_open: bool) -> Option<Reading> {
        let aboard = crate::read_mem::<u8>(base + ABOARD);
        let speed = if aboard == Some(1) {
            crate::read_mem::<f32>(base + SPEED)
                .map(f32::abs)
                .filter(|&v| v.is_finite() && v <= MAX_SPEED)
        } else {
            None
        };
        let Some(speed) = speed else {
            self.gearbox = None;
            self.nos_seen = false;
            if self.demo || menu_open {
                return Some(DEMO);
            }
            self.needle = 0.0;
            return None;
        };
        let forward = crate::read_mem::<[f32; 3]>(base + VELOCITY)
            .zip(crate::read_mem::<[f32; 3]>(base + HEADING))
            .map(|(v, h)| v[0] * h[0] + v[1] * h[1] + v[2] * h[2])
            .filter(|d| d.is_finite());
        let nos = crate::read_mem::<f32>(base + NOS)
            .filter(|l| l.is_finite())
            .map_or(0.0, |l| l.clamp(0.0, 1.0));
        self.nos_seen |= nos > 0.0;
        let gearbox = if manual_gearbox::non_land_vehicle() {
            self.gearbox = None;
            None
        } else {
            match manual_gearbox::gearbox_shown() {
                Some(g) => {
                    self.gearbox = Some(g);
                    Some(g)
                }
                None => self.gearbox.map(|g| GearboxShown {
                    refused: false,
                    ..g
                }),
            }
        };
        let seat = crate::drivecam::current_vehicle_seat();
        Some(Reading {
            speed,
            forward,
            gearbox,
            reversing: manual_gearbox::brake_held(),
            in_watercraft: crate::drivecam::in_watercraft(base),
            nos: self.nos_seen.then_some(nos),
            fuel: crate::fuel::current(),
            boost: if self.boost_enabled {
                crate::hud_telemetry::boost_level(base, self.boost_all)
            } else {
                None
            },
            kind: seat.map_or(LayoutKind::Other, |(class, _)| LayoutKind::of(class)),
            model: seat.map_or(0, |(_, hash)| hash),
        })
    }
}

pub fn draw(ov: &Overlay, base: usize) {
    let mut s = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let menu_open = crate::overlay_menu::is_open();
    if s.units == SpeedoUnits::Off
        || (s.layout == SpeedoLayout::Off
            && [s.layout_bike, s.layout_boat, s.layout_air]
                .iter()
                .all(|l| l.is_none_or(|l| l == SpeedoLayout::Off)))
        || ov.width <= 0.0
        || ov.height <= 0.0
    {
        return;
    }
    // Hidden in the pause menu and map, cutscenes and Photo Studio (demo mode keeps it for placement).
    if !s.demo && !menu_open && !crate::drivecam::gameplay_view(base) {
        return;
    }
    // Hidden in mod shops, Pay 'n' Spray and other shops; clear if on foot or actively driving
    // away in gameplay view (guards against missed `_TELEMETRY_SHOP_EXIT` calls).
    if !s.demo && !menu_open && crate::shop::open() {
        if crate::drivecam::player_in_vehicle() == Some(false) {
            crate::shop::clear();
        } else if crate::read_mem::<f32>(base + SPEED)
            .map(f32::abs)
            .is_some_and(|v| v.is_finite() && v > 2.5 && v <= MAX_SPEED)
        {
            crate::shop::clear_driving();
        } else {
            return;
        }
    }
    let now = Instant::now();
    let origin = *s.origin_time.get_or_insert(now);
    let now_s = now.duration_since(origin).as_secs_f64();
    if s.last.is_none_or(|t| now.duration_since(t) >= EVERY) {
        s.last = Some(now);
        s.reading = s.sample(base, menu_open);
        if s.reading.is_some() && !s.demo && !menu_open {
            s.veh_lamps = if s.lamps_enabled {
                s.lamp_reader.sample(base, now_s)
            } else {
                VehicleLamps::default()
            };
            if s.popup_avoid != SpeedoPopupMode::Off {
                s.hud_dodge.sample_ui(base, now_s);
            }
            s.gps_dir = if s.gps_route_hud {
                s.gps_reader.sample(base, now_s)
            } else {
                None
            };
        } else {
            s.veh_lamps = VehicleLamps::default();
            s.gps_dir = None;
        }
    }
    let Some(r) = s.reading else {
        s.dodge_dx = 0.0;
        s.dodge_dy = 0.0;
        return;
    };
    ON_KIND.store(r.kind as u8, Ordering::Relaxed);
    ON_MODEL.store(r.model, Ordering::Relaxed);
    let layout = crate::vehicle_layouts::get(r.model)
        .or(match r.kind {
            LayoutKind::Bike => s.layout_bike,
            LayoutKind::Boat => s.layout_boat,
            LayoutKind::Air => s.layout_air,
            LayoutKind::Other => None,
        })
        .unwrap_or(s.layout);
    if layout == SpeedoLayout::Off {
        return;
    }
    let display = DisplayUnits::resolve(s.units, s.boat_knots, r.in_watercraft);
    let (scale, target_val, revs) = match r.gearbox.filter(|g| g.redline_rpm >= 1000) {
        Some(g) => (rpm_scale(g.redline_rpm), g.rpm as f32, true),
        None => (display.speed_scale(), r.speed * display.per_mps(), false),
    };
    let dt = s
        .last_draw
        .map_or(1.0 / 60.0, |t| now.duration_since(t).as_secs_f32());
    if s.needle_revs != revs {
        s.needle = target_val;
        s.needle_revs = revs;
    } else {
        s.needle = ease_needle(s.needle, target_val, dt);
    }
    s.last_draw = Some(now);
    let frac = (s.needle / f32::from(scale.top)).clamp(0.0, 1.0);
    let ui_scale = (ov.height / 1080.0).max(0.5) * s.scale;
    let approx_w = match layout {
        SpeedoLayout::Gear => 78.0 * ui_scale,
        SpeedoLayout::Man6 => 186.0 * ui_scale,
        _ => s.canvas.as_ref().map_or(210.0 * ui_scale, |c| c.w as f32),
    };
    let approx_h = match layout {
        SpeedoLayout::Gear => 76.0 * ui_scale,
        SpeedoLayout::Man6 => 110.0 * ui_scale,
        _ => s.canvas.as_ref().map_or(210.0 * ui_scale, |c| c.h as f32),
    };
    let (rest_x, rest_y) = position_rect(
        ov.width, ov.height, approx_w, approx_h, ui_scale, s.pos_x, s.pos_y,
    );
    let dodge = if s.demo || menu_open {
        s.dodge_dx = 0.0;
        s.dodge_dy = 0.0;
        crate::hud_telemetry::DodgeResult {
            dx: 0.0,
            dy: 0.0,
            alpha: 1.0,
        }
    } else {
        let phone = crate::drivecam::phone_active(base);
        let popup_mode = s.popup_avoid;
        let d = s.hud_dodge.step(
            popup_mode,
            phone,
            ov.width,
            ov.height,
            rest_x,
            rest_y,
            approx_w,
            approx_h,
            now_s,
            f64::from(dt),
        );
        s.dodge_dx = d.dx;
        s.dodge_dy = d.dy;
        d
    };
    let eff_opacity = (s.opacity * dodge.alpha).clamp(0.0, 1.0);
    if eff_opacity < 0.01 {
        return;
    }
    let dodge_off = (dodge.dx, dodge.dy);
    match layout {
        SpeedoLayout::Dial => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Classic,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Forza => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Forza,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Nfs => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Nfs,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Sport => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Sport,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Retro => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Retro,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Truck => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Truck,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Cruiser => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Cruiser,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Marine => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Marine,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Aviation => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Aviation,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Tape => draw_dial_canvas(
            ov,
            &mut s,
            &r,
            (display, revs),
            scale,
            frac,
            ui_scale,
            DialStyle::Tape,
            dodge_off,
            eff_opacity,
        ),
        SpeedoLayout::Man6 => {
            let strip = s.odometer_strip(ov, ui_scale, display.is_knots());
            draw_man6(
                ov,
                &r,
                display,
                strip,
                s.colors,
                ui_scale,
                eff_opacity,
                s.pos_x,
                s.pos_y,
                dodge_off,
            )
        }
        SpeedoLayout::Gear => draw_gear_only(
            ov,
            &r,
            s.colors,
            ui_scale,
            eff_opacity,
            s.pos_x,
            s.pos_y,
            dodge_off,
        ),
        SpeedoLayout::Off => {}
    }
    if layout != SpeedoLayout::Off && s.strip_enabled {
        let strip_top = draw_assist_strip(
            ov,
            display,
            s.lamps_enabled.then_some(s.veh_lamps),
            ui_scale,
            eff_opacity,
            s.pos_x,
            s.pos_y,
            approx_w,
            approx_h,
            dodge_off,
            layout == SpeedoLayout::Gear,
        );
        if s.gps_route_hud
            && let Some(ref gps) = s.gps_dir
        {
            draw_gps_strip(
                ov,
                gps,
                display,
                ui_scale,
                eff_opacity,
                s.pos_x,
                s.pos_y,
                approx_w,
                approx_h,
                dodge_off,
                strip_top,
            );
        }
    }
}

/// Compact pill strip above the speedometer showing active turn signals, vehicle indicator lamps
/// (headlights, boat underglow/anchor, check engine, wheel slip, landing gear), cruise control,
/// launch control, jake brake, soft throttle, and physics assist lamps.
/// Returns the top Y coordinate occupied (or the speedometer's top Y if no pills were drawn).
#[allow(clippy::too_many_arguments)]
fn draw_assist_strip(
    ov: &Overlay,
    units: DisplayUnits,
    veh_lamps: Option<VehicleLamps>,
    ui_scale: f32,
    opacity: f32,
    pos_x: f32,
    pos_y: f32,
    box_w: f32,
    box_h: f32,
    dodge: (f32, f32),
    minimal: bool,
) -> f32 {
    let hud = manual_gearbox::assist_hud();
    let phys = crate::wheel::physics::active_lamps();
    let vl = veh_lamps.unwrap_or_default();
    let sig_l = hud.signal_left || vl.left_ind;
    let sig_r = hud.signal_right || vl.right_ind;

    let blink = (manual_gearbox::ms() / 420).is_multiple_of(2);
    let mut badges: Vec<(String, [f32; 4])> = Vec::with_capacity(14);
    if sig_l {
        let a = if blink { 0.95 } else { 0.25 };
        badges.push(("<".to_owned(), [0.22, 0.96, 0.42, a]));
    }
    if veh_lamps.is_some() {
        match vl.kind {
            VehicleKind::Road => {
                if vl.high_beam {
                    badges.push(("HIGH".to_owned(), [0.45, 0.72, 1.00, 0.96]));
                } else if vl.low_beam {
                    badges.push(("LOW".to_owned(), [0.37, 0.88, 0.54, 0.94]));
                }
            }
            VehicleKind::Boat => {
                if vl.underglow {
                    badges.push(("GLOW".to_owned(), [0.37, 0.88, 0.54, 0.95]));
                }
                if vl.anchored {
                    badges.push(("ANCHOR".to_owned(), [1.00, 0.79, 0.30, 0.96]));
                }
            }
            VehicleKind::Aircraft => match vl.landing_gear {
                LandingGear::Down => {
                    badges.push(("GEAR".to_owned(), [0.37, 0.88, 0.54, 0.95]));
                }
                LandingGear::Moving => {
                    badges.push(("GEAR".to_owned(), [1.00, 0.79, 0.30, 0.96]));
                }
                LandingGear::Broken => {
                    badges.push(("GEAR !".to_owned(), [1.00, 0.32, 0.32, 0.98]));
                }
                LandingGear::None | LandingGear::Up => {}
            },
        }
        if vl.engine_critical {
            badges.push(("ENG".to_owned(), [1.00, 0.30, 0.30, 0.98]));
        } else if vl.engine_warn {
            badges.push(("ENG".to_owned(), [1.00, 0.79, 0.30, 0.95]));
        }
        if vl.wheelspin && !phys.tcs && !minimal {
            badges.push(("SLIP".to_owned(), [1.00, 0.72, 0.24, 0.95]));
        }
        if vl.nitrous_active {
            badges.push(("NOS".to_owned(), [0.35, 0.88, 1.00, 0.98]));
        }
    }
    if let Some(mps) = hud.cruise_mps {
        let spd = (mps * units.per_mps()).round().max(0.0) as u32;
        badges.push((format!("CC {spd}"), [0.25, 0.85, 1.0, 0.95]));
    }
    if hud.launch_staged {
        badges.push(("LC READY".to_owned(), [1.0, 0.52, 0.18, 0.95]));
    } else if hud.launch_active {
        badges.push(("LAUNCH".to_owned(), [1.0, 0.30, 0.22, 0.95]));
    }
    if hud.jake_active {
        badges.push(("JAKE".to_owned(), [1.0, 0.78, 0.22, 0.95]));
    }
    // The gear-only layout is the least information: no driving-aid flags.
    if hud.soft_throttle && !minimal {
        badges.push(("SOFT".to_owned(), [0.55, 0.82, 1.0, 0.90]));
    }
    if phys.abs && !minimal {
        badges.push(("ABS".to_owned(), [1.0, 0.82, 0.20, 0.95]));
    }
    if phys.tcs && !minimal {
        badges.push(("TCS".to_owned(), [1.0, 0.62, 0.18, 0.95]));
    }
    if phys.esp && !minimal {
        badges.push(("ESP".to_owned(), [1.0, 0.42, 0.20, 0.95]));
    }
    if phys.lsd && !minimal {
        badges.push(("LSD".to_owned(), [0.45, 0.92, 0.68, 0.92]));
    }
    if phys.awd && !minimal {
        badges.push(("AWD".to_owned(), [0.40, 0.80, 1.0, 0.92]));
    }
    if sig_r {
        let a = if blink { 0.95 } else { 0.25 };
        badges.push((">".to_owned(), [0.22, 0.96, 0.42, a]));
    }

    let s = ui_scale.clamp(0.5, 2.5);
    let (bx, by) = placed_rect(
        ov.width, ov.height, box_w, box_h, ui_scale, pos_x, pos_y, dodge,
    );
    if badges.is_empty() {
        return by;
    }

    let ts = crate::overlay_menu::text_unit_scale(ov, s);
    let pill_h = 22.0 * s;
    let gap = 6.0 * s;
    let pad_x = 8.0 * s;
    let font = 0.95 * ts;
    let mut widths = Vec::with_capacity(badges.len());
    let mut total_w = 0.0f32;
    for (i, (txt, _)) in badges.iter().enumerate() {
        let mut tw = 0.0f32;
        let mut th = 0.0f32;
        unsafe { (ov.measure)(ov.ctx, Utf8::new(txt), font, &mut tw, &mut th) };
        let w = (tw + pad_x * 2.0).max(24.0 * s);
        widths.push(w);
        total_w += w;
        if i > 0 {
            total_w += gap;
        }
    }

    let mut x =
        (bx + (box_w - total_w) * 0.5).clamp(8.0 * s, (ov.width - total_w - 8.0 * s).max(8.0 * s));
    let y = (by - pill_h - 6.0 * s).max(8.0 * s);
    let alpha = opacity.clamp(0.0, 1.0);

    for ((txt, col), w) in badges.into_iter().zip(widths) {
        unsafe {
            (ov.rect)(
                ov.ctx,
                x,
                y,
                w,
                pill_h,
                0.05,
                0.07,
                0.10,
                0.78 * alpha,
                5.0 * s,
            );
            (ov.outline)(
                ov.ctx,
                x,
                y,
                w,
                pill_h,
                col[0],
                col[1],
                col[2],
                col[3] * alpha,
                5.0 * s,
                1.2 * s,
            );
        }
        draw_text(
            ov,
            x + w * 0.5,
            y + pill_h * 0.5,
            &txt,
            font,
            [col[0], col[1], col[2], col[3] * alpha],
            1,
        );
        x += w + gap;
    }
    y
}

/// Turn-by-turn GPS navigation pill drawn above the speedometer / indicator strip.
#[allow(clippy::too_many_arguments)]
fn draw_gps_strip(
    ov: &Overlay,
    gps: &GpsDirections,
    units: DisplayUnits,
    ui_scale: f32,
    opacity: f32,
    pos_x: f32,
    pos_y: f32,
    box_w: f32,
    box_h: f32,
    dodge: (f32, f32),
    above_y: f32,
) {
    let dist_unit = match units {
        DisplayUnits::Kmh => DistUnit::Metric,
        DisplayUnits::Knots => DistUnit::Nautical,
        DisplayUnits::Mph | DisplayUnits::Off => DistUnit::Imperial,
    };
    let left_txt = format_distance(gps.left_m, dist_unit);
    let (primary, secondary) = match gps.next_turn {
        Some((_, turn_m)) => (format_distance(turn_m, dist_unit), Some(left_txt)),
        None => (left_txt, None),
    };

    let s = ui_scale.clamp(0.5, 2.5);
    let ts = crate::overlay_menu::text_unit_scale(ov, s);
    let font_big = 1.15 * ts;
    let font_small = 0.92 * ts;
    let mut pw = 0.0f32;
    let mut ph = 0.0f32;
    unsafe { (ov.measure)(ov.ctx, Utf8::new(&primary), font_big, &mut pw, &mut ph) };
    let mut sw = 0.0f32;
    let mut sh = 0.0f32;
    if let Some(ref sec) = secondary {
        unsafe { (ov.measure)(ov.ctx, Utf8::new(sec), font_small, &mut sw, &mut sh) };
    }

    let icon_w = 24.0 * s;
    let pad_x = 10.0 * s;
    let gap = 8.0 * s;
    let pill_h = 30.0 * s;
    let total_w = (pad_x
        + icon_w
        + gap
        + pw
        + if secondary.is_some() {
            gap * 1.4 + sw
        } else {
            0.0
        }
        + pad_x)
        .max(116.0 * s);

    let (bx, _) = placed_rect(
        ov.width, ov.height, box_w, box_h, ui_scale, pos_x, pos_y, dodge,
    );
    let x =
        (bx + (box_w - total_w) * 0.5).clamp(8.0 * s, (ov.width - total_w - 8.0 * s).max(8.0 * s));
    let y = (above_y - pill_h - 6.0 * s).max(8.0 * s);
    let alpha = opacity.clamp(0.0, 1.0);
    let c = gps.color;

    unsafe {
        (ov.rect)(
            ov.ctx,
            x,
            y,
            total_w,
            pill_h,
            0.05,
            0.07,
            0.10,
            0.82 * alpha,
            7.0 * s,
        );
        (ov.outline)(
            ov.ctx,
            x,
            y,
            total_w,
            pill_h,
            c[0],
            c[1],
            c[2],
            0.85 * alpha,
            7.0 * s,
            1.3 * s,
        );
    }

    draw_gps_turn_icon(
        ov,
        x + pad_x + icon_w * 0.5,
        y + pill_h * 0.5,
        18.0 * s,
        gps.next_turn.map(|(deg, _)| deg),
        [c[0], c[1], c[2], 0.98 * alpha],
    );

    let text_x = x + pad_x + icon_w + gap;
    draw_text(
        ov,
        text_x,
        y + pill_h * 0.5 - ph * 0.5,
        &primary,
        font_big,
        [0.97, 0.98, 1.0, 0.98 * alpha],
        0,
    );
    if let Some(ref sec) = secondary {
        draw_text(
            ov,
            x + total_w - pad_x,
            y + pill_h * 0.5 - sh * 0.5,
            sec,
            font_small,
            [0.72, 0.76, 0.84, 0.90 * alpha],
            2,
        );
    }
}

/// Draws a crisp vector turn arrow (left positive: ±45, ±90, ±135, ±180) or destination flag (`None`).
fn draw_gps_turn_icon(
    ov: &Overlay,
    cx: f32,
    cy: f32,
    size: f32,
    turn_deg: Option<i32>,
    rgba: [f32; 4],
) {
    let r = size * 0.5;
    let thick = (size * 0.14).max(1.8);
    let seg = |x1: f32, y1: f32, x2: f32, y2: f32| unsafe {
        (ov.line)(
            ov.ctx,
            cx + x1 * r,
            cy + y1 * r,
            cx + x2 * r,
            cy + y2 * r,
            rgba[0],
            rgba[1],
            rgba[2],
            rgba[3],
            thick,
        );
    };
    let head = |tx: f32, ty: f32, dx: f32, dy: f32| {
        let len = (dx * dx + dy * dy).sqrt().max(1e-4);
        let (ux, uy) = (dx / len, dy / len);
        let (px, py) = (-uy, ux);
        let wing = 0.44;
        let back = 0.44;
        seg(
            tx,
            ty,
            tx - ux * back + px * wing,
            ty - uy * back + py * wing,
        );
        seg(
            tx,
            ty,
            tx - ux * back - px * wing,
            ty - uy * back - py * wing,
        );
    };

    let Some(deg) = turn_deg else {
        // Destination flag icon.
        seg(-0.45, -0.82, -0.45, 0.85);
        seg(-0.45, -0.78, 0.65, -0.40);
        seg(0.65, -0.40, -0.45, 0.02);
        return;
    };

    // Left turns draw with m = +1, right turns mirror horizontally (m = -1).
    let m = if deg < 0 { -1.0 } else { 1.0 };
    let seg_m = |x1: f32, y1: f32, x2: f32, y2: f32| seg(x1 * m, y1, x2 * m, y2);
    let head_m = |tx: f32, ty: f32, dx: f32, dy: f32| head(tx * m, ty, dx * m, dy);

    match deg.abs() {
        180.. => {
            seg_m(0.45, 0.82, 0.45, -0.45);
            seg_m(0.45, -0.45, -0.45, -0.45);
            seg_m(-0.45, -0.45, -0.45, 0.55);
            head_m(-0.45, 0.62, 0.0, 1.0);
        }
        120..=179 => {
            seg_m(0.45, 0.82, 0.45, -0.55);
            seg_m(0.45, -0.55, -0.55, 0.35);
            head_m(-0.55, 0.35, -1.0, 0.9);
        }
        65..=119 => {
            seg_m(0.42, 0.82, 0.42, -0.25);
            seg_m(0.42, -0.25, -0.68, -0.25);
            head_m(-0.72, -0.25, -1.0, 0.0);
        }
        _ => {
            seg_m(0.25, 0.82, 0.25, 0.05);
            seg_m(0.25, 0.05, -0.55, -0.72);
            head_m(-0.58, -0.75, -0.8, -0.77);
        }
    }
}

fn draw_text(ov: &Overlay, x: f32, y: f32, text: &str, scale: f32, rgba: [f32; 4], align: i32) {
    unsafe {
        (ov.text)(
            ov.ctx,
            x,
            y,
            Utf8::new(text),
            scale,
            rgba[0],
            rgba[1],
            rgba[2],
            rgba[3],
            align,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_dial_canvas(
    ov: &Overlay,
    s: &mut State,
    r: &Reading,
    (display, revs): (DisplayUnits, bool),
    scale: Scale,
    frac: f32,
    ui_scale: f32,
    style: DialStyle,
    dodge: (f32, f32),
    opacity: f32,
) {
    let mut gauges = Vec::with_capacity(2);
    if let Some(nos) = r.nos {
        gauges.push(GaugeLevel {
            kind: GaugeKind::Nos,
            percent: (nos.clamp(0.0, 1.0) * 100.0).round() as u8,
        });
    }
    if let Some(tank) = r.fuel {
        gauges.push(GaugeLevel {
            kind: if tank.electric {
                GaugeKind::Charge
            } else {
                GaugeKind::Fuel
            },
            percent: (tank.level * 100.0).round() as u8,
        });
    }
    let d = Dial {
        scale: dial::Scale {
            top: scale.top,
            step: scale.step,
            per: scale.per,
            red: (scale.red_frac * 1000.0).round().clamp(0.0, 1000.0) as u16,
        },
        needle: (frac * 1000.0).round().clamp(0.0, 1000.0) as u16,
        gear: gear_text(r),
        manual: r.gearbox.map(|g| g.manual),
        speed: (r.speed * display.per_mps()).round().max(0.0) as u32,
        unit: display.label(),
        odometer: s.odometer(display.is_knots()),
        alert: r.gearbox.is_some_and(|g| g.refused),
        gauges,
        colors: s.colors,
        revs,
        speed_scale: {
            let speed = display.speed_scale();
            dial::Scale {
                top: speed.top,
                step: speed.step,
                per: speed.per,
                red: (speed.red_frac * 1000.0).round().clamp(0.0, 1000.0) as u16,
            }
        },
    };
    let k = (ui_scale * 0.90).clamp(0.45, 4.5);
    let k_bits = k.to_bits();

    let needs_render = match s.canvas.as_ref() {
        Some(c) => c.style != style || c.dial != d || c.k_bits != k_bits,
        None => true,
    };

    if needs_render {
        let (rgba, w, h) = s.painter.render(style, &d, k);
        let recreate = s.canvas.as_ref().is_none_or(|c| c.w != w || c.h != h);
        let id = if recreate {
            if let Some(old) = s.canvas.take() {
                unsafe { (ov.canvas_destroy)(ov.ctx, old.id) };
            }
            unsafe { (ov.canvas_create)(ov.ctx, w, h) }
        } else {
            s.canvas.as_ref().map_or(0, |c| c.id)
        };
        if id == 0 {
            return;
        }
        let ok = unsafe { (ov.canvas_update)(ov.ctx, id, rgba.as_ptr(), rgba.len(), w * 4) };
        if ok == 0 {
            unsafe { (ov.canvas_destroy)(ov.ctx, id) };
            s.canvas = None;
            return;
        }
        s.canvas = Some(CanvasCache {
            id,
            w,
            h,
            style,
            dial: d,
            k_bits,
        });
    }

    if let Some(c) = s.canvas.as_ref() {
        let (x, y) = placed_rect(
            ov.width, ov.height, c.w as f32, c.h as f32, ui_scale, s.pos_x, s.pos_y, dodge,
        );
        unsafe {
            (ov.canvas_draw)(
                ov.ctx, c.id, x, y, c.w as f32, c.h as f32, 1.0, 1.0, 1.0, opacity,
            );
        }
        let face_bottom = y + dial::face_bottom(style, k);
        draw_boost_gauge(ov, s, r, k, (x, c.w as f32, face_bottom), opacity);
    }
}

/// The boost gauge beside the dial, on its left (on its right where the left is off screen),
/// its bottom edge level with the dial's. `dial` is the dial canvas's `(x, width, face_bottom)`:
/// where its face ends, in screen pixels.
fn draw_boost_gauge(
    ov: &Overlay,
    s: &mut State,
    r: &Reading,
    k: f32,
    dial: (f32, f32, f32),
    opacity: f32,
) {
    let Some(level) = r.boost.filter(|_| s.boost_enabled) else {
        return;
    };
    let shown = dial::boost::Boost::from_level(level, s.boost_psi);
    let k_bits = k.to_bits();
    let side = dial::boost::side(k);
    let needs_render = match s.boost_canvas.as_ref() {
        Some(c) => c.shown != shown || c.k_bits != k_bits || c.side != side,
        None => true,
    };
    if needs_render {
        let mut pixels = std::mem::take(&mut s.boost_pixels);
        dial::boost::render(&mut pixels, shown, k);
        let recreate = s.boost_canvas.as_ref().is_none_or(|c| c.side != side);
        let id = if recreate {
            if let Some(old) = s.boost_canvas.take() {
                unsafe { (ov.canvas_destroy)(ov.ctx, old.id) };
            }
            unsafe { (ov.canvas_create)(ov.ctx, side, side) }
        } else {
            s.boost_canvas.as_ref().map_or(0, |c| c.id)
        };
        let ok = id != 0
            && unsafe { (ov.canvas_update)(ov.ctx, id, pixels.as_ptr(), pixels.len(), side * 4) }
                != 0;
        s.boost_pixels = pixels;
        if !ok {
            if id != 0 {
                unsafe { (ov.canvas_destroy)(ov.ctx, id) };
            }
            s.boost_canvas = None;
            return;
        }
        s.boost_canvas = Some(BoostCache {
            id,
            side,
            shown,
            k_bits,
        });
    }
    let Some(c) = s.boost_canvas.as_ref() else {
        return;
    };
    let w = side as f32;
    let left = dial.0 - w;
    let x = if left >= 0.0 { left } else { dial.0 + dial.1 };
    let y = dial.2 - dial::boost::face_bottom(k);
    unsafe {
        (ov.canvas_draw)(ov.ctx, c.id, x, y, w, w, 1.0, 1.0, 1.0, opacity);
    }
}

fn rgb_f(c: Option<[u8; 3]>, fallback: [f32; 4]) -> [f32; 4] {
    match c {
        Some([r, g, b]) => [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            fallback[3],
        ],
        None => fallback,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_gear_only(
    ov: &Overlay,
    r: &Reading,
    colors: DialColors,
    s: f32,
    opacity: f32,
    pos_x: f32,
    pos_y: f32,
    dodge: (f32, f32),
) {
    let w = 78.0 * s;
    let h = 76.0 * s;
    let (x, y) = placed_rect(ov.width, ov.height, w, h, s, pos_x, pos_y, dodge);
    let a = opacity.clamp(0.0, 1.0);
    let fade = |col: [f32; 4]| [col[0], col[1], col[2], col[3] * a];
    let ts = crate::overlay_menu::text_unit_scale(ov, s);
    let alert = r.gearbox.is_some_and(|g| g.refused || g.stalled);

    let border = if alert {
        [0.95, 0.30, 0.25, 0.90]
    } else {
        [0.35, 0.42, 0.52, 0.72]
    };
    unsafe {
        (ov.rect)(ov.ctx, x, y, w, h, 0.05, 0.06, 0.08, 0.84 * a, 10.0 * s);
        (ov.outline)(
            ov.ctx,
            x,
            y,
            w,
            h,
            border[0],
            border[1],
            border[2],
            border[3] * a,
            10.0 * s,
            1.6 * s,
        );
    }

    let g_col = if alert {
        [0.95, 0.32, 0.28, 1.0]
    } else {
        rgb_f(colors.gear, [0.96, 0.98, 1.0, 1.0])
    };
    draw_text(
        ov,
        x + w * 0.5,
        y + 8.0 * s,
        &gear_text(r),
        2.15 * ts,
        fade(g_col),
        1,
    );

    let tag = match r.gearbox {
        Some(g) if g.stalled => "STALL",
        Some(g) if g.manual => "MAN",
        Some(_) => "AUTO",
        None => "",
    };
    if !tag.is_empty() {
        let tag_col = if r.gearbox.is_some_and(|g| g.stalled) {
            [0.96, 0.32, 0.26, 0.98]
        } else if r.gearbox.is_some_and(|g| g.manual) {
            [1.0, 0.68, 0.26, 0.95]
        } else {
            [0.62, 0.72, 0.84, 0.88]
        };
        draw_text(
            ov,
            x + w * 0.5,
            y + 47.0 * s,
            tag,
            0.72 * ts,
            fade(tag_col),
            1,
        );
    }

    // Thin RPM strip at the bottom of the gear badge.
    let pad = 8.0 * s;
    let bar_x = x + pad;
    let bar_w = w - pad * 2.0;
    let bar_y = y + h - 10.0 * s;
    let bar_h = 4.5 * s;
    let share = match r.gearbox {
        Some(g) if g.redline_rpm > 0 => (g.rpm as f32 / g.redline_rpm as f32).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let bar_col = if share >= 0.92 {
        rgb_f(colors.redline, [0.94, 0.30, 0.26, 0.98])
    } else if share >= 0.78 {
        rgb_f(colors.mid, [1.0, 0.77, 0.36, 0.95])
    } else {
        rgb_f(colors.low, [0.36, 0.87, 0.51, 0.95])
    };
    unsafe {
        (ov.rect)(
            ov.ctx,
            bar_x,
            bar_y,
            bar_w,
            bar_h,
            0.16,
            0.19,
            0.24,
            0.85 * a,
            2.0 * s,
        );
        if share > 0.01 {
            (ov.rect)(
                ov.ctx,
                bar_x,
                bar_y,
                bar_w * share,
                bar_h,
                bar_col[0],
                bar_col[1],
                bar_col[2],
                bar_col[3] * a,
                2.0 * s,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_man6(
    ov: &Overlay,
    r: &Reading,
    units: DisplayUnits,
    odometer: Option<OdoStrip>,
    colors: DialColors,
    s: f32,
    opacity: f32,
    pos_x: f32,
    pos_y: f32,
    dodge: (f32, f32),
) {
    let w = 186.0 * s;
    let extra_rows = usize::from(r.nos.is_some()) + usize::from(r.fuel.is_some());
    let odo_h = if odometer.is_some() { 22.0 } else { 0.0 };
    let h = (84.0 + odo_h + extra_rows as f32 * 26.0) * s;
    let (x, y) = placed_rect(ov.width, ov.height, w, h, s, pos_x, pos_y, dodge);
    let pad = 10.0 * s;
    let a = opacity.clamp(0.0, 1.0);
    let fade = |col: [f32; 4]| [col[0], col[1], col[2], col[3] * a];
    let ts = crate::overlay_menu::text_unit_scale(ov, s);

    unsafe {
        (ov.rect)(ov.ctx, x, y, w, h, 0.05, 0.06, 0.08, 0.82 * a, 8.0 * s);
        (ov.outline)(
            ov.ctx,
            x,
            y,
            w,
            h,
            0.35,
            0.40,
            0.48,
            0.65 * a,
            8.0 * s,
            1.5 * s,
        );
    }

    let alert = r.gearbox.is_some_and(|g| g.refused || g.stalled);
    let g_col = if alert {
        [0.95, 0.32, 0.28, 1.0]
    } else {
        rgb_f(colors.gear, [0.96, 0.98, 1.0, 1.0])
    };
    draw_text(
        ov,
        x + pad,
        y + 8.0 * s,
        &gear_text(r),
        1.35 * ts,
        fade(g_col),
        0,
    );
    if let Some(g) = r.gearbox {
        let mode = if g.stalled {
            "STALLED"
        } else if g.manual {
            "MANUAL"
        } else {
            "AUTO"
        };
        let m_col = if alert {
            [0.95, 0.32, 0.28, 1.0]
        } else {
            [1.0, 0.62, 0.26, 0.95]
        };
        draw_text(
            ov,
            x + 42.0 * s,
            y + 11.0 * s,
            mode,
            0.82 * ts,
            fade(m_col),
            0,
        );
        let rpm_s = format!("{:>4}", (g.rpm + 5) / 10 * 10);
        draw_text(
            ov,
            x + w - pad,
            y + 11.0 * s,
            &rpm_s,
            0.85 * ts,
            fade([0.85, 0.90, 0.96, 0.95]),
            2,
        );
    }

    let spd = (r.speed * units.per_mps()).round() as u32;
    draw_text(
        ov,
        x + pad,
        y + 36.0 * s,
        &format!("{spd:>3}"),
        1.40 * ts,
        fade([0.96, 0.98, 1.0, 1.0]),
        0,
    );
    draw_text(
        ov,
        x + 74.0 * s,
        y + 44.0 * s,
        units.label(),
        0.85 * ts,
        fade(rgb_f(colors.low, [0.36, 0.88, 0.52, 0.95])),
        0,
    );

    // Segmented rev bar (low -> mid -> redline).
    let bar_x = x + pad;
    let bar_w = w - pad * 2.0;
    let mut bar_y = y + 66.0 * s;
    let bar_h = 8.0 * s;
    let share = match r.gearbox {
        Some(g) if g.redline_rpm > 0 => (g.rpm as f32 / g.redline_rpm as f32).clamp(0.0, 1.0),
        _ => (r.speed * units.per_mps() / f32::from(units.speed_scale().top)).clamp(0.0, 1.0),
    };
    let low_c = rgb_f(colors.low, [0.36, 0.87, 0.51, 0.95]);
    let mid_c = rgb_f(colors.mid, [1.0, 0.77, 0.36, 0.95]);
    let red_c = rgb_f(colors.redline, [0.92, 0.33, 0.28, 0.98]);
    unsafe {
        (ov.rect)(
            ov.ctx,
            bar_x,
            bar_y,
            bar_w,
            bar_h,
            0.16,
            0.19,
            0.24,
            0.85 * a,
            3.0 * s,
        );
    }
    let g_part = share.min(0.8);
    if g_part > 0.001 {
        unsafe {
            (ov.rect)(
                ov.ctx,
                bar_x,
                bar_y,
                bar_w * g_part,
                bar_h,
                low_c[0],
                low_c[1],
                low_c[2],
                low_c[3] * a,
                2.0 * s,
            );
        }
    }
    if share > 0.8 {
        let y_part = share.min(0.92) - 0.8;
        unsafe {
            (ov.rect)(
                ov.ctx,
                bar_x + bar_w * 0.8,
                bar_y,
                bar_w * y_part,
                bar_h,
                mid_c[0],
                mid_c[1],
                mid_c[2],
                mid_c[3] * a,
                2.0 * s,
            );
        }
    }
    if share > 0.92 {
        let r_part = share - 0.92;
        unsafe {
            (ov.rect)(
                ov.ctx,
                bar_x + bar_w * 0.92,
                bar_y,
                bar_w * r_part,
                bar_h,
                red_c[0],
                red_c[1],
                red_c[2],
                red_c[3] * a,
                2.0 * s,
            );
        }
    }

    if let Some(strip) = odometer {
        bar_y += 14.0 * s;
        let col = fade([0.69, 0.72, 0.78, 0.95]);
        draw_text(ov, bar_x, bar_y, "ODO", 0.72 * ts, col, 0);
        let (sw, sh) = (strip.w as f32, strip.h as f32);
        let (sx, sy) = ((bar_x + bar_w - sw).round(), (bar_y - 1.5 * s).round());
        unsafe { (ov.canvas_draw)(ov.ctx, strip.id, sx, sy, sw, sh, 1.0, 1.0, 1.0, a) };
        bar_y += 6.0 * s;
    }

    let mut draw_bar = |label: &str, lvl: f32, col: [f32; 4]| {
        bar_y += 14.0 * s;
        draw_text(ov, bar_x, bar_y, label, 0.72 * ts, fade(col), 0);
        let pct = format!("{}%", (lvl * 100.0).round() as u32);
        draw_text(
            ov,
            bar_x + bar_w,
            bar_y,
            &pct,
            0.72 * ts,
            fade([0.94, 0.96, 0.98, 0.95]),
            2,
        );
        bar_y += 14.0 * s;
        unsafe {
            (ov.rect)(
                ov.ctx,
                bar_x,
                bar_y,
                bar_w,
                6.0 * s,
                0.16,
                0.19,
                0.24,
                0.85 * a,
                2.0 * s,
            );
            if lvl > 0.005 {
                (ov.rect)(
                    ov.ctx,
                    bar_x,
                    bar_y,
                    bar_w * lvl.clamp(0.0, 1.0),
                    6.0 * s,
                    col[0],
                    col[1],
                    col[2],
                    col[3] * a,
                    2.0 * s,
                );
            }
        }
    };
    if let Some(nos) = r.nos {
        draw_bar("NOS", nos, rgb_f(colors.nos, [0.47, 0.75, 1.0, 0.95]));
    }
    if let Some(tank) = r.fuel {
        let def = if tank.electric {
            [0.36, 0.87, 0.51, 0.95]
        } else {
            [1.0, 0.77, 0.36, 0.95]
        };
        draw_bar(
            if tank.electric { "CHARGE" } else { "FUEL" },
            tank.level,
            rgb_f(colors.fuel, def),
        );
    }
}

fn ease_needle(current: f32, target: f32, dt_secs: f32) -> f32 {
    let diff = target - current;
    if diff.abs() <= 0.25 {
        return target;
    }
    if dt_secs <= 0.0 {
        return current;
    }
    let steps = (dt_secs * 60.0).clamp(0.0, 4.0);
    let alpha = 1.0 - (1.0 - NEEDLE_EASE).powf(steps);
    let next = current + diff * alpha;
    if (target - next).abs() <= 0.25 {
        target
    } else {
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bikes_boats_and_aircraft_have_a_layout_kind_of_their_own() {
        use crate::drivecam::VehicleClass as C;
        for (class, kind) in [
            (C::Motorbike, LayoutKind::Bike),
            (C::Watercraft, LayoutKind::Boat),
            (C::Plane, LayoutKind::Air),
            (C::Helicopter, LayoutKind::Air),
            (C::Car, LayoutKind::Other),
            (C::Quad, LayoutKind::Other),
            (C::Bicycle, LayoutKind::Other),
        ] {
            assert!(LayoutKind::of(class) == kind);
            assert!(LayoutKind::from_code(kind as u8) == kind);
        }
    }

    #[test]
    fn ease_needle_is_frame_rate_independent_and_snaps_when_converged() {
        // One 60 Hz step matches the original NEEDLE_EASE factor.
        let one_60 = ease_needle(0.0, 1000.0, 1.0 / 60.0);
        assert!((one_60 - 350.0).abs() < 1e-2);
        // Four 240 Hz steps (e.g. 4x frame gen) match one 60 Hz step.
        let mut four_240 = 0.0;
        for _ in 0..4 {
            four_240 = ease_needle(four_240, 1000.0, 1.0 / 240.0);
        }
        assert!((four_240 - one_60).abs() < 1e-2);
        // Zero-dt burst present leaves needle untouched; tiny residual snaps cleanly.
        assert_eq!(ease_needle(500.0, 1000.0, 0.0), 500.0);
        assert_eq!(ease_needle(999.8, 1000.0, 1.0 / 240.0), 1000.0);
    }

    #[test]
    fn position_rect_maps_percentage_across_screen() {
        // 1920x1080, 300x300 dial, ui_scale=1.0 -> margin=20, span_x=1580, span_y=740
        assert_eq!(
            position_rect(1920.0, 1080.0, 300.0, 300.0, 1.0, 0.0, 0.0),
            (20.0, 20.0)
        );
        assert_eq!(
            position_rect(1920.0, 1080.0, 300.0, 300.0, 1.0, 100.0, 100.0),
            (1600.0, 760.0)
        );
        assert_eq!(
            position_rect(1920.0, 1080.0, 300.0, 300.0, 1.0, 50.0, 50.0),
            (810.0, 390.0)
        );
        // Default (98, 84) lifts cleanly above the bottom-right corner prompts.
        let (dx, dy) = position_rect(1920.0, 1080.0, 300.0, 300.0, 1.0, 98.0, 84.0);
        assert!(dx < 1600.0 && dx > 1550.0);
        assert!(dy < 660.0 && dy > 620.0);
    }

    #[test]
    fn boat_knots_override_applies_only_on_watercraft_when_enabled() {
        assert_eq!(
            DisplayUnits::resolve(SpeedoUnits::Mph, true, true),
            DisplayUnits::Knots
        );
        assert_eq!(
            DisplayUnits::resolve(SpeedoUnits::Kmh, true, true),
            DisplayUnits::Knots
        );
        assert_eq!(
            DisplayUnits::resolve(SpeedoUnits::Mph, true, false),
            DisplayUnits::Mph
        );
        assert_eq!(
            DisplayUnits::resolve(SpeedoUnits::Kmh, false, true),
            DisplayUnits::Kmh
        );
        assert_eq!(
            DisplayUnits::resolve(SpeedoUnits::Off, true, true),
            DisplayUnits::Off
        );
        assert_eq!(DisplayUnits::Knots.label(), "KTS");
        assert!((18.52 * DisplayUnits::Knots.per_mps() - 36.0).abs() < 1e-3);
        let scale = DisplayUnits::Knots.speed_scale();
        assert_eq!((scale.top, scale.step), (100, 10));
    }
}
