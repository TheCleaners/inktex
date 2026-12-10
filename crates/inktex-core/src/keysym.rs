//! X keysyms to core keys. IBus and fcitx5 both report keys as X keysyms;
//! each frontend maps its own modifier masks.

use crate::tex::Key;

/// The core key for a keysym. `None` for modifier keys pressed on their
/// own, which TeX mode ignores entirely (holding Shift must not end a
/// composition).
pub fn key(keyval: u32) -> Option<Key> {
    if is_modifier(keyval) {
        return None;
    }
    Some(match keyval {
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
    })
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
        assert_eq!(key(0x5c), Some(Key::Char('\\')));
        assert_eq!(key(0x20), Some(Key::Char(' ')));
        assert_eq!(key(0xe9), Some(Key::Char('é')));
        assert_eq!(key(0x0100_03b1), Some(Key::Char('α')));
        assert_eq!(key(0xffb3), Some(Key::Char('3')));
    }

    #[test]
    fn special_keys() {
        assert_eq!(key(0xff08), Some(Key::Backspace));
        assert_eq!(key(0xfe20), Some(Key::Tab));
        assert_eq!(key(0xff51), Some(Key::Other)); // Left
    }

    #[test]
    fn modifiers_alone_are_ignored() {
        assert_eq!(key(0xffe1), None); // Shift_L
        assert_eq!(key(0xfe03), None); // ISO_Level3_Shift
    }
}
