//! The window pad's undo shortcut. The application keeps the keyboard, so
//! the input method sees the keys: while the pad has ink it claims the
//! shortcut from the frontend (`org.inktex.Frontend1.Claim`), which takes
//! the key from the application and signals it (`ShortcutPressed`). With
//! an empty pad the claim is released and the application gets the key.
//! The GNOME Shell extension holds the key itself (`Ink1.GetUndoShortcut`).

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::glib;
use zbus::Connection;
use zbus::message::Type;

use crate::ink::{self, SharedInk};

const FRONTEND: &str = "org.inktex.Frontend";
const FRONTEND_PATH: &str = "/org/inktex/Frontend1";
const FRONTEND_INTERFACE: &str = "org.inktex.Frontend1";

#[derive(Default)]
struct State {
    conn: Option<Connection>,
    /// The shortcut claimed now, if any.
    claimed: Option<String>,
}

#[derive(Clone, Default)]
pub struct Claims(Rc<RefCell<State>>);

impl Claims {
    /// Connects, and undoes a stroke whenever the claimed shortcut comes.
    pub fn start(ink: &SharedInk) -> Claims {
        let claims = Claims::default();
        let (this, ink) = (claims.clone(), Rc::downgrade(ink));
        glib::MainContext::default().spawn_local(async move {
            let conn = match Connection::session().await {
                Ok(c) => c,
                Err(e) => {
                    debug!("no undo shortcut: {e}");
                    return;
                }
            };
            let rule = format!(
                "type='signal',interface='{FRONTEND_INTERFACE}',member='ShortcutPressed',path='{FRONTEND_PATH}'"
            );
            let added = conn
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "AddMatch",
                    &rule,
                )
                .await;
            if let Err(e) = added {
                debug!("no undo shortcut: {e}");
                return;
            }
            let mut stream = zbus::MessageStream::from(&conn);
            this.0.borrow_mut().conn = Some(conn);
            if let Some(ink) = ink.upgrade() {
                this.sync(&ink);
            }
            while let Some(msg) = std::future::poll_fn(|cx| {
                futures_core::Stream::poll_next(std::pin::Pin::new(&mut stream), cx)
            })
            .await
            {
                let Ok(msg) = msg else { continue };
                let header = msg.header();
                if msg.message_type() != Type::Signal
                    || header.member().is_none_or(|m| m != "ShortcutPressed")
                {
                    continue;
                }
                let Ok(shortcut) = msg.body().deserialize::<String>() else {
                    continue;
                };
                let claimed = this.0.borrow().claimed.clone();
                if claimed.as_deref() == Some(shortcut.as_str()) {
                    let Some(ink) = ink.upgrade() else { break };
                    debug!("undo by shortcut");
                    ink::undo(&ink);
                }
            }
        });
        claims
    }

    /// Claims the undo shortcut while the pad has ink, and releases it when
    /// it has none.
    pub fn sync(&self, ink: &SharedInk) {
        let has_ink = !ink.borrow().session.document().strokes().is_empty();
        let wanted = if has_ink {
            Some(crate::settings().pad.undo_shortcut).filter(|s| !s.is_empty())
        } else {
            None
        };
        let conn = {
            let mut state = self.0.borrow_mut();
            if state.claimed == wanted {
                return;
            }
            let Some(conn) = state.conn.clone() else {
                return;
            };
            state.claimed.clone_from(&wanted);
            conn
        };
        glib::MainContext::default().spawn_local(async move {
            let shortcuts: Vec<String> = wanted.iter().cloned().collect();
            let sent = conn
                .call_method(
                    Some(FRONTEND),
                    FRONTEND_PATH,
                    Some(FRONTEND_INTERFACE),
                    "Claim",
                    &shortcuts,
                )
                .await;
            match sent {
                Ok(_) => debug!("claimed {shortcuts:?}"),
                Err(e) => debug!("cannot claim {shortcuts:?}: {e}"),
            }
        });
    }
}
