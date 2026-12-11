//! IBus key events to core keys: IBus modifier masks here, keysyms in
//! `inktex_core::keysym`.

use inktex_core::{Key, Modifiers, keysym};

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
    if state & RELEASE_MASK != 0 {
        return None;
    }
    Some((keysym::key(keyval)?, modifiers(state)))
}

/// The modifiers held, from IBus's state bits.
pub fn modifiers(state: u32) -> Modifiers {
    Modifiers {
        shift: state & SHIFT_MASK != 0,
        control: state & CONTROL_MASK != 0,
        alt: state & MOD1_MASK != 0,
        super_: state & (MOD4_MASK | SUPER_MASK) != 0,
    }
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
