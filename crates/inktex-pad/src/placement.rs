//! The pad's remembered placement (position and canvas size), in
//! `$XDG_STATE_HOME/inktex/pad.json`: where the user left it, not a
//! setting. The rules (limits, staying on screen) are the core's
//! `inktex_core::placement`.

use std::path::PathBuf;

use inktex_core::placement::Placement;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Saved {
    left: i32,
    top: i32,
    canvas_width: i32,
    canvas_height: i32,
}

fn path() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(state.join("inktex").join("pad.json"))
}

/// The remembered placement made to fit `area`, or the default there.
pub fn load(area: (i32, i32), chrome: (i32, i32)) -> Placement {
    load_from(path(), area, chrome)
}

fn load_from(path: Option<PathBuf>, area: (i32, i32), chrome: (i32, i32)) -> Placement {
    let saved = path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str::<Saved>(&text).ok());
    match saved {
        Some(s) => Placement {
            left: s.left,
            top: s.top,
            canvas_width: s.canvas_width,
            canvas_height: s.canvas_height,
        }
        .fit(area, chrome),
        None => Placement::default_in(area, chrome),
    }
}

/// Remembers `p`, replacing the file in one step.
pub fn save(p: Placement) {
    if let Some(path) = path() {
        save_to(&path, p);
    }
}

fn save_to(path: &std::path::Path, p: Placement) {
    let saved = Saved {
        left: p.left,
        top: p.top,
        canvas_width: p.canvas_width,
        canvas_height: p.canvas_height,
    };
    let result = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let json = serde_json::to_string(&saved).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, json + "\n")?;
        std::fs::rename(&tmp, path)
    })();
    match result {
        Ok(()) => debug!(
            "placement {} {} {} {}",
            p.left, p.top, p.canvas_width, p.canvas_height
        ),
        Err(e) => eprintln!("inktex-pad: {}: {e}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_and_fits() {
        let dir = std::env::temp_dir().join(format!("inktex-pad-test-{}", std::process::id()));
        let path = dir.join("inktex").join("pad.json");
        let (area, chrome) = ((1920, 1080), (12, 120));
        assert_eq!(
            load_from(Some(path.clone()), area, chrome),
            Placement::default_in(area, chrome)
        );
        let p = Placement {
            left: 100,
            top: 50,
            canvas_width: 800,
            canvas_height: 300,
        };
        save_to(&path, p);
        let back = load_from(Some(path.clone()), area, chrome);
        // A smaller monitor: the same placement, made to fit.
        let small = load_from(Some(path.clone()), (900, 400), chrome);
        std::fs::write(&path, "not json").unwrap();
        let broken = load_from(Some(path.clone()), area, chrome);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back, p);
        assert_eq!(small, p.fit((900, 400), chrome));
        assert_eq!(broken, Placement::default_in(area, chrome));
    }
}
