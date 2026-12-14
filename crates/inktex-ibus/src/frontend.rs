//! `org.inktex.Frontend1`: what the drawing pad calls, on the session bus.
//!
//! Engines live on IBus's own bus, one per input context. They report focus
//! changes here, and the service commits through the focused one, or holds
//! the text for the one used last until it is focused again.
//!
//! The window pad claims shortcuts while it has ink (undo): the engines
//! take those keys from the application and the service signals them to
//! the pad. A claim ends when the pad releases it or leaves the bus. While
//! there are claims, the service also signals modifiers being pressed and
//! released, so the pad can show what a click will do, and pan with the
//! pan key.

use std::sync::{Arc, Mutex};

use inktex_core::Modifiers;
use inktex_core::shortcut::Shortcut;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, interface};

use crate::engine::Engine;
use crate::wire;

pub const BUS_NAME: &str = "org.inktex.Frontend";
pub const OBJECT_PATH: &str = "/org/inktex/Frontend1";

/// An input context and the engine serving it. In IBus's global-engine
/// mode one engine serves several contexts, so contexts are told apart by
/// their own object path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub path: String,
    pub engine: String,
}

/// Which input context has focus, and text waiting for one. Shared by all
/// engines and the service.
#[derive(Debug, Default)]
pub struct Focus {
    focused: Option<Context>,
    last: Option<Context>,
    held: String,
    held_for: Option<Context>,
    /// Shortcuts claimed by the pad: its bus name, the shortcut as
    /// written, and parsed.
    claims: Vec<(String, String, Shortcut)>,
    /// The modifiers as last signalled to the pad.
    pad_modifiers: Modifiers,
    /// The session bus connection, where the service signals shortcuts.
    pub session: Option<Connection>,
}

pub type SharedFocus = Arc<Mutex<Focus>>;

/// ibus-daemon's own placeholder context, focused when no application's is.
pub const PLACEHOLDER_CLIENT: &str = "fake";

/// Where `Commit` sends text.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    /// Commit now, through this engine.
    Now(String),
    /// Held for this input context.
    Held(String),
    /// No input context was ever used.
    None,
}

impl Focus {
    pub fn commit(&mut self, text: &str) -> Target {
        if let Some(ctx) = &self.focused {
            return Target::Now(ctx.engine.clone());
        }
        // Text already held keeps its target.
        let Some(target) = self.held_for.clone().or_else(|| self.last.clone()) else {
            return Target::None;
        };
        self.held.push_str(text);
        let path = target.path.clone();
        self.held_for = Some(target);
        Target::Held(path)
    }

    /// A context gained focus: returns held text its engine should commit.
    pub fn focus_in(&mut self, ctx: Context, client: &str) -> Option<String> {
        if client == PLACEHOLDER_CLIENT {
            self.focused = None;
            return None;
        }
        let take = match &self.held_for {
            Some(target) => target.path == ctx.path,
            // The target is gone: the next focused context takes the text,
            // so it is never dropped silently.
            None => !self.held.is_empty(),
        };
        self.focused = Some(ctx.clone());
        self.last = Some(ctx);
        if take && !self.held.is_empty() {
            self.held_for = None;
            Some(std::mem::take(&mut self.held))
        } else {
            None
        }
    }

    pub fn focus_out(&mut self, path: &str) {
        if self.focused.as_ref().is_some_and(|c| c.path == path) {
            self.focused = None;
        }
    }

    /// Replaces `owner`'s claims; an empty list releases them.
    pub fn claim(&mut self, owner: &str, shortcuts: Vec<(String, Shortcut)>) {
        self.claims.retain(|(o, _, _)| o != owner);
        self.claims.extend(
            shortcuts
                .into_iter()
                .map(|(text, s)| (owner.to_owned(), text, s)),
        );
        // Without claims the pad is told nothing, and forgets what it was
        // told: the next claims start from nothing held.
        if self.claims.is_empty() {
            self.pad_modifiers = Modifiers::NONE;
        }
    }

    /// The claimed shortcut, as written, that this key press is (`keycode`
    /// is the evdev code: digits and Enter match by position, whatever
    /// Shift makes of them).
    pub fn claimed(&self, keysym: u32, keycode: u32, mods: Modifiers) -> Option<String> {
        self.claims
            .iter()
            .find(|(_, _, s)| s.matches_key(keysym, keycode, mods))
            .map(|(_, text, _)| text.clone())
    }

    /// The modifiers held after this key event, if the pad should be
    /// told: it has claims, and they changed.
    pub fn modifiers_changed(
        &mut self,
        keysym: u32,
        released: bool,
        before: Modifiers,
    ) -> Option<Modifiers> {
        let held = inktex_core::padkeys::held_after(keysym, released, before)?;
        if self.claims.is_empty() || held == self.pad_modifiers {
            return None;
        }
        self.pad_modifiers = held;
        Some(held)
    }

    /// Where a paste goes: the focused input context's engine.
    pub fn focused_engine(&self) -> Option<String> {
        self.focused.as_ref().map(|c| c.engine.clone())
    }

    /// An engine was destroyed: the contexts it served are gone.
    pub fn engine_destroyed(&mut self, engine: &str) {
        for slot in [&mut self.focused, &mut self.last, &mut self.held_for] {
            if slot.as_ref().is_some_and(|c| c.engine == engine) {
                *slot = None;
            }
        }
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.inktex.Frontend1.Error")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    /// No input context was ever used.
    NoTarget(String),
    /// Not a shortcut.
    InvalidShortcut(String),
}

/// The service, on the session bus.
pub struct Frontend {
    pub focus: SharedFocus,
    /// The connection to IBus's bus, where the engines are.
    pub ibus: Connection,
}

#[interface(name = "org.inktex.Frontend1")]
impl Frontend {
    /// Commits `text` to the focused input context; without one, holds it
    /// for the context used last and commits it when that is focused again.
    async fn commit(&self, text: &str) -> Result<(), Error> {
        if text.is_empty() {
            return Ok(());
        }
        let target = self.focus.lock().expect("focus lock").commit(text);
        crate::debug(format_args!("pad commit: {target:?}"));
        match target {
            Target::Now(path) => {
                let emitter = SignalEmitter::new(&self.ibus, path)?;
                Engine::commit_text(&emitter, &wire::text(text)).await?;
                Ok(())
            }
            Target::Held(_) => Ok(()),
            Target::None => Err(Error::NoTarget("no input context to commit to".into())),
        }
    }

    /// The caller takes these shortcuts (`<Control>z`) from the
    /// application, replacing what it claimed before; none releases them.
    /// Released too when the caller leaves the bus.
    async fn claim(
        &self,
        shortcuts: Vec<String>,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let owner = header
            .sender()
            .map(|s| s.to_string())
            .ok_or_else(|| Error::NoTarget("no sender".into()))?;
        let mut parsed = Vec::new();
        for text in shortcuts {
            let s = Shortcut::parse(&text)
                .ok_or_else(|| Error::InvalidShortcut(format!("not a shortcut: {text:?}")))?;
            parsed.push((text, s));
        }
        crate::debug(format_args!(
            "claimed by {owner}: {:?}",
            parsed.iter().map(|(t, _)| t).collect::<Vec<_>>()
        ));
        self.focus.lock().expect("focus lock").claim(&owner, parsed);
        Ok(())
    }

    /// Pastes into the focused input context: sends it Control+V. An
    /// error when no context has focus.
    async fn paste(&self) -> Result<(), Error> {
        let engine = self.focus.lock().expect("focus lock").focused_engine();
        crate::debug(format_args!("pad paste: {engine:?}"));
        let engine =
            engine.ok_or_else(|| Error::NoTarget("no input context to paste into".into()))?;
        let emitter = SignalEmitter::new(&self.ibus, engine)?;
        Engine::paste(&emitter).await?;
        Ok(())
    }

    /// A claimed shortcut was pressed.
    #[zbus(signal)]
    pub async fn shortcut_pressed(emitter: &SignalEmitter<'_>, shortcut: &str) -> zbus::Result<()>;

    /// Shift or Control was pressed or released, while the pad has claims.
    #[zbus(signal)]
    pub async fn modifiers(
        emitter: &SignalEmitter<'_>,
        shift: bool,
        control: bool,
    ) -> zbus::Result<()>;

    /// A modifier was pressed or released, while the pad has claims: all
    /// of them held now, as bits (Shift 1, Control 2, Alt 4, Super 8).
    #[zbus(signal)]
    pub async fn held(emitter: &SignalEmitter<'_>, modifiers: u32) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(n: u32) -> Context {
        Context {
            path: format!("/ic/{n}"),
            engine: "/e/1".into(),
        }
    }

    #[test]
    fn commits_to_the_focused_context() {
        let mut f = Focus::default();
        assert_eq!(f.commit("x"), Target::None);
        f.focus_in(ctx(1), "app");
        assert_eq!(f.commit("x"), Target::Now("/e/1".into()));
        assert!(f.held.is_empty());
    }

    #[test]
    fn the_placeholder_context_is_no_focus() {
        let mut f = Focus::default();
        f.focus_in(ctx(1), "app");
        f.focus_out("/ic/1");
        assert_eq!(f.focus_in(ctx(9), PLACEHOLDER_CLIENT), None);
        assert_eq!(f.commit("x"), Target::Held("/ic/1".into()));
    }

    #[test]
    fn holds_for_the_context_used_last() {
        let mut f = Focus::default();
        f.focus_in(ctx(1), "app");
        f.focus_out("/ic/1");
        assert_eq!(f.commit("a"), Target::Held("/ic/1".into()));
        assert_eq!(f.commit("b"), Target::Held("/ic/1".into()));
        // Another context does not take it; the target does, once.
        assert_eq!(f.focus_in(ctx(2), "app"), None);
        f.focus_out("/ic/2");
        assert_eq!(
            f.commit("c"),
            Target::Held("/ic/1".into()),
            "keeps its target"
        );
        assert_eq!(f.focus_in(ctx(1), "app").as_deref(), Some("abc"));
        f.focus_out("/ic/1");
        assert_eq!(f.focus_in(ctx(1), "app"), None);
    }

    #[test]
    fn a_vanished_target_passes_the_text_on() {
        let mut f = Focus::default();
        f.focus_in(ctx(1), "app");
        f.focus_out("/ic/1");
        f.commit("held");
        f.engine_destroyed("/e/1");
        let other = Context {
            path: "/ic/2".into(),
            engine: "/e/2".into(),
        };
        assert_eq!(f.focus_in(other, "app").as_deref(), Some("held"));
    }

    #[test]
    fn focus_out_of_another_context_keeps_focus() {
        let mut f = Focus::default();
        f.focus_in(ctx(1), "app");
        f.focus_in(ctx(2), "app");
        f.focus_out("/ic/1"); // late, after /ic/2 took focus
        assert_eq!(f.commit("x"), Target::Now("/e/1".into()));
    }

    #[test]
    fn claims_belong_to_their_owner() {
        let mut f = Focus::default();
        let z = Shortcut::parse("<Control>z").unwrap();
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::NONE
        };
        assert_eq!(f.claimed(0x7a, 44, ctrl), None);
        f.claim(":1.5", vec![("<Control>z".into(), z)]);
        assert_eq!(f.claimed(0x7a, 44, ctrl).as_deref(), Some("<Control>z"));
        assert_eq!(f.claimed(0x7a, 44, Modifiers::NONE), None);
        // Another client's release leaves it; its owner's releases it.
        f.claim(":1.9", vec![]);
        assert!(f.claimed(0x7a, 44, ctrl).is_some());
        f.claim(":1.5", vec![]);
        assert_eq!(f.claimed(0x7a, 44, ctrl), None);
    }

    #[test]
    fn shift_digits_match_by_position_and_modifiers_are_told() {
        let mut f = Focus::default();
        let shift = Modifiers {
            shift: true,
            ..Modifiers::NONE
        };
        // No claims: nothing to tell.
        assert_eq!(f.modifiers_changed(0xffe1, false, Modifiers::NONE), None);
        let one = Shortcut::parse("<Shift>1").unwrap();
        f.claim(":1.5", vec![("<Shift>1".into(), one)]);
        // Shift+1 is "!" on a US layout, keycode 2 on all of them.
        assert_eq!(f.claimed(0x21, 2, shift).as_deref(), Some("<Shift>1"));
        assert_eq!(
            f.modifiers_changed(0xffe1, false, Modifiers::NONE),
            Some(shift)
        );
        // Repeats of a held key change nothing.
        assert_eq!(f.modifiers_changed(0xffe1, false, shift), None);
        assert_eq!(f.modifiers_changed(0x21, false, shift), None);
        assert_eq!(
            f.modifiers_changed(0xffe1, true, shift),
            Some(Modifiers::NONE)
        );
        // Alt too (the pad pans with it).
        let alt = f.modifiers_changed(0xffe9, false, Modifiers::NONE);
        assert!(alt.is_some_and(|m| m.alt));
        // Claims ending forget Shift: pressed again under new claims, it
        // is told again.
        assert!(
            f.modifiers_changed(0xffe1, false, Modifiers::NONE)
                .is_some()
        );
        f.claim(":1.5", vec![]);
        f.claim(":1.5", vec![("<Shift>1".into(), one)]);
        assert!(
            f.modifiers_changed(0xffe1, false, Modifiers::NONE)
                .is_some()
        );
    }
}
