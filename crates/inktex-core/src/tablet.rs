//! Pen capture: while the pad is open it can read a drawing tablet's pen
//! itself and take it from the desktop, so the whole tablet maps onto the
//! canvas, not the strip of it that the pad covers on the screen. The pad
//! opens the devices; this module decides which (`capturable`), turns
//! their raw events into pen events (`PenReader`) and maps the tablet onto
//! the canvas (`Mapping`).
//!
//! Events are the kernel's evdev events (type, code, value), as read from
//! `/dev/input/event*`.

/// evdev event types and codes this module reads.
pub mod codes {
    pub const EV_SYN: u16 = 0x00;
    pub const EV_KEY: u16 = 0x01;
    pub const EV_ABS: u16 = 0x03;
    pub const SYN_REPORT: u16 = 0x00;
    pub const ABS_X: u16 = 0x00;
    pub const ABS_Y: u16 = 0x01;
    pub const ABS_PRESSURE: u16 = 0x18;
    pub const BTN_TOOL_PEN: u16 = 0x140;
    pub const BTN_TOOL_RUBBER: u16 = 0x141;
    pub const BTN_TOUCH: u16 = 0x14a;
    pub const BTN_STYLUS: u16 = 0x14b;
    pub const BTN_STYLUS2: u16 = 0x14c;
}
use codes::*;

/// One axis as the device reports it: its range, and units per millimetre
/// (0 when unknown).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axis {
    pub min: i32,
    pub max: i32,
    pub resolution: i32,
}

impl Axis {
    fn span(self) -> f64 {
        f64::from(self.max - self.min).max(1.0)
    }

    /// `value` as 0..=1 of the range.
    fn normalized(self, value: i32) -> f64 {
        (f64::from(value - self.min) / self.span()).clamp(0.0, 1.0)
    }

    /// The range in millimetres, or in units when the resolution is unknown.
    fn length(self) -> f64 {
        if self.resolution > 0 {
            self.span() / f64::from(self.resolution)
        } else {
            self.span()
        }
    }
}

/// A pen device's axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PenAxes {
    pub x: Axis,
    pub y: Axis,
    pub pressure: Option<Axis>,
}

/// What a pen did, in tablet coordinates (0..=1 across each axis).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PenEvent {
    /// Over the tablet, not touching it. `eraser`: what touching now
    /// would draw with, as `Down` says; reported again when a side button
    /// is pressed or let go, so the pad can show it before the touch.
    Hover {
        x: f64,
        y: f64,
        eraser: Option<bool>,
    },
    /// Touched down. `eraser`: drawn with the eraser end (`Some(true)`) or
    /// with a side button held (`Some(false)`).
    Down {
        x: f64,
        y: f64,
        pressure: f64,
        t_ms: f64,
        eraser: Option<bool>,
    },
    Move {
        x: f64,
        y: f64,
        pressure: f64,
        t_ms: f64,
    },
    Up,
    /// Out of the tablet's range.
    Leave,
}

/// Turns one pen device's raw events into [`PenEvent`]s, one report
/// (`SYN_REPORT`) at a time.
#[derive(Clone, Debug)]
pub struct PenReader {
    axes: PenAxes,
    x: i32,
    y: i32,
    pressure: i32,
    near: bool,
    rubber: bool,
    touching: bool,
    buttons: u8,
    /// What the last report left: near and touching.
    was_near: bool,
    was_touching: bool,
    moved: bool,
    /// A side button or the tool changed since the last report.
    tool_changed: bool,
    /// How hard (0..1 of the pressure range) the pen presses before it
    /// draws; 0: when the tablet says it touches.
    threshold: f64,
}

/// Let up to this part of the threshold before a stroke ends: a pressure
/// wavering around the threshold does not break the stroke.
const RELEASE: f64 = 0.6;

impl PenReader {
    pub fn new(axes: PenAxes) -> PenReader {
        PenReader {
            axes,
            x: axes.x.min,
            y: axes.y.min,
            pressure: 0,
            near: false,
            rubber: false,
            touching: false,
            buttons: 0,
            was_near: false,
            was_touching: false,
            moved: false,
            tool_changed: false,
            threshold: 0.0,
        }
    }

    /// How hard the pen must press to draw, as 0..1 of its pressure range
    /// (the `press_threshold` setting); 0, or a pen without pressure,
    /// draws when the tablet says it touches.
    pub fn set_threshold(&mut self, threshold: f64) {
        self.threshold = threshold.clamp(0.0, 1.0);
    }

    /// Feeds one event; a report gives the pen's event, if any.
    pub fn feed(&mut self, kind: u16, code: u16, value: i32, t_ms: f64) -> Option<PenEvent> {
        match (kind, code) {
            (EV_ABS, ABS_X) => (self.x, self.moved) = (value, true),
            (EV_ABS, ABS_Y) => (self.y, self.moved) = (value, true),
            (EV_ABS, ABS_PRESSURE) => (self.pressure, self.moved) = (value, true),
            (EV_KEY, BTN_TOOL_PEN) => self.near = value != 0,
            (EV_KEY, BTN_TOOL_RUBBER) => {
                self.rubber = value != 0;
                self.near = value != 0;
                self.tool_changed = true;
            }
            (EV_KEY, BTN_TOUCH) => self.touching = value != 0,
            (EV_KEY, BTN_STYLUS) => self.set_button(0, value != 0),
            (EV_KEY, BTN_STYLUS2) => self.set_button(1, value != 0),
            (EV_SYN, SYN_REPORT) => return self.report(t_ms),
            _ => {}
        }
        None
    }

    fn set_button(&mut self, bit: u8, down: bool) {
        self.tool_changed = true;
        if down {
            self.buttons |= 1 << bit;
        } else {
            self.buttons &= !(1 << bit);
        }
    }

    fn report(&mut self, t_ms: f64) -> Option<PenEvent> {
        let pressure = self
            .axes
            .pressure
            .map_or(crate::ink::Point::NO_PRESSURE, |a| {
                a.normalized(self.pressure)
            });
        // Pressed hard enough: to start a stroke, the threshold; to go on,
        // a little less.
        let pressed = self.axes.pressure.is_none()
            || self.threshold <= 0.0
            || pressure
                >= if self.was_touching {
                    self.threshold * RELEASE
                } else {
                    self.threshold
                };
        // Touching implies near, whatever the tool bits said.
        let touching =
            self.touching && pressed && (self.near || self.was_near || self.was_touching);
        let (x, y) = (
            self.axes.x.normalized(self.x),
            self.axes.y.normalized(self.y),
        );
        let moved = std::mem::take(&mut self.moved);
        let tool_changed = std::mem::take(&mut self.tool_changed);
        let eraser = if self.rubber {
            Some(true)
        } else if self.buttons != 0 {
            Some(false)
        } else {
            None
        };
        let event = match (self.was_touching, touching) {
            (false, true) => Some(PenEvent::Down {
                x,
                y,
                pressure,
                t_ms,
                eraser,
            }),
            (true, true) => moved.then_some(PenEvent::Move {
                x,
                y,
                pressure,
                t_ms,
            }),
            (true, false) => Some(PenEvent::Up),
            (false, false) if self.near => {
                (moved || tool_changed).then_some(PenEvent::Hover { x, y, eraser })
            }
            (false, false) => self.was_near.then_some(PenEvent::Leave),
        };
        self.was_touching = touching;
        self.was_near = self.near || touching;
        event
    }
}

/// The tablet mapped onto the canvas without distorting the writing: the
/// largest band of the tablet with the canvas's shape, centred, maps onto
/// the whole canvas. A wide canvas uses the tablet's whole width and a
/// strip of its height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mapping {
    /// The band, in 0..=1 of the tablet: left, top, width, height.
    band: (f64, f64, f64, f64),
    canvas: (f64, f64),
}

impl Mapping {
    pub fn new(axes: &PenAxes, canvas: (f64, f64)) -> Mapping {
        let (tw, th) = (axes.x.length(), axes.y.length());
        let (cw, ch) = (canvas.0.max(1.0), canvas.1.max(1.0));
        let band = if cw / ch >= tw / th {
            let h = (tw * ch / cw) / th;
            (0.0, (1.0 - h) / 2.0, 1.0, h)
        } else {
            let w = (th * cw / ch) / tw;
            ((1.0 - w) / 2.0, 0.0, w, 1.0)
        };
        Mapping { band, canvas }
    }

    /// Where tablet point `(x, y)` (0..=1) is on the canvas; a point off
    /// the band is clamped to the canvas's edge.
    pub fn canvas_point(&self, x: f64, y: f64) -> (f64, f64) {
        let (l, t, w, h) = self.band;
        (
            ((x - l) / w).clamp(0.0, 1.0) * self.canvas.0,
            ((y - t) / h).clamp(0.0, 1.0) * self.canvas.1,
        )
    }

    /// Whether `(x, y)` is on the band (a hover off it shows no pen).
    pub fn on_canvas(&self, x: f64, y: f64) -> bool {
        let (l, t, w, h) = self.band;
        (l..=l + w).contains(&x) && (t..=t + h).contains(&y)
    }
}

/// An input device, as the pad sees it before opening it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub vendor: u16,
    pub product: u16,
    /// It has a pen: absolute x and y, and a pen tool.
    pub pen: bool,
    /// A screen tablet (the pen points where it touches): never captured.
    pub direct: bool,
}

/// `INPUT_PROP_DIRECT`: the device's surface is a screen.
const INPUT_PROP_DIRECT: u16 = 0x01;

/// Whether bit `bit` is set in a kernel bitmap as sysfs writes it: hex
/// words of 64 bits, the most significant first (`1c01 0 0 0 0 0`).
pub fn has_bit(bitmap: &str, bit: u16) -> bool {
    let words: Vec<&str> = bitmap.split_whitespace().collect();
    let index = usize::from(bit / 64);
    let Some(word) = words.len().checked_sub(index + 1).map(|i| words[i]) else {
        return false;
    };
    u64::from_str_radix(word, 16).is_ok_and(|w| w >> (bit % 64) & 1 == 1)
}

impl Device {
    /// A device from what sysfs says of it (`/sys/class/input/eventN/device`):
    /// `name`, `id/vendor` and `id/product` (hex), and the bitmaps in
    /// `capabilities/abs`, `capabilities/key` and `properties`.
    pub fn from_sysfs(
        name: &str,
        vendor: &str,
        product: &str,
        abs: &str,
        key: &str,
        properties: &str,
    ) -> Device {
        let hex = |s: &str| u16::from_str_radix(s.trim(), 16).unwrap_or(0);
        Device {
            name: name.trim().to_owned(),
            vendor: hex(vendor),
            product: hex(product),
            pen: has_bit(abs, ABS_X) && has_bit(abs, ABS_Y) && has_bit(key, BTN_TOOL_PEN),
            direct: has_bit(properties, INPUT_PROP_DIRECT),
        }
    }

    /// The tablet it belongs to, as the settings name it: `256c:0064`.
    pub fn tablet(&self) -> String {
        format!("{:04x}:{:04x}", self.vendor, self.product)
    }
}

/// Whether to capture `device`: a pen of an external tablet, of the
/// chosen tablet (`256c:0064`), or of any when none is chosen. Every pen
/// device of the tablet is captured: some tablets report the pen through
/// more than one.
pub fn capturable(device: &Device, chosen: &str) -> bool {
    device.pen
        && !device.direct
        && (chosen.is_empty() || device.tablet().eq_ignore_ascii_case(chosen.trim()))
}

/// What opening one pen device gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    Captured,
    /// No permission to read it.
    NoAccess,
    /// Another program holds it.
    Busy,
    /// Anything else: the device went away while being opened, or has no
    /// position.
    Failed,
}

/// Where pen capture is, as the pad tells the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureState {
    /// The pen is the pad's.
    Captured,
    /// No tablet to capture: the pen, if any, is the desktop's.
    NoTablet,
    NoAccess,
    Busy,
    /// The captured tablet went away; it is taken again when it is back.
    Unplugged,
}

impl CaptureState {
    /// The state after opening the chosen tablet's pen devices (`opened`,
    /// one each; none when none was found), given the state before. Any
    /// pen captured is enough; otherwise the reason that most needs the
    /// user's attention.
    pub fn after(opened: &[Opened], before: Option<CaptureState>) -> CaptureState {
        let any = |o: Opened| opened.contains(&o);
        if any(Opened::Captured) {
            CaptureState::Captured
        } else if any(Opened::NoAccess) {
            CaptureState::NoAccess
        } else if any(Opened::Busy) {
            CaptureState::Busy
        } else if matches!(
            before,
            Some(CaptureState::Captured | CaptureState::Unplugged)
        ) {
            CaptureState::Unplugged
        } else {
            CaptureState::NoTablet
        }
    }

    /// What the pad says about it, in its status line while empty; nothing
    /// while the pen is captured. Each says what the pen does meanwhile.
    pub fn notice(self) -> Option<&'static str> {
        match self {
            CaptureState::Captured => None,
            CaptureState::NoTablet => Some("No tablet to capture: the pen works as usual"),
            CaptureState::NoAccess => Some(
                "Pen not captured: no access to the tablet (see inktex-pad(1)); \
                 the pen works as usual",
            ),
            CaptureState::Busy => {
                Some("Pen not captured: another program holds it; the pen works as usual")
            }
            CaptureState::Unplugged => Some("Tablet unplugged: it is captured again when back"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            CaptureState::Captured => "captured",
            CaptureState::NoTablet => "no tablet",
            CaptureState::NoAccess => "no access",
            CaptureState::Busy => "busy",
            CaptureState::Unplugged => "unplugged",
        }
    }
}

/// The tablets to offer for capture, from the input devices: their id
/// (`256c:0064`) and name, once each, in the order found. The name is the
/// pen device's, without a trailing `Pen` or `Stylus`.
pub fn tablets(devices: &[Device]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for d in devices.iter().filter(|d| capturable(d, "")) {
        let id = d.tablet();
        let name = d.name.trim();
        let name = ["Pen", "Stylus"]
            .iter()
            .find_map(|s| name.strip_suffix(s).map(str::trim_end))
            .filter(|n| !n.is_empty())
            .unwrap_or(name);
        match out.iter_mut().find(|(i, _)| *i == id) {
            // Of several pen devices, the shortest name is the tablet's.
            Some(entry) if name.len() < entry.1.len() => entry.1 = name.to_owned(),
            Some(_) => {}
            None => out.push((id, name.to_owned())),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Huion H640P: 160 × 100 mm, 200 units per mm.
    const H640P: PenAxes = PenAxes {
        x: Axis {
            min: 0,
            max: 32000,
            resolution: 200,
        },
        y: Axis {
            min: 0,
            max: 20000,
            resolution: 200,
        },
        pressure: Some(Axis {
            min: 0,
            max: 8191,
            resolution: 0,
        }),
    };

    fn report(r: &mut PenReader, events: &[(u16, u16, i32)], t: f64) -> Option<PenEvent> {
        for &(k, c, v) in events {
            assert_eq!(r.feed(k, c, v, t), None);
        }
        r.feed(EV_SYN, SYN_REPORT, 0, t)
    }

    #[test]
    fn a_threshold_needs_a_firmer_touch_and_keeps_a_wavering_one() {
        let mut r = PenReader::new(H640P);
        r.set_threshold(0.3);
        report(
            &mut r,
            &[
                (EV_KEY, BTN_TOOL_PEN, 1),
                (EV_ABS, ABS_X, 16000),
                (EV_ABS, ABS_Y, 5000),
            ],
            0.0,
        );
        // Touching lightly (a tenth of the range): still hovering.
        let light = report(
            &mut r,
            &[(EV_KEY, BTN_TOUCH, 1), (EV_ABS, ABS_PRESSURE, 819)],
            5.0,
        );
        assert!(matches!(light, Some(PenEvent::Hover { .. })), "{light:?}");
        // Pressing past the threshold starts the stroke.
        let firm = report(&mut r, &[(EV_ABS, ABS_PRESSURE, 2900)], 10.0);
        assert!(matches!(firm, Some(PenEvent::Down { .. })), "{firm:?}");
        // Easing a little below it goes on drawing.
        let eased = report(&mut r, &[(EV_ABS, ABS_PRESSURE, 2000)], 15.0);
        assert!(matches!(eased, Some(PenEvent::Move { .. })), "{eased:?}");
        // Well below it, the stroke ends though the pen still touches.
        let lifted = report(&mut r, &[(EV_ABS, ABS_PRESSURE, 800)], 20.0);
        assert_eq!(lifted, Some(PenEvent::Up));
        // No threshold: the tablet's touch draws, however light.
        r.set_threshold(0.0);
        let plain = report(&mut r, &[(EV_ABS, ABS_PRESSURE, 400)], 25.0);
        assert!(matches!(plain, Some(PenEvent::Down { .. })), "{plain:?}");
    }

    #[test]
    fn a_side_button_pressed_while_hovering_is_reported_at_once() {
        let mut r = PenReader::new(H640P);
        report(
            &mut r,
            &[
                (EV_KEY, BTN_TOOL_PEN, 1),
                (EV_ABS, ABS_X, 16000),
                (EV_ABS, ABS_Y, 5000),
            ],
            0.0,
        );
        // No motion, only the button: the pen would now erase.
        let pressed = report(&mut r, &[(EV_KEY, BTN_STYLUS, 1)], 5.0);
        assert_eq!(
            pressed,
            Some(PenEvent::Hover {
                x: 0.5,
                y: 0.25,
                eraser: Some(false)
            })
        );
        let released = report(&mut r, &[(EV_KEY, BTN_STYLUS, 0)], 10.0);
        assert!(matches!(
            released,
            Some(PenEvent::Hover { eraser: None, .. })
        ));
        assert_eq!(report(&mut r, &[], 15.0), None, "nothing changed");
    }

    #[test]
    fn a_stroke_hovers_touches_moves_lifts_and_leaves() {
        let mut r = PenReader::new(H640P);
        let hover = report(
            &mut r,
            &[
                (EV_KEY, BTN_TOOL_PEN, 1),
                (EV_ABS, ABS_X, 16000),
                (EV_ABS, ABS_Y, 5000),
            ],
            0.0,
        );
        assert_eq!(
            hover,
            Some(PenEvent::Hover {
                x: 0.5,
                y: 0.25,
                eraser: None
            })
        );
        let down = report(
            &mut r,
            &[(EV_KEY, BTN_TOUCH, 1), (EV_ABS, ABS_PRESSURE, 8191)],
            5.0,
        );
        assert_eq!(
            down,
            Some(PenEvent::Down {
                x: 0.5,
                y: 0.25,
                pressure: 1.0,
                t_ms: 5.0,
                eraser: None
            })
        );
        let moved = report(&mut r, &[(EV_ABS, ABS_X, 32000)], 10.0);
        assert!(matches!(moved, Some(PenEvent::Move { x, .. }) if x == 1.0));
        // A report with nothing new is nothing.
        assert_eq!(report(&mut r, &[], 12.0), None);
        let up = report(
            &mut r,
            &[(EV_KEY, BTN_TOUCH, 0), (EV_ABS, ABS_PRESSURE, 0)],
            15.0,
        );
        assert_eq!(up, Some(PenEvent::Up));
        let leave = report(&mut r, &[(EV_KEY, BTN_TOOL_PEN, 0)], 20.0);
        assert_eq!(leave, Some(PenEvent::Leave));
        assert_eq!(report(&mut r, &[], 25.0), None);
    }

    #[test]
    fn the_eraser_end_and_a_side_button_erase() {
        let mut r = PenReader::new(H640P);
        let rubber = report(
            &mut r,
            &[(EV_KEY, BTN_TOOL_RUBBER, 1), (EV_KEY, BTN_TOUCH, 1)],
            0.0,
        );
        assert!(matches!(
            rubber,
            Some(PenEvent::Down {
                eraser: Some(true),
                ..
            })
        ));
        report(&mut r, &[(EV_KEY, BTN_TOUCH, 0)], 1.0);
        report(&mut r, &[(EV_KEY, BTN_TOOL_RUBBER, 0)], 2.0);
        let side = report(
            &mut r,
            &[
                (EV_KEY, BTN_TOOL_PEN, 1),
                (EV_KEY, BTN_STYLUS, 1),
                (EV_KEY, BTN_TOUCH, 1),
            ],
            3.0,
        );
        assert!(matches!(
            side,
            Some(PenEvent::Down {
                eraser: Some(false),
                ..
            })
        ));
        report(
            &mut r,
            &[(EV_KEY, BTN_TOUCH, 0), (EV_KEY, BTN_STYLUS, 0)],
            4.0,
        );
        let plain = report(&mut r, &[(EV_KEY, BTN_TOUCH, 1)], 5.0);
        assert!(matches!(plain, Some(PenEvent::Down { eraser: None, .. })));
    }

    #[test]
    fn a_wide_canvas_takes_a_band_of_the_tablet() {
        // 640 × 220 on 160 × 100 mm: the whole width, 55 mm of the height.
        let m = Mapping::new(&H640P, (640.0, 220.0));
        let band_h = 160.0 * 220.0 / 640.0 / 100.0;
        let top = (1.0 - band_h) / 2.0;
        assert_eq!(m.canvas_point(0.0, top), (0.0, 0.0));
        let (x, y) = m.canvas_point(1.0, top + band_h);
        assert!((x - 640.0).abs() < 1e-9 && (y - 220.0).abs() < 1e-9);
        assert_eq!(m.canvas_point(0.5, 0.5), (320.0, 110.0));
        // Off the band: clamped, and not on the canvas.
        assert_eq!(m.canvas_point(0.5, 0.0), (320.0, 0.0));
        assert!(!m.on_canvas(0.5, 0.0) && m.on_canvas(0.5, 0.5));
        // The same millimetre makes the same distance either way.
        let (x1, _) = m.canvas_point(0.0, 0.5);
        let (x2, _) = m.canvas_point(10.0 / 160.0, 0.5);
        let (_, y1) = m.canvas_point(0.5, 0.5);
        let (_, y2) = m.canvas_point(0.5, 0.5 + 10.0 / 100.0);
        assert!(((x2 - x1) - (y2 - y1)).abs() < 1e-9);
    }

    #[test]
    fn a_tall_canvas_takes_a_column_of_the_tablet() {
        let m = Mapping::new(&H640P, (300.0, 400.0));
        let w = 100.0 * 300.0 / 400.0 / 160.0;
        assert_eq!(m.canvas_point((1.0 - w) / 2.0, 0.0), (0.0, 0.0));
        assert_eq!(m.canvas_point(0.5, 1.0), (150.0, 400.0));
    }

    #[test]
    fn reads_devices_from_sysfs() {
        // The H640P's pen, its buttons, and a screen tablet.
        let pen = Device::from_sysfs(
            "HUION Huion Tablet_H640P Pen\n",
            "256c\n",
            "0064\n",
            "d000003\n",
            "1c01 0 0 0 0 0\n",
            "1\n",
        );
        assert!(pen.pen && !pen.direct);
        assert_eq!(
            (pen.name.as_str(), pen.tablet()),
            ("HUION Huion Tablet_H640P Pen", "256c:0064".into())
        );
        let buttons = Device::from_sysfs("Pad", "256c", "0064", "3", "1ff0000 0 0 0 0", "0");
        assert!(!buttons.pen);
        let screen = Device::from_sysfs("Screen", "056a", "5000", "3000003", "1c03 0 0 0 0 0", "2");
        assert!(screen.pen && screen.direct);
        assert!(!has_bit("", 3) && !has_bit("zz", 0) && has_bit("8000000000000000 0", 127));
    }

    #[test]
    fn capture_state_says_why_the_pen_was_not_taken() {
        use CaptureState as S;
        use Opened as O;
        // The H640P has two pen devices: one captured is enough.
        assert_eq!(S::after(&[O::NoAccess, O::Captured], None), S::Captured);
        assert_eq!(S::after(&[O::Busy, O::NoAccess], None), S::NoAccess);
        assert_eq!(S::after(&[O::Failed, O::Busy], None), S::Busy);
        assert_eq!(S::after(&[], None), S::NoTablet);
        assert_eq!(S::after(&[O::Failed], Some(S::NoAccess)), S::NoTablet);
        // Gone after being captured: unplugged, until it is back.
        assert_eq!(S::after(&[], Some(S::Captured)), S::Unplugged);
        assert_eq!(S::after(&[], Some(S::Unplugged)), S::Unplugged);
        assert_eq!(S::after(&[O::Captured], Some(S::Unplugged)), S::Captured);
        assert_eq!(S::Captured.notice(), None);
        for s in [S::NoTablet, S::NoAccess, S::Busy, S::Unplugged] {
            assert!(s.notice().is_some(), "{s:?}");
        }
    }

    #[test]
    fn offers_each_tablet_once() {
        let dev = |name: &str, product: u16, pen: bool| Device {
            name: name.into(),
            vendor: 0x256c,
            product,
            pen,
            direct: false,
        };
        let devices = [
            dev("HUION Huion Tablet_H640P Pen", 0x64, true),
            dev("HUION Huion Tablet_H640P Pad", 0x64, false),
            dev("HUION Huion Tablet_H640P", 0x64, true),
            dev("Other Stylus", 0x6d, true),
        ];
        assert_eq!(
            tablets(&devices),
            [
                (
                    "256c:0064".to_owned(),
                    "HUION Huion Tablet_H640P".to_owned()
                ),
                ("256c:006d".to_owned(), "Other".to_owned()),
            ]
        );
    }

    #[test]
    fn only_pens_of_external_tablets_are_captured() {
        let pen = Device {
            name: "HUION Huion Tablet_H640P Pen".into(),
            vendor: 0x256c,
            product: 0x0064,
            pen: true,
            direct: false,
        };
        assert_eq!(pen.tablet(), "256c:0064");
        assert!(capturable(&pen, ""));
        assert!(capturable(&pen, "256C:0064"));
        assert!(!capturable(&pen, "056a:0357"));
        let buttons = Device {
            pen: false,
            ..pen.clone()
        };
        assert!(!capturable(&buttons, ""));
        let screen = Device {
            direct: true,
            ..pen
        };
        assert!(!capturable(&screen, ""));
    }
}
