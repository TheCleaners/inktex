use super::*;
use proptest::prelude::*;

fn line(x: f64) -> Vec<Point> {
    vec![Point::new(x, 0.0, 0.0), Point::new(x + 5.0, 10.0, 16.0)]
}

/// A fake recognizer: the answer names the strokes it saw.
fn answer(req: &RecognitionRequest) -> Vec<Recognized> {
    vec![Recognized {
        latex: names(req.strokes.iter().map(|s| s.id)),
        score: 1.0,
    }]
}

fn names(ids: impl Iterator<Item = StrokeId>) -> String {
    ids.map(|s| s.0.to_string()).collect::<Vec<_>>().join(",")
}

fn current(session: &InkSession) -> String {
    names(session.document().strokes().keys().copied())
}

fn recognize(session: &mut InkSession) {
    while let Some(req) = session.next_request() {
        let a = answer(&req);
        session.finish(req.region, Ok(a));
    }
}

#[test]
fn empty_session() {
    let mut s = InkSession::new();
    assert_eq!(s.status(), Status::Empty);
    assert_eq!(s.next_request(), None);
    assert!(s.candidates().is_empty());
    assert!(!s.add_stroke(Vec::new()));
    assert_eq!(s.take(0), None);
}

#[test]
fn recognize_then_take() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    s.add_stroke(line(10.0));
    assert_eq!(s.status(), Status::Recognizing);
    recognize(&mut s);
    assert_eq!(s.status(), Status::Ready);
    assert_eq!(s.candidates(), ["0,1"]);
    assert_eq!(s.take(0).as_deref(), Some("0,1"));
    assert_eq!(s.status(), Status::Empty);
    // Taking clears undoably.
    assert!(s.undo());
    assert_eq!(s.candidates(), ["0,1"]);
}

#[test]
fn one_request_at_a_time() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    let first = s.next_request().unwrap();
    s.add_stroke(line(10.0));
    assert_eq!(s.next_request(), None, "still waiting for the first");
    s.finish(first.region, Ok(answer(&first)));
    let second = s.next_request().unwrap();
    assert_eq!(second.strokes.len(), 2);
}

#[test]
fn stale_results_are_not_shown_but_kept_for_undo() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    let req = s.next_request().unwrap();
    s.add_stroke(line(10.0)); // the ink changes while recognizing
    s.finish(req.region, Ok(answer(&req)));
    assert!(s.candidates().is_empty(), "the stale answer must not show");
    assert_eq!(s.status(), Status::Recognizing);
    recognize(&mut s);
    assert_eq!(s.candidates(), ["0,1"]);
    // Undo back to the first stroke: its answer is known already.
    s.undo();
    assert_eq!(s.candidates(), ["0"]);
    assert_eq!(s.next_request(), None);
}

#[test]
fn a_late_answer_serves_ink_that_came_back() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    let req = s.next_request().unwrap();
    s.add_stroke(line(10.0));
    s.undo(); // back to the first stroke, as a new region
    s.finish(req.region, Ok(answer(&req)));
    assert_eq!(s.candidates(), ["0"]);
    assert_eq!(s.next_request(), None, "no second recognition needed");
}

#[test]
fn failures_and_unknown_answers() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    let req = s.next_request().unwrap();
    s.finish(RegionId(9999), Ok(Vec::new())); // not the request that is out
    assert_eq!(s.next_request(), None);
    s.finish(req.region, Err("recognizer timed out".into()));
    assert_eq!(s.status(), Status::Failed("recognizer timed out".into()));
    // An empty answer is a failure too, and drawing more retries.
    s.add_stroke(line(10.0));
    let req = s.next_request().unwrap();
    s.finish(req.region, Ok(Vec::new()));
    assert!(matches!(s.status(), Status::Failed(_)));
}

#[test]
fn duplicate_and_empty_candidates_are_dropped() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    let req = s.next_request().unwrap();
    let c = |l: &str| Recognized {
        latex: l.into(),
        score: 0.0,
    };
    s.finish(req.region, Ok(vec![c("x"), c(""), c("x"), c("y")]));
    assert_eq!(s.candidates(), ["x", "y"]);
}

#[derive(Clone, Debug)]
enum Op {
    Draw,
    Undo,
    Redo,
    Clear,
    Request,
    Answer,
    Fail,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => Just(Op::Draw),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
        1 => Just(Op::Clear),
        3 => Just(Op::Request),
        3 => Just(Op::Answer),
        1 => Just(Op::Fail),
    ]
}

proptest! {
    /// Whatever the interleaving of edits and late answers: shown
    /// candidates always describe exactly the current ink, and once the
    /// recognizer keeps answering, the ink always ends up recognized.
    #[test]
    fn candidates_match_the_ink(ops in prop::collection::vec(op(), 0..60)) {
        let mut s = InkSession::new();
        let mut out: Option<RecognitionRequest> = None;
        let mut x = 0.0;
        for op in ops {
            match op {
                Op::Draw => { x += 10.0; s.add_stroke(line(x)); }
                Op::Undo => { s.undo(); }
                Op::Redo => { s.redo(); }
                Op::Clear => s.clear(),
                Op::Request => {
                    if let Some(req) = s.next_request() {
                        prop_assert!(out.is_none(), "two requests out");
                        out = Some(req);
                    }
                }
                Op::Answer => if let Some(req) = out.take() {
                    let a = answer(&req);
                    s.finish(req.region, Ok(a));
                },
                Op::Fail => if let Some(req) = out.take() {
                    s.finish(req.region, Err("failed".into()));
                },
            }
            let shown = s.candidates();
            if let Some(first) = shown.first() {
                prop_assert_eq!(first, &current(&s));
            }
        }
        // Drain: answer what is out, then keep recognizing.
        if let Some(req) = out.take() {
            let a = answer(&req);
            s.finish(req.region, Ok(a));
        }
        recognize(&mut s);
        match s.status() {
            Status::Empty => prop_assert!(s.document().is_empty()),
            Status::Ready => prop_assert_eq!(s.candidates(), vec![current(&s)]),
            // A failure for the current ink stays until the ink changes.
            Status::Failed(_) => {}
            Status::Recognizing => prop_assert!(false, "stuck recognizing"),
        }
    }
}

#[test]
fn the_pad_closes_after_an_insert_unless_pinned() {
    assert!(closes_after_insert(false, false));
    assert!(!closes_after_insert(true, false));
    // Opened for one formula: closes even when pinned.
    assert!(closes_after_insert(true, true));
    assert!(closes_after_insert(false, true));
}

fn zigzag(x0: f64, x1: f64, n: usize) -> Vec<Point> {
    (0..=n)
        .map(|i| Point::new(if i % 2 == 0 { x0 } else { x1 }, 2.0 + i as f64, i as f64))
        .collect()
}

#[test]
fn a_scribble_over_ink_erases_it_and_undo_brings_it_back() {
    let mut s = InkSession::new();
    assert_eq!(s.add_ink(line(10.0), true), Added::Stroke);
    assert_eq!(s.add_ink(zigzag(0.0, 30.0, 6), true), Added::Erased(1));
    assert!(s.document().is_empty());
    assert_eq!(s.status(), Status::Empty);
    assert!(s.undo());
    assert_eq!(s.document().strokes().len(), 1);
}

#[test]
fn a_scribble_over_nothing_or_turned_off_is_ink() {
    let mut s = InkSession::new();
    assert_eq!(s.add_ink(zigzag(0.0, 30.0, 6), true), Added::Stroke);
    let mut s = InkSession::new();
    s.add_ink(line(10.0), true);
    assert_eq!(s.add_ink(zigzag(0.0, 30.0, 6), false), Added::Stroke);
    assert_eq!(s.document().strokes().len(), 2);
}

#[test]
fn an_eraser_path_erases_what_it_touches() {
    let mut s = InkSession::new();
    s.add_ink(line(10.0), true);
    s.add_ink(line(100.0), true);
    let across = vec![Point::new(12.0, -5.0, 0.0), Point::new(12.0, 20.0, 10.0)];
    assert_eq!(s.erase_along(&across), 1);
    assert_eq!(s.document().strokes().len(), 1);
    assert_eq!(s.erase_along(&across), 0);
    assert!(s.undo());
    assert_eq!(s.document().strokes().len(), 2);
}

#[test]
fn the_undo_key_stays_after_erasing_but_not_after_an_insert() {
    let mut s = InkSession::new();
    assert!(!s.wants_undo_key());
    s.add_ink(line(10.0), true);
    assert!(s.wants_undo_key());
    s.erase_along(&[Point::new(12.0, -5.0, 0.0), Point::new(12.0, 20.0, 10.0)]);
    assert!(s.document().is_empty());
    assert!(s.wants_undo_key(), "Ctrl+Z brings back what was erased");
    s.undo();
    let req = s.next_request().unwrap();
    s.finish(req.region, Ok(answer(&req)));
    assert!(s.take(0).is_some());
    assert!(
        !s.wants_undo_key(),
        "after an insert the application's undo is wanted"
    );
    s.add_ink(line(10.0), true);
    assert!(s.wants_undo_key());
    // Undoing the last stroke hands the key back, though there is more
    // to undo (the insert's clear).
    s.undo();
    assert!(!s.wants_undo_key());
    s.add_ink(line(10.0), true);
    s.clear();
    assert!(s.wants_undo_key(), "Clear is an erasure too");
}

#[test]
fn a_corrected_candidate_is_taken_with_the_correction() {
    let mut s = InkSession::new();
    s.add_ink(line(10.0), true);
    let req = s.next_request().unwrap();
    s.finish(req.region, Ok(answer(&req)));
    let candidate = s.candidates()[0].clone();
    assert_eq!(
        s.take_corrected(0, "   "),
        None,
        "an empty correction takes nothing"
    );
    assert_eq!(s.take_corrected(1, "x"), None, "no such candidate");
    assert!(!s.document().is_empty());
    assert_eq!(
        s.take_corrected(0, " 3+22i\n"),
        Some((candidate, "3+22i".to_owned()))
    );
    assert!(s.document().is_empty());
}

fn alternatives(latex: &[&str]) -> Vec<Recognized> {
    latex
        .iter()
        .map(|l| Recognized {
            latex: (*l).into(),
            score: 0.5,
        })
        .collect()
}

#[test]
fn the_first_round_asks_for_one_answer_the_second_for_more() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    assert_eq!(s.next_alternatives(), None, "no first answer yet");
    let first = s.next_request().unwrap();
    assert_eq!(first.max_candidates, 1);
    assert_eq!(s.next_alternatives(), None, "a request is out");
    s.finish(first.region, Ok(answer(&first)));
    let more = s.next_alternatives().unwrap();
    assert_eq!(more.max_candidates, ALTERNATIVES);
    assert_eq!(more.region, first.region);
    assert_eq!(more.strokes, first.strokes);
    assert_eq!(s.status(), Status::Ready, "the answer stays up meanwhile");
    assert_eq!(s.next_request(), None, "one request at a time");
    s.finish(more.region, Ok(alternatives(&["y", "0", "z"])));
    // The shown answer stays first; repeats are dropped.
    assert_eq!(s.candidates(), ["0", "y", "z"]);
    assert_eq!(s.next_alternatives(), None, "asked once");
}

#[test]
fn alternatives_wait_for_new_ink_to_be_recognized() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    recognize(&mut s);
    s.add_stroke(line(10.0));
    assert_eq!(s.next_alternatives(), None, "the new ink comes first");
    recognize(&mut s);
    let more = s.next_alternatives().unwrap();
    assert_eq!(more.strokes.len(), 2);
}

#[test]
fn alternatives_for_ink_that_changed_meanwhile_are_kept_for_undo() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    recognize(&mut s);
    let more = s.next_alternatives().unwrap();
    s.add_stroke(line(10.0));
    s.finish(more.region, Ok(alternatives(&["y"])));
    assert!(s.candidates().is_empty(), "not shown for the new ink");
    recognize(&mut s);
    assert_eq!(s.candidates(), ["0,1"]);
    assert!(s.undo());
    assert_eq!(s.candidates(), ["0", "y"]);
    assert_eq!(
        s.next_alternatives(),
        None,
        "already asked for these strokes"
    );
}

#[test]
fn failing_to_find_alternatives_keeps_the_answer() {
    let mut s = InkSession::new();
    s.add_stroke(line(0.0));
    recognize(&mut s);
    let more = s.next_alternatives().unwrap();
    s.finish(more.region, Err("the recognizer timed out".into()));
    assert_eq!(s.status(), Status::Ready);
    assert_eq!(s.candidates(), ["0"]);
    assert_eq!(s.next_alternatives(), None);
}
