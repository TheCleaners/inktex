//! Beam search: the decoder scores the next token of several sequences at
//! once, and the best few continuations are kept at each step.
//!
//! The decoder is a closure, so the search is tested without a model. It is
//! called with one token per row and, for each row, the row of the previous
//! call that it continues (its parent): the closure reorders its cache by
//! the parents before scoring the tokens. It returns the next token's
//! logits, one row per sequence.

use ndarray::{Array2, ArrayView1};

/// A finished sequence: token ids without the start and end tokens, and its
/// score, the mean log-probability of its tokens (the end token included).
#[derive(Clone, Debug, PartialEq)]
pub struct Hypothesis {
    pub ids: Vec<i64>,
    pub score: f64,
}

/// Searches with `width` beams; the decoder always sees `width` rows (at
/// the first step they are all the start token). Returns at most `width`
/// hypotheses, best first. A width of 1 is greedy decoding.
///
/// Once the first hypothesis finishes after `n` tokens, the others get at
/// most `n / 2 + 2` more steps: the ink fixes roughly how long the formula
/// is, and a mean score can never rule out a beam that keeps repeating a
/// confident token.
pub fn search<E>(
    width: usize,
    max_tokens: usize,
    start: i64,
    end: i64,
    mut step: impl FnMut(&[i64], &[usize]) -> Result<Array2<f32>, E>,
) -> Result<Vec<Hypothesis>, E> {
    let width = width.max(1);
    // Live sequences and their summed log-probabilities.
    let mut live: Vec<(Vec<i64>, f64)> = vec![(Vec::new(), 0.0); width];
    let mut tokens = vec![start; width];
    let mut parents: Vec<usize> = (0..width).collect();
    let mut finished: Vec<Hypothesis> = Vec::new();
    let mut limit = max_tokens;
    for n in 0..max_tokens {
        if n >= limit {
            break;
        }
        let logits = step(&tokens, &parents)?;
        // The rows are identical at the first step: continue only one.
        let rows = if n == 0 { 1 } else { width };
        let mut options: Vec<(f64, usize, i64)> = Vec::with_capacity(rows * 2 * width);
        for (r, (_, sum)) in live.iter().enumerate().take(rows) {
            let row = logits.row(r);
            let lse = log_sum_exp(row);
            for (token, logit) in best(row, 2 * width) {
                options.push((sum + f64::from(logit) - lse, r, token as i64));
            }
        }
        options.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut next = Vec::with_capacity(width);
        tokens.clear();
        parents.clear();
        for (rank, &(sum, r, token)) in options.iter().enumerate() {
            if token == end {
                // An end among the best `width` finishes its sequence.
                if rank < width {
                    let ids = live[r].0.clone();
                    let score = sum / (ids.len() + 1) as f64;
                    finished.push(Hypothesis { ids, score });
                }
            } else {
                let mut ids = live[r].0.clone();
                ids.push(token);
                next.push((ids, sum));
                tokens.push(token);
                parents.push(r);
                if next.len() == width {
                    break;
                }
            }
        }
        live = next;
        if let Some(first) = finished.first()
            && limit == max_tokens
        {
            limit = (n + 1 + first.ids.len() / 2 + 2).min(max_tokens);
        }
        if live.is_empty() {
            break;
        }
        if finished.len() >= width {
            let worst = finished
                .iter()
                .map(|h| h.score)
                .fold(f64::INFINITY, f64::min);
            let hope = live
                .iter()
                .map(|(ids, sum)| sum / (ids.len() + 1) as f64)
                .fold(f64::NEG_INFINITY, f64::max);
            if hope <= worst {
                break;
            }
        }
    }
    // Cut off: unfinished sequences fill the places left, after every
    // finished one (their mean says nothing about how they would end).
    finished.sort_by(|a, b| b.score.total_cmp(&a.score));
    if finished.len() < width {
        let mut rest: Vec<Hypothesis> = live
            .into_iter()
            .map(|(ids, sum)| {
                let score = sum / (ids.len() + 1) as f64;
                Hypothesis { ids, score }
            })
            .collect();
        rest.sort_by(|a, b| b.score.total_cmp(&a.score));
        finished.extend(rest);
    }
    finished.truncate(width);
    Ok(finished)
}

fn log_sum_exp(row: ArrayView1<'_, f32>) -> f64 {
    let max = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f64 = row.iter().map(|&v| f64::from(v - max).exp()).sum();
    f64::from(max) + sum.ln()
}

/// The `n` largest logits of a row and their tokens, in no order.
fn best(row: ArrayView1<'_, f32>, n: usize) -> Vec<(usize, f32)> {
    let mut all: Vec<(usize, f32)> = row.iter().copied().enumerate().collect();
    let n = n.min(all.len());
    if n < all.len() {
        all.select_nth_unstable_by(n, |a, b| b.1.total_cmp(&a.1));
        all.truncate(n);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 0;
    const END: i64 = 1;
    const A: i64 = 2;
    const B: i64 = 3;
    const C: i64 = 4;

    /// A toy decoder over tokens {start, end, a, b, c}: given each row's
    /// sequence so far, the probabilities of the next token.
    fn decoder(
        model: impl Fn(&[i64]) -> [f32; 5],
    ) -> impl FnMut(&[i64], &[usize]) -> Result<Array2<f32>, ()> {
        let mut seqs: Vec<Vec<i64>> = Vec::new();
        move |tokens, parents| {
            let old = std::mem::take(&mut seqs);
            seqs = tokens
                .iter()
                .zip(parents)
                .map(|(&t, &p)| {
                    let mut s = old.get(p).cloned().unwrap_or_default();
                    if t != START {
                        s.push(t);
                    }
                    s
                })
                .collect();
            let mut logits = Array2::zeros((seqs.len(), 5));
            for (r, s) in seqs.iter().enumerate() {
                for (t, p) in model(s).into_iter().enumerate() {
                    logits[[r, t]] = p.max(1e-9).ln();
                }
            }
            Ok(logits)
        }
    }

    /// Greedy reading takes "a" (0.5) and then an unsure guess; "b" (0.4)
    /// leads to a sure "c": the better whole sequence.
    fn garden_path(s: &[i64]) -> [f32; 5] {
        match s {
            [] => [0.0, 0.0, 0.5, 0.4, 0.1],
            [A] => [0.0, 0.0, 0.3, 0.3, 0.4],
            [A, _] | [B, C] => [0.0, 1.0, 0.0, 0.0, 0.0],
            [B] => [0.0, 0.0, 0.0, 0.0, 1.0],
            _ => [0.0, 1.0, 0.0, 0.0, 0.0],
        }
    }

    #[test]
    fn width_one_is_greedy() {
        let found = search(1, 10, START, END, decoder(garden_path)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].ids, [A, C]);
    }

    #[test]
    fn beams_find_the_better_sequence_and_offer_others() {
        let found = search(3, 10, START, END, decoder(garden_path)).unwrap();
        let ids: Vec<_> = found.iter().map(|h| h.ids.clone()).collect();
        assert_eq!(ids[0], [B, C]);
        assert!(ids.contains(&vec![A, C]), "{ids:?}");
        assert!(found.windows(2).all(|w| w[0].score >= w[1].score));
        // log(0.4 · 1 · 1) over three tokens.
        assert!((found[0].score - 0.4f64.ln() / 3.0).abs() < 1e-6);
    }

    #[test]
    fn stops_at_the_token_limit() {
        // Never ends: always "a".
        let found = search(2, 4, START, END, decoder(|_| [0.0, 0.0, 0.9, 0.1, 0.0])).unwrap();
        assert_eq!(found[0].ids, [A, A, A, A]);
        assert!(found.iter().all(|h| h.ids.len() == 4));
    }

    #[test]
    fn a_beam_that_never_ends_is_cut_off_after_the_first_answer() {
        // "b" ends at once; "a" repeats itself with certainty, forever.
        let model = |s: &[i64]| match s {
            [] => [0.0, 0.0, 0.5, 0.5, 0.0],
            [B] => [0.0, 1.0, 0.0, 0.0, 0.0],
            _ => [0.0, 0.0, 1.0, 0.0, 0.0],
        };
        let mut calls = 0;
        let mut inner = decoder(model);
        let found = search(2, 500, START, END, |t: &[i64], p: &[usize]| {
            calls += 1;
            inner(t, p)
        })
        .unwrap();
        assert_eq!(found[0].ids, [B]);
        assert!(calls <= 5, "{calls} decoder calls");
    }

    #[test]
    fn the_decoder_always_gets_full_rows() {
        let mut calls = Vec::new();
        let mut inner = decoder(garden_path);
        search(3, 10, START, END, |t: &[i64], p: &[usize]| {
            calls.push((t.len(), p.len()));
            inner(t, p)
        })
        .unwrap();
        assert!(calls.iter().all(|&c| c == (3, 3)), "{calls:?}");
    }
}
