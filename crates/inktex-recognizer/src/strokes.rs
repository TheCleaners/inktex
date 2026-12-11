//! The ink file format: strokes as JSON, for fixtures, the evaluation set
//! and the command line.
//!
//! ```json
//! { "format": 1, "label": "x^{2}",
//!   "strokes": [ [[x, y, t_ms, pressure], …], … ] }
//! ```
//!
//! `label` (optional) is the expected LaTeX. `recognized` (optional) is
//! what the recognizer read when the label corrects it (a recording the
//! user corrected before inserting). Pressure is −1 when unknown.

use inktex_core::ink::{Point, STROKE_FORMAT_VERSION, Stroke, StrokeId};
use serde::{Deserialize, Serialize};

use crate::Error;

/// Limits on what one request or file may hold.
pub const MAX_STROKES: usize = 4096;
pub const MAX_POINTS: usize = 1 << 20;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InkFile {
    pub format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// What the recognizer read, when the label is the user's correction
    /// of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recognized: Option<String>,
    pub strokes: Vec<Vec<[f64; 4]>>,
}

impl InkFile {
    pub fn parse(json: &str) -> Result<InkFile, Error> {
        let f: InkFile =
            serde_json::from_str(json).map_err(|e| Error::new(format!("ink file: {e}")))?;
        if f.format != STROKE_FORMAT_VERSION {
            return Err(Error::new(format!(
                "ink file format {} (this build reads {STROKE_FORMAT_VERSION})",
                f.format
            )));
        }
        Ok(f)
    }

    pub fn to_strokes(&self) -> Result<Vec<Stroke>, Error> {
        to_strokes(
            self.strokes
                .iter()
                .map(|s| s.iter().map(|&[x, y, t, p]| (x, y, t, p)).collect()),
        )
    }
}

/// Validated strokes from `(x, y, t_ms, pressure)` tuples: finite numbers,
/// within the size limits, empty strokes dropped.
pub fn to_strokes(
    strokes: impl IntoIterator<Item = Vec<(f64, f64, f64, f64)>>,
) -> Result<Vec<Stroke>, Error> {
    let mut out = Vec::new();
    let mut points = 0usize;
    for (i, s) in strokes.into_iter().enumerate() {
        if i >= MAX_STROKES {
            return Err(Error::new(format!("more than {MAX_STROKES} strokes")));
        }
        points += s.len();
        if points > MAX_POINTS {
            return Err(Error::new(format!("more than {MAX_POINTS} points")));
        }
        if s.iter().any(|&(x, y, t, p)| {
            !(x.is_finite() && y.is_finite() && t.is_finite() && p.is_finite())
        }) {
            return Err(Error::new(format!("stroke {i} has a non-finite value")));
        }
        if s.is_empty() {
            continue;
        }
        out.push(Stroke {
            id: StrokeId(i as u32),
            points: s
                .into_iter()
                .map(|(x, y, t_ms, pressure)| Point {
                    x,
                    y,
                    t_ms,
                    pressure,
                })
                .collect(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates() {
        let f =
            InkFile::parse(r#"{"format":1,"label":"x","strokes":[[[0,0,0,-1],[1,1,8,0.5]],[]]}"#)
                .unwrap();
        assert_eq!(f.label.as_deref(), Some("x"));
        let corrected =
            InkFile::parse(r#"{"format":1,"label":"x","recognized":"y","strokes":[]}"#).unwrap();
        assert_eq!(corrected.recognized.as_deref(), Some("y"));
        let s = f.to_strokes().unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].points[1].pressure, 0.5);

        assert!(InkFile::parse(r#"{"format":2,"strokes":[]}"#).is_err());
        assert!(InkFile::parse(r#"{"format":1,"strokes":[],"extra":1}"#).is_err());
        assert!(to_strokes(vec![vec![(f64::NAN, 0.0, 0.0, 0.0)]]).is_err());
        assert!(to_strokes((0..=MAX_STROKES).map(|_| vec![(0.0, 0.0, 0.0, 0.0)])).is_err());
    }
}
