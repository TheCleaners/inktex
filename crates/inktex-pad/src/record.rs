//! Recording formulas as ink files, for fixtures and the evaluation set.
//!
//! Recording is on while the settings say `[pad] record = true`: each
//! inserted formula is saved in `$XDG_DATA_HOME/inktex/recorded/` with the
//! strokes it was recognized from, in the ink file format the recognizer
//! reads (`inktex-recognizer recognize FILE` checks it). The label is what
//! was inserted: the candidate picked, or the user's correction of it,
//! with the candidate kept as `recognized`.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use inktex_core::ink::{InkDocument, STROKE_FORMAT_VERSION};
use serde::Serialize;

/// The ink file format (see `inktex-recognizer`'s `strokes.rs`).
#[derive(Serialize)]
struct InkFile<'a> {
    format: u32,
    label: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    recognized: Option<&'a str>,
    strokes: Vec<Vec<[f64; 4]>>,
}

/// The strokes to record, taken before the candidate clears the canvas.
pub fn strokes(doc: &InkDocument) -> Vec<Vec<[f64; 4]>> {
    doc.strokes()
        .values()
        .map(|s| {
            s.points
                .iter()
                .map(|p| [p.x, p.y, p.t_ms, p.pressure])
                .collect()
        })
        .collect()
}

/// Where recordings go, created when needed; `None` while recording is off.
fn directory() -> Option<PathBuf> {
    if !crate::settings().pad.record {
        return None;
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    let dir = data.join("inktex").join("recorded");
    match std::fs::create_dir_all(&dir) {
        Ok(()) => Some(dir),
        Err(e) => {
            eprintln!("inktex-pad: cannot record in {}: {e}", dir.display());
            None
        }
    }
}

/// Saves `strokes` labelled `label`, when recording is on; `recognized`
/// is the candidate when `label` corrects it.
pub fn save(label: &str, recognized: Option<&str>, strokes: Vec<Vec<[f64; 4]>>) {
    let Some(dir) = directory() else { return };
    let file = InkFile {
        format: STROKE_FORMAT_VERSION,
        label,
        recognized: recognized.filter(|r| *r != label),
        strokes,
    };
    let json = match serde_json::to_string(&file) {
        Ok(json) => json + "\n",
        Err(e) => {
            debug!("cannot record: {e}");
            return;
        }
    };
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    // A new name each time: never overwrite a recording.
    for n in 0..100 {
        let name = if n == 0 {
            format!("{ms}.json")
        } else {
            format!("{ms}-{n}.json")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                use std::io::Write;
                match f.write_all(json.as_bytes()) {
                    Ok(()) => debug!("recorded {}", path.display()),
                    Err(e) => debug!("cannot record {}: {e}", path.display()),
                }
                return;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                debug!("cannot record {}: {e}", path.display());
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_ink_file_format() {
        let file = InkFile {
            format: STROKE_FORMAT_VERSION,
            label: "x^{2}",
            recognized: None,
            strokes: vec![vec![[1.0, 2.0, 0.0, -1.0], [3.0, 4.0, 8.0, 0.5]]],
        };
        assert_eq!(
            serde_json::to_string(&file).unwrap(),
            r#"{"format":1,"label":"x^{2}","strokes":[[[1.0,2.0,0.0,-1.0],[3.0,4.0,8.0,0.5]]]}"#
        );
        let corrected = InkFile {
            recognized: Some("x^{z}"),
            ..file
        };
        assert_eq!(
            serde_json::to_string(&corrected).unwrap(),
            r#"{"format":1,"label":"x^{2}","recognized":"x^{z}","strokes":[[[1.0,2.0,0.0,-1.0],[3.0,4.0,8.0,0.5]]]}"#
        );
    }
}
