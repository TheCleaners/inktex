//! `org.inktex.Frontend1`: what the drawing pad calls, on the session bus.
//!
//! Engines live on IBus's own bus, one per input context. They report focus
//! changes here, and the service commits through the focused one, or holds
//! the text for the one used last until it is focused again.

use std::sync::{Arc, Mutex};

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
}
