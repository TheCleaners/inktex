//! Erasing with a stroke: scribbling over ink, and an eraser path (a pen's
//! side button or eraser end) taking out every stroke it touches.
//!
//! Coordinates are the canvas's, in pixels.

use std::collections::BTreeMap;

use crate::ink::{Point, Rect, Stroke, StrokeId};

/// How close an eraser path must pass to a stroke to take it.
pub const ERASER_RADIUS: f64 = 8.0;

/// Back-and-forth passes a scribble makes at least: writing turns back far
/// less along its longer side (an `m` or a `w` goes on in one direction).
const SCRIBBLE_REVERSALS: usize = 4;

/// Whether a stroke is a scribble: it goes back and forth along its longer
/// side at least four times, each time over a good part of its length.
pub fn is_scribble(points: &[Point]) -> bool {
    let Some(rect) = Rect::of_points(points) else {
        return false;
    };
    let (w, h) = (rect.width(), rect.height());
    let along: Vec<f64> = if w >= h {
        points.iter().map(|p| p.x).collect()
    } else {
        points.iter().map(|p| p.y).collect()
    };
    let extent = w.max(h);
    if extent < 10.0 {
        return false;
    }
    // A turn counts once the pen has come back this far from its furthest
    // point: wobbles do not.
    let back = (0.3 * extent).max(4.0);
    let mut reversals = 0;
    let mut direction = 0.0f64; // +1 or -1 once moving
    let mut extreme = along[0];
    for &v in &along[1..] {
        let d = v - extreme;
        if direction == 0.0 {
            if d.abs() >= back {
                direction = d.signum();
                extreme = v;
            }
        } else if d * direction > 0.0 {
            extreme = v;
        } else if -d * direction >= back {
            reversals += 1;
            direction = -direction;
            extreme = v;
        }
    }
    reversals >= SCRIBBLE_REVERSALS
}

/// The strokes a scribble covers: touched by it, with more than half of
/// their points inside the area it scribbled over.
pub fn scribbled_over(scribble: &[Point], strokes: &BTreeMap<StrokeId, Stroke>) -> Vec<StrokeId> {
    let Some(area) = Rect::of_points(scribble) else {
        return Vec::new();
    };
    let area = area.grown(ERASER_RADIUS);
    strokes
        .iter()
        .filter(|(_, s)| {
            let inside = s.points.iter().filter(|p| area.contains(p.x, p.y)).count();
            2 * inside > s.points.len() && touches(scribble, &s.points, ERASER_RADIUS)
        })
        .map(|(&id, _)| id)
        .collect()
}

/// The strokes an eraser path passes within `ERASER_RADIUS` of.
pub fn touched(path: &[Point], strokes: &BTreeMap<StrokeId, Stroke>) -> Vec<StrokeId> {
    strokes
        .iter()
        .filter(|(_, s)| touches(path, &s.points, ERASER_RADIUS))
        .map(|(&id, _)| id)
        .collect()
}

/// Whether two polylines come within `radius` of each other.
fn touches(a: &[Point], b: &[Point], radius: f64) -> bool {
    let (Some(ra), Some(rb)) = (Rect::of_points(a), Rect::of_points(b)) else {
        return false;
    };
    if !ra.grown(radius).intersects(&rb) {
        return false;
    }
    let segments = |p: &[Point]| -> Vec<(Point, Point)> {
        if p.len() == 1 {
            vec![(p[0], p[0])]
        } else {
            p.windows(2).map(|w| (w[0], w[1])).collect()
        }
    };
    let (sa, sb) = (segments(a), segments(b));
    sa.iter().any(|&(p, q)| {
        sb.iter()
            .any(|&(r, s)| segment_distance(p, q, r, s) <= radius)
    })
}

/// The distance between segments pq and rs.
fn segment_distance(p: Point, q: Point, r: Point, s: Point) -> f64 {
    if segments_cross(p, q, r, s) {
        return 0.0;
    }
    point_segment(p, r, s)
        .min(point_segment(q, r, s))
        .min(point_segment(r, p, q))
        .min(point_segment(s, p, q))
}

fn point_segment(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.x + t * dx, a.y + t * dy);
    ((p.x - cx).powi(2) + (p.y - cy).powi(2)).sqrt()
}

fn segments_cross(p: Point, q: Point, r: Point, s: Point) -> bool {
    let cross =
        |o: Point, a: Point, b: Point| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let (d1, d2) = (cross(r, s, p), cross(r, s, q));
    let (d3, d4) = (cross(p, q, r), cross(p, q, s));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(xy: &[(f64, f64)]) -> Vec<Point> {
        xy.iter()
            .enumerate()
            .map(|(i, &(x, y))| Point::new(x, y, i as f64 * 10.0))
            .collect()
    }

    /// `n` passes back and forth between x0 and x1, drifting down.
    fn zigzag(x0: f64, x1: f64, y: f64, n: usize) -> Vec<Point> {
        let xy: Vec<(f64, f64)> = (0..=n)
            .map(|i| (if i % 2 == 0 { x0 } else { x1 }, y + i as f64 * 3.0))
            .collect();
        path(&xy)
    }

    fn strokes(list: Vec<Vec<Point>>) -> BTreeMap<StrokeId, Stroke> {
        let mut doc = crate::ink::InkDocument::new();
        for p in list {
            doc.add_stroke(p);
        }
        doc.strokes().clone()
    }

    #[test]
    fn a_zigzag_is_a_scribble() {
        assert!(is_scribble(&zigzag(0.0, 80.0, 0.0, 6)));
        // Up and down, too.
        let vertical: Vec<Point> = zigzag(0.0, 80.0, 0.0, 6)
            .into_iter()
            .map(|p| Point::new(p.y, p.x, p.t_ms))
            .collect();
        assert!(is_scribble(&vertical));
    }

    #[test]
    fn writing_is_not_a_scribble() {
        // A line, an m (humps moving right), a w, a z, a small dot.
        assert!(!is_scribble(&path(&[(0.0, 0.0), (100.0, 40.0)])));
        let m = path(&[
            (0.0, 40.0),
            (2.0, 0.0),
            (12.0, 0.0),
            (14.0, 40.0),
            (16.0, 0.0),
            (26.0, 0.0),
            (28.0, 40.0),
        ]);
        assert!(!is_scribble(&m));
        let w = path(&[
            (0.0, 0.0),
            (10.0, 40.0),
            (20.0, 10.0),
            (30.0, 40.0),
            (40.0, 0.0),
        ]);
        assert!(!is_scribble(&w));
        let z = path(&[(0.0, 0.0), (40.0, 0.0), (0.0, 40.0), (40.0, 40.0)]);
        assert!(!is_scribble(&z));
        assert!(!is_scribble(&zigzag(0.0, 4.0, 0.0, 8)));
        // Three passes are a hesitant z or a sum sign, not yet a scribble.
        assert!(!is_scribble(&zigzag(0.0, 80.0, 0.0, 3)));
    }

    #[test]
    fn a_scribble_takes_what_it_covers_and_not_its_neighbours() {
        let under = path(&[(10.0, 10.0), (60.0, 20.0)]);
        let beside = path(&[(200.0, 10.0), (240.0, 20.0)]);
        // Grazed at one end only: most of it is outside.
        let grazed = path(&[(75.0, 15.0), (180.0, 15.0)]);
        let all = strokes(vec![under, beside, grazed]);
        let ids: Vec<StrokeId> = all.keys().copied().collect();
        let gone = scribbled_over(&zigzag(0.0, 80.0, 0.0, 8), &all);
        assert_eq!(gone, [ids[0]]);
    }

    #[test]
    fn an_eraser_takes_every_stroke_it_touches() {
        let a = path(&[(10.0, 10.0), (60.0, 10.0)]);
        let b = path(&[(10.0, 50.0), (60.0, 50.0)]);
        let c = path(&[(10.0, 90.0), (60.0, 90.0)]);
        let all = strokes(vec![a, b, c]);
        let ids: Vec<StrokeId> = all.keys().copied().collect();
        // Down through the first two; passes near (within the radius) the
        // second's end; stops short of the third.
        let eraser = path(&[(30.0, 0.0), (30.0, 30.0), (66.0, 46.0), (66.0, 70.0)]);
        assert_eq!(touched(&eraser, &all), [ids[0], ids[1]]);
        assert_eq!(touched(&path(&[(300.0, 0.0)]), &all), []);
        // A tap on a stroke takes it.
        assert_eq!(touched(&path(&[(20.0, 92.0)]), &all), [ids[2]]);
    }
}
