//! The IBus Factory, Engine and Service objects.

use inktex_core::{Key, Modifiers, TexMode};
use zbus::object_server::{ObjectServer, SignalEmitter};
use zbus::{OwnedObjectPath, OwnedVariant, fdo, interface};

use crate::frontend::{Context, SharedFocus};
use crate::{ENGINE_NAME, keys, wire};

/// `IBusPreeditFocusMode`: the client commits a visible preedit when focus
/// leaves, so focus loss never drops what was typed.
const PREEDIT_COMMIT: u32 = 1;

/// `org.freedesktop.IBus.Factory`: makes one engine per input context.
pub struct Factory {
    next_id: u32,
    focus: SharedFocus,
}

impl Factory {
    pub fn new(focus: SharedFocus) -> Factory {
        Factory { next_id: 0, focus }
    }
}

#[interface(name = "org.freedesktop.IBus.Factory")]
impl Factory {
    async fn create_engine(
        &mut self,
        name: &str,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> fdo::Result<OwnedObjectPath> {
        if name != ENGINE_NAME {
            return Err(fdo::Error::InvalidArgs(format!("no engine named {name}")));
        }
        self.next_id += 1;
        let path = format!("/org/freedesktop/IBus/Engine/{}", self.next_id);
        server
            .at(path.as_str(), Engine::new(path.clone(), self.focus.clone()))
            .await?;
        server
            .at(
                path.as_str(),
                Service {
                    path: path.clone(),
                    focus: self.focus.clone(),
                },
            )
            .await?;
        crate::debug(format_args!("created {path}"));
        OwnedObjectPath::try_from(path).map_err(|e| fdo::Error::Failed(e.to_string()))
    }
}

/// `org.freedesktop.IBus.Service`: the daemon destroys engines through it.
pub struct Service {
    path: String,
    focus: SharedFocus,
}

#[interface(name = "org.freedesktop.IBus.Service")]
impl Service {
    async fn destroy(&self, #[zbus(object_server)] server: &ObjectServer) -> fdo::Result<()> {
        crate::debug(format_args!("destroying {}", self.path));
        self.focus
            .lock()
            .expect("focus lock")
            .engine_destroyed(&self.path);
        server.remove::<Engine, _>(self.path.as_str()).await?;
        server.remove::<Service, _>(self.path.as_str()).await?;
        Ok(())
    }
}

/// `org.freedesktop.IBus.Engine`: TeX mode for one input context.
pub struct Engine {
    /// This engine's object path, which names it to the pad's service.
    path: String,
    focus: SharedFocus,
    tex: TexMode,
    /// What the panel currently shows, so updates are only sent on change.
    shown_preedit: String,
    shown_candidates: Option<(Vec<String>, Option<usize>)>,
    content_type: (u32, u32),
    /// The user's settings file, read again when it changes.
    settings: inktex_config::Watch,
}

impl Engine {
    pub fn new(path: String, focus: SharedFocus) -> Engine {
        let mut settings = inktex_config::Watch::new("inktex-ibus");
        let tex = TexMode::new(settings.changed().unwrap_or_default().tex);
        Engine {
            path,
            focus,
            tex,
            settings,
            shown_preedit: String::new(),
            shown_candidates: None,
            content_type: (0, 0),
        }
    }

    /// Input context `context` (by `client`) took focus: commits text the
    /// pad held for it.
    async fn focused(
        &mut self,
        context: &str,
        client: &str,
        emitter: &SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let ctx = Context {
            path: context.to_owned(),
            engine: self.path.clone(),
        };
        let held = self.focus.lock().expect("focus lock").focus_in(ctx, client);
        crate::debug(format_args!("focus in {context} ({client})"));
        // Settings changed meanwhile apply from here on.
        if let Some(config) = self.settings.changed() {
            self.abandon(emitter).await?;
            self.tex.set_config(config.tex);
        }
        if let Some(text) = held {
            crate::debug(format_args!("held text committed to {}", self.path));
            Self::commit_text(emitter, &wire::text(&text)).await?;
        }
        Ok(())
    }

    async fn unfocused(&mut self, context: &str, emitter: &SignalEmitter<'_>) -> fdo::Result<()> {
        self.focus.lock().expect("focus lock").focus_out(context);
        crate::debug(format_args!("focus out {context}"));
        Ok(self.abandon(emitter).await?)
    }

    /// Commits `commit`, then brings the preedit and candidates up to date.
    async fn sync(&mut self, emitter: &SignalEmitter<'_>, commit: &str) -> zbus::Result<()> {
        if !commit.is_empty() {
            Self::commit_text(emitter, &wire::text(commit)).await?;
        }
        let preedit = self.tex.preedit();
        if preedit != self.shown_preedit {
            let cursor = preedit.chars().count() as u32;
            Self::update_preedit_text(
                emitter,
                &wire::underlined_text(&preedit),
                cursor,
                !preedit.is_empty(),
                PREEDIT_COMMIT,
            )
            .await?;
            self.shown_preedit = preedit;
        }
        let candidates: Vec<String> = self
            .tex
            .candidates()
            .into_iter()
            .map(|c| c.label())
            .collect();
        let state = (!candidates.is_empty()).then(|| (candidates, self.tex.cursor()));
        if state != self.shown_candidates {
            let page_size = self.tex.config().page_size as u32;
            let (table, visible) = match &state {
                Some((c, cursor)) => (wire::lookup_table(c, page_size, *cursor), true),
                None => (wire::lookup_table(&[], page_size, None), false),
            };
            Self::update_lookup_table(emitter, &table, visible).await?;
            self.shown_candidates = state;
        }
        Ok(())
    }

    /// Ends any composition without committing it (the client commits a
    /// visible preedit itself on focus-out) and hides it.
    async fn abandon(&mut self, emitter: &SignalEmitter<'_>) -> zbus::Result<()> {
        self.tex.reset();
        self.sync(emitter, "").await
    }

    async fn feed(&mut self, emitter: &SignalEmitter<'_>, key: Key) -> fdo::Result<()> {
        let r = self.tex.process_key(key, Modifiers::NONE);
        Ok(self.sync(emitter, &r.commit).await?)
    }
}

#[interface(name = "org.freedesktop.IBus.Engine")]
impl Engine {
    async fn process_key_event(
        &mut self,
        keyval: u32,
        keycode: u32,
        state: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<bool> {
        // Modifiers, while the pad has claims: it shows what a click will
        // do, and pans with the pan key. The keys still go to the
        // application.
        let held = self.focus.lock().expect("focus lock").modifiers_changed(
            keyval,
            state & keys::RELEASE_MASK != 0,
            keys::modifiers(state),
        );
        if let Some(held) = held {
            let session = self.focus.lock().expect("focus lock").session.clone();
            if let Some(session) = session {
                let emitter = SignalEmitter::new(&session, crate::frontend::OBJECT_PATH)?;
                crate::frontend::Frontend::modifiers(&emitter, held.shift, held.control).await?;
                crate::frontend::Frontend::held(&emitter, held.bits()).await?;
            }
        }
        // A shortcut the pad claimed (undo while it has ink): taken from
        // the application, press and release, and signalled to the pad.
        let claimed =
            self.focus
                .lock()
                .expect("focus lock")
                .claimed(keyval, keycode, keys::modifiers(state));
        if let Some(shortcut) = claimed {
            if state & keys::RELEASE_MASK == 0 {
                crate::debug(format_args!("shortcut {shortcut} for the pad"));
                let session = self.focus.lock().expect("focus lock").session.clone();
                if let Some(session) = session {
                    let emitter = SignalEmitter::new(&session, crate::frontend::OBJECT_PATH)?;
                    crate::frontend::Frontend::shortcut_pressed(&emitter, &shortcut).await?;
                }
            }
            return Ok(true);
        }
        let Some((key, mods)) = keys::translate(keyval, state) else {
            return Ok(false);
        };
        let r = self.tex.process_key(key, mods);
        crate::debug(format_args!(
            "key {key:?} handled {} commit {:?} preedit {:?}",
            r.handled,
            r.commit,
            self.tex.preedit()
        ));
        self.sync(&emitter, &r.commit).await?;
        Ok(r.handled)
    }

    async fn candidate_clicked(
        &mut self,
        index: u32,
        _button: u32,
        _state: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        // IBus reports the index on the visible page.
        let commit = self.tex.select_on_page(index as usize).unwrap_or_default();
        Ok(self.sync(&emitter, &commit).await?)
    }

    async fn page_up(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) -> fdo::Result<()> {
        self.feed(&e, Key::PageUp).await
    }

    async fn page_down(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) -> fdo::Result<()> {
        self.feed(&e, Key::PageDown).await
    }

    async fn cursor_up(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) -> fdo::Result<()> {
        self.feed(&e, Key::Up).await
    }

    async fn cursor_down(
        &mut self,
        #[zbus(signal_emitter)] e: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        self.feed(&e, Key::Down).await
    }

    /// Without ids (daemons not asking for them): the engine stands for its
    /// context.
    async fn focus_in(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) -> fdo::Result<()> {
        let path = self.path.clone();
        self.focused(&path, "", &e).await
    }

    async fn focus_in_id(
        &mut self,
        object_path: &str,
        client: &str,
        #[zbus(signal_emitter)] e: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        self.focused(object_path, client, &e).await
    }

    async fn focus_out(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) -> fdo::Result<()> {
        let path = self.path.clone();
        self.unfocused(&path, &e).await
    }

    async fn focus_out_id(
        &mut self,
        object_path: &str,
        #[zbus(signal_emitter)] e: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        self.unfocused(object_path, &e).await
    }

    async fn reset(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) -> fdo::Result<()> {
        crate::debug(format_args!("reset, preedit {:?}", self.tex.preedit()));
        Ok(self.abandon(&e).await?)
    }

    async fn enable(&mut self) {}

    async fn disable(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) -> fdo::Result<()> {
        Ok(self.abandon(&e).await?)
    }

    async fn set_cursor_location(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    async fn set_capabilities(&mut self, _caps: u32) {}

    async fn set_surrounding_text(&mut self, _text: OwnedVariant, _cursor: u32, _anchor: u32) {}

    async fn property_activate(&mut self, _name: &str, _state: u32) {}

    async fn property_show(&mut self, _name: &str) {}

    async fn property_hide(&mut self, _name: &str) {}

    async fn process_hand_writing_event(&mut self, _coordinates: Vec<f64>) {}

    async fn cancel_hand_writing(&mut self, _n_strokes: u32) {}

    async fn panel_extension_received(&mut self, _event: OwnedVariant) {}

    async fn panel_extension_register_keys(&mut self, _data: OwnedVariant) {}

    /// Whether the daemon should call `FocusInId`/`FocusOutId`.
    #[zbus(property)]
    fn focus_id(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn active_surrounding_text(&self) -> bool {
        false
    }

    /// (purpose, hints) of the focused field.
    #[zbus(property)]
    fn content_type(&self) -> (u32, u32) {
        self.content_type
    }

    #[zbus(property)]
    fn set_content_type(&mut self, value: (u32, u32)) {
        self.content_type = value;
    }

    #[zbus(signal)]
    pub async fn commit_text(emitter: &SignalEmitter<'_>, text: &OwnedVariant) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_preedit_text(
        emitter: &SignalEmitter<'_>,
        text: &OwnedVariant,
        cursor_pos: u32,
        visible: bool,
        mode: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_auxiliary_text(
        emitter: &SignalEmitter<'_>,
        text: &OwnedVariant,
        visible: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_lookup_table(
        emitter: &SignalEmitter<'_>,
        table: &OwnedVariant,
        visible: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn forward_key_event(
        emitter: &SignalEmitter<'_>,
        keyval: u32,
        keycode: u32,
        state: u32,
    ) -> zbus::Result<()>;
}

impl Engine {
    /// Control+V to the application, pressed and released: it pastes.
    pub async fn paste(emitter: &SignalEmitter<'_>) -> zbus::Result<()> {
        const V: (u32, u32) = (0x76, 47);
        Self::forward_key_event(emitter, V.0, V.1, keys::CONTROL_MASK).await?;
        Self::forward_key_event(emitter, V.0, V.1, keys::CONTROL_MASK | keys::RELEASE_MASK).await
    }
}
