//! The pad as a window: a layer surface where the compositor has
//! wlr-layer-shell (KDE Plasma, wlroots), so the application keeps typing
//! focus while the user draws; an ordinary window elsewhere.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use inktex_core::ink::Point;
use inktex_core::session::Status;

use crate::debug_enabled;
use crate::ink::{self, SharedInk};

const CANVAS_WIDTH: i32 = 640;
const CANVAS_HEIGHT: i32 = 220;

struct Pad {
    ink: SharedInk,
    /// The stroke being drawn, in canvas coordinates.
    current: Vec<Point>,
    start: (f64, f64),
    /// Event time of the session's first point: stroke times count from it.
    t0: Option<u32>,
    window: gtk::ApplicationWindow,
    canvas: gtk::DrawingArea,
    candidates: gtk::Box,
    status: gtk::Label,
    layer_shell: bool,
}

type Shared = Rc<RefCell<Pad>>;

pub fn build(app: &gtk::Application) {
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

    let ink = ink::new(None);
    let pad: Shared = Rc::new(RefCell::new(Pad {
        ink: ink.clone(),
        current: Vec::new(),
        start: (0.0, 0.0),
        t0: None,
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
            ink::pen_down(&p.ink);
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
            let (ink, stroke) = {
                let mut p = pad.borrow_mut();
                (p.ink.clone(), std::mem::take(&mut p.current))
            };
            ink::add_stroke(&ink, stroke);
        });
    }
    canvas.add_controller(drag);

    {
        let ink = ink.clone();
        undo.connect_clicked(move |_| ink::undo(&ink));
    }
    {
        let ink = ink.clone();
        clear.connect_clicked(move |_| ink::clear(&ink));
    }
    {
        let pad = Rc::downgrade(&pad);
        ink::set_listener(&ink, move || {
            if let Some(pad) = pad.upgrade() {
                refresh(&pad);
            }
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

/// A candidate as it reads, with its LaTeX underneath when that differs.
fn candidate_label(latex: &str, shown: &str) -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let big = gtk::Label::new(None);
    big.set_markup(&format!(
        "<span size=\"x-large\">{}</span>",
        glib::markup_escape_text(shown)
    ));
    content.append(&big);
    if shown != latex {
        let small = gtk::Label::new(Some(latex));
        small.add_css_class("dim-label");
        small.add_css_class("caption");
        small.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        small.set_max_width_chars(24);
        content.append(&small);
    }
    content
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
    let ink = pad.ink.borrow();
    let strokes = ink.session.document().strokes().values().map(|s| &s.points);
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

/// Shows the session's state: status line and candidate buttons.
fn refresh(pad: &Shared) {
    let (status, candidates) = {
        let p = pad.borrow();
        p.canvas.queue_draw();
        let ink = p.ink.borrow();
        (ink.session.status(), ink.session.candidates())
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
    let previews: Vec<String> = candidates
        .iter()
        .map(|latex| inktex_core::preview::preview(latex))
        .collect();
    for (i, (latex, shown)) in candidates.iter().zip(&previews).enumerate() {
        let button = gtk::Button::builder()
            .child(&candidate_label(latex, shown))
            .tooltip_text(latex)
            .focus_on_click(false)
            .can_focus(false)
            .name(format!("candidate{i}"))
            .build();
        let pad = pad.clone();
        button.connect_clicked(move |_| choose(&pad, i));
        row.append(&button);
    }
    // An invisible two-line candidate keeps the row's height whatever it
    // holds, so the pad never changes size and the canvas stays put.
    let placeholder = gtk::Button::builder()
        .child(&candidate_label("\\frac{1}{2}", "½"))
        .opacity(0.0)
        .can_target(false)
        .can_focus(false)
        .name("placeholder")
        .build();
    row.append(&placeholder);
    debug!("status {status:?} candidates {candidates:?}");
    debug!("previews {previews:?}");
    let pad = pad.clone();
    // Geometry is known once GTK has laid the new buttons out.
    glib::timeout_add_local_once(Duration::from_millis(50), move || report_geometry(&pad));
}

/// Commits candidate `index` through the frontend, or copies it to the
/// clipboard when no frontend is there to take it.
fn choose(pad: &Shared, index: usize) {
    let pad = pad.clone();
    glib::MainContext::default().spawn_local(async move {
        let ink = pad.borrow().ink.clone();
        if let Some((text, Err(_))) = ink::choose(&ink, index).await {
            let p = pad.borrow();
            p.window.clipboard().set_text(&text);
            p.status.set_text(&format!(
                "Copied {text} to the clipboard: no input method took it"
            ));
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
