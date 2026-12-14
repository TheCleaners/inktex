//! The keys the pad takes from the application while it is open, and what
//! each one does. The pad never has the keyboard (the application keeps
//! typing focus), so it holds these through the input method or the
//! desktop: the undo shortcut while there is ink to undo, the clear
//! shortcut while there is ink, the digits 1 to 9
//! and Enter while candidates are shown (Enter takes the first), and
//! Escape, which closes a pad that is not pinned open. While a candidate is
//! being corrected the pad has the keyboard itself and holds none.

use crate::session::InkSession;

/// What a held key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Undo the last stroke or erasure.
    Undo,
    /// Clear the ink (undone as one step).
    Clear,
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
            Action::Clear => "clear".to_owned(),
            Action::Choose(n) => format!("choose {n}"),
            Action::Close => "close".to_owned(),
        }
    }

    pub fn parse(name: &str) -> Option<Action> {
        match name {
            "undo" => Some(Action::Undo),
            "clear" => Some(Action::Clear),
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
    /// The clear shortcut (`<Control>Delete`); empty for none.
    pub clear: &'a str,
    /// Whether 1 to 9, Enter and Escape pick candidates and close the pad.
    pub pick_keys: bool,
}

/// What the pad is doing, as far as its keys are concerned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    /// There is ink to undo, or an erasure that emptied the pad.
    pub wants_undo: bool,
    /// There is ink to clear.
    pub has_ink: bool,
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
            has_ink: !session.document().is_empty(),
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
    if pad.has_ink && !settings.clear.is_empty() {
        keys.push((settings.clear.to_owned(), Action::Clear));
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

/// A button of the pad's toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Correct,
    Undo,
    Clear,
    Pin,
    Large,
    Close,
}

impl Button {
    pub const ALL: [Button; 6] = [
        Button::Correct,
        Button::Undo,
        Button::Clear,
        Button::Pin,
        Button::Large,
        Button::Close,
    ];

    /// Its name, as frontends receive it.
    pub fn name(self) -> &'static str {
        match self {
            Button::Correct => "correct",
            Button::Undo => "undo",
            Button::Clear => "clear",
            Button::Pin => "pin",
            Button::Large => "large",
            Button::Close => "close",
        }
    }

    /// What it says when the pointer rests on it: what it does, and the
    /// key that does the same, as the settings have it.
    pub fn tooltip(self, settings: &Settings) -> String {
        let with_key = |text: &str, key: &str| match crate::shortcut::label(key) {
            Some(key) => format!("{text} ({key})"),
            None => text.to_owned(),
        };
        match self {
            Button::Correct => "Correct the best candidate before inserting it".to_owned(),
            Button::Undo => with_key("Undo the last stroke", settings.undo),
            Button::Clear => with_key("Clear the pad", settings.clear),
            Button::Pin => "Keep the pad open after inserting".to_owned(),
            Button::Large => "Large pad: write bigger".to_owned(),
            Button::Close => with_key("Close", if settings.pick_keys { "Escape" } else { "" }),
        }
    }
}

/// Every button's tooltip, by name.
pub fn tooltips(settings: &Settings) -> Vec<(String, String)> {
    Button::ALL
        .iter()
        .map(|b| (b.name().to_owned(), b.tooltip(settings)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcut::Shortcut;

    const ON: Settings = Settings {
        undo: "<Control>z",
        clear: "<Control>Delete",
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
    fn the_clear_key_is_held_while_there_is_ink() {
        let pad = Pad {
            wants_undo: true,
            has_ink: true,
            ..Pad::default()
        };
        assert_eq!(
            names(&keys(&pad, &ON)),
            ["<Control>z=undo", "<Control>Delete=clear", "Escape=close"]
        );
        // After clearing: undo brings it back, nothing left to clear.
        let cleared = Pad {
            has_ink: false,
            ..pad
        };
        assert_eq!(
            names(&keys(&cleared, &ON)),
            ["<Control>z=undo", "Escape=close"]
        );
        let none = Settings { clear: "", ..ON };
        assert_eq!(
            names(&keys(&pad, &none)),
            ["<Control>z=undo", "Escape=close"]
        );
    }

    #[test]
    fn tooltips_name_the_keys() {
        assert_eq!(Button::Undo.tooltip(&ON), "Undo the last stroke (Ctrl+Z)");
        assert_eq!(Button::Clear.tooltip(&ON), "Clear the pad (Ctrl+Delete)");
        assert_eq!(Button::Close.tooltip(&ON), "Close (Escape)");
        let off = Settings {
            undo: "",
            clear: "",
            pick_keys: false,
        };
        assert_eq!(Button::Clear.tooltip(&off), "Clear the pad");
        assert_eq!(Button::Close.tooltip(&off), "Close");
        let all = tooltips(&ON);
        assert_eq!(all.len(), Button::ALL.len());
        assert!(all.iter().all(|(_, t)| !t.is_empty()));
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
        assert!(pad.wants_undo && pad.has_ink && pad.pinned && pad.candidates == 0);
        s.clear();
        let pad = Pad::of(&s, true, false);
        assert!(pad.wants_undo && !pad.has_ink);
    }

    #[test]
    fn action_names_round_trip() {
        for a in [
            Action::Undo,
            Action::Clear,
            Action::Choose(0),
            Action::Choose(8),
            Action::Close,
        ] {
            assert_eq!(Action::parse(&a.name()), Some(a));
        }
        for bad in ["", "choose", "choose x", "Undo", "Clear"] {
            assert_eq!(Action::parse(bad), None, "{bad:?}");
        }
    }
}
