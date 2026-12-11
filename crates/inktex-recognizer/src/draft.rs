//! Greedy decoding that checks a draft: tokens the answer probably
//! contains, such as the previous answer while the user is still writing.
//!
//! Each decoder run feeds the last accepted token followed by a proposal
//! from the draft, and gets the next-token logits after every one of them.
//! The model's own choice is taken at each position, and the run goes on
//! along the proposal only while the proposal agrees with it. The result is
//! the same as plain greedy decoding (up to rounding); a good draft only
//! means fewer runs, which cost little more for several tokens than for one
//! because decoding a step is bound by reading the weights.
//!
//! The decoder is a closure, so the search is tested without a model. It
//! is called with the number of fed positions its cache must keep (the
//! rest were proposals that turned out wrong) and the tokens to feed; it
//! returns one row of logits per fed token.

use ndarray::{Array2, ArrayView1};

use crate::beam::Hypothesis;

/// The most draft tokens checked in one run.
pub const PROPOSAL: usize = 12;

/// Tokens matched to find the place in the draft after a difference.
pub const WINDOW: usize = 3;

/// What the draft proposes after `seq`, the tokens accepted so far: while
/// `seq` is a prefix of the draft, what follows it; otherwise what follows
/// the last `WINDOW` tokens of `seq` where they occur in the draft, the
/// occurrence nearest to where `seq` has got to. At most `PROPOSAL` tokens.
pub fn propose<'d>(seq: &[i64], draft: &'d [i64]) -> &'d [i64] {
    let take = |from: usize| &draft[from..draft.len().min(from + PROPOSAL)];
    if draft.starts_with(seq) {
        return take(seq.len());
    }
    if seq.len() < WINDOW || draft.len() < WINDOW {
        return &[];
    }
    let window = &seq[seq.len() - WINDOW..];
    let here = seq.len() - WINDOW;
    draft
        .windows(WINDOW)
        .enumerate()
        .filter(|(_, w)| *w == window)
        .map(|(j, _)| j)
        .min_by_key(|&j| j.abs_diff(here))
        .map_or(&[], |j| take(j + WINDOW))
}

/// Greedy decoding of at most `max_tokens` tokens, checking `draft` on
/// the way. Returns the tokens (without the start and end tokens) and
/// their mean log-probability, the end token included.
pub fn greedy<E>(
    max_tokens: usize,
    start: i64,
    end: i64,
    draft: &[i64],
    mut step: impl FnMut(usize, &[i64]) -> Result<Array2<f32>, E>,
) -> Result<Hypothesis, E> {
    let mut seq: Vec<i64> = Vec::new();
    let mut sum = 0.0f64;
    let mut feed = vec![start];
    while seq.len() < max_tokens {
        feed.extend_from_slice(propose(&seq, draft));
        // Every fed position but the last token's is already accepted.
        let logits = step(seq.len(), &feed)?;
        let mut r = 1;
        let own = loop {
            let (token, logp) = best(logits.row(r - 1));
            sum += logp;
            if token == end {
                return Ok(finish(seq, sum));
            }
            seq.push(token);
            // The proposal ends or is wrong here: the model's own token is
            // fed next.
            if seq.len() >= max_tokens || r == feed.len() || feed[r] != token {
                break token;
            }
            r += 1;
        };
        feed = vec![own];
    }
    Ok(finish(seq, sum))
}

fn finish(ids: Vec<i64>, sum: f64) -> Hypothesis {
    let score = sum / (ids.len() + 1) as f64;
    Hypothesis { ids, score }
}

/// The most likely token of a row of logits and its log-probability.
fn best(row: ArrayView1<'_, f32>) -> (i64, f64) {
    let (best, top) = row
        .iter()
        .copied()
        .enumerate()
        .fold(
            (0, f32::NEG_INFINITY),
            |b, (i, v)| if v > b.1 { (i, v) } else { b },
        );
    let sum: f64 = row.iter().map(|&v| f64::from(v - top).exp()).sum();
    (best as i64, -sum.ln())
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 0;
    const END: i64 = 1;

    #[test]
    fn a_prefix_of_the_draft_proposes_what_follows() {
        assert_eq!(propose(&[], &[5, 6, 7]), [5, 6, 7]);
        assert_eq!(propose(&[5], &[5, 6, 7]), [6, 7]);
        assert_eq!(propose(&[5, 6, 7], &[5, 6, 7]), [] as [i64; 0]);
        let long: Vec<i64> = (10..40).collect();
        assert_eq!(propose(&[], &long).len(), PROPOSAL);
    }

    #[test]
    fn after_a_difference_the_window_finds_the_place_again() {
        // The new answer has 9 where the draft has 6, then goes on alike.
        let draft = [5, 6, 7, 8, 9, 10, 11];
        assert_eq!(propose(&[5, 9], &draft), [] as [i64; 0]);
        assert_eq!(propose(&[5, 9, 7, 8, 9], &draft), [10, 11]);
        // The nearest of several occurrences.
        let draft = [2, 3, 4, 50, 2, 3, 4, 60];
        assert_eq!(propose(&[9, 9, 9, 9, 2, 3, 4], &draft), [60]);
        assert_eq!(
            propose(&[2, 3, 4], &[7, 2, 3, 4, 50, 2, 3, 4, 60]),
            [50, 2, 3, 4, 60]
        );
    }

    /// A decoder that knows the answer, so every row's best token is the
    /// next token of `answer` after the fed ones, and that checks the cache
    /// it is told to keep against the tokens it really saw.
    fn oracle(
        answer: Vec<i64>,
        runs: &mut usize,
    ) -> impl FnMut(usize, &[i64]) -> Result<Array2<f32>, ()> + '_ {
        let mut cache: Vec<i64> = Vec::new();
        move |keep, feed| {
            *runs += 1;
            assert!(keep <= cache.len(), "keep {keep} of {}", cache.len());
            cache.truncate(keep);
            cache.extend_from_slice(feed);
            let mut logits = Array2::zeros((feed.len(), 50));
            for r in 0..feed.len() {
                // Tokens so far, without the start token.
                let so_far = &cache[1..cache.len() - feed.len() + r + 1];
                let next = if answer.starts_with(so_far) {
                    answer.get(so_far.len()).copied().unwrap_or(END)
                } else {
                    END
                };
                logits[[r, next as usize]] = 10.0;
            }
            Ok(logits)
        }
    }

    fn decode(answer: &[i64], draft: &[i64]) -> (Vec<i64>, usize) {
        let mut runs = 0;
        let h = greedy(100, START, END, draft, oracle(answer.to_vec(), &mut runs)).unwrap();
        (h.ids, runs)
    }

    #[test]
    fn without_a_draft_every_token_is_a_run() {
        assert_eq!(decode(&[5, 6, 7], &[]), (vec![5, 6, 7], 4));
    }

    #[test]
    fn a_right_draft_is_checked_in_one_run() {
        assert_eq!(decode(&[5, 6, 7], &[5, 6, 7]), (vec![5, 6, 7], 1));
    }

    #[test]
    fn a_draft_that_grew_needs_runs_only_for_the_new_tokens() {
        assert_eq!(decode(&[5, 6, 7, 8], &[5, 6, 7]), (vec![5, 6, 7, 8], 2));
    }

    #[test]
    fn a_draft_with_a_difference_is_picked_up_again() {
        // One run up to the difference (6 → 9), three more while the
        // window holds the difference, then one for the rest.
        let (ids, runs) = decode(&[5, 9, 7, 8, 10, 11, 12], &[5, 6, 7, 8, 10, 11, 12]);
        assert_eq!(ids, [5, 9, 7, 8, 10, 11, 12]);
        assert_eq!(runs, 5);
    }

    #[test]
    fn a_wrong_draft_still_gives_the_answer() {
        let (ids, runs) = decode(&[5, 6, 7], &[20, 21, 22, 23]);
        assert_eq!(ids, [5, 6, 7]);
        assert_eq!(runs, 4);
    }

    #[test]
    fn the_token_limit_holds_with_a_long_draft() {
        let answer: Vec<i64> = (10..40).collect();
        let mut runs = 0;
        let h = greedy(5, START, END, &answer, oracle(answer.clone(), &mut runs)).unwrap();
        assert_eq!(h.ids, [10, 11, 12, 13, 14]);
    }

    #[test]
    fn the_score_is_the_mean_log_probability() {
        let (ids, _) = decode(&[5], &[5]);
        assert_eq!(ids, [5]);
        let mut runs = 0;
        let h = greedy(10, START, END, &[5], oracle(vec![5], &mut runs)).unwrap();
        // Both tokens (5 and the end) have probability e^10 / (e^10 + 49).
        let p = (10f64.exp() / (10f64.exp() + 49.0)).ln();
        assert!((h.score - p).abs() < 1e-9, "{}", h.score);
    }
}
