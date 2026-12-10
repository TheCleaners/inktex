//! `inktex-pad`: the surface the user draws formulas on.
//!
//! The pad holds the ink (the core's `InkSession`), asks the recognizer
//! for candidates, and hands the chosen one to the active frontend, which
//! commits it to the application. It never takes keyboard focus where the
//! compositor supports wlr-layer-shell (KDE Plasma, wlroots): the
//! application keeps typing focus while the user draws.

mod dbus;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use inktex_core::ink::Point;
use inktex_core::session::{InkSession, Status};

const APP_ID: &str = "org.inktex.Pad";
/// Recognize after the pen rests this long.
const PAUSE: Duration = Duration::from_millis(350);
const CANVAS_WIDTH: i32 = 640;
const CANVAS_HEIGHT: i32 = 220;

fn debug_enabled() -> bool {
    std::env::var_os("INKTEX_DEBUG").is_some()
}

macro_rules! debug {
    ($($arg:tt)*) => {
        if debug_enabled() {
            println!("inktex-pad: {}", format_args!($($arg)*));
        }
    };
}

struct Pad {
    session: InkSession,
    /// The stroke being drawn, in canvas coordinates.
    current: Vec<Point>,
    start: (f64, f64),
    /// Event time of the session's first point: stroke times count from it.
    t0: Option<u32>,
    /// Bumped on every edit, so only the last pause triggers recognition.
    generation: u64,
    conn: Option<zbus::Connection>,
    window: gtk::ApplicationWindow,
    canvas: gtk::DrawingArea,
    candidates: gtk::Box,
    status: gtk::Label,
    layer_shell: bool,
}

type Shared = Rc<RefCell<Pad>>;

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "usage: inktex-pad [--version]\n\nOpens the InkTeX drawing pad; see inktex-pad(1)."
        );
        return glib::ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version") {
        println!("inktex-pad {}", env!("CARGO_PKG_VERSION"));
        return glib::ExitCode::SUCCESS;
    }
    let app = gtk::Application::builder().application_id(APP_ID).build();
    // A second launch (the "open pad" key) raises the running pad.
    app.connect_activate(|app| match app.active_window() {
        Some(w) => w.present(),
        None => build(app),
    });
    app.run_with_args::<&str>(&[])
}

fn build(app: &gtk::Application) {
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("InkTeX")
        .resizable(false)
        .build();
    let layer_shell = gtk4_layer_shell::is_supported();
    if layer_shell {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some("inktex-pad"));
        window.set_anchor(Edge::Bottom, true);
        // Never take the keyboard: the application keeps typing focus.
        window.set_keyboard_mode(KeyboardMode::None);
    }

    let canvas = gtk::DrawingArea::builder()
        .content_width(CANVAS_WIDTH)
        .content_height(CANVAS_HEIGHT)
        .can_focus(false)
        .build();
    let candidates = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let status = gtk::Label::builder().xalign(0.0).hexpand(true).build();
    let undo = tool_button("edit-undo-symbolic", "Undo");
    let clear = tool_button("edit-clear-all-symbolic", "Clear");
    let close = tool_button("window-close-symbolic", "Close");
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    tools.append(&status);
    tools.append(&undo);
    tools.append(&clear);
    tools.append(&close);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    for (w, margin) in [
        (candidates.upcast_ref::<gtk::Widget>(), 6),
        (tools.upcast_ref(), 6),
    ] {
        w.set_margin_start(margin);
        w.set_margin_end(margin);
    }
    tools.set_margin_bottom(6);
    // A frame, so the white canvas stands out from what is behind the pad.
    let frame = gtk::Frame::builder()
        .child(&canvas)
        .margin_top(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    content.append(&frame);
    content.append(&candidates);
    content.append(&tools);
    window.set_child(Some(&content));

    let pad: Shared = Rc::new(RefCell::new(Pad {
        session: InkSession::new(),
        current: Vec::new(),
        start: (0.0, 0.0),
        t0: None,
        generation: 0,
        conn: None,
        window: window.clone(),
        canvas: canvas.clone(),
        candidates,
        status,
        layer_shell,
    }));

    {
        let pad = pad.clone();
        canvas.set_draw_func(move |_, cr, w, h| draw(&pad.borrow(), cr, w, h));
    }
    let drag = gtk::GestureDrag::new();
    // Any button, touch or stylus contact draws.
    drag.set_button(0);
    {
        let pad = pad.clone();
        drag.connect_drag_begin(move |g, x, y| {
            let mut p = pad.borrow_mut();
            debug!("drag begin {x:.0} {y:.0}");
            p.start = (x, y);
            let t0 = *p.t0.get_or_insert(g.current_event_time());
            p.current = vec![point(g, t0, x, y)];
            p.generation += 1;
            p.canvas.queue_draw();
        });
    }
    {
        let pad = pad.clone();
        drag.connect_drag_update(move |g, dx, dy| {
            let mut p = pad.borrow_mut();
            let (x, y) = (p.start.0 + dx, p.start.1 + dy);
            let pt = point(g, p.t0.unwrap_or(0), x, y);
            p.current.push(pt);
            p.canvas.queue_draw();
        });
    }
    {
        let pad = pad.clone();
        drag.connect_drag_end(move |_, _, _| {
            let stroke = std::mem::take(&mut pad.borrow_mut().current);
            let n = stroke.len();
            if pad.borrow_mut().session.add_stroke(stroke) {
                debug!("stroke {n} points");
            }
            edited(&pad);
        });
    }
    canvas.add_controller(drag);

    {
        let pad = pad.clone();
        undo.connect_clicked(move |_| {
            pad.borrow_mut().session.undo();
            edited(&pad);
        });
    }
    {
        let pad = pad.clone();
        clear.connect_clicked(move |_| {
            pad.borrow_mut().session.clear();
            edited(&pad);
        });
    }
    {
        let window = window.clone();
        close.connect_clicked(move |_| window.close());
    }
    {
        let pad = pad.clone();
        window.connect_map(move |_| {
            let pad = pad.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || report_geometry(&pad));
        });
    }
    refresh(&pad);
    window.present();
    debug!("ready layer-shell={layer_shell}");
}

fn tool_button(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .focus_on_click(false)
        .can_focus(false)
        .build()
}

/// A point at the gesture's current event, with its time (from `t0`) and
/// pressure.
fn point(g: &gtk::GestureDrag, t0: u32, x: f64, y: f64) -> Point {
    let t = g.current_event_time().wrapping_sub(t0);
    let mut p = Point::new(x, y, f64::from(t));
    if let Some(event) = g.current_event()
        && let Some(pressure) = event.axis(gdk::AxisUse::Pressure)
    {
        p.pressure = pressure;
    }
    p
}

fn draw(pad: &Pad, cr: &gtk::cairo::Context, w: i32, h: i32) {
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.rectangle(0.0, 0.0, f64::from(w), f64::from(h));
    let _ = cr.fill();
    cr.set_source_rgb(0.0, 0.0, 0.0);
    cr.set_line_width(3.0);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    cr.set_line_join(gtk::cairo::LineJoin::Round);
    let strokes = pad.session.document().strokes().values().map(|s| &s.points);
    for points in strokes.chain(std::iter::once(&pad.current)) {
        let mut it = points.iter();
        let Some(first) = it.next() else { continue };
        cr.move_to(first.x, first.y);
        if points.len() == 1 {
            cr.line_to(first.x + 0.1, first.y);
        }
        for p in it {
            cr.line_to(p.x, p.y);
        }
        let _ = cr.stroke();
    }
}

/// After any edit: redraw, and recognize once the pen rests.
fn edited(pad: &Shared) {
    refresh(pad);
    let generation = {
        let mut p = pad.borrow_mut();
        p.generation += 1;
        p.generation
    };
    let pad = pad.clone();
    glib::timeout_add_local_once(PAUSE, move || {
        if pad.borrow().generation == generation {
            pump(&pad);
        }
    });
}

/// Sends the next recognition request, if one is due. The session allows
/// one at a time; each answer pumps again.
fn pump(pad: &Shared) {
    let Some(req) = pad.borrow_mut().session.next_request() else {
        return;
    };
    debug!("recognize {} strokes", req.strokes.len());
    refresh(pad);
    let pad = pad.clone();
    glib::MainContext::default().spawn_local(async move {
        let result = match connection(&pad).await {
            Ok(conn) => dbus::recognize(&conn, &req).await,
            Err(e) => Err(e),
        };
        if let Err(e) = &result {
            debug!("recognition failed: {e}");
        }
        pad.borrow_mut().session.finish(req.region, result);
        refresh(&pad);
        pump(&pad);
    });
}

/// The session bus connection, opened on first use.
async fn connection(pad: &Shared) -> Result<zbus::Connection, String> {
    if let Some(c) = pad.borrow().conn.clone() {
        return Ok(c);
    }
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| format!("no session bus: {e}"))?;
    pad.borrow_mut().conn = Some(conn.clone());
    Ok(conn)
}

/// Shows the session's state: status line and candidate buttons.
fn refresh(pad: &Shared) {
    let (status, candidates) = {
        let p = pad.borrow();
        p.canvas.queue_draw();
        (p.session.status(), p.session.candidates())
    };
    let text = match &status {
        Status::Empty => "Draw a formula".to_owned(),
        Status::Recognizing => "Recognizing…".to_owned(),
        Status::Ready => "Click a candidate to insert it".to_owned(),
        Status::Failed(e) => format!("Not recognized: {e}"),
    };
    let row = {
        let p = pad.borrow();
        p.status.set_text(&text);
        p.candidates.clone()
    };
    while let Some(child) = row.first_child() {
        row.remove(&child);
    }
    for (i, latex) in candidates.iter().enumerate() {
        let button = gtk::Button::builder()
            .label(latex)
            .focus_on_click(false)
            .can_focus(false)
            .name(format!("candidate{i}"))
            .build();
        let pad = pad.clone();
        button.connect_clicked(move |_| choose(&pad, i));
        row.append(&button);
    }
    debug!("status {status:?} candidates {candidates:?}");
    let pad = pad.clone();
    // Geometry is known once GTK has laid the new buttons out.
    glib::timeout_add_local_once(Duration::from_millis(50), move || report_geometry(&pad));
}

/// Commits candidate `index` through the frontend, or copies it to the
/// clipboard when no frontend is there to take it.
fn choose(pad: &Shared, index: usize) {
    let Some(text) = pad.borrow_mut().session.take(index) else {
        return;
    };
    refresh(pad);
    let pad = pad.clone();
    glib::MainContext::default().spawn_local(async move {
        let sent = match connection(&pad).await {
            Ok(conn) => dbus::commit(&conn, &text).await,
            Err(e) => Err(e),
        };
        match sent {
            Ok(()) => debug!("commit {text:?} via frontend"),
            Err(e) => {
                debug!("commit {text:?} via clipboard ({e})");
                let p = pad.borrow();
                p.window.clipboard().set_text(&text);
                p.status.set_text(&format!(
                    "Copied {text} to the clipboard: no input method took it"
                ));
            }
        }
    });
}

/// For tests: where the canvas and candidate buttons are on the output,
/// so a virtual pointer can draw and click. Only with INKTEX_DEBUG, and
/// only for layer-shell pads, whose position follows from their anchor.
fn report_geometry(pad: &Shared) {
    if !debug_enabled() {
        return;
    }
    let p = pad.borrow();
    if !p.layer_shell {
        return;
    }
    let window = p.window.clone();
    let Some(surface) = window.surface() else {
        return;
    };
    let Some(monitor) = WidgetExt::display(&window).monitor_at_surface(&surface) else {
        return;
    };
    let mon = monitor.geometry();
    // Anchored to the bottom edge only: centered horizontally.
    let (ww, wh) = (window.width(), window.height());
    if ww == 0 || wh == 0 || p.canvas.width() == 0 {
        return; // not laid out yet; refresh reports again
    }
    let ox = mon.x() + (mon.width() - ww) / 2;
    let oy = mon.y() + mon.height() - wh;
    let mut widgets: Vec<(String, gtk::Widget)> =
        vec![("canvas".into(), p.canvas.clone().upcast())];
    let mut child = p.candidates.first_child();
    while let Some(c) = child {
        widgets.push((c.widget_name().to_string(), c.clone()));
        child = c.next_sibling();
    }
    for (name, w) in widgets {
        if let Some(b) = w.compute_bounds(&window) {
            println!(
                "inktex-pad: geometry {name} {} {} {} {}",
                ox + b.x() as i32,
                oy + b.y() as i32,
                b.width() as i32,
                b.height() as i32
            );
        }
    }
}
