//! IBus key events (X keysyms and modifier masks) to core keys.

use inktex_core::{Key, Modifiers};

/// `IBusModifierType` bits.
pub const SHIFT_MASK: u32 = 1 << 0;
pub const CONTROL_MASK: u32 = 1 << 2;
pub const MOD1_MASK: u32 = 1 << 3; // Alt
pub const MOD4_MASK: u32 = 1 << 6; // Super, as most keymaps map it
pub const SUPER_MASK: u32 = 1 << 26;
pub const RELEASE_MASK: u32 = 1 << 30;

/// The key and modifiers for a key press. `None` for releases and for
/// modifier keys pressed on their own, which TeX mode ignores entirely
/// (holding Shift must not end a composition).
pub fn translate(keyval: u32, state: u32) -> Option<(Key, Modifiers)> {
    if state & RELEASE_MASK != 0 || is_modifier(keyval) {
        return None;
    }
    let mods = Modifiers {
        shift: state & SHIFT_MASK != 0,
        control: state & CONTROL_MASK != 0,
        alt: state & MOD1_MASK != 0,
        super_: state & (MOD4_MASK | SUPER_MASK) != 0,
    };
    let key = match keyval {
        0xff08 => Key::Backspace,
        0xff09 | 0xfe20 => Key::Tab,   // Tab, ISO_Left_Tab
        0xff0d | 0xff8d => Key::Enter, // Return, KP_Enter
        0xff1b => Key::Escape,
        0xff52 | 0xff97 => Key::Up,
        0xff54 | 0xff99 => Key::Down,
        0xff55 | 0xff9a => Key::PageUp,
        0xff56 | 0xff9b => Key::PageDown,
        0xff80 => Key::Char(' '), // KP_Space
        0xffb0..=0xffb9 => Key::Char(char::from(b'0' + (keyval - 0xffb0) as u8)), // KP_0..9
        _ => keysym_char(keyval).map_or(Key::Other, Key::Char),
    };
    Some((key, mods))
}

/// The character a keysym types, for Latin-1 and Unicode keysyms.
fn keysym_char(keyval: u32) -> Option<char> {
    match keyval {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(keyval),
        0x0100_0100..=0x0110_ffff => char::from_u32(keyval - 0x0100_0000),
        _ => None,
    }
}

fn is_modifier(keyval: u32) -> bool {
    // Shift_L … Hyper_R, and ISO_Lock … ISO_Level5_Lock.
    matches!(keyval, 0xffe1..=0xffee | 0xfe01..=0xfe0f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters() {
        assert_eq!(translate(0x5c, 0), Some((Key::Char('\\'), Modifiers::NONE)));
        assert_eq!(translate(0x20, 0).unwrap().0, Key::Char(' '));
        assert_eq!(translate(0xe9, 0).unwrap().0, Key::Char('é'));
        assert_eq!(translate(0x0100_03b1, 0).unwrap().0, Key::Char('α'));
        assert_eq!(translate(0xffb3, 0).unwrap().0, Key::Char('3'));
    }

    #[test]
    fn special_keys_and_modifiers() {
        assert_eq!(translate(0xff08, 0).unwrap().0, Key::Backspace);
        assert_eq!(translate(0xff51, 0).unwrap().0, Key::Other); // Left
        let (_, m) = translate(0x63, CONTROL_MASK | SHIFT_MASK).unwrap();
        assert!(m.control && m.shift && !m.alt);
        assert!(translate(0x63, MOD4_MASK).unwrap().1.super_);
    }

    #[test]
    fn ignored() {
        assert_eq!(translate(0x61, RELEASE_MASK), None);
        assert_eq!(translate(0xffe1, SHIFT_MASK), None); // Shift_L
        assert_eq!(translate(0xfe03, 0), None); // ISO_Level3_Shift
    }
}
