//! The ink document: strokes, grouped into blocks and regions.
//!
//! See `doc/design/structured-input.md`. The first version only produces one
//! `Expression` block with one region, but every structure extension point
//! is here: stable stroke ids, a [`Layout`] stage, per-region recognition
//! state with dirty tracking, and an [`assemble`] step.

use std::collections::BTreeMap;

/// Version of the stroke and point format, carried on the wire and in saved
/// documents. Bump only for incompatible changes; new optional fields go in
/// extras.
pub const STROKE_FORMAT_VERSION: u32 = 1;

/// One sampled point. Coordinates are logical pixels from the pad's top-left
/// corner; time is milliseconds since the session's first point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    pub t_ms: f64,
    /// 0..=1, or [`Point::NO_PRESSURE`] when the device reports none.
    pub pressure: f64,
}

impl Point {
    pub const NO_PRESSURE: f64 = -1.0;

    pub fn new(x: f64, y: f64, t_ms: f64) -> Point {
        Point {
            x,
            y,
            t_ms,
            pressure: Point::NO_PRESSURE,
        }
    }
}

macro_rules! id_type {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u32);
    };
}

id_type!(
    /// Stable for the stroke's lifetime, including across undo and redo.
    StrokeId
);
id_type!(BlockId);
id_type!(RegionId);

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub id: StrokeId,
    pub points: Vec<Point>,
}

/// An axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn of_points<'a>(points: impl IntoIterator<Item = &'a Point>) -> Option<Rect> {
        points.into_iter().fold(None, |r, p| {
            Some(match r {
                None => Rect {
                    x0: p.x,
                    y0: p.y,
                    x1: p.x,
                    y1: p.y,
                },
                Some(r) => Rect {
                    x0: r.x0.min(p.x),
                    y0: r.y0.min(p.y),
                    x1: r.x1.max(p.x),
                    y1: r.y1.max(p.y),
                },
            })
        })
    }

    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }

    /// The box grown by `by` on every side.
    pub fn grown(&self, by: f64) -> Rect {
        Rect {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0..=self.x1).contains(&x) && (self.y0..=self.y1).contains(&y)
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.x0 <= other.x1 && other.x0 <= self.x1 && self.y0 <= other.y1 && other.y0 <= self.y1
    }
}

/// What a block holds. Later kinds assemble environments from their
/// regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlockKind {
    Expression,
    Lines,
    Matrix,
    Cases,
}

/// A recognition result for one region.
#[derive(Clone, Debug, PartialEq)]
pub struct Recognized {
    pub latex: String,
    pub score: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecognitionState {
    /// Its strokes changed since it was last recognized.
    Dirty,
    /// Sent to the recognizer; the answer is outstanding.
    Pending,
    /// Candidates, best first.
    Done(Vec<Recognized>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub id: RegionId,
    /// Sorted.
    pub strokes: Vec<StrokeId>,
    pub state: RecognitionState,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: BlockId,
    pub kind: BlockKind,
    pub regions: Vec<Region>,
}

/// A block as a [`Layout`] proposes it: kinds and stroke groupings only.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockLayout {
    pub kind: BlockKind,
    /// One entry per region, each a set of strokes.
    pub regions: Vec<Vec<StrokeId>>,
}

/// Groups strokes into blocks and regions. Runs in the core, before
/// recognition; the recognizer only ever sees single regions.
pub trait Layout {
    fn layout(&self, strokes: &BTreeMap<StrokeId, Stroke>) -> Vec<BlockLayout>;
}

/// The first version's layout: all ink is one expression.
#[derive(Clone, Copy, Debug, Default)]
pub struct SingleExpression;

impl Layout for SingleExpression {
    fn layout(&self, strokes: &BTreeMap<StrokeId, Stroke>) -> Vec<BlockLayout> {
        if strokes.is_empty() {
            return Vec::new();
        }
        vec![BlockLayout {
            kind: BlockKind::Expression,
            regions: vec![strokes.keys().copied().collect()],
        }]
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Edit {
    Add(Stroke),
    Erase(Vec<Stroke>),
}

/// The canvas contents. The only copy of the strokes: pads render it and
/// frontends commit from it.
#[derive(Clone, Debug, Default)]
pub struct InkDocument {
    strokes: BTreeMap<StrokeId, Stroke>,
    blocks: Vec<Block>,
    next_stroke: u32,
    next_block: u32,
    next_region: u32,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

impl InkDocument {
    pub fn new() -> InkDocument {
        InkDocument::default()
    }

    pub fn strokes(&self) -> &BTreeMap<StrokeId, Stroke> {
        &self.strokes
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn is_empty(&self) -> bool {
        self.strokes.is_empty()
    }

    /// Adds a finished stroke and returns its id. Empty strokes are ignored.
    pub fn add_stroke(&mut self, points: Vec<Point>) -> Option<StrokeId> {
        if points.is_empty() {
            return None;
        }
        let id = StrokeId(self.next_stroke);
        self.next_stroke += 1;
        let stroke = Stroke { id, points };
        self.strokes.insert(id, stroke.clone());
        self.undo.push(Edit::Add(stroke));
        self.redo.clear();
        Some(id)
    }

    /// Erases strokes by id; unknown ids are ignored. Returns how many went.
    pub fn erase(&mut self, ids: &[StrokeId]) -> usize {
        let gone: Vec<Stroke> = ids
            .iter()
            .filter_map(|id| self.strokes.remove(id))
            .collect();
        let n = gone.len();
        if n > 0 {
            self.undo.push(Edit::Erase(gone));
            self.redo.clear();
        }
        n
    }

    /// Erases everything, as one undoable edit.
    pub fn clear(&mut self) {
        let ids: Vec<StrokeId> = self.strokes.keys().copied().collect();
        self.erase(&ids);
    }

    pub fn undo(&mut self) -> bool {
        let Some(edit) = self.undo.pop() else {
            return false;
        };
        self.revert(&edit);
        self.redo.push(edit);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        self.apply(&edit);
        self.undo.push(edit);
        true
    }

    fn apply(&mut self, edit: &Edit) {
        match edit {
            Edit::Add(s) => {
                self.strokes.insert(s.id, s.clone());
            }
            Edit::Erase(ss) => ss.iter().for_each(|s| {
                self.strokes.remove(&s.id);
            }),
        }
    }

    fn revert(&mut self, edit: &Edit) {
        match edit {
            Edit::Add(s) => {
                self.strokes.remove(&s.id);
            }
            Edit::Erase(ss) => ss.iter().for_each(|s| {
                self.strokes.insert(s.id, s.clone());
            }),
        }
    }

    /// Re-runs `layout`. Regions whose stroke set is unchanged keep their id
    /// and recognition state; all others are new and [`RecognitionState::Dirty`].
    pub fn relayout(&mut self, layout: &dyn Layout) {
        let old: Vec<Block> = std::mem::take(&mut self.blocks);
        let mut old_regions: Vec<(BlockId, Region)> = old
            .iter()
            .flat_map(|b| b.regions.iter().map(move |r| (b.id, r.clone())))
            .collect();
        for proposed in layout.layout(&self.strokes) {
            let mut regions = Vec::new();
            let mut reused_block = None;
            for mut strokes in proposed.regions {
                strokes.sort();
                if let Some(i) = old_regions.iter().position(|(_, r)| r.strokes == strokes) {
                    let (block, region) = old_regions.swap_remove(i);
                    reused_block.get_or_insert(block);
                    regions.push(region);
                } else {
                    let id = RegionId(self.next_region);
                    self.next_region += 1;
                    regions.push(Region {
                        id,
                        strokes,
                        state: RecognitionState::Dirty,
                    });
                }
            }
            // Keep the block id while any of its regions survive and it was
            // not already reused, so candidates stay attached to it.
            let id = match reused_block {
                Some(id) if !self.blocks.iter().any(|b| b.id == id) => id,
                _ => {
                    let id = BlockId(self.next_block);
                    self.next_block += 1;
                    id
                }
            };
            self.blocks.push(Block {
                id,
                kind: proposed.kind,
                regions,
            });
        }
    }

    /// Regions that need recognition, as (block, region) ids.
    pub fn dirty_regions(&self) -> Vec<(BlockId, RegionId)> {
        self.blocks
            .iter()
            .flat_map(|b| {
                b.regions
                    .iter()
                    .filter(|r| r.state == RecognitionState::Dirty)
                    .map(move |r| (b.id, r.id))
            })
            .collect()
    }

    pub fn region_mut(&mut self, id: RegionId) -> Option<&mut Region> {
        self.blocks
            .iter_mut()
            .flat_map(|b| b.regions.iter_mut())
            .find(|r| r.id == id)
    }

    /// The points of a region's strokes, in stroke order, for rendering or
    /// sending to a recognizer.
    pub fn region_strokes(&self, id: RegionId) -> Vec<&Stroke> {
        self.blocks
            .iter()
            .flat_map(|b| b.regions.iter())
            .find(|r| r.id == id)
            .map(|r| {
                r.strokes
                    .iter()
                    .filter_map(|s| self.strokes.get(s))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Builds a block's LaTeX from its regions' best results. `None` while any
/// region has no result yet.
pub fn assemble(block: &Block) -> Option<String> {
    let best = |r: &Region| match &r.state {
        RecognitionState::Done(c) => c.first().map(|c| c.latex.clone()),
        _ => None,
    };
    match block.kind {
        BlockKind::Expression => block.regions.first().and_then(best),
        // Structured kinds are assembled once layout analysis produces them.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(x: f64) -> Vec<Point> {
        vec![Point::new(x, 0.0, 0.0), Point::new(x + 10.0, 10.0, 16.0)]
    }

    #[test]
    fn strokes_get_stable_ids() {
        let mut doc = InkDocument::new();
        let a = doc.add_stroke(line(0.0)).unwrap();
        let b = doc.add_stroke(line(20.0)).unwrap();
        assert_ne!(a, b);
        assert_eq!(doc.add_stroke(Vec::new()), None);
        doc.erase(&[a]);
        doc.undo();
        assert!(doc.strokes().contains_key(&a));
        assert!(doc.strokes().contains_key(&b));
    }

    #[test]
    fn undo_redo_round_trip() {
        let mut doc = InkDocument::new();
        doc.add_stroke(line(0.0));
        doc.add_stroke(line(20.0));
        doc.clear();
        assert!(doc.is_empty());
        assert!(doc.undo());
        assert_eq!(doc.strokes().len(), 2);
        assert!(doc.undo());
        assert_eq!(doc.strokes().len(), 1);
        assert!(doc.redo());
        assert!(doc.redo());
        assert!(doc.is_empty());
        assert!(!doc.redo());
    }

    #[test]
    fn new_edit_clears_redo() {
        let mut doc = InkDocument::new();
        doc.add_stroke(line(0.0));
        doc.undo();
        doc.add_stroke(line(5.0));
        assert!(!doc.redo());
    }

    #[test]
    fn single_expression_layout_and_dirty_tracking() {
        let mut doc = InkDocument::new();
        doc.relayout(&SingleExpression);
        assert!(doc.blocks().is_empty());

        let a = doc.add_stroke(line(0.0)).unwrap();
        doc.relayout(&SingleExpression);
        assert_eq!(doc.blocks().len(), 1);
        assert_eq!(doc.blocks()[0].kind, BlockKind::Expression);
        let [(block, region)] = doc.dirty_regions()[..] else {
            panic!("one dirty region expected");
        };
        assert_eq!(doc.region_strokes(region).len(), 1);

        doc.region_mut(region).unwrap().state = RecognitionState::Done(vec![Recognized {
            latex: "x".into(),
            score: 0.9,
        }]);
        assert_eq!(assemble(&doc.blocks()[0]).as_deref(), Some("x"));

        // Unchanged strokes: the result is kept.
        doc.relayout(&SingleExpression);
        assert!(doc.dirty_regions().is_empty());
        assert_eq!(doc.blocks()[0].id, block);

        // A new stroke changes the region: dirty again, no assembly.
        let b = doc.add_stroke(line(20.0)).unwrap();
        doc.relayout(&SingleExpression);
        assert_eq!(doc.dirty_regions().len(), 1);
        assert_eq!(assemble(&doc.blocks()[0]), None);
        assert_eq!(doc.blocks()[0].regions[0].strokes, vec![a, b]);
    }

    #[test]
    fn bounding_box() {
        let r = Rect::of_points(&line(5.0)).unwrap();
        assert_eq!((r.x0, r.y0, r.x1, r.y1), (5.0, 0.0, 15.0, 10.0));
        assert_eq!(Rect::of_points(&[]), None);
    }
}
