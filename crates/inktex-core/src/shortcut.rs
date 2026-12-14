//! Keyboard shortcuts the pad uses while it has ink (undo), written as GTK
//! and GNOME Shell write accelerators (`<Control>z`, `<Shift><Alt>BackSpace`),
//! and matched against X keysyms, as IBus and fcitx5 report keys.

use crate::tex::Modifiers;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub mods: Modifiers,
    /// The keysym, with letters lower case.
    pub keysym: u32,
}

/// Key names besides single characters.
const NAMES: &[(&str, u32)] = &[
    ("space", 0x20),
    ("BackSpace", 0xff08),
    ("Tab", 0xff09),
    ("Return", 0xff0d),
    ("Escape", 0xff1b),
    ("Delete", 0xffff),
    ("Insert", 0xff63),
    ("Home", 0xff50),
    ("End", 0xff57),
    ("Left", 0xff51),
    ("Up", 0xff52),
    ("Right", 0xff53),
    ("Down", 0xff54),
    ("Page_Up", 0xff55),
    ("Page_Down", 0xff56),
];

impl Shortcut {
    /// Parses `<Modifier>…key`. Modifier names are case-insensitive
    /// (`Control`, `Ctrl`, `Primary`, `Shift`, `Alt`, `Mod1`, `Super`);
    /// the key is one character, `F1`…`F12`, or a keysym name such as
    /// `BackSpace`. `None` when it is not a shortcut.
    pub fn parse(text: &str) -> Option<Shortcut> {
        let mut mods = Modifiers::NONE;
        let mut rest = text.trim();
        while let Some(after) = rest.strip_prefix('<') {
            let (name, tail) = after.split_once('>')?;
            match name.to_ascii_lowercase().as_str() {
                "control" | "ctrl" | "primary" => mods.control = true,
                "shift" => mods.shift = true,
                "alt" | "mod1" => mods.alt = true,
                "super" | "meta" | "mod4" => mods.super_ = true,
                _ => return None,
            }
            rest = tail;
        }
        let keysym = key_named(rest)?;
        Some(Shortcut {
            mods,
            keysym: lower(keysym),
        })
    }

    /// Whether a key press is this shortcut: the same key (letters in
    /// either case) with exactly these modifiers.
    pub fn matches(&self, keysym: u32, mods: Modifiers) -> bool {
        lower(keysym) == self.keysym && mods == self.mods
    }
}

/// A shortcut as people read it: `<Control>z` is `Ctrl+Z`, `Return` is
/// `Enter`. `None` when it is not a shortcut.
pub fn label(text: &str) -> Option<String> {
    let shortcut = Shortcut::parse(text)?;
    let key = text.trim().rsplit('>').next().unwrap_or_default();
    let key = match key {
        "Return" => "Enter".to_owned(),
        "BackSpace" => "Backspace".to_owned(),
        "Page_Up" => "Page Up".to_owned(),
        "Page_Down" => "Page Down".to_owned(),
        "space" => "Space".to_owned(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k => k.to_owned(),
    };
    let m = shortcut.mods;
    let mut out = String::new();
    for (on, name) in [
        (m.super_, "Super"),
        (m.control, "Ctrl"),
        (m.alt, "Alt"),
        (m.shift, "Shift"),
    ] {
        if on {
            out.push_str(name);
            out.push('+');
        }
    }
    out.push_str(&key);
    Some(out)
}

fn key_named(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(match c {
            ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32,
            c if !c.is_control() => 0x0100_0000 + c as u32,
            _ => return None,
        });
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok())
        && (1..=12).contains(&n)
    {
        return Some(0xffbe + n - 1);
    }
    NAMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|&(_, k)| k)
}

/// Letters' keysyms are their characters: upper case comes with Shift.
fn lower(keysym: u32) -> u32 {
    match keysym {
        0x41..=0x5a => keysym + 0x20,
        _ => keysym,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_read_as_people_write_them() {
        assert_eq!(label("<Control>z").as_deref(), Some("Ctrl+Z"));
        assert_eq!(
            label("<Shift><Control>Delete").as_deref(),
            Some("Ctrl+Shift+Delete")
        );
        assert_eq!(label("Return").as_deref(), Some("Enter"));
        assert_eq!(label("<Alt>BackSpace").as_deref(), Some("Alt+Backspace"));
        assert_eq!(label("<Hyper>x"), None);
    }

    const CTRL: Modifiers = Modifiers {
        control: true,
        ..Modifiers::NONE
    };

    #[test]
    fn parses_accelerators() {
        let z = Shortcut::parse("<Control>z").unwrap();
        assert_eq!(
            z,
            Shortcut {
                mods: CTRL,
                keysym: 0x7a
            }
        );
        assert_eq!(Shortcut::parse("<Primary>Z"), Some(z));
        assert_eq!(Shortcut::parse("<ctrl>z"), Some(z));
        let s = Shortcut::parse("<Shift><Alt>BackSpace").unwrap();
        assert!(s.mods.shift && s.mods.alt && !s.mods.control);
        assert_eq!(s.keysym, 0xff08);
        assert_eq!(Shortcut::parse("F2").unwrap().keysym, 0xffbf);
        assert_eq!(Shortcut::parse("<Super>u").unwrap().keysym, 0x75);
    }

    #[test]
    fn rejects_what_is_not_a_shortcut() {
        for text in [
            "",
            "<Control>",
            "<Hyper>z",
            "<Control>zz",
            "<Control",
            "F13",
        ] {
            assert_eq!(Shortcut::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn matches_exactly_these_modifiers() {
        let z = Shortcut::parse("<Control>z").unwrap();
        assert!(z.matches(0x7a, CTRL));
        // Caps Lock gives the upper case keysym.
        assert!(z.matches(0x5a, CTRL));
        assert!(!z.matches(0x7a, Modifiers::NONE));
        let ctrl_shift = Modifiers {
            shift: true,
            ..CTRL
        };
        // Ctrl+Shift+Z is redo in many applications: not undo.
        assert!(!z.matches(0x5a, ctrl_shift));
        assert!(!z.matches(0x79, CTRL));
    }
}
