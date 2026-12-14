//! What the pad remembers, in `$XDG_STATE_HOME/inktex/pad.json`: where
//! the user left it (position and canvas size), whether they pinned it
//! open, and whether they made it large (the large pad does not replace
//! the size they left it at). These are where the user left things, not settings. The rules
//! (limits, staying on screen) are the core's `inktex_core::placement`.

use std::path::PathBuf;

use inktex_core::placement::Placement;
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    left: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    top: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    canvas_width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    canvas_height: Option<i32>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    large: bool,
}

impl Saved {
    fn placement(&self) -> Option<Placement> {
        Some(Placement {
            left: self.left?,
            top: self.top?,
            canvas_width: self.canvas_width?,
            canvas_height: self.canvas_height?,
        })
    }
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
    let saved = read(path.as_deref());
    if saved.large {
        return Placement::large_in(area, chrome);
    }
    match saved.placement() {
        Some(p) => p.fit(area, chrome),
        None => Placement::default_in(area, chrome),
    }
}

fn read(path: Option<&std::path::Path>) -> Saved {
    path.and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str::<Saved>(&text).ok())
        .unwrap_or_default()
}

/// Remembers `p`, replacing the file in one step.
pub fn save(p: Placement) {
    if let Some(path) = path() {
        save_to(&path, p);
    }
}

fn save_to(path: &std::path::Path, p: Placement) {
    let mut saved = read(Some(path));
    // Moved or resized while large: for now; the size left stays.
    if saved.large {
        return;
    }
    saved.left = Some(p.left);
    saved.top = Some(p.top);
    saved.canvas_width = Some(p.canvas_width);
    saved.canvas_height = Some(p.canvas_height);
    if write(path, &saved) {
        debug!(
            "placement {} {} {} {}",
            p.left, p.top, p.canvas_width, p.canvas_height
        );
    }
}

/// Whether the user pinned the pad open for more than one formula.
pub fn pinned() -> bool {
    read(path().as_deref()).pinned
}

pub fn set_pinned(pinned: bool) {
    if let Some(path) = path() {
        set_pinned_in(&path, pinned);
    }
}

fn set_pinned_in(path: &std::path::Path, pinned: bool) {
    let mut saved = read(Some(path));
    saved.pinned = pinned;
    if write(path, &saved) {
        debug!("pinned {pinned}");
    }
}

/// Whether the user made the pad large.
pub fn large() -> bool {
    read(path().as_deref()).large
}

pub fn set_large(large: bool) {
    if let Some(path) = path() {
        set_large_in(&path, large);
    }
}

fn set_large_in(path: &std::path::Path, large: bool) {
    let mut saved = read(Some(path));
    saved.large = large;
    if write(path, &saved) {
        debug!("large {large}");
    }
}

/// Replaces the file in one step; false (and a message) if it cannot.
fn write(path: &std::path::Path, saved: &Saved) -> bool {
    let result = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let json = serde_json::to_string(saved).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, json + "\n")?;
        std::fs::rename(&tmp, path)
    })();
    match result {
        Ok(()) => true,
        Err(e) => {
            eprintln!("inktex-pad: {}: {e}", path.display());
            false
        }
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

    #[test]
    fn the_pin_and_the_placement_are_kept_together() {
        let dir = std::env::temp_dir().join(format!("inktex-pad-pin-{}", std::process::id()));
        let path = dir.join("pad.json");
        let (area, chrome) = ((1920, 1080), (12, 120));
        let unpinned = read(Some(&path)).pinned;
        set_pinned_in(&path, true);
        // Pinned before any placement: the default placement.
        let first = load_from(Some(path.clone()), area, chrome);
        let p = Placement {
            left: 10,
            top: 20,
            canvas_width: 500,
            canvas_height: 200,
        };
        save_to(&path, p);
        let still = read(Some(&path)).pinned;
        set_pinned_in(&path, false);
        let back = load_from(Some(path.clone()), area, chrome);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!unpinned);
        assert_eq!(first, Placement::default_in(area, chrome));
        assert!(still, "saving a placement keeps the pin");
        assert_eq!(back, p, "unpinning keeps the placement");
    }

    #[test]
    fn large_leaves_the_size_the_user_left() {
        let dir = std::env::temp_dir().join(format!("inktex-pad-large-{}", std::process::id()));
        let path = dir.join("pad.json");
        let (area, chrome) = ((1920, 1080), (12, 120));
        let p = Placement {
            left: 10,
            top: 20,
            canvas_width: 500,
            canvas_height: 200,
        };
        save_to(&path, p);
        set_large_in(&path, true);
        let large = load_from(Some(path.clone()), area, chrome);
        // Moved while large: not remembered.
        save_to(&path, Placement { left: 99, ..large });
        let still = load_from(Some(path.clone()), area, chrome);
        set_large_in(&path, false);
        let back = load_from(Some(path.clone()), area, chrome);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(large, Placement::large_in(area, chrome));
        assert_eq!(still, large);
        assert_eq!(back, p, "the size left before comes back");
    }
}
