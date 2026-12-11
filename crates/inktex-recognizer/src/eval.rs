//! Measuring recognition against labelled ink: what `inktex-recognizer
//! eval` reports.
//!
//! Two LaTeX strings can differ and still mean the same formula (`x^2` and
//! `x^{2}`, spacing, `\left(` and `(`). Exact matches are counted as
//! they are, and also after [`normalize`], which removes those
//! differences; the token error rate is the edit distance between the
//! normalized token sequences, over the label's length.

/// LaTeX split into tokens: a command (`\alpha`, `\{`), or one character.
/// Whitespace is dropped.
pub fn tokens(latex: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = latex.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c != '\\' {
            out.push(c.to_string());
            continue;
        }
        let mut cmd = String::from('\\');
        match chars.peek() {
            Some(n) if n.is_ascii_alphabetic() => {
                while let Some(n) = chars.peek().filter(|n| n.is_ascii_alphabetic()) {
                    cmd.push(*n);
                    chars.next();
                }
            }
            Some(_) => cmd.push(chars.next().expect("peeked")),
            None => {}
        }
        out.push(cmd);
    }
    out
}

/// Commands that change nothing but size or spacing.
const IGNORED: &[&str] = &[
    "\\left",
    "\\right",
    "\\big",
    "\\Big",
    "\\bigg",
    "\\Bigg",
    "\\bigl",
    "\\bigr",
    "\\Bigl",
    "\\Bigr",
    "\\,",
    "\\;",
    "\\:",
    "\\!",
    "\\ ",
    "\\quad",
    "\\qquad",
    "\\displaystyle",
    "\\textstyle",
];

/// Tokens of `latex` with differences that do not change the formula
/// removed: sizing and spacing commands, and braces around a single token
/// after `^` or `_` (`x^{2}` is `x^2`).
pub fn normalize(latex: &str) -> Vec<String> {
    let toks: Vec<String> = tokens(latex)
        .into_iter()
        .filter(|t| !IGNORED.contains(&t.as_str()))
        .collect();
    let mut out: Vec<String> = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        let after_script = matches!(out.last().map(String::as_str), Some("^" | "_"));
        if after_script
            && toks[i] == "{"
            && toks.get(i + 2).is_some_and(|t| t == "}")
            && toks.get(i + 1).is_some_and(|t| t != "{" && t != "}")
        {
            out.push(toks[i + 1].clone());
            i += 3;
            continue;
        }
        out.push(toks[i].clone());
        i += 1;
    }
    out
}

/// Edit distance (insertions, deletions, substitutions) between token
/// sequences.
pub fn edit_distance(a: &[String], b: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (diag + usize::from(x != y))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diag = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// One labelled file's result.
#[derive(Clone, Debug)]
pub struct Sample {
    pub label: String,
    /// Candidates, best first.
    pub candidates: Vec<String>,
    pub millis: f64,
}

impl Sample {
    pub fn best(&self) -> &str {
        self.candidates.first().map_or("", String::as_str)
    }

    pub fn exact(&self) -> bool {
        self.best() == self.label
    }

    pub fn normalized(&self) -> bool {
        normalize(self.best()) == normalize(&self.label)
    }

    /// Whether any candidate matches, after normalizing.
    pub fn in_candidates(&self) -> bool {
        let label = normalize(&self.label);
        self.candidates.iter().any(|c| normalize(c) == label)
    }
}

/// Totals over samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub count: usize,
    pub exact: usize,
    pub normalized: usize,
    pub in_candidates: usize,
    /// Token edits over label tokens, over all samples.
    pub token_error_rate: f64,
    pub mean_ms: f64,
    pub median_ms: f64,
    pub p90_ms: f64,
}

pub fn summarize(samples: &[Sample]) -> Summary {
    let (mut edits, mut label_tokens) = (0usize, 0usize);
    for s in samples {
        let label = normalize(&s.label);
        edits += edit_distance(&normalize(s.best()), &label);
        label_tokens += label.len();
    }
    let mut times: Vec<f64> = samples.iter().map(|s| s.millis).collect();
    times.sort_by(f64::total_cmp);
    let at = |q: f64| {
        if times.is_empty() {
            0.0
        } else {
            times[((times.len() - 1) as f64 * q).round() as usize]
        }
    };
    Summary {
        count: samples.len(),
        exact: samples.iter().filter(|s| s.exact()).count(),
        normalized: samples.iter().filter(|s| s.normalized()).count(),
        in_candidates: samples.iter().filter(|s| s.in_candidates()).count(),
        token_error_rate: if label_tokens == 0 {
            0.0
        } else {
            edits as f64 / label_tokens as f64
        },
        mean_ms: if times.is_empty() {
            0.0
        } else {
            times.iter().sum::<f64>() / times.len() as f64
        },
        median_ms: at(0.5),
        p90_ms: at(0.9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn tokenizes_commands_and_characters() {
        assert_eq!(
            tokens(r"\frac{a}{2} + \{x\}\,"),
            s(&[
                r"\frac", "{", "a", "}", "{", "2", "}", "+", r"\{", "x", r"\}", r"\,"
            ])
        );
        assert_eq!(tokens("\\"), s(&["\\"]));
    }

    #[test]
    fn normalizing_removes_harmless_differences() {
        assert_eq!(normalize("x^{2}"), normalize("x^2"));
        assert_eq!(normalize(r"\left( a \right)"), normalize("(a)"));
        assert_eq!(normalize(r"a\,b"), normalize("ab"));
        assert_ne!(normalize("x^{10}"), normalize("x^10"));
        assert_ne!(normalize(r"\frac{1}{2}"), normalize("1/2"));
    }

    #[test]
    fn edit_distance_counts_token_edits() {
        assert_eq!(edit_distance(&s(&["a", "b", "c"]), &s(&["a", "c"])), 1);
        assert_eq!(edit_distance(&s(&["a"]), &s(&["b"])), 1);
        assert_eq!(edit_distance(&[], &s(&["a", "b"])), 2);
        assert_eq!(edit_distance(&s(&["a", "b"]), &s(&["a", "b"])), 0);
    }

    #[test]
    fn summarizes() {
        let sample = |label: &str, cands: &[&str], ms| Sample {
            label: label.into(),
            candidates: s(cands),
            millis: ms,
        };
        let sum = summarize(&[
            sample("x^{2}", &["x^{2}"], 100.0),
            sample("x^{2}", &["x^2"], 200.0),
            sample("a+b", &["a-b", "a+b"], 300.0),
            sample("ab", &[], 400.0),
        ]);
        assert_eq!(
            (sum.count, sum.exact, sum.normalized, sum.in_candidates),
            (4, 1, 2, 3)
        );
        // Edits: 0 + 0 + 1 (- for +) + 2 (nothing for a b), over 3+3+3+2 tokens.
        assert!((sum.token_error_rate - 3.0 / 11.0).abs() < 1e-9);
        assert_eq!(
            (sum.mean_ms, sum.median_ms, sum.p90_ms),
            (250.0, 300.0, 400.0)
        );
        assert_eq!(summarize(&[]).count, 0);
    }
}
