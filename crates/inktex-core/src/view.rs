//! The pad's view of its ink: which part of the document the canvas shows,
//! leaning on an edge to slide it, and panning it by hand.
//!
//! Strokes are kept in document coordinates; the canvas shows the document
//! from [`View`]'s corner on. A pen resting at the left or right edge of
//! the canvas (hovering, or touching and held still) leans on it: a glow
//! builds up there for [`BUILDUP_MS`], then the view slides that way,
//! slowly at first, while the pen stays at the edge. Times are in
//! milliseconds, coordinates in canvas pixels.

use crate::ink::{Point, Rect};

/// How long a lean builds up before the view slides.
pub const BUILDUP_MS: f64 = 600.0;
/// How far a pen held still may wander (a hovering one twice as far).
pub const STILL_RADIUS: f64 = 6.0;
/// Slide speed, in canvas widths a second: at the start, and after
/// [`RAMP_MS`].
const SLOW: f64 = 0.15;
const FAST: f64 = 0.9;
const RAMP_MS: f64 = 1500.0;

/// The document point at the canvas's top left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub x: f64,
    pub y: f64,
}

impl View {
    /// A canvas point in the document.
    pub fn to_document(self, x: f64, y: f64) -> (f64, f64) {
        (x + self.x, y + self.y)
    }

    /// A document point on the canvas.
    pub fn to_canvas(self, x: f64, y: f64) -> (f64, f64) {
        (x - self.x, y - self.y)
    }

    /// Canvas points in the document.
    pub fn points_to_document(self, points: &mut [Point]) {
        for p in points {
            (p.x, p.y) = self.to_document(p.x, p.y);
        }
    }

    /// The view after dragging the ink by (`dx`, `dy`): the ink follows
    /// the pen, but some of it stays in sight (`ink` is its bounding box,
    /// in the document; `canvas` the canvas's size).
    pub fn panned(self, dx: f64, dy: f64, canvas: (f64, f64), ink: Option<Rect>) -> View {
        let (w, h) = canvas;
        let ((xlo, xhi), (ylo, yhi)) = match ink {
            None => ((0.0, 0.0), (0.0, 0.0)),
            Some(r) => (
                ((r.x0 - 0.5 * w).min(0.0), (r.x1 - 0.25 * w).max(0.0)),
                ((r.y0 - 0.5 * h).min(0.0), (r.y1 - 0.25 * h).max(0.0)),
            ),
        };
        View {
            x: towards(self.x, self.x - dx, xlo, xhi),
            y: towards(self.y, self.y - dy, ylo, yhi),
        }
    }
}

/// `to`, kept within `lo..=hi`, except that a value already outside stays
/// where it is rather than jumping in, and may move back in.
fn towards(from: f64, to: f64, lo: f64, hi: f64) -> f64 {
    to.clamp(lo.min(from), hi.max(from))
}

/// The bounding box of strokes, in the document.
pub fn ink_bounds<'a>(strokes: impl IntoIterator<Item = &'a [Point]>) -> Option<Rect> {
    Rect::of_points(strokes.into_iter().flatten())
}

/// An edge of the canvas the pen can lean on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
}

impl Edge {
    pub fn name(self) -> &'static str {
        match self {
            Edge::Left => "left",
            Edge::Right => "right",
        }
    }
}

/// How wide the edge a pen leans on is, on a canvas `width` wide.
pub fn band(width: f64) -> f64 {
    (width * 0.06).max(24.0)
}

/// What is at a point of the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contact {
    /// A pen above the surface: it leans by resting there.
    Hover,
    /// A pen, finger or mouse button down: it leans by being held still.
    Pressed,
    /// A mouse pointer with no button down: it never leans (a pointer
    /// left at the edge would slide the view on and on).
    Pointer,
}

/// A lean as it is shown: the edge, how far it has built up (0 to 1), and
/// whether the view is sliding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Leaning {
    pub edge: Option<Edge>,
    pub glow: f64,
    pub sliding: bool,
}

/// Leaning on the canvas's edges.
#[derive(Clone, Debug, Default)]
pub struct Lean {
    /// The edge leaned on, where the pen came to rest, since when, and
    /// how it touches.
    resting: Option<(Edge, (f64, f64), f64, Contact)>,
    /// When the slide started.
    sliding: Option<f64>,
    /// The last tick's time.
    ticked: f64,
    /// Whether the touching pen, finger or button slid the view: its
    /// stroke is a lean, not ink.
    pressed_slid: bool,
}

impl Lean {
    pub fn new() -> Lean {
        Lean::default()
    }

    /// The pen (or pointer) is at `at` on a canvas `width` wide, or has
    /// left it (`None`).
    pub fn feed(&mut self, at: Option<(f64, f64)>, contact: Contact, width: f64, t_ms: f64) {
        let edge = at.and_then(|(x, _)| {
            let band = band(width);
            if contact == Contact::Pointer {
                None
            } else if x < band {
                Some(Edge::Left)
            } else if x > width - band {
                Some(Edge::Right)
            } else {
                None
            }
        });
        let (Some(edge), Some(at)) = (edge, at) else {
            self.resting = None;
            self.sliding = None;
            return;
        };
        let radius = match contact {
            Contact::Hover => 2.0 * STILL_RADIUS,
            _ => STILL_RADIUS,
        };
        match &mut self.resting {
            // Sliding goes on while the pen stays at that edge.
            Some((e, _, _, c)) if *e == edge && self.sliding.is_some() => *c = contact,
            Some((e, (x, y), _, c))
                if *e == edge && *c == contact && (at.0 - *x).hypot(at.1 - *y) <= radius => {}
            _ => {
                self.resting = Some((edge, at, t_ms, contact));
                self.sliding = None;
            }
        }
        self.start_sliding(t_ms);
    }

    /// A lean that has built up starts sliding.
    fn start_sliding(&mut self, t_ms: f64) {
        if let Some((_, _, since, contact)) = self.resting
            && self.sliding.is_none()
            && t_ms - since >= BUILDUP_MS
        {
            self.sliding = Some(t_ms);
            self.ticked = t_ms;
            if contact == Contact::Pressed {
                self.pressed_slid = true;
            }
        }
    }

    /// The lean at `t_ms`.
    pub fn state(&self, t_ms: f64) -> Leaning {
        match self.resting {
            None => Leaning::default(),
            Some((edge, _, since, _)) => Leaning {
                edge: Some(edge),
                glow: ((t_ms - since) / BUILDUP_MS).clamp(0.0, 1.0),
                sliding: self.sliding.is_some(),
            },
        }
    }

    /// Whether the pad needs ticks: a lean is building up or sliding.
    pub fn active(&self) -> bool {
        self.resting.is_some()
    }

    /// Time passes: a lean that has built up starts sliding, and a slide
    /// moves the view, no further than keeps the ink in sight (`ink`, in
    /// the document) on a `canvas` this size.
    pub fn tick(&mut self, view: View, t_ms: f64, canvas: (f64, f64), ink: Option<Rect>) -> View {
        self.start_sliding(t_ms);
        let (Some((edge, ..)), Some(started)) = (self.resting, self.sliding) else {
            return view;
        };
        let w = canvas.0;
        let ramp = ((t_ms - started) / RAMP_MS).clamp(0.0, 1.0);
        let speed = w * (SLOW + (FAST - SLOW) * ramp);
        let step = speed * (t_ms - self.ticked).max(0.0) / 1000.0;
        self.ticked = t_ms;
        let (lo, hi) = match ink {
            None => (0.0, 0.0),
            Some(r) => ((r.x0 - 0.05 * w).min(0.0), (r.x1 - 0.25 * w).max(0.0)),
        };
        let to = match edge {
            Edge::Left => view.x - step,
            Edge::Right => view.x + step,
        };
        View {
            x: towards(view.x, to, lo, hi),
            y: view.y,
        }
    }

    /// Whether the touching pen has slid the view: the pad stops drawing
    /// its stroke.
    pub fn slid_while_pressed(&self) -> bool {
        self.pressed_slid
    }

    /// The touch ended: whether it slid the view (its stroke, then, is
    /// kept only as [`kept_after_lean`] says).
    pub fn lifted(&mut self) -> bool {
        std::mem::take(&mut self.pressed_slid)
    }
}

/// Whether a stroke that ended in a lean is ink: it is, unless all of it
/// is the resting pen.
pub fn kept_after_lean(points: &[Point]) -> bool {
    Rect::of_points(points).is_some_and(|r| r.width().max(r.height()) > 2.0 * STILL_RADIUS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 600.0;
    const CANVAS: (f64, f64) = (W, 200.0);

    fn ink(x0: f64, x1: f64) -> Option<Rect> {
        Some(Rect {
            x0,
            y0: 50.0,
            x1,
            y1: 150.0,
        })
    }

    #[test]
    fn view_converts_both_ways() {
        let v = View { x: 100.0, y: -20.0 };
        assert_eq!(v.to_document(10.0, 10.0), (110.0, -10.0));
        assert_eq!(v.to_canvas(110.0, -10.0), (10.0, 10.0));
    }

    #[test]
    fn resting_at_the_right_edge_builds_up_then_slides() {
        let mut lean = Lean::new();
        let mut view = View::default();
        let at = Some((W - 5.0, 100.0));
        lean.feed(at, Contact::Hover, W, 0.0);
        assert_eq!(lean.state(0.0).edge, Some(Edge::Right));
        assert_eq!(lean.state(300.0).glow, 0.5);
        view = lean.tick(view, 300.0, CANVAS, ink(10.0, 590.0));
        assert_eq!(view.x, 0.0, "no slide while it builds up");
        lean.feed(at, Contact::Hover, W, 600.0);
        assert!(lean.state(600.0).sliding);
        let mut last = 0.0;
        for t in (616..2000).step_by(16) {
            view = lean.tick(view, f64::from(t), CANVAS, ink(10.0, 590.0));
            assert!(view.x >= last);
            last = view.x;
        }
        assert!(view.x > 0.0 && view.x <= 590.0 - 0.25 * W, "{view:?}");
    }

    #[test]
    fn slide_speeds_up() {
        let mut lean = Lean::new();
        let mut view = View::default();
        let at = Some((W - 5.0, 100.0));
        lean.feed(at, Contact::Hover, W, 0.0);
        lean.feed(at, Contact::Hover, W, BUILDUP_MS);
        let far = ink(0.0, 100_000.0);
        view = lean.tick(view, BUILDUP_MS + 100.0, CANVAS, far);
        let first = view.x;
        view = lean.tick(view, BUILDUP_MS + 2000.0, CANVAS, far);
        let later = lean.tick(view, BUILDUP_MS + 2100.0, CANVAS, far).x - view.x;
        assert!(later > 3.0 * first, "{first} then {later}");
    }

    #[test]
    fn moving_or_leaving_resets_the_lean() {
        let mut lean = Lean::new();
        lean.feed(Some((W - 5.0, 100.0)), Contact::Pressed, W, 0.0);
        // Writing at the edge: the pen keeps moving.
        lean.feed(Some((W - 5.0, 120.0)), Contact::Pressed, W, 400.0);
        assert!(lean.state(800.0).glow < 1.0, "moved: builds up again");
        assert!(!lean.state(800.0).sliding);
        lean.feed(Some((W - 5.0, 140.0)), Contact::Pressed, W, 800.0);
        assert!(!lean.state(800.0).sliding);
        lean.feed(Some((300.0, 100.0)), Contact::Pressed, W, 900.0);
        assert_eq!(lean.state(900.0), Leaning::default());
        lean.feed(None, Contact::Hover, W, 1000.0);
        assert!(!lean.active());
    }

    #[test]
    fn a_hovering_pen_may_wander_more_than_a_touching_one() {
        let mut lean = Lean::new();
        lean.feed(Some((W - 5.0, 100.0)), Contact::Hover, W, 0.0);
        lean.feed(Some((W - 5.0, 110.0)), Contact::Hover, W, BUILDUP_MS);
        assert!(lean.state(BUILDUP_MS).sliding);
    }

    #[test]
    fn a_mouse_pointer_never_leans() {
        let mut lean = Lean::new();
        lean.feed(Some((W - 5.0, 100.0)), Contact::Pointer, W, 0.0);
        lean.feed(Some((W - 5.0, 100.0)), Contact::Pointer, W, 5000.0);
        assert!(!lean.active());
    }

    #[test]
    fn sliding_goes_on_while_the_pen_stays_at_the_edge() {
        let mut lean = Lean::new();
        lean.feed(Some((W - 5.0, 100.0)), Contact::Hover, W, 0.0);
        lean.feed(Some((W - 5.0, 100.0)), Contact::Hover, W, BUILDUP_MS);
        lean.feed(
            Some((W - 20.0, 160.0)),
            Contact::Hover,
            W,
            BUILDUP_MS + 100.0,
        );
        assert!(lean.state(BUILDUP_MS + 100.0).sliding);
    }

    #[test]
    fn left_edge_slides_back_but_not_past_the_ink() {
        let mut lean = Lean::new();
        let mut view = View { x: 1000.0, y: 0.0 };
        lean.feed(Some((5.0, 100.0)), Contact::Hover, W, 0.0);
        lean.feed(Some((5.0, 100.0)), Contact::Hover, W, BUILDUP_MS);
        for t in (0..10_000).step_by(16) {
            view = lean.tick(view, BUILDUP_MS + f64::from(t), CANVAS, ink(10.0, 1500.0));
        }
        assert_eq!(view.x, 10.0 - 0.05 * W);
    }

    #[test]
    fn no_ink_no_slide() {
        let mut lean = Lean::new();
        lean.feed(Some((W - 5.0, 100.0)), Contact::Hover, W, 0.0);
        let view = lean.tick(View::default(), 5000.0, CANVAS, None);
        assert_eq!(view, View::default());
    }

    #[test]
    fn a_lean_built_up_between_events_slides_on_a_tick() {
        let mut lean = Lean::new();
        lean.feed(Some((W - 5.0, 100.0)), Contact::Pressed, W, 0.0);
        let view = lean.tick(
            View::default(),
            BUILDUP_MS + 500.0,
            CANVAS,
            ink(0.0, 2000.0),
        );
        assert!(lean.state(BUILDUP_MS + 500.0).sliding);
        assert!(
            lean.slid_while_pressed(),
            "a pen held still sends no events"
        );
        let later = lean.tick(view, BUILDUP_MS + 600.0, CANVAS, ink(0.0, 2000.0));
        assert!(later.x > view.x);
    }

    #[test]
    fn touching_down_starts_a_new_lean() {
        let mut lean = Lean::new();
        lean.feed(Some((W - 5.0, 100.0)), Contact::Hover, W, 0.0);
        lean.feed(Some((W - 5.0, 100.0)), Contact::Pressed, W, 400.0);
        lean.feed(Some((W - 5.0, 100.0)), Contact::Pressed, W, BUILDUP_MS);
        assert!(
            !lean.state(BUILDUP_MS).sliding,
            "the hover's time does not count"
        );
    }

    #[test]
    fn a_pressed_lean_is_not_ink() {
        let mut lean = Lean::new();
        lean.feed(Some((W - 5.0, 100.0)), Contact::Pressed, W, 0.0);
        assert!(!lean.slid_while_pressed());
        lean.feed(Some((W - 5.0, 101.0)), Contact::Pressed, W, BUILDUP_MS);
        assert!(lean.slid_while_pressed());
        assert!(lean.lifted());
        assert!(!lean.lifted(), "once per touch");
        let dot = [
            Point::new(595.0, 100.0, 0.0),
            Point::new(596.0, 101.0, 600.0),
        ];
        assert!(!kept_after_lean(&dot));
        let written = [
            Point::new(500.0, 60.0, 0.0),
            Point::new(595.0, 100.0, 600.0),
        ];
        assert!(kept_after_lean(&written));
    }

    #[test]
    fn panning_moves_the_ink_with_the_pen_and_keeps_it_in_sight() {
        let v = View::default().panned(-100.0, 0.0, CANVAS, ink(10.0, 590.0));
        assert_eq!(v, View { x: 100.0, y: 0.0 });
        let far = View::default().panned(-10_000.0, -10_000.0, CANVAS, ink(10.0, 590.0));
        assert_eq!(far.x, 590.0 - 0.25 * W);
        assert_eq!(far.y, 150.0 - 0.25 * 200.0);
        let none = View::default().panned(-100.0, 50.0, CANVAS, None);
        assert_eq!(none, View::default());
    }

    #[test]
    fn a_view_already_out_of_range_does_not_jump() {
        let v = View { x: 5000.0, y: 0.0 };
        assert_eq!(v.panned(-10.0, 0.0, CANVAS, ink(10.0, 590.0)).x, 5000.0);
        assert_eq!(v.panned(10.0, 0.0, CANVAS, ink(10.0, 590.0)).x, 4990.0);
    }
}
