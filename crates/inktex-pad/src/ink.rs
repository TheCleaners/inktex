//! The ink session and what drives it: recognition once the pen rests, one
//! request at a time, and commits through the frontend. The window and the
//! GNOME Shell pad share it, so both behave the same.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use inktex_core::ink::Point;
use inktex_core::padkeys::{self, Action};
use inktex_core::session::{Added, InkSession, RecognitionRequest, Status};

use crate::dbus;

/// Recognize after the pen rests this long.
pub const PAUSE: Duration = Duration::from_millis(350);

/// Ask for alternatives once the first answer has been up this long with
/// the pen at rest: asking sooner would hold up the next stroke's
/// recognition, which waits for the request that is out.
pub const ALTERNATIVES_PAUSE: Duration = Duration::from_millis(400);

pub struct Ink {
    pub session: InkSession,
    /// Bumped on every edit, so only the last pause triggers recognition.
    generation: u64,
    conn: Option<zbus::Connection>,
    /// Called after every change to the session's state.
    listener: Option<Rc<dyn Fn()>>,
    /// Opened for one formula (`inktex-pad --once`): close after it.
    once: bool,
}

pub type SharedInk = Rc<RefCell<Ink>>;

pub fn new(conn: Option<zbus::Connection>) -> SharedInk {
    Rc::new(RefCell::new(Ink {
        session: InkSession::new(),
        generation: 0,
        conn,
        listener: None,
        once: false,
    }))
}

/// The pad was opened for one formula.
pub fn set_once(ink: &SharedInk) {
    ink.borrow_mut().once = true;
    debug!("once");
}

/// Whether the pad closes after an insert: opened for one formula, or not
/// pinned open.
pub fn closes_after_insert(ink: &SharedInk) -> bool {
    inktex_core::session::closes_after_insert(crate::placement::pinned(), ink.borrow().once)
}

pub fn set_listener(ink: &SharedInk, f: impl Fn() + 'static) {
    ink.borrow_mut().listener = Some(Rc::new(f));
}

/// Tells the listener; no borrow of the ink is held while it runs.
pub fn changed(ink: &SharedInk) {
    let listener = ink.borrow().listener.clone();
    if let Some(f) = listener {
        f();
    }
}

/// The pen touched down: recognition waits for the next pause.
pub fn pen_down(ink: &SharedInk) {
    ink.borrow_mut().generation += 1;
}

/// A stroke drawn: ink, or, scribbled over ink, an erasure (a setting).
pub fn add_stroke(ink: &SharedInk, points: Vec<Point>) {
    let n = points.len();
    let scribbles_erase = crate::settings().pad.scribble_erases;
    match ink.borrow_mut().session.add_ink(points, scribbles_erase) {
        Added::Stroke => debug!("stroke {n} points"),
        Added::Erased(k) => debug!("scribble erased {k}"),
        Added::Nothing => {}
    }
    edited(ink);
}

/// A stroke drawn with an eraser: a pen's eraser end, or a side button
/// (or a mouse's right or middle button), which erases when the settings
/// say so and draws otherwise.
pub fn eraser_stroke(ink: &SharedInk, points: Vec<Point>, eraser_end: bool) {
    if !eraser_end && !crate::settings().pad.button_erases {
        add_stroke(ink, points);
        return;
    }
    let n = ink.borrow_mut().session.erase_along(&points);
    debug!("erased {n}");
    edited(ink);
}

/// The keys the pad holds now, and what each does (`padkeys`). While a
/// candidate is being corrected it holds none.
pub fn keys(ink: &SharedInk, correcting: bool) -> Vec<(String, Action)> {
    let settings = crate::settings().pad;
    let pad = padkeys::Pad::of(
        &ink.borrow().session,
        crate::placement::pinned(),
        correcting,
    );
    padkeys::keys(&pad, &key_settings(&settings))
}

fn key_settings(settings: &inktex_config::Pad) -> padkeys::Settings<'_> {
    padkeys::Settings {
        undo: &settings.undo_shortcut,
        clear: &settings.clear_shortcut,
        pick_keys: settings.pick_keys,
        images: images_available(),
    }
}

/// Whether candidates can be picked as images: the chosen renderer, or
/// one for `auto`, is installed.
pub fn images_available() -> bool {
    crate::formula::available(crate::settings().images.renderer).is_some()
}

/// Candidate `index` drawn as an image. Once drawn, the candidate is taken
/// from the session (as an insert takes it) and recorded; if it cannot be
/// drawn, the ink stays, to pick it as text. The LaTeX, and the image or
/// why not.
pub async fn image(
    ink: &SharedInk,
    index: usize,
) -> Option<(String, Result<crate::formula::Image, String>)> {
    let latex = ink.borrow().session.candidates().get(index)?.clone();
    let renderer = crate::settings().images.renderer;
    let drawing = latex.clone();
    let drawn = gtk4::gio::spawn_blocking(move || crate::formula::render(&drawing, renderer))
        .await
        .unwrap_or_else(|_| Err("the renderer failed".to_owned()));
    match &drawn {
        Ok(image) => {
            debug!(
                "image {latex:?} by {}: {} bytes of PNG{}",
                image.renderer,
                image.png.len(),
                if image.svg.is_some() { ", and SVG" } else { "" }
            );
            let still_there = ink.borrow().session.candidates().get(index) == Some(&latex);
            if still_there {
                let strokes = crate::record::strokes(ink.borrow().session.document());
                ink.borrow_mut().session.take(index);
                crate::record::save(&latex, None, strokes);
                changed(ink);
            }
        }
        Err(e) => debug!("image {latex:?} not drawn: {e}"),
    }
    Some((latex, drawn))
}

/// Pastes the clipboard into the application, through the input method.
pub async fn paste(ink: &SharedInk) -> Result<(), String> {
    let conn = connection(ink).await?;
    let pasted = dbus::paste(&conn).await;
    match &pasted {
        Ok(()) => debug!("pasted"),
        Err(e) => debug!("not pasted: {e}"),
    }
    pasted
}

/// The toolbar buttons' tooltips, by button name (`padkeys::tooltips`):
/// they name the keys the settings give.
pub fn tooltips() -> Vec<(String, String)> {
    let settings = crate::settings().pad;
    padkeys::tooltips(&key_settings(&settings))
}

/// The undo shortcut alone, while undoing is wanted: for a GNOME Shell
/// extension from before the other keys (`Ink1.UndoKey`).
pub fn undo_key(ink: &SharedInk) -> Option<String> {
    let wanted = ink.borrow().session.wants_undo_key();
    let key = crate::settings().pad.undo_shortcut;
    (wanted && !key.is_empty()).then_some(key)
}

pub fn undo(ink: &SharedInk) {
    debug!("undo");
    ink.borrow_mut().session.undo();
    edited(ink);
}

pub fn clear(ink: &SharedInk) {
    debug!("clear");
    ink.borrow_mut().session.clear();
    edited(ink);
}

/// After any edit: tell the listener, and recognize once the pen rests.
fn edited(ink: &SharedInk) {
    changed(ink);
    let generation = {
        let mut i = ink.borrow_mut();
        i.generation += 1;
        i.generation
    };
    let weak = Rc::downgrade(ink);
    glib::timeout_add_local_once(PAUSE, move || {
        if let Some(ink) = weak.upgrade()
            && ink.borrow().generation == generation
        {
            pump(&ink);
        }
    });
}

/// Sends the next recognition request, if one is due. The session allows
/// one at a time; each answer pumps again. With nothing left to recognize,
/// asks for alternatives after a further rest.
fn pump(ink: &SharedInk) {
    let Some(req) = ink.borrow_mut().session.next_request() else {
        let generation = ink.borrow().generation;
        let weak = Rc::downgrade(ink);
        glib::timeout_add_local_once(ALTERNATIVES_PAUSE, move || {
            if let Some(ink) = weak.upgrade()
                && ink.borrow().generation == generation
            {
                let req = ink.borrow_mut().session.next_alternatives();
                if let Some(req) = req {
                    send(&ink, req);
                }
            }
        });
        return;
    };
    send(ink, req);
}

/// Sends one request, hands the answer to the session, and pumps again.
fn send(ink: &SharedInk, req: RecognitionRequest) {
    debug!(
        "recognize {} strokes, {} candidates",
        req.strokes.len(),
        req.max_candidates
    );
    changed(ink);
    let ink = ink.clone();
    glib::MainContext::default().spawn_local(async move {
        let result = match connection(&ink).await {
            Ok(conn) => dbus::recognize(&conn, &req).await,
            Err(e) => Err(e),
        };
        if let Err(e) = &result {
            debug!("recognition failed: {e}");
        }
        ink.borrow_mut().session.finish(req.region, result);
        changed(&ink);
        pump(&ink);
    });
}

/// Takes candidate `index`, or the user's correction of it, and commits it
/// through the frontend. Returns the text, and why the frontend did not
/// take it, if it did not.
pub async fn choose(
    ink: &SharedInk,
    index: usize,
    corrected: Option<&str>,
) -> Option<(String, Result<(), String>)> {
    let strokes = crate::record::strokes(ink.borrow().session.document());
    let text = match corrected {
        None => {
            let text = ink.borrow_mut().session.take(index)?;
            crate::record::save(&text, None, strokes);
            text
        }
        Some(corrected) => {
            let (candidate, text) = ink.borrow_mut().session.take_corrected(index, corrected)?;
            debug!("corrected {candidate:?} to {text:?}");
            crate::record::save(&text, Some(&candidate), strokes);
            text
        }
    };
    changed(ink);
    let sent = match connection(ink).await {
        Ok(conn) => dbus::commit(&conn, &text).await,
        Err(e) => Err(e),
    };
    match &sent {
        Ok(()) => debug!("commit {text:?} via frontend"),
        Err(e) => debug!("commit {text:?} via clipboard ({e})"),
    }
    Some((text, sent))
}

/// The session bus connection, opened on first use.
async fn connection(ink: &SharedInk) -> Result<zbus::Connection, String> {
    if let Some(c) = ink.borrow().conn.clone() {
        return Ok(c);
    }
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| format!("no session bus: {e}"))?;
    ink.borrow_mut().conn = Some(conn.clone());
    Ok(conn)
}

/// The session's state as the shell pad receives it: a status name, a
/// message for failures, the candidates, and the strokes to draw (x, y).
pub type State = (String, String, Vec<String>, Vec<Vec<(f64, f64)>>);

pub fn state(ink: &SharedInk) -> State {
    let i = ink.borrow();
    let strokes = i
        .session
        .document()
        .strokes()
        .values()
        .map(|s| s.points.iter().map(|p| (p.x, p.y)).collect())
        .collect();
    let (status, message) = match i.session.status() {
        Status::Empty => ("empty", String::new()),
        Status::Recognizing => ("recognizing", String::new()),
        Status::Ready => ("ready", String::new()),
        Status::Failed(e) => ("failed", e),
    };
    (status.to_owned(), message, i.session.candidates(), strokes)
}
