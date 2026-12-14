//! The keys the pad takes from the application while it is open, and what
//! each one does. The pad never has the keyboard (the application keeps
//! typing focus), so it holds these through the input method or the
//! desktop: the undo shortcut while there is ink to undo, the digits 1 to 9
//! and Enter while candidates are shown (Enter takes the first), and
//! Escape, which closes a pad that is not pinned open. While a candidate is
//! being corrected the pad has the keyboard itself and holds none.

use crate::session::InkSession;

/// What a held key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Undo the last stroke or erasure.
    Undo,
    /// Insert candidate n (from 0).
    Choose(usize),
    /// Close the pad; its ink goes with it.
    Close,
}

impl Action {
    /// The action's name, as frontends receive it: `undo`, `choose 2`,
    /// `close`.
    pub fn name(self) -> String {
        match self {
            Action::Undo => "undo".to_owned(),
            Action::Choose(n) => format!("choose {n}"),
            Action::Close => "close".to_owned(),
        }
    }

    pub fn parse(name: &str) -> Option<Action> {
        match name {
            "undo" => Some(Action::Undo),
            "close" => Some(Action::Close),
            _ => name
                .strip_prefix("choose ")
                .and_then(|n| n.parse().ok())
                .map(Action::Choose),
        }
    }
}

/// The settings that say which keys the pad takes.
#[derive(Clone, Copy, Debug)]
pub struct Settings<'a> {
    /// The undo shortcut (`<Control>z`); empty for none.
    pub undo: &'a str,
    /// Whether 1 to 9, Enter and Escape pick candidates and close the pad.
    pub pick_keys: bool,
}

/// What the pad is doing, as far as its keys are concerned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    /// There is ink to undo, or an erasure that emptied the pad.
    pub wants_undo: bool,
    /// How many candidates are shown.
    pub candidates: usize,
    /// Pinned open: it stays after an insert, and Escape is left to the
    /// application.
    pub pinned: bool,
    /// A candidate is being corrected in a field that has the keyboard.
    pub correcting: bool,
}

impl Pad {
    pub fn of(session: &InkSession, pinned: bool, correcting: bool) -> Pad {
        Pad {
            wants_undo: session.wants_undo_key(),
            candidates: session.candidates().len(),
            pinned,
            correcting,
        }
    }
}

/// The most candidates that have a key: 1 to 9.
pub const NUMBERED: usize = 9;

/// The keys the pad holds now, as accelerators (see `shortcut`), with
/// what each does.
pub fn keys(pad: &Pad, settings: &Settings) -> Vec<(String, Action)> {
    let mut keys = Vec::new();
    if pad.correcting {
        return keys;
    }
    if pad.wants_undo && !settings.undo.is_empty() {
        keys.push((settings.undo.to_owned(), Action::Undo));
    }
    if !settings.pick_keys {
        return keys;
    }
    for n in 0..pad.candidates.min(NUMBERED) {
        keys.push(((n + 1).to_string(), Action::Choose(n)));
    }
    if pad.candidates > 0 {
        keys.push(("Return".to_owned(), Action::Choose(0)));
    }
    if !pad.pinned {
        keys.push(("Escape".to_owned(), Action::Close));
    }
    keys
}

/// The key that chooses candidate `index`, to label it with.
pub fn label(keys: &[(String, Action)], index: usize) -> Option<&str> {
    keys.iter()
        .find(|(k, a)| *a == Action::Choose(index) && k.len() == 1)
        .map(|(k, _)| k.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcut::Shortcut;

    const ON: Settings = Settings {
        undo: "<Control>z",
        pick_keys: true,
    };

    fn names(keys: &[(String, Action)]) -> Vec<String> {
        keys.iter()
            .map(|(k, a)| format!("{k}={}", a.name()))
            .collect()
    }

    #[test]
    fn an_empty_pad_holds_only_escape() {
        let pad = Pad::default();
        assert_eq!(names(&keys(&pad, &ON)), ["Escape=close"]);
    }

    #[test]
    fn candidates_get_numbers_and_enter_takes_the_first() {
        let pad = Pad {
            wants_undo: true,
            candidates: 3,
            ..Pad::default()
        };
        let held = keys(&pad, &ON);
        assert_eq!(
            names(&held),
            [
                "<Control>z=undo",
                "1=choose 0",
                "2=choose 1",
                "3=choose 2",
                "Return=choose 0",
                "Escape=close"
            ]
        );
        assert_eq!(label(&held, 1), Some("2"));
        assert_eq!(label(&held, 3), None);
        // Every key is one the frontends can hold.
        assert!(held.iter().all(|(k, _)| Shortcut::parse(k).is_some()));
    }

    #[test]
    fn only_nine_candidates_are_numbered() {
        let pad = Pad {
            candidates: 12,
            ..Pad::default()
        };
        let held = keys(&pad, &ON);
        assert_eq!(label(&held, 8), Some("9"));
        assert_eq!(label(&held, 9), None);
        assert_eq!(label(&held, 0), Some("1"), "not Return");
    }

    #[test]
    fn pinned_the_application_keeps_escape() {
        let pad = Pad {
            candidates: 1,
            pinned: true,
            ..Pad::default()
        };
        assert_eq!(names(&keys(&pad, &ON)), ["1=choose 0", "Return=choose 0"]);
    }

    #[test]
    fn correcting_holds_nothing() {
        let pad = Pad {
            wants_undo: true,
            candidates: 2,
            correcting: true,
            ..Pad::default()
        };
        assert!(keys(&pad, &ON).is_empty());
    }

    #[test]
    fn turned_off_only_undo_is_held() {
        let off = Settings {
            pick_keys: false,
            ..ON
        };
        let pad = Pad {
            wants_undo: true,
            candidates: 2,
            ..Pad::default()
        };
        assert_eq!(names(&keys(&pad, &off)), ["<Control>z=undo"]);
        let none = Settings { undo: "", ..off };
        assert!(keys(&pad, &none).is_empty());
    }

    #[test]
    fn follows_the_session() {
        let mut s = InkSession::new();
        assert_eq!(Pad::of(&s, false, false), Pad::default());
        s.add_stroke(vec![
            crate::ink::Point::new(0.0, 0.0, 0.0),
            crate::ink::Point::new(5.0, 10.0, 16.0),
        ]);
        let pad = Pad::of(&s, true, false);
        assert!(pad.wants_undo && pad.pinned && pad.candidates == 0);
    }

    #[test]
    fn action_names_round_trip() {
        for a in [
            Action::Undo,
            Action::Choose(0),
            Action::Choose(8),
            Action::Close,
        ] {
            assert_eq!(Action::parse(&a.name()), Some(a));
        }
        for bad in ["", "choose", "choose x", "Undo", "clear"] {
            assert_eq!(Action::parse(bad), None, "{bad:?}");
        }
    }
}
