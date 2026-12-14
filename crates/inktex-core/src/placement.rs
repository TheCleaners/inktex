//! Where the pad is and how big its canvas is: the user moves and resizes
//! it, and the pad remembers that. Both pads (GTK and the GNOME Shell
//! extension) use the same rules, so they behave the same.
//!
//! Geometry is in logical pixels of the area the pad lives in (a
//! monitor): `left` and `top` place the whole pad, the canvas size is the
//! drawing area. Everything else the pad shows (candidates, tools, the
//! grip) is its *chrome*, which each pad measures and passes in.

/// The canvas size when nothing is remembered.
pub const DEFAULT_CANVAS: (i32, i32) = (640, 220);
/// The smallest canvas: room for a short formula.
pub const MIN_CANVAS: (i32, i32) = (240, 100);
/// The large pad's margin on each side, as a fraction of the area.
pub const LARGE_MARGIN: f64 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub left: i32,
    pub top: i32,
    pub canvas_width: i32,
    pub canvas_height: i32,
}

impl Placement {
    /// The default: the default canvas, at the bottom centre of the area.
    pub fn default_in(area: (i32, i32), chrome: (i32, i32)) -> Placement {
        Placement {
            left: 0,
            top: i32::MAX,
            canvas_width: DEFAULT_CANVAS.0,
            canvas_height: DEFAULT_CANVAS.1,
        }
        .centred(area, chrome)
    }

    /// The large pad: the canvas as big as the area allows, leaving a
    /// margin around the pad ([`LARGE_MARGIN`] of the area on each side),
    /// centred. Writing larger uses more of a tablet mapped to the whole
    /// screen, so strokes are bigger and the hand's jitter smaller beside
    /// them.
    pub fn large_in(area: (i32, i32), chrome: (i32, i32)) -> Placement {
        let margin = |extent: i32| (extent as f64 * LARGE_MARGIN) as i32;
        let (mx, my) = (margin(area.0), margin(area.1));
        let fitted = Placement {
            left: mx,
            top: my,
            canvas_width: area.0 - 2 * mx - chrome.0,
            canvas_height: area.1 - 2 * my - chrome.1,
        }
        .fit(area, chrome);
        Placement {
            top: (area.1 - (fitted.canvas_height + chrome.1)).max(0) / 2,
            ..fitted.centred(area, chrome)
        }
    }

    fn centred(self, area: (i32, i32), chrome: (i32, i32)) -> Placement {
        let fitted = self.fit(area, chrome);
        Placement {
            left: (area.0 - (fitted.canvas_width + chrome.0)).max(0) / 2,
            ..fitted
        }
    }

    /// This placement made to fit `area`: the canvas no smaller than
    /// [`MIN_CANVAS`] and no larger than the area leaves room for, and the
    /// whole pad (canvas and chrome) inside the area. An area too small
    /// for even the smallest pad puts it at the top left.
    pub fn fit(self, area: (i32, i32), chrome: (i32, i32)) -> Placement {
        let size = |want: i32, min: i32, area: i32, chrome: i32| want.min(area - chrome).max(min);
        let canvas_width = size(self.canvas_width, MIN_CANVAS.0, area.0, chrome.0);
        let canvas_height = size(self.canvas_height, MIN_CANVAS.1, area.1, chrome.1);
        let pos = |want: i32, area: i32, extent: i32| want.min(area - extent).max(0);
        Placement {
            left: pos(self.left, area.0, canvas_width + chrome.0),
            top: pos(self.top, area.1, canvas_height + chrome.1),
            canvas_width,
            canvas_height,
        }
    }

    /// Moved by a drag of `(dx, dy)` from this placement.
    pub fn moved(self, dx: i32, dy: i32, area: (i32, i32), chrome: (i32, i32)) -> Placement {
        Placement {
            left: self.left.saturating_add(dx),
            top: self.top.saturating_add(dy),
            ..self
        }
        .fit(area, chrome)
    }

    /// Resized by a drag of `(dx, dy)` on the bottom right corner: the top
    /// left corner stays where it is while there is room.
    pub fn resized(self, dx: i32, dy: i32, area: (i32, i32), chrome: (i32, i32)) -> Placement {
        let wanted = Placement {
            canvas_width: self.canvas_width.saturating_add(dx),
            canvas_height: self.canvas_height.saturating_add(dy),
            ..self
        };
        // Growing past the area's edge moves the pad rather than clipping it.
        wanted.fit(area, chrome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const AREA: (i32, i32) = (1920, 1080);
    const CHROME: (i32, i32) = (12, 120);

    #[test]
    fn default_is_bottom_centre() {
        let p = Placement::default_in(AREA, CHROME);
        assert_eq!((p.canvas_width, p.canvas_height), DEFAULT_CANVAS);
        assert_eq!(p.left, (1920 - 652) / 2);
        assert_eq!(p.top, 1080 - 220 - 120);
    }

    #[test]
    fn large_fills_the_area_but_a_margin() {
        let p = Placement::large_in(AREA, CHROME);
        let (mx, my) = (
            (1920.0 * LARGE_MARGIN) as i32,
            (1080.0 * LARGE_MARGIN) as i32,
        );
        assert_eq!(p.canvas_width, 1920 - 2 * mx - CHROME.0);
        assert_eq!(p.canvas_height, 1080 - 2 * my - CHROME.1);
        assert_eq!((p.left, p.top), (mx, my));
        assert_eq!(p, p.fit(AREA, CHROME), "inside the area");
        // A tiny area still gets the smallest pad, at the top left.
        let tiny = Placement::large_in((200, 150), CHROME);
        assert_eq!(
            (tiny.left, tiny.top, tiny.canvas_width, tiny.canvas_height),
            (0, 0, MIN_CANVAS.0, MIN_CANVAS.1)
        );
    }

    #[test]
    fn moving_stops_at_the_edges() {
        let p = Placement::default_in(AREA, CHROME);
        let q = p.moved(-5000, -5000, AREA, CHROME);
        assert_eq!((q.left, q.top), (0, 0));
        let q = p.moved(5000, 5000, AREA, CHROME);
        assert_eq!((q.left + 652, q.top + 340), AREA);
        assert_eq!((q.canvas_width, q.canvas_height), DEFAULT_CANVAS);
    }

    #[test]
    fn resizing_keeps_the_top_left_and_its_limits() {
        let p = Placement::default_in(AREA, CHROME).moved(-5000, -5000, AREA, CHROME);
        let q = p.resized(100, 50, AREA, CHROME);
        assert_eq!(
            (q.left, q.top, q.canvas_width, q.canvas_height),
            (0, 0, 740, 270)
        );
        let q = p.resized(-5000, -5000, AREA, CHROME);
        assert_eq!((q.canvas_width, q.canvas_height), MIN_CANVAS);
        let q = p.resized(5000, 5000, AREA, CHROME);
        assert_eq!((q.canvas_width, q.canvas_height), (1920 - 12, 1080 - 120));
    }

    #[test]
    fn growing_at_the_bottom_moves_the_pad_up() {
        let p = Placement::default_in(AREA, CHROME);
        let q = p.resized(0, 100, AREA, CHROME);
        assert_eq!(q.canvas_height, 320);
        assert_eq!(q.top + 320 + 120, 1080);
    }

    #[test]
    fn a_remembered_placement_fits_a_smaller_screen() {
        let big = Placement {
            left: 3000,
            top: 2000,
            canvas_width: 2000,
            canvas_height: 900,
        };
        let q = big.fit((1280, 720), CHROME);
        assert_eq!((q.left, q.top), (0, 0));
        assert_eq!((q.canvas_width, q.canvas_height), (1268, 600));
    }

    proptest! {
        #[test]
        fn always_inside_when_it_can_be(
            left in any::<i32>(), top in any::<i32>(),
            w in any::<i32>(), h in any::<i32>(),
            aw in 400..5000i32, ah in 300..3000i32,
        ) {
            let q = Placement { left, top, canvas_width: w, canvas_height: h }
                .fit((aw, ah), CHROME);
            prop_assert!(q.canvas_width >= MIN_CANVAS.0 && q.canvas_height >= MIN_CANVAS.1);
            prop_assert!(q.left >= 0 && q.top >= 0);
            prop_assert!(q.left + q.canvas_width + CHROME.0 <= aw);
            prop_assert!(q.top + q.canvas_height + CHROME.1 <= ah);
            prop_assert_eq!(q.fit((aw, ah), CHROME), q);
        }
    }
}
