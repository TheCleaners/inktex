use super::*;
use proptest::prelude::*;

/// Types `input` (one key per char; `⌫` Backspace, `⎋` Escape, `⏎` Enter,
/// `⇥` Tab, `↓`/`↑` Down/Up) and returns everything committed, with keys
/// TeX mode passed through appended as-is, plus the final preedit.
fn type_str(tex: &mut TexMode, input: &str) -> (String, String) {
    let mut out = String::new();
    for c in input.chars() {
        let key = match c {
            '⌫' => Key::Backspace,
            '⎋' => Key::Escape,
            '⏎' => Key::Enter,
            '⇥' => Key::Tab,
            '↓' => Key::Down,
            '↑' => Key::Up,
            c => Key::Char(c),
        };
        let r = tex.process_key(key, Modifiers::NONE);
        out.push_str(&r.commit);
        if !r.handled
            && let Key::Char(c) = key
        {
            out.push(c);
        }
    }
    (out, tex.preedit())
}

fn typed(input: &str) -> String {
    let mut tex = TexMode::default();
    let (out, preedit) = type_str(&mut tex, input);
    out + &preedit
}

#[test]
fn plain_text_passes_through() {
    assert_eq!(typed("hello, world"), "hello, world");
}

#[test]
fn commands_convert_on_terminators() {
    assert_eq!(typed("\\alpha "), "α ");
    assert_eq!(typed("a \\to b"), "a → b");
    assert_eq!(typed("\\alpha,"), "α,");
    assert_eq!(typed("\\alpha\\beta "), "αβ ");
    assert_eq!(typed("\\alpha⏎"), "α");
}

#[test]
fn exact_match_wins_over_longer_commands() {
    // \to is also a prefix of \top.
    assert_eq!(typed("\\to "), "→ ");
    assert_eq!(typed("\\top "), "⊤ ");
}

#[test]
fn unknown_commands_stay_literal() {
    // Letters extend a command even past a known one (\not), as in TeX.
    assert_eq!(typed("\\notacommandx "), "\\notacommandx ");
    assert_eq!(typed("\\alph,"), "\\alph,");
    assert_eq!(typed("\\ "), "\\ ");
}

#[test]
fn escape_and_shift_space_keep_the_text() {
    assert_eq!(typed("\\alpha⎋"), "\\alpha");
    let mut tex = TexMode::default();
    type_str(&mut tex, "\\alpha");
    let shift = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    let r = tex.process_key(Key::Char(' '), shift);
    assert_eq!(r, KeyResult::handled("\\alpha"));
}

#[test]
fn backspace_edits_and_cancels() {
    assert_eq!(typed("\\alphx⌫a "), "α ");
    assert_eq!(typed("\\alpi⌫ha "), "α ");
    let mut tex = TexMode::default();
    let (out, preedit) = type_str(&mut tex, "\\a⌫⌫");
    assert_eq!((out.as_str(), preedit.as_str()), ("", ""));
    assert!(!tex.is_composing());
}

#[test]
fn candidates_rank_exact_then_shorter() {
    let mut tex = TexMode::default();
    type_str(&mut tex, "\\to");
    let c = tex.candidates();
    assert_eq!(c[0].command, "\\to");
    assert!(
        c.windows(2)
            .skip(1)
            .all(|w| w[0].command.len() <= w[1].command.len())
    );
    assert!(c.iter().all(|c| c.command.starts_with("\\to")));
}

#[test]
fn candidate_selection() {
    let mut tex = TexMode::default();
    type_str(&mut tex, "\\al");
    let cands = tex.candidates();
    // Number keys pick from the current page.
    let mut pick = tex.clone();
    assert_eq!(
        pick.process_key(Key::Char('2'), Modifiers::NONE),
        KeyResult::handled(cands[1].text.clone())
    );
    // Arrow keys move the highlight; a terminator commits the highlight.
    let (out, _) = type_str(&mut tex, "↓↓ ");
    assert_eq!(out, format!("{} ", cands[1].text));
    // Tab takes the first candidate when nothing is highlighted.
    assert_eq!(typed("\\alph⇥"), "α");
}

#[test]
fn click_selects() {
    let mut tex = TexMode::default();
    type_str(&mut tex, "\\alp");
    assert_eq!(tex.select(0).as_deref(), Some("α"));
    assert!(!tex.is_composing());
}

#[test]
fn scripts() {
    assert_eq!(typed("x^2"), "x²");
    assert_eq!(typed("a_i"), "aᵢ");
    assert_eq!(typed("x^{10}"), "x¹⁰");
    assert_eq!(typed("e^{i\\pi}"), "e^{i\\pi}");
    // No superscript % in Unicode: stays literal.
    assert_eq!(typed("x^%"), "x^%");
    assert_eq!(typed("x^{2%}"), "x^{2%}");
    assert_eq!(typed("x^⌫y"), "xy");
}

#[test]
fn scripts_can_be_disabled() {
    let mut tex = TexMode::new(TexConfig {
        scripts: false,
        ..TexConfig::default()
    });
    assert_eq!(type_str(&mut tex, "x^2").0, "x^2");
}

#[test]
fn accents() {
    assert_eq!(typed("\\hat{x}"), "x̂");
    assert_eq!(typed("\\vec{v}"), "v⃗");
    // Unicode cannot put one accent over several characters.
    assert_eq!(typed("\\hat{xy}"), "\\hat{xy}");
    assert_eq!(typed("\\hat{⌫ "), "\u{302} ");
}

#[test]
fn shortcuts_flush_and_pass() {
    let mut tex = TexMode::default();
    type_str(&mut tex, "\\alp");
    let ctrl = Modifiers {
        control: true,
        ..Modifiers::NONE
    };
    assert_eq!(
        tex.process_key(Key::Char('c'), ctrl),
        KeyResult::passed("\\alp")
    );
    assert!(!tex.is_composing());
    assert_eq!(tex.process_key(Key::Char('v'), ctrl), KeyResult::passed(""));
}

#[test]
fn flush_returns_unconverted_text() {
    let mut tex = TexMode::default();
    type_str(&mut tex, "\\alp");
    assert_eq!(tex.flush(), "\\alp");
    assert_eq!(tex.preedit(), "");
}

fn key_strategy() -> impl Strategy<Value = Key> {
    prop_oneof![
        8 => prop::char::range(' ', '~').prop_map(Key::Char),
        2 => prop::sample::select(vec!['\\', '^', '_', '{', '}', 'α', '2']).prop_map(Key::Char),
        1 => prop::sample::select(vec![
            Key::Backspace, Key::Escape, Key::Enter, Key::Tab,
            Key::Up, Key::Down, Key::PageUp, Key::PageDown, Key::Other,
        ]),
    ]
}

proptest! {
    /// Any key sequence leaves a consistent state: the cursor stays inside
    /// the candidate list, and flushing always returns to idle.
    #[test]
    fn never_inconsistent(keys in prop::collection::vec(key_strategy(), 0..40)) {
        let mut tex = TexMode::default();
        for key in keys {
            tex.process_key(key, Modifiers::NONE);
            if let Some(i) = tex.cursor() {
                prop_assert!(i < tex.candidates().len());
            }
            prop_assert_eq!(tex.is_composing(), !tex.preedit().is_empty());
        }
        tex.flush();
        prop_assert!(!tex.is_composing());
    }

    /// Text without TeX syntax is never altered.
    #[test]
    fn plain_text_is_untouched(s in "[a-zA-Z0-9 .,;:!?()+=*/-]{0,40}") {
        prop_assert_eq!(typed(&s), s);
    }
}

#[test]
fn labels() {
    let c = Candidate {
        text: "α".into(),
        command: "\\alpha".into(),
    };
    assert_eq!(c.label(), "α  \\alpha");
    let bare = Candidate {
        text: "x".into(),
        command: String::new(),
    };
    assert_eq!(bare.label(), "x");
}

#[test]
fn clicks_are_relative_to_the_visible_page() {
    let mut tex = TexMode::new(TexConfig::default());
    type_str(&mut tex, "\\a");
    let all = tex.candidates();
    assert!(all.len() > 10, "need a second page");
    assert_eq!(tex.page_start(), 0);
    // Page down: the highlighted candidate moves to the second page.
    tex.process_key(Key::PageDown, Modifiers::NONE);
    assert_eq!(tex.page_start(), 9);
    let mut clicked = tex.clone();
    assert_eq!(clicked.select_on_page(1), Some(all[10].text.clone()));
    assert_eq!(tex.clone().select_on_page(9), None);
    // Nothing composing: nothing to click.
    assert_eq!(TexMode::new(TexConfig::default()).select_on_page(0), None);
}
