//! An ink-mode session: the ink document, which regions to send for
//! recognition, and which results to show. Pads drive it; it never does
//! I/O. The caller sends each [`RecognitionRequest`] to a recognizer and
//! hands the answer back with [`InkSession::finish`].
//!
//! Results can arrive after the ink they describe has changed. A region's
//! id names a fixed set of strokes (any change makes a new region), so a
//! result for a region that no longer exists is stale: it is never shown,
//! but it is kept by stroke set, so undoing back to that ink shows it at
//! once without asking the recognizer again.

use std::collections::{HashMap, HashSet};

use crate::ink::{
    InkDocument, Point, RecognitionState, Recognized, RegionId, SingleExpression, Stroke, StrokeId,
    assemble,
};

/// One region to recognize: send `strokes`, asking for at most
/// `max_candidates` answers, then call [`InkSession::finish`] with `region`
/// and the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct RecognitionRequest {
    pub region: RegionId,
    pub strokes: Vec<Stroke>,
    pub max_candidates: usize,
}

/// Candidates asked for in the second round
/// ([`InkSession::next_alternatives`]). The first round asks for one: the
/// recognizer finds a single answer fastest.
pub const ALTERNATIVES: usize = 3;

/// The request that is out.
#[derive(Debug)]
struct InFlight {
    region: RegionId,
    strokes: Vec<StrokeId>,
    /// A second-round request, for alternatives to a shown answer.
    alternatives: bool,
}

/// What the pad shows besides the ink.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// No ink.
    Empty,
    /// Waiting for the recognizer.
    Recognizing,
    /// Candidates are available.
    Ready,
    /// The last recognition failed; the message is for the user.
    Failed(String),
}

/// Results kept for stroke sets no longer on the canvas (for undo).
const CACHE_LIMIT: usize = 64;

/// What a stroke did (`InkSession::add_ink`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    Stroke,
    /// A scribble: it erased this many strokes.
    Erased(usize),
    /// An empty stroke.
    Nothing,
}

#[derive(Debug, Default)]
pub struct InkSession {
    doc: InkDocument,
    /// The region whose request is out, if any. At most one: the
    /// recognizer works serially, so queuing more only delays the newest.
    in_flight: Option<InFlight>,
    cache: HashMap<Vec<StrokeId>, Vec<Recognized>>,
    /// Stroke sets whose alternatives were asked for (at most once each).
    asked_alternatives: HashSet<Vec<StrokeId>>,
    /// Insertion order of `cache`, oldest first.
    cache_order: Vec<Vec<StrokeId>>,
    /// The last edit was an erasure the user made (a scribble, an eraser,
    /// Clear), so the undo shortcut brings the ink back.
    erased: bool,
}

impl InkSession {
    pub fn new() -> InkSession {
        InkSession::default()
    }

    pub fn document(&self) -> &InkDocument {
        &self.doc
    }

    /// Adds a finished stroke. Returns false for an empty one.
    pub fn add_stroke(&mut self, points: Vec<Point>) -> bool {
        let added = self.doc.add_stroke(points).is_some();
        if added {
            self.relayout();
        }
        added
    }

    /// Adds a finished stroke, unless `scribbles_erase` and it scribbles
    /// over ink: then it erases what it covers, as one undoable edit, and
    /// is not kept. A scribble over nothing is ink.
    pub fn add_ink(&mut self, points: Vec<Point>, scribbles_erase: bool) -> Added {
        if scribbles_erase && crate::erase::is_scribble(&points) {
            let covered = crate::erase::scribbled_over(&points, self.doc.strokes());
            if !covered.is_empty() {
                return Added::Erased(self.erase(&covered));
            }
        }
        if self.add_stroke(points) {
            Added::Stroke
        } else {
            Added::Nothing
        }
    }

    /// Erases every stroke an eraser path touches, as one undoable edit.
    /// Returns how many.
    pub fn erase_along(&mut self, path: &[Point]) -> usize {
        let touched = crate::erase::touched(path, self.doc.strokes());
        self.erase(&touched)
    }

    fn erase(&mut self, ids: &[StrokeId]) -> usize {
        let n = self.doc.erase(ids);
        if n > 0 {
            self.relayout();
            self.erased = true;
        }
        n
    }

    pub fn undo(&mut self) -> bool {
        let done = self.doc.undo();
        if done {
            self.relayout();
        }
        done
    }

    pub fn redo(&mut self) -> bool {
        let done = self.doc.redo();
        if done {
            self.relayout();
        }
        done
    }

    /// Erases all ink, as one undoable edit.
    pub fn clear(&mut self) {
        if !self.doc.is_empty() {
            self.doc.clear();
            self.relayout();
            self.erased = true;
        }
    }

    /// Whether the pad's undo shortcut should undo here rather than reach
    /// the application: while there is ink, and after an erasure that
    /// emptied the pad (so the key brings the ink back). Not once the last
    /// stroke was undone, nor after the pad was cleared for an insert:
    /// there the application's own undo is wanted.
    pub fn wants_undo_key(&self) -> bool {
        !self.doc.is_empty() || self.erased
    }

    fn relayout(&mut self) {
        self.erased = false;
        self.doc.relayout(&SingleExpression);
        // New regions whose strokes were recognized before need no request.
        let dirty: Vec<RegionId> = self
            .doc
            .dirty_regions()
            .into_iter()
            .map(|(_, r)| r)
            .collect();
        for id in dirty {
            if let Some(region) = self.doc.region_mut(id)
                && let Some(cached) = self.cache.get(&region.strokes)
            {
                region.state = RecognitionState::Done(cached.clone());
            }
        }
    }

    /// The next region to recognize, marked as pending; `None` while a
    /// request is out or when nothing needs recognizing.
    pub fn next_request(&mut self) -> Option<RecognitionRequest> {
        if self.in_flight.is_some() {
            return None;
        }
        let (_, id) = self.doc.dirty_regions().into_iter().next()?;
        let strokes: Vec<Stroke> = self.doc.region_strokes(id).into_iter().cloned().collect();
        let region = self.doc.region_mut(id)?;
        region.state = RecognitionState::Pending;
        self.in_flight = Some(InFlight {
            region: id,
            strokes: region.strokes.clone(),
            alternatives: false,
        });
        Some(RecognitionRequest {
            region: id,
            strokes,
            max_candidates: 1,
        })
    }

    /// The second round: a request for more candidates for a region that
    /// shows its first answer. Their answers come after the ones shown, so
    /// nothing the user may be about to pick moves. `None` while a request
    /// is out, while any region still needs its first answer, and once
    /// every region has been asked. Pads ask once the pen has rested a
    /// while longer, so the next stroke's recognition is not held up.
    pub fn next_alternatives(&mut self) -> Option<RecognitionRequest> {
        if self.in_flight.is_some() || !self.doc.dirty_regions().is_empty() {
            return None;
        }
        let (id, ids) = self
            .doc
            .blocks()
            .iter()
            .flat_map(|b| b.regions.iter())
            .find(|r| {
                matches!(r.state, RecognitionState::Done(_))
                    && !self.asked_alternatives.contains(&r.strokes)
            })
            .map(|r| (r.id, r.strokes.clone()))?;
        let strokes: Vec<Stroke> = self.doc.region_strokes(id).into_iter().cloned().collect();
        self.asked_alternatives.insert(ids.clone());
        self.in_flight = Some(InFlight {
            region: id,
            strokes: ids,
            alternatives: true,
        });
        Some(RecognitionRequest {
            region: id,
            strokes,
            max_candidates: ALTERNATIVES,
        })
    }

    /// Hands back the answer for `region`. Answers for regions that changed
    /// meanwhile are cached but not shown. Every request must be finished,
    /// with an error if the recognizer failed or timed out, or no further
    /// requests are issued.
    pub fn finish(&mut self, region: RegionId, result: Result<Vec<Recognized>, String>) {
        let Some(InFlight {
            region: id,
            strokes,
            alternatives,
        }) = self.in_flight.take_if(|f| f.region == region)
        else {
            return; // not the request that is out: ignore
        };
        if alternatives {
            // Failing to find more is not worth telling the user about.
            if let Ok(more) = result {
                if let Some(r) = self.doc.region_mut(id)
                    && let RecognitionState::Done(shown) = &r.state
                {
                    r.state = RecognitionState::Done(merged(shown, &more));
                }
                if let Some(cached) = self.cache.get(&strokes) {
                    let all = merged(cached, &more);
                    self.remember(strokes, all);
                }
            }
            return;
        }
        if let Some(r) = self.doc.region_mut(id)
            && r.state == RecognitionState::Pending
        {
            r.state = match &result {
                Ok(c) => RecognitionState::Done(c.clone()),
                Err(e) => RecognitionState::Failed(e.clone()),
            };
        }
        if let Ok(candidates) = result {
            // The ink may have come back to these strokes as a new region
            // (an undo while recognizing): answer it too.
            let dirty: Vec<RegionId> = self
                .doc
                .dirty_regions()
                .into_iter()
                .map(|(_, r)| r)
                .collect();
            for d in dirty {
                if let Some(r) = self.doc.region_mut(d)
                    && r.strokes == strokes
                {
                    r.state = RecognitionState::Done(candidates.clone());
                }
            }
            self.remember(strokes, candidates);
        }
    }

    fn remember(&mut self, strokes: Vec<StrokeId>, candidates: Vec<Recognized>) {
        if self.cache.insert(strokes.clone(), candidates).is_none() {
            self.cache_order.push(strokes);
            if self.cache_order.len() > CACHE_LIMIT {
                let oldest = self.cache_order.remove(0);
                self.cache.remove(&oldest);
                self.asked_alternatives.remove(&oldest);
            }
        }
    }

    /// The candidates for the current ink, best first: empty until it is
    /// recognized.
    pub fn candidates(&self) -> Vec<String> {
        let Some(block) = self.doc.blocks().first() else {
            return Vec::new();
        };
        if assemble(block).is_none() {
            return Vec::new();
        }
        // One expression: its region's candidates in order.
        match block.regions.first().map(|r| &r.state) {
            Some(RecognitionState::Done(c)) => {
                let mut out: Vec<String> = Vec::new();
                for r in c {
                    if !r.latex.is_empty() && !out.contains(&r.latex) {
                        out.push(r.latex.clone());
                    }
                }
                out
            }
            _ => Vec::new(),
        }
    }

    pub fn status(&self) -> Status {
        let Some(block) = self.doc.blocks().first() else {
            return Status::Empty;
        };
        for region in &block.regions {
            match &region.state {
                RecognitionState::Dirty | RecognitionState::Pending => return Status::Recognizing,
                RecognitionState::Failed(e) => return Status::Failed(e.clone()),
                RecognitionState::Done(_) => {}
            }
        }
        if self.candidates().is_empty() {
            Status::Failed("nothing recognized".into())
        } else {
            Status::Ready
        }
    }

    /// Takes candidate `index` as corrected by the user: returns the
    /// candidate and the text to commit (trimmed), and clears the canvas as
    /// `take` does. `None`, changing nothing, when there is no such
    /// candidate or the correction is empty.
    pub fn take_corrected(&mut self, index: usize, text: &str) -> Option<(String, String)> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let candidate = self.take(index)?;
        Some((candidate, text.to_owned()))
    }

    /// Takes candidate `index` to commit, and clears the canvas for the
    /// next formula (undoable).
    pub fn take(&mut self, index: usize) -> Option<String> {
        let text = self.candidates().into_iter().nth(index)?;
        self.clear();
        self.erased = false;
        Some(text)
    }
}

/// `shown`, then the candidates of `more` it does not have yet.
fn merged(shown: &[Recognized], more: &[Recognized]) -> Vec<Recognized> {
    let mut all = shown.to_vec();
    for m in more {
        if !all.iter().any(|r| r.latex == m.latex) {
            all.push(m.clone());
        }
    }
    all
}

/// Whether the pad closes once a formula is inserted: always when it was
/// opened for one formula, otherwise unless the user pinned it open for
/// more.
pub fn closes_after_insert(pinned: bool, once: bool) -> bool {
    once || !pinned
}

#[cfg(test)]
mod tests;
