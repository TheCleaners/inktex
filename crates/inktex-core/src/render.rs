//! Rendering ink to the grayscale image a recognizer reads.
//!
//! Every backend gets the same input from here: anti-aliased black strokes
//! on white, cropped to the ink, scaled to a fixed ink height, with a margin.
//! Model-specific preprocessing (resizing to the model's input, normalizing)
//! happens in the recognizer.

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke as SkStroke, Transform,
};

use crate::ink::{Rect, Stroke};

/// An 8-bit grayscale image, row-major, 0 = black, 255 = white.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrayImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl GrayImage {
    pub fn get(&self, x: u32, y: u32) -> u8 {
        self.pixels[(y * self.width + x) as usize]
    }
}

/// How ink is turned into an image. Models may override these in their
/// manifests.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderOptions {
    /// Height in pixels the ink's bounding box is scaled to.
    pub ink_height: f64,
    /// Upper bound on the ink's scaled width; very wide ink is scaled down
    /// further to fit, keeping its aspect ratio.
    pub max_ink_width: f64,
    /// Stroke width in output pixels.
    pub stroke_width: f64,
    /// White border around the ink, in output pixels.
    pub margin: f64,
}

impl Default for RenderOptions {
    fn default() -> RenderOptions {
        RenderOptions {
            ink_height: 96.0,
            max_ink_width: 1600.0,
            stroke_width: 3.0,
            margin: 12.0,
        }
    }
}

/// Renders strokes; `None` when there is no ink.
pub fn render(strokes: &[&Stroke], opts: &RenderOptions) -> Option<GrayImage> {
    let bbox = Rect::of_points(strokes.iter().flat_map(|s| s.points.iter()))?;
    let (w, h) = (bbox.x1 - bbox.x0, bbox.y1 - bbox.y0);
    // Flat ink (a minus sign, a dot) must not blow up: scale by the larger
    // of height and a fraction of width.
    let reference = h.max(w / 4.0).max(1e-6);
    let mut scale = opts.ink_height / reference;
    if w * scale > opts.max_ink_width {
        scale = opts.max_ink_width / w.max(1e-6);
    }
    let width = (w * scale + 2.0 * opts.margin).ceil().max(1.0) as u32;
    let height = (h * scale + 2.0 * opts.margin).ceil().max(1.0) as u32;
    let mut pixmap = Pixmap::new(width, height)?;
    pixmap.fill(Color::WHITE);

    let mut paint = Paint::default();
    paint.set_color(Color::BLACK);
    paint.anti_alias = true;
    let style = SkStroke {
        width: opts.stroke_width as f32,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..SkStroke::default()
    };
    let map = |x: f64, y: f64| {
        (
            ((x - bbox.x0) * scale + opts.margin) as f32,
            ((y - bbox.y0) * scale + opts.margin) as f32,
        )
    };
    for stroke in strokes {
        let mut pb = PathBuilder::new();
        let mut points = stroke.points.iter();
        let Some(first) = points.next() else { continue };
        let (x, y) = map(first.x, first.y);
        if stroke.points.len() == 1 {
            // A tap: a dot the size of the pen.
            pb.push_circle(x, y, opts.stroke_width as f32 / 2.0);
            if let Some(path) = pb.finish() {
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            continue;
        }
        pb.move_to(x, y);
        for p in points {
            let (x, y) = map(p.x, p.y);
            pb.line_to(x, y);
        }
        if let Some(path) = pb.finish() {
            pixmap.stroke_path(&path, &paint, &style, Transform::identity(), None);
        }
    }
    // Premultiplied RGBA on white with black ink: any channel is the gray.
    let pixels = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px[0])
        .collect();
    Some(GrayImage {
        width,
        height,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::{Point, StrokeId};

    fn stroke(points: &[(f64, f64)]) -> Stroke {
        Stroke {
            id: StrokeId(0),
            points: points.iter().map(|&(x, y)| Point::new(x, y, 0.0)).collect(),
        }
    }

    #[test]
    fn empty_is_none() {
        assert_eq!(render(&[], &RenderOptions::default()), None);
    }

    #[test]
    fn scales_to_ink_height_with_margin() {
        let s = stroke(&[(10.0, 10.0), (10.0, 30.0)]);
        let o = RenderOptions::default();
        let img = render(&[&s], &o).unwrap();
        assert_eq!(img.height, (o.ink_height + 2.0 * o.margin) as u32);
        // Ink runs down the middle column; the corners stay white.
        let mid = img.width / 2;
        assert!(img.get(mid, img.height / 2) < 64);
        assert_eq!(img.get(0, 0), 255);
        assert_eq!(img.get(img.width - 1, img.height - 1), 255);
    }

    #[test]
    fn same_shape_any_size_renders_the_same() {
        let small = stroke(&[(0.0, 0.0), (10.0, 10.0), (20.0, 0.0)]);
        let big = stroke(&[(0.0, 0.0), (100.0, 100.0), (200.0, 0.0)]);
        let o = RenderOptions::default();
        assert_eq!(render(&[&small], &o), render(&[&big], &o));
    }

    #[test]
    fn flat_and_wide_ink_stay_bounded() {
        let o = RenderOptions::default();
        let minus = stroke(&[(0.0, 5.0), (40.0, 5.0)]);
        let img = render(&[&minus], &o).unwrap();
        assert!(img.width as f64 <= o.ink_height * 4.0 + 2.0 * o.margin + 1.0);
        let long = stroke(&[(0.0, 0.0), (10_000.0, 10.0)]);
        let img = render(&[&long], &o).unwrap();
        assert!(img.width as f64 <= o.max_ink_width + 2.0 * o.margin + 1.0);
    }

    #[test]
    fn taps_become_dots() {
        let dot = stroke(&[(5.0, 5.0)]);
        let line = stroke(&[(0.0, 0.0), (0.0, 20.0)]);
        let img = render(&[&line, &dot], &RenderOptions::default()).unwrap();
        assert!(img.pixels.iter().filter(|&&p| p < 128).count() > 100);
    }
}
