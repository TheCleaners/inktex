//! The window pad's keys: the undo shortcut, and the keys that pick
//! candidates and close the pad (`inktex_core::padkeys` says which, when).
//! The application keeps the keyboard, so the input method sees the keys:
//! the pad claims them from the frontend (`org.inktex.Frontend1.Claim`),
//! which takes them from the application and signals each press
//! (`ShortcutPressed`). Keys the pad does not hold go to the application.
//! While it holds any, the frontend also says which modifiers are held
//! (`Held`): the pad has no keyboard, so it learns them only so, to show
//! that a click picks as an image, and to pan with the pan key.
//! The GNOME Shell extension holds the keys itself (`Ink1.Keys`).

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::glib;
use zbus::Connection;
use zbus::message::Type;

use inktex_core::padkeys::Action;

const FRONTEND: &str = "org.inktex.Frontend";
const FRONTEND_PATH: &str = "/org/inktex/Frontend1";
const FRONTEND_INTERFACE: &str = "org.inktex.Frontend1";

#[derive(Default)]
struct State {
    conn: Option<Connection>,
    /// The keys claimed now, and what each does.
    claimed: Vec<(String, Action)>,
}

#[derive(Clone, Default)]
pub struct Claims(Rc<RefCell<State>>);

impl Claims {
    /// Connects, and runs `on_key` with the action of each claimed key
    /// pressed. `wanted` gives the keys to claim once connected.
    pub fn start(
        &self,
        wanted: impl Fn() -> Vec<(String, Action)> + 'static,
        on_key: impl Fn(Action) + 'static,
        on_modifiers: impl Fn(inktex_core::Modifiers) + 'static,
    ) {
        let this = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let conn = match Connection::session().await {
                Ok(c) => c,
                Err(e) => {
                    debug!("no keys: {e}");
                    return;
                }
            };
            let rule =
                format!("type='signal',interface='{FRONTEND_INTERFACE}',path='{FRONTEND_PATH}'");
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
                debug!("no keys: {e}");
                return;
            }
            let mut stream = zbus::MessageStream::from(&conn);
            this.0.borrow_mut().conn = Some(conn);
            this.sync(wanted());
            while let Some(msg) = std::future::poll_fn(|cx| {
                futures_core::Stream::poll_next(std::pin::Pin::new(&mut stream), cx)
            })
            .await
            {
                let Ok(msg) = msg else { continue };
                let header = msg.header();
                if msg.message_type() != Type::Signal {
                    continue;
                }
                let member = header.member().map(|m| m.to_string()).unwrap_or_default();
                if member == "Held" {
                    if let Ok(bits) = msg.body().deserialize::<u32>() {
                        on_modifiers(inktex_core::Modifiers::from_bits(bits));
                    }
                    continue;
                }
                if member != "ShortcutPressed" {
                    continue;
                }
                let Ok(shortcut) = msg.body().deserialize::<String>() else {
                    continue;
                };
                let action = this
                    .0
                    .borrow()
                    .claimed
                    .iter()
                    .find(|(k, _)| *k == shortcut)
                    .map(|&(_, a)| a);
                if let Some(action) = action {
                    debug!("{} by key {shortcut}", action.name());
                    on_key(action);
                }
            }
        });
    }

    /// Claims these keys, releasing those claimed before; none releases
    /// them all.
    pub fn sync(&self, wanted: Vec<(String, Action)>) {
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
            let shortcuts: Vec<String> = wanted.into_iter().map(|(k, _)| k).collect();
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
