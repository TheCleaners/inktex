//! The pad as a window: a layer surface where the compositor has
//! wlr-layer-shell (KDE Plasma, wlroots), so the application keeps typing
//! focus while the user draws; an ordinary window elsewhere.
//!
//! As a layer surface the pad has no title bar: its grip (the bar along
//! the top) moves it and the corner at the bottom right resizes the
//! canvas. Where it was left is remembered (`placement.rs`). An ordinary
//! window is moved and resized by the desktop.
//!
//! Inserting a formula closes the pad, unless the pin keeps it open for
//! more; either way the canvas glows green for a moment, so the user sees
//! that it went in.
//!
//! The canvas is a view of the ink (`inktex_core::view`): a pen resting at
//! its left or right edge slides it, and dragging with the pan key held
//! pans it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use inktex_core::ink::Point;
use inktex_core::placement::{DEFAULT_CANVAS, Placement};
use inktex_core::session::Status;
use inktex_core::view::{Contact, Lean, View};

use crate::debug_enabled;
use crate::ink::{self, SharedInk};
use inktex_core::padkeys::{Action, Pick};

struct Pad {
    ink: SharedInk,
    /// The stroke being drawn, in the document.
    current: Vec<Point>,
    start: (f64, f64),
    /// Event time of the session's first point: stroke times count from it.
    t0: Option<u32>,
    window: gtk::ApplicationWindow,
    canvas: gtk::DrawingArea,
    candidates: gtk::Box,
    /// Where the candidates are, or the field correcting one of them.
    row: gtk::Stack,
    editor: gtk::Entry,
    /// The candidate being corrected: its index and its LaTeX.
    editing: Option<(usize, String)>,
    correct: gtk::Button,
    /// The toolbar, its buttons named as `padkeys::Button` names them.
    tools: gtk::Box,
    status: gtk::Label,
    layer_shell: bool,
    /// Where the layer surface is, once mapped.
    placement: Option<Placement>,
    /// When the last insert happened: the canvas glows, then fades.
    inserted: Option<Instant>,
    /// The stroke being drawn erases: drawn with an eraser end (true) or a
    /// side button (false).
    erasing: Option<bool>,
    /// It erases, so it is drawn as an eraser, not as ink.
    looks_erasing: bool,
    /// The keys taken from the application through the input method.
    claims: crate::claims::Claims,
    /// The captured pen (the `pen_capture` setting), and where it hovers
    /// over the canvas.
    capture: Option<crate::pen::Capture>,
    pen_at: Option<(f64, f64)>,
    /// Whether the hovering pen would erase (its eraser end, or a side
    /// button held): its ring shows it.
    hover_erases: bool,
    /// Why the pen is not captured, while capture is on and it is not.
    pen_notice: Option<&'static str>,
    /// The modifiers as the input method last said (the pad has no
    /// keyboard to know them by).
    held: inktex_core::Modifiers,
    /// The part of the ink the canvas shows, and leaning on its edges.
    view: View,
    lean: Lean,
    /// Whether frames tick the lean along.
    leaning: bool,
    /// Whether a pen, finger or button is down on the canvas.
    touching: bool,
    /// Where a drag with the pan key held was last: it pans the view.
    panning: Option<(f64, f64)>,
    /// How the candidate being clicked picks it, as it was when pressed:
    /// the keys may be let go before the click ends.
    pressed: Option<Pick>,
}

type Shared = Rc<RefCell<Pad>>;

/// How long the glow after an insert lasts, and the pad's fade on closing.
const GLOW: Duration = Duration::from_millis(500);
const FADE: Duration = Duration::from_millis(250);

thread_local! {
    /// The open pad, for the application's actions.
    static OPEN: RefCell<std::rc::Weak<RefCell<Pad>>> = const { RefCell::new(std::rc::Weak::new()) };
}

/// The pad was opened for one formula (`inktex-pad --once`).
pub fn once() {
    if let Some(pad) = OPEN.with(|o| o.borrow().upgrade()) {
        let ink = pad.borrow().ink.clone();
        ink::set_once(&ink);
    }
}

pub fn build(app: &gtk::Application) {
    let layer_shell = gtk4_layer_shell::is_supported();
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("InkTeX")
        .resizable(!layer_shell)
        .build();
    if layer_shell {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some("inktex-pad"));
        // Bottom centre until mapped; then where it was left.
        window.set_anchor(Edge::Bottom, true);
        // Never take the keyboard: the application keeps typing focus.
        window.set_keyboard_mode(KeyboardMode::None);
    }

    let canvas = gtk::DrawingArea::builder()
        .content_width(DEFAULT_CANVAS.0)
        .content_height(DEFAULT_CANVAS.1)
        .hexpand(true)
        .vexpand(true)
        .can_focus(false)
        .build();
    let candidates = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let status = gtk::Label::builder().xalign(0.0).hexpand(true).build();
    let editor = gtk::Entry::builder()
        .name("editor")
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    // The field types without the input method (whatever GTK_IM_MODULE
    // says): were it an input context, the input method would put the
    // formula there, not in the application.
    if let Some(text) = editor.delegate().and_downcast::<gtk::Text>() {
        text.set_im_module(Some("gtk-im-context-simple"));
    }
    // The candidates take the width the canvas gives, never more: a long
    // one is cut short (its labels ellipsize) rather than widening the pad.
    let candidates_area = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&candidates)
        .build();
    let row = gtk::Stack::new();
    row.add_named(&candidates_area, Some("candidates"));
    row.add_named(&editor, Some("editor"));
    let correct = tool_button("document-edit-symbolic", "Correct the best candidate");
    correct.set_widget_name("correct");
    correct.set_sensitive(false);
    let undo = tool_button("edit-undo-symbolic", "Undo");
    undo.set_widget_name("undo");
    let clear = tool_button("edit-clear-all-symbolic", "Clear");
    clear.set_widget_name("clear");
    let pin = gtk::ToggleButton::builder()
        .icon_name("view-pin-symbolic")
        .tooltip_text("Keep the pad open after inserting")
        .focus_on_click(false)
        .can_focus(false)
        .name("pin")
        .active(crate::placement::pinned())
        .build();
    let large = gtk::ToggleButton::builder()
        .icon_name("view-fullscreen-symbolic")
        .tooltip_text("Large pad: write bigger")
        .focus_on_click(false)
        .can_focus(false)
        .name("large")
        .active(crate::placement::large())
        .build();
    let close = tool_button("window-close-symbolic", "Close");
    close.set_widget_name("close");
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    tools.append(&status);
    tools.append(&correct);
    tools.append(&undo);
    tools.append(&clear);
    tools.append(&pin);
    tools.append(&large);
    tools.append(&close);
    let grip = handle("grip");
    let resize = handle("resize");
    if layer_shell {
        tools.append(&resize);
    }
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    if layer_shell {
        content.append(&grip);
    }
    for (w, margin) in [
        (row.upcast_ref::<gtk::Widget>(), 6),
        (tools.upcast_ref(), 6),
    ] {
        w.set_margin_start(margin);
        w.set_margin_end(margin);
    }
    tools.set_margin_bottom(6);
    // A frame, so the white canvas stands out from what is behind the pad.
    let frame = gtk::Frame::builder()
        .child(&canvas)
        .margin_top(if layer_shell { 0 } else { 6 })
        .margin_start(6)
        .margin_end(6)
        .build();
    content.append(&frame);
    content.append(&row);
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
        row,
        editor: editor.clone(),
        editing: None,
        correct: correct.clone(),
        tools: tools.clone(),
        status,
        layer_shell,
        placement: None,
        inserted: None,
        erasing: None,
        looks_erasing: false,
        claims: crate::claims::Claims::default(),
        capture: None,
        pen_at: None,
        hover_erases: false,
        pen_notice: None,
        held: inktex_core::Modifiers::NONE,
        view: View::default(),
        lean: Lean::new(),
        leaning: false,
        touching: false,
        panning: None,
        pressed: None,
    }));
    OPEN.with(|o| *o.borrow_mut() = Rc::downgrade(&pad));
    if layer_shell {
        drag_handle(&pad, &grip, Placement::moved);
        drag_handle(&pad, &resize, Placement::resized);
    }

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
            debug!("drag begin {x:.0} {y:.0}");
            let pans = {
                let mut p = pad.borrow_mut();
                p.start = (x, y);
                p.touching = true;
                pan_key_held(&p, g.current_event().map(|e| e.modifier_state()))
            };
            if pans {
                start_panning(&pad, (x, y));
                return;
            }
            let first = {
                let mut p = pad.borrow_mut();
                let t0 = *p.t0.get_or_insert(g.current_event_time());
                point(g, t0, x, y)
            };
            begin_stroke(&pad, first, eraser(g));
            lean(&pad, Some((x, y)), Contact::Pressed);
        });
    }
    {
        let pad = pad.clone();
        drag.connect_drag_update(move |g, dx, dy| {
            let (x, y, panning) = {
                let p = pad.borrow();
                (p.start.0 + dx, p.start.1 + dy, p.panning.is_some())
            };
            if panning {
                pan_to(&pad, (x, y));
                return;
            }
            lean(&pad, Some((x, y)), Contact::Pressed);
            let mut p = pad.borrow_mut();
            let t0 = p.t0.unwrap_or(0);
            let mut points = merged_points(g, t0, x, y);
            points.push(point(g, t0, x, y));
            add_points(&mut p, points);
        });
    }
    {
        let pad = pad.clone();
        drag.connect_drag_end(move |_, _, _| {
            pad.borrow_mut().touching = false;
            if !stop_panning(&pad) {
                end_stroke(&pad);
            }
        });
    }
    canvas.add_controller(drag);
    // A pen hovering at an edge leans on it too; a mouse pointer does not.
    let motion = gtk::EventControllerMotion::new();
    {
        let pad = pad.clone();
        motion.connect_motion(move |c, x, y| {
            if pad.borrow().touching {
                return;
            }
            let pen = c
                .current_event()
                .and_then(|e| e.device_tool())
                .is_some_and(|t| t.tool_type() != gdk::DeviceToolType::Mouse);
            let contact = if pen {
                Contact::Hover
            } else {
                Contact::Pointer
            };
            lean(&pad, Some((x, y)), contact);
        });
    }
    {
        let pad = pad.clone();
        motion.connect_leave(move |_| {
            if !pad.borrow().touching {
                lean(&pad, None, Contact::Pointer);
            }
        });
    }
    canvas.add_controller(motion);
    {
        let weak = Rc::downgrade(&pad);
        let noticed = Rc::downgrade(&pad);
        let capture = crate::pen::start(
            move |event, axes| {
                if let Some(pad) = weak.upgrade() {
                    pen_event(&pad, event, axes);
                }
            },
            move |state| {
                let Some(pad) = noticed.upgrade() else { return };
                // At start the pad is still being built: refreshed then.
                let Ok(mut p) = pad.try_borrow_mut() else {
                    return;
                };
                p.pen_notice = state.notice();
                debug!("pen notice: {}", state.notice().unwrap_or_default());
                drop(p);
                refresh(&pad);
            },
        );
        pad.borrow_mut().capture = capture;
        // The pen goes back to the desktop as the pad closes.
        let pad = pad.clone();
        window.connect_close_request(move |_| {
            pad.borrow_mut().capture = None;
            glib::Propagation::Proceed
        });
    }

    {
        let ink = ink.clone();
        undo.connect_clicked(move |_| ink::undo(&ink));
    }
    {
        let pad = pad.clone();
        correct.connect_clicked(move |_| start_correcting(&pad, 0));
    }
    {
        let pad = pad.clone();
        editor.connect_activate(move |e| {
            let text = e.text().to_string();
            if let Some((index, _)) = stop_correcting(&pad) {
                choose(&pad, index, Some(text));
            }
        });
    }
    {
        let keys = gtk::EventControllerKey::new();
        let pad = pad.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                stop_correcting(&pad);
                refresh(&pad);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        editor.add_controller(keys);
    }
    {
        let ink = ink.clone();
        clear.connect_clicked(move |_| ink::clear(&ink));
    }
    {
        let wanted = Rc::downgrade(&pad);
        let pressed = Rc::downgrade(&pad);
        let modifiers = Rc::downgrade(&pad);
        let claims = pad.borrow().claims.clone();
        claims.start(
            move || wanted.upgrade().map(|p| keys(&p)).unwrap_or_default(),
            move |action| {
                if let Some(pad) = pressed.upgrade() {
                    key_pressed(&pad, action);
                }
            },
            move |held| {
                if let Some(pad) = modifiers.upgrade() {
                    set_held(&pad, held);
                }
            },
        );
    }
    {
        let pad = pad.clone();
        pin.connect_toggled(move |b| {
            crate::placement::set_pinned(b.is_active());
            sync_keys(&pad);
        });
    }
    {
        let pad = pad.clone();
        large.connect_toggled(move |b| {
            crate::placement::set_large(b.is_active());
            resize_for_large(&pad, b.is_active());
        });
    }
    if !layer_shell && crate::placement::large() {
        window.maximize();
    }
    {
        let pad = Rc::downgrade(&pad);
        ink::set_listener(&ink, move || {
            if let Some(pad) = pad.upgrade() {
                refresh(&pad);
                sync_keys(&pad);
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
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                place(&pad);
                report_geometry(&pad);
            });
        });
    }
    refresh(&pad);
    window.present();
    debug!("ready layer-shell={layer_shell}");
}

/// The keys the pad holds now (none while correcting).
fn keys(pad: &Shared) -> Vec<(String, inktex_core::padkeys::Action)> {
    let p = pad.borrow();
    ink::keys(&p.ink, p.editing.is_some())
}

/// Claims the keys the pad holds now, releasing the others.
fn sync_keys(pad: &Shared) {
    let (keys, claims) = (keys(pad), pad.borrow().claims.clone());
    // With no claims the input method stops saying what is held (and
    // starts afresh with the next ones).
    if keys.is_empty() {
        pad.borrow_mut().held = inktex_core::Modifiers::NONE;
    }
    claims.sync(keys);
    let tools = pad.borrow().tools.clone();
    set_tooltips(&tools);
}

/// Each toolbar button's tooltip, from the core (it names the button's
/// key, as the settings have it).
fn set_tooltips(tools: &gtk::Box) {
    let tips = ink::tooltips();
    let mut child = tools.first_child();
    while let Some(widget) = child {
        if let Some((name, tip)) = tips.iter().find(|(n, _)| *n == widget.widget_name())
            && widget.tooltip_text().as_deref() != Some(tip.as_str())
        {
            debug!("tooltip {name}: {tip}");
            widget.set_tooltip_text(Some(tip));
        }
        child = widget.next_sibling();
    }
}

/// A held key was pressed in the application.
fn key_pressed(pad: &Shared, action: inktex_core::padkeys::Action) {
    use inktex_core::padkeys::Action;
    match action {
        Action::Undo => {
            let ink = pad.borrow().ink.clone();
            ink::undo(&ink);
        }
        Action::Clear => {
            let ink = pad.borrow().ink.clone();
            ink::clear(&ink);
        }
        Action::Choose(index) => choose(pad, index, None),
        Action::Image(index) | Action::CopyImage(index) => {
            let paste = inktex_core::padkeys::pastes(action, crate::settings().images.paste);
            choose_image(pad, index, paste);
        }
        Action::Close => {
            let window = pad.borrow().window.clone();
            window.close();
        }
    }
}

/// A stroke starts at `first` (on the canvas); `eraser` as `eraser()`
/// says.
fn begin_stroke(pad: &Shared, first: Point, eraser: Option<bool>) {
    let mut p = pad.borrow_mut();
    p.current.clear();
    add_points(&mut p, vec![first]);
    p.erasing = eraser;
    p.looks_erasing =
        eraser == Some(true) || (eraser.is_some() && crate::settings().pad.button_erases);
    if let Some(end) = eraser {
        debug!(
            "eraser stroke ({})",
            if end { "eraser end" } else { "button" }
        );
    }
    ink::pen_down(&p.ink);
    p.canvas.queue_draw();
}

/// Canvas points of the stroke being drawn, unless the pen touching has
/// slid the view (it leans, and draws no more).
fn add_points(p: &mut Pad, mut points: Vec<Point>) {
    if p.lean.slid_while_pressed() {
        return;
    }
    p.view.points_to_document(&mut points);
    p.current.extend(points);
    p.canvas.queue_draw();
}

/// The stroke is done: ink, or an erasure. One that only leaned on an
/// edge is neither.
fn end_stroke(pad: &Shared) {
    let (ink, stroke, erasing, leaned) = {
        let mut p = pad.borrow_mut();
        p.looks_erasing = false;
        let leaned = p.lean.lifted();
        (
            p.ink.clone(),
            std::mem::take(&mut p.current),
            p.erasing.take(),
            leaned,
        )
    };
    lean(pad, None, Contact::Pressed);
    if stroke.is_empty() {
        return;
    }
    if leaned && !inktex_core::view::kept_after_lean(&stroke) {
        debug!("leaned, no ink");
        pad.borrow().canvas.queue_draw();
        return;
    }
    match erasing {
        Some(eraser_end) => ink::eraser_stroke(&ink, stroke, eraser_end),
        None => ink::add_stroke(&ink, stroke),
    }
}

/// An event of the captured pen: the whole tablet maps onto the canvas.
fn pen_event(
    pad: &Shared,
    event: inktex_core::tablet::PenEvent,
    axes: &inktex_core::tablet::PenAxes,
) {
    use inktex_core::tablet::{Mapping, PenEvent};
    let mapping = {
        let p = pad.borrow();
        Mapping::new(
            axes,
            (f64::from(p.canvas.width()), f64::from(p.canvas.height())),
        )
    };
    let at = |x, y, t_ms, pressure| {
        let (x, y) = mapping.canvas_point(x, y);
        Point {
            x,
            y,
            t_ms,
            pressure,
        }
    };
    match event {
        PenEvent::Hover { x, y, eraser } => {
            let at = mapping.on_canvas(x, y).then(|| mapping.canvas_point(x, y));
            {
                let mut p = pad.borrow_mut();
                p.pen_at = at;
                let erases = eraser == Some(true)
                    || (eraser.is_some() && crate::settings().pad.button_erases);
                if erases != p.hover_erases {
                    debug!("pen hovers as {}", if erases { "an eraser" } else { "ink" });
                }
                p.hover_erases = erases;
                p.canvas.queue_draw();
            }
            lean(pad, at, Contact::Hover);
        }
        PenEvent::Down {
            x,
            y,
            pressure,
            t_ms,
            eraser,
        } => {
            let first = at(x, y, t_ms, pressure);
            debug!("pen down {:.0} {:.0}", first.x, first.y);
            let pans = {
                let mut p = pad.borrow_mut();
                p.pen_at = Some((first.x, first.y));
                p.touching = true;
                pan_key_held(&p, None)
            };
            if pans {
                start_panning(pad, (first.x, first.y));
                return;
            }
            begin_stroke(pad, first, eraser);
            lean(pad, Some((first.x, first.y)), Contact::Pressed);
        }
        PenEvent::Move {
            x,
            y,
            pressure,
            t_ms,
        } => {
            let pt = at(x, y, t_ms, pressure);
            let (touching, panning) = {
                let mut p = pad.borrow_mut();
                p.pen_at = Some((pt.x, pt.y));
                p.canvas.queue_draw();
                (p.touching, p.panning.is_some())
            };
            if panning {
                pan_to(pad, (pt.x, pt.y));
            } else if touching {
                lean(pad, Some((pt.x, pt.y)), Contact::Pressed);
                add_points(&mut pad.borrow_mut(), vec![pt]);
            }
        }
        PenEvent::Up => {
            if let Some(last) = pad.borrow().current.last() {
                debug!("pen up {:.0} {:.0}", last.x, last.y);
            }
            pad.borrow_mut().touching = false;
            if !stop_panning(pad) {
                end_stroke(pad);
            }
        }
        PenEvent::Leave => {
            {
                let mut p = pad.borrow_mut();
                p.pen_at = None;
                p.canvas.queue_draw();
            }
            lean(pad, None, Contact::Hover);
        }
    }
}

/// A candidate as it reads, with its LaTeX underneath when that differs,
/// and the key that inserts it, if one does.
fn candidate_label(latex: &str, shown: &str, key: Option<&str>, pick: Pick) -> gtk::Box {
    let outer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    if let Some(key) = key {
        let number = gtk::Label::new(Some(key));
        number.set_widget_name("key");
        number.add_css_class("dim-label");
        number.set_valign(gtk::Align::Start);
        outer.append(&number);
    }
    // Shift held: a click picks it as an image (Control too: copies it).
    // Always there, shown or not, so the button keeps its size.
    let badge = gtk::Image::new();
    badge.set_widget_name("pick");
    badge.add_css_class("dim-label");
    badge.set_valign(gtk::Align::Start);
    show_pick(&badge, pick);
    outer.append(&badge);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.append(&content);
    let big = gtk::Label::new(None);
    big.set_markup(&format!(
        "<span size=\"x-large\">{}</span>",
        glib::markup_escape_text(shown)
    ));
    big.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    content.append(&big);
    if shown != latex {
        let small = gtk::Label::new(Some(latex));
        small.add_css_class("dim-label");
        small.add_css_class("caption");
        small.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        small.set_max_width_chars(24);
        content.append(&small);
    }
    outer
}

/// A handle the pointer drags: the grip along the top, or the resize
/// corner.
fn handle(name: &str) -> gtk::Widget {
    let w: gtk::Widget = if name == "grip" {
        let bar = gtk::Box::builder().hexpand(true).height_request(18).build();
        let image = gtk::Image::from_icon_name("list-drag-handle-symbolic");
        image.set_hexpand(true);
        bar.append(&image);
        bar.set_tooltip_text(Some("Move"));
        bar.set_cursor_from_name(Some("move"));
        bar.upcast()
    } else {
        // Big enough to hit with a pen, whatever the font.
        let corner = gtk::Label::builder()
            .label("◢")
            .valign(gtk::Align::End)
            .xalign(1.0)
            .yalign(1.0)
            .width_request(24)
            .height_request(24)
            .margin_start(6)
            .tooltip_text("Resize")
            .build();
        corner.add_css_class("dim-label");
        corner.set_cursor_from_name(Some("se-resize"));
        corner.upcast()
    };
    w.set_widget_name(name);
    w
}

/// The area the pad lives in (its monitor) and the size of what is not
/// canvas, once laid out.
fn area_and_chrome(p: &Pad) -> Option<((i32, i32), (i32, i32))> {
    let surface = p.window.surface()?;
    let monitor = WidgetExt::display(&p.window).monitor_at_surface(&surface)?;
    let mon = monitor.geometry();
    let (ww, wh) = (p.window.width(), p.window.height());
    let (cw, ch) = (p.canvas.width(), p.canvas.height());
    if ww == 0 || cw == 0 {
        return None;
    }
    Some(((mon.width(), mon.height()), (ww - cw, wh - ch)))
}

/// Puts the layer surface where `placement` says.
fn apply(p: &Pad, placement: Placement) {
    p.window.set_anchor(Edge::Bottom, false);
    p.window.set_anchor(Edge::Top, true);
    p.window.set_anchor(Edge::Left, true);
    p.window.set_margin(Edge::Left, placement.left);
    p.window.set_margin(Edge::Top, placement.top);
    p.canvas.set_content_width(placement.canvas_width);
    p.canvas.set_content_height(placement.canvas_height);
}

/// Once mapped: the remembered placement, fitted to this monitor.
fn place(pad: &Shared) {
    let mut p = pad.borrow_mut();
    if !p.layer_shell || p.placement.is_some() {
        return;
    }
    let Some((area, chrome)) = area_and_chrome(&p) else {
        return;
    };
    let placement = crate::placement::load(area, chrome);
    debug!("placed in {area:?} chrome {chrome:?}: {placement:?}");
    apply(&p, placement);
    p.placement = Some(placement);
}

/// The large pad turned on or off: the large placement, or the one the
/// user left; an ordinary window is maximized instead.
fn resize_for_large(pad: &Shared, large: bool) {
    let mut p = pad.borrow_mut();
    if !p.layer_shell {
        if large {
            p.window.maximize();
        } else {
            p.window.unmaximize();
        }
        return;
    }
    let Some((area, chrome)) = area_and_chrome(&p) else {
        return;
    };
    let placement = crate::placement::load(area, chrome);
    debug!("large {large}: {placement:?}");
    apply(&p, placement);
    p.placement = Some(placement);
    drop(p);
    let pad = pad.clone();
    glib::timeout_add_local_once(Duration::from_millis(100), move || report_geometry(&pad));
}

/// A placement change by a drag: `Placement::moved` or `Placement::resized`.
type Change = fn(Placement, i32, i32, (i32, i32), (i32, i32)) -> Placement;

/// Dragging `widget` changes the placement with `change` (move or
/// resize), live, and remembers the result when the drag ends.
///
/// The drag's offset is in the widget's coordinates, which move with the
/// pad: the pointer's real motion is the offset plus how far the pad has
/// moved since, so each update applies the offset to where the pad is now.
fn drag_handle(pad: &Shared, widget: &gtk::Widget, change: Change) {
    let drag = gtk::GestureDrag::new();
    {
        let name = widget.widget_name();
        drag.connect_drag_begin(move |_, x, y| debug!("{name} drag at {x:.0} {y:.0}"));
    }
    {
        let pad = pad.clone();
        drag.connect_drag_update(move |_, dx, dy| {
            place(&pad);
            let mut p = pad.borrow_mut();
            let (Some(now), Some((area, chrome))) = (p.placement, area_and_chrome(&p)) else {
                return;
            };
            let next = change(now, dx.round() as i32, dy.round() as i32, area, chrome);
            if next != now {
                apply(&p, next);
                p.placement = Some(next);
            }
        });
    }
    {
        let pad = pad.clone();
        drag.connect_drag_end(move |_, _, _| {
            let p = pad.borrow();
            if let Some(placement) = p.placement {
                crate::placement::save(placement);
            }
            let pad = pad.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || report_geometry(&pad));
        });
    }
    widget.add_controller(drag);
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

/// The points GTK merged into the gesture's current motion event (`x`, `y`
/// is where that event is, in the canvas): GTK delivers motion once a
/// frame, so a fast pen, or a compositor sending no frame callbacks, would
/// otherwise lose the turns of a scribble.
fn merged_points(g: &gtk::GestureDrag, t0: u32, x: f64, y: f64) -> Vec<Point> {
    let Some(event) = g.current_event() else {
        return Vec::new();
    };
    // The history is in the surface's coordinates.
    let Some((ex, ey)) = event.position() else {
        return Vec::new();
    };
    let (ox, oy) = (x - ex, y - ey);
    let axis = |h: &gdk::TimeCoord, a: gdk::AxisUse| {
        use glib::translate::IntoGlib;
        h.axes()[a.into_glib() as usize]
    };
    event
        .history()
        .iter()
        .filter(|h| h.flags().contains(gdk::AxisFlags::X | gdk::AxisFlags::Y))
        .map(|h| {
            let (hx, hy) = (axis(h, gdk::AxisUse::X), axis(h, gdk::AxisUse::Y));
            let mut p = Point::new(hx + ox, hy + oy, f64::from(h.time().wrapping_sub(t0)));
            if h.flags().contains(gdk::AxisFlags::PRESSURE) {
                p.pressure = axis(h, gdk::AxisUse::Pressure);
            }
            p
        })
        // The history may end with the event itself.
        .filter(|p| p.x != x || p.y != y)
        .collect()
}

/// The glow of a lean on `edge`: it builds up (`glow` 0 to 1), and is
/// strongest while the view slides.
fn edge_glow(
    cr: &gtk::cairo::Context,
    w: f64,
    h: f64,
    edge: inktex_core::view::Edge,
    glow: f64,
    sliding: bool,
) {
    use inktex_core::view::Edge;
    let band = 1.5 * inktex_core::view::band(w);
    let alpha = if sliding { 0.4 } else { 0.08 + 0.22 * glow };
    let (x0, x1) = match edge {
        Edge::Left => (0.0, band),
        Edge::Right => (w, w - band),
    };
    let g = gtk::cairo::LinearGradient::new(x0, 0.0, x1, 0.0);
    g.add_color_stop_rgba(0.0, 0.2, 0.45, 0.95, alpha);
    g.add_color_stop_rgba(1.0, 0.2, 0.45, 0.95, 0.0);
    let _ = cr.set_source(&g);
    cr.rectangle(x0.min(x1), 0.0, band, h);
    let _ = cr.fill();
}

/// A faint shade at each edge the ink goes on past.
fn edge_shade(cr: &gtk::cairo::Context, w: f64, h: f64, left: bool, right: bool) {
    let band = 16.0;
    for (on, x0, x1) in [(left, 0.0, band), (right, w, w - band)] {
        if !on {
            continue;
        }
        let g = gtk::cairo::LinearGradient::new(x0, 0.0, x1, 0.0);
        g.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 0.12);
        g.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0);
        let _ = cr.set_source(&g);
        cr.rectangle(x0.min(x1), 0.0, band, h);
        let _ = cr.fill();
    }
}

/// Milliseconds on the clock leans are timed by.
fn now_ms() -> f64 {
    glib::monotonic_time() as f64 / 1000.0
}

/// The bounding box of the pad's ink, in the document.
fn ink_bounds(p: &Pad) -> Option<inktex_core::ink::Rect> {
    let ink = p.ink.borrow();
    let strokes = ink.session.document().strokes();
    inktex_core::view::ink_bounds(strokes.values().map(|s| s.points.as_slice()))
}

/// The pen (or pointer) is at `at` on the canvas, or has left it: a lean
/// on an edge builds up, and once it has, a timer slides the view.
fn lean(pad: &Shared, at: Option<(f64, f64)>, contact: Contact) {
    if !crate::settings().pad.edge_slide {
        return;
    }
    let start = {
        let mut p = pad.borrow_mut();
        let t = now_ms();
        let before = p.lean.state(t).edge;
        let width = f64::from(p.canvas.width());
        p.lean.feed(at, contact, width, t);
        let after = p.lean.state(t).edge;
        if after != before {
            match after {
                Some(edge) => debug!("leaning {}", edge.name()),
                None => debug!("not leaning"),
            }
            p.canvas.queue_draw();
        }
        let start = p.lean.active() && !p.leaning;
        p.leaning |= start;
        start
    };
    if !start {
        return;
    }
    let weak = Rc::downgrade(pad);
    let canvas = pad.borrow().canvas.clone();
    let sliding = std::cell::Cell::new(false);
    // A timer, not frames: a compositor may send a surface no frame
    // callbacks, and the slide goes on all the same.
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let Some(pad) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let mut p = pad.borrow_mut();
        let t = now_ms();
        let size = (f64::from(canvas.width()), f64::from(canvas.height()));
        let bounds = ink_bounds(&p);
        let before = p.view;
        let view = p.lean.tick(before, t, size, bounds);
        p.view = view;
        let now = p.lean.state(t);
        if now.sliding && !sliding.get() {
            debug!("sliding {}", now.edge.map_or("", |e| e.name()));
        }
        if sliding.get() && !now.sliding {
            debug!("view at {:.0} {:.0}", view.x, view.y);
        }
        sliding.set(now.sliding);
        canvas.queue_draw();
        if p.lean.active() {
            glib::ControlFlow::Continue
        } else {
            p.leaning = false;
            glib::ControlFlow::Break
        }
    });
}

/// Whether the pan key is held: as the input method says, or as the
/// event says (`state`), where the compositor tells the pad.
fn pan_key_held(p: &Pad, state: Option<gdk::ModifierType>) -> bool {
    let key = crate::settings().pad.pan_key;
    let mut held = p.held;
    if let Some(state) = state {
        held.alt |= state.contains(gdk::ModifierType::ALT_MASK);
        held.super_ |= state.contains(gdk::ModifierType::SUPER_MASK);
    }
    key.held(held)
}

/// A drag with the pan key held starts at `at` on the canvas.
fn start_panning(pad: &Shared, at: (f64, f64)) {
    debug!("panning");
    pad.borrow_mut().panning = Some(at);
}

/// The panning drag is at `at`: the ink follows it.
fn pan_to(pad: &Shared, at: (f64, f64)) {
    let mut p = pad.borrow_mut();
    let Some(last) = p.panning else { return };
    let size = (f64::from(p.canvas.width()), f64::from(p.canvas.height()));
    let bounds = ink_bounds(&p);
    p.view = p.view.panned(at.0 - last.0, at.1 - last.1, size, bounds);
    p.panning = Some(at);
    p.canvas.queue_draw();
}

/// The drag ended: whether it was panning.
fn stop_panning(pad: &Shared) -> bool {
    let mut p = pad.borrow_mut();
    if p.panning.take().is_none() {
        return false;
    }
    debug!("view at {:.0} {:.0}", p.view.x, p.view.y);
    true
}

fn draw(pad: &Pad, cr: &gtk::cairo::Context, w: i32, h: i32) {
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.rectangle(0.0, 0.0, f64::from(w), f64::from(h));
    let _ = cr.fill();
    if let Some(t) = pad.inserted {
        let left = 1.0 - t.elapsed().as_secs_f64() / GLOW.as_secs_f64();
        if left > 0.0 {
            cr.set_source_rgba(0.2, 0.7, 0.35, 0.22 * left);
            cr.rectangle(0.0, 0.0, f64::from(w), f64::from(h));
            let _ = cr.fill();
        }
    }
    let (w, h) = (f64::from(w), f64::from(h));
    let ink = pad.ink.borrow();
    let strokes = ink.session.document().strokes();
    let bounds = inktex_core::view::ink_bounds(strokes.values().map(|s| s.points.as_slice()));
    // Ink beyond the left or right edge: a faint shade there.
    if let Some(b) = bounds {
        let (left, right) = (b.x0 < pad.view.x, b.x1 > pad.view.x + w);
        edge_shade(cr, w, h, left, right);
    }
    let leaning = pad.lean.state(now_ms());
    if let Some(edge) = leaning.edge {
        edge_glow(cr, w, h, edge, leaning.glow, leaning.sliding);
    }
    let _ = cr.save();
    cr.translate(-pad.view.x, -pad.view.y);
    cr.set_source_rgb(0.0, 0.0, 0.0);
    cr.set_line_width(3.0);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    cr.set_line_join(gtk::cairo::LineJoin::Round);
    for stroke in strokes.values() {
        polyline(cr, &stroke.points);
    }
    if pad.looks_erasing {
        // An eraser's path: wide, faint red.
        cr.set_source_rgba(0.85, 0.25, 0.25, 0.35);
        cr.set_line_width(2.0 * inktex_core::erase::ERASER_RADIUS);
    }
    polyline(cr, &pad.current);
    let _ = cr.restore();
    // The captured pen, hovering or drawing: a ring where it is.
    if let Some((x, y)) = pad.pen_at {
        if pad.hover_erases || pad.looks_erasing {
            // An eraser: the faint red of its path, its size.
            cr.set_source_rgba(0.85, 0.25, 0.25, 0.35);
            cr.arc(
                x,
                y,
                inktex_core::erase::ERASER_RADIUS,
                0.0,
                std::f64::consts::TAU,
            );
            let _ = cr.fill();
        } else {
            cr.set_source_rgba(0.2, 0.4, 0.9, 0.7);
            cr.set_line_width(1.5);
            cr.arc(x, y, 5.0, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
        }
    }
}

fn polyline(cr: &gtk::cairo::Context, points: &[Point]) {
    let mut it = points.iter();
    let Some(first) = it.next() else { return };
    cr.move_to(first.x, first.y);
    if points.len() == 1 {
        cr.line_to(first.x + 0.1, first.y);
    }
    for p in it {
        cr.line_to(p.x, p.y);
    }
    let _ = cr.stroke();
}

/// Whether the stroke a gesture starts erases: `Some(true)` for a pen's
/// eraser end, `Some(false)` for a side button (a pen's, held as it
/// touches, or a mouse's right or middle button), `None` for ink.
fn eraser(g: &gtk::GestureDrag) -> Option<bool> {
    let event = g.current_event()?;
    if event
        .device_tool()
        .is_some_and(|t| t.tool_type() == gdk::DeviceToolType::Eraser)
    {
        return Some(true);
    }
    let held = gdk::ModifierType::BUTTON2_MASK | gdk::ModifierType::BUTTON3_MASK;
    let side = matches!(g.current_button(), 2 | 3) || event.modifier_state().intersects(held);
    side.then_some(false)
}

/// Shows the session's state: status line and candidate buttons.
fn refresh(pad: &Shared) {
    let (status, candidates, pen_notice) = {
        let mut p = pad.borrow_mut();
        p.canvas.queue_draw();
        // No ink: the view starts over.
        if p.ink.borrow().session.document().is_empty() && p.current.is_empty() {
            p.view = View::default();
        }
        let ink = p.ink.borrow();
        (ink.session.status(), ink.session.candidates(), p.pen_notice)
    };
    let text = match &status {
        Status::Empty => pen_notice.unwrap_or("Draw a formula").to_owned(),
        Status::Recognizing => "Recognizing…".to_owned(),
        Status::Ready => "Click a candidate to insert it".to_owned(),
        Status::Failed(e) => format!("Not recognized: {e}"),
    };
    // New candidates under the one being corrected: the correction is of
    // something no longer there.
    let stale = {
        let p = pad.borrow();
        p.editing
            .as_ref()
            .is_some_and(|(i, latex)| candidates.get(*i) != Some(latex))
    };
    if stale {
        stop_correcting(pad);
    }
    let row = {
        let p = pad.borrow();
        if p.editing.is_none() {
            p.status.set_text(&text);
        }
        p.correct.set_sensitive(!candidates.is_empty());
        p.candidates.clone()
    };
    while let Some(child) = row.first_child() {
        row.remove(&child);
    }
    let previews: Vec<String> = candidates
        .iter()
        .map(|latex| inktex_core::preview::preview(latex))
        .collect();
    let held = keys(pad);
    let mode = pick_mode(pad, (false, false));
    for (i, (latex, shown)) in candidates.iter().zip(&previews).enumerate() {
        let key = inktex_core::padkeys::label(&held, i);
        let button = gtk::Button::builder()
            .child(&candidate_label(latex, shown, key, mode))
            .tooltip_text(latex)
            .focus_on_click(false)
            .can_focus(false)
            .name(format!("candidate{i}"))
            .build();
        {
            // How the click picks, as the press finds it: from the
            // modifiers the press had (GTK knows them when the compositor
            // tells the pad) and those the input method says are held.
            let press = gtk::GestureClick::builder().button(1).build();
            press.set_propagation_phase(gtk::PropagationPhase::Capture);
            let pad = pad.clone();
            press.connect_pressed(move |g, _, _, _| {
                let state = g.current_event_state();
                let mode = pick_mode(
                    &pad,
                    (
                        state.contains(gdk::ModifierType::SHIFT_MASK),
                        state.contains(gdk::ModifierType::CONTROL_MASK),
                    ),
                );
                pad.borrow_mut().pressed = Some(mode);
            });
            button.add_controller(press);
        }
        {
            let pad = pad.clone();
            button.connect_clicked(move |_| pick(&pad, i));
        }
        // A side button (a pen's, or the right mouse button) or a long
        // press corrects the candidate instead.
        let side = gtk::GestureClick::builder().button(0).build();
        {
            let pad = pad.clone();
            side.connect_pressed(move |g, _, _, _| {
                if matches!(g.current_button(), 2 | 3) {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    start_correcting(&pad, i);
                }
            });
        }
        button.add_controller(side);
        let long = gtk::GestureLongPress::new();
        {
            let pad = pad.clone();
            long.connect_pressed(move |g, _, _| {
                g.set_state(gtk::EventSequenceState::Claimed);
                start_correcting(&pad, i);
            });
        }
        button.add_controller(long);
        row.append(&button);
    }
    // An invisible two-line candidate keeps the row's height whatever it
    // holds, so the pad never changes size and the canvas stays put.
    let placeholder = gtk::Button::builder()
        .child(&candidate_label("\\frac{1}{2}", "½", None, Pick::Text))
        .opacity(0.0)
        .can_target(false)
        .can_focus(false)
        .name("placeholder")
        .build();
    row.append(&placeholder);
    debug!("status {status:?} candidates {candidates:?}");
    debug!("previews {previews:?}");
    let labels: Vec<&str> = (0..candidates.len())
        .filter_map(|i| inktex_core::padkeys::label(&held, i))
        .collect();
    debug!("keys {labels:?}");
    let pad = pad.clone();
    // Geometry is known once GTK has laid the new buttons out.
    glib::timeout_add_local_once(Duration::from_millis(50), move || report_geometry(&pad));
}

/// Opens candidate `index` for correction: its LaTeX in a field that has
/// the keyboard until Enter inserts it or Escape gives up.
fn start_correcting(pad: &Shared, index: usize) {
    let mut guard = pad.borrow_mut();
    let p = &mut *guard;
    let Some(latex) = p.ink.borrow().session.candidates().into_iter().nth(index) else {
        return;
    };
    debug!("correcting {index} {latex:?}");
    p.editor.set_text(&latex);
    p.editing = Some((index, latex));
    p.row.set_visible_child_name("editor");
    p.status
        .set_text("Correct the LaTeX, then press Enter (Escape cancels)");
    if p.layer_shell {
        // Only while correcting does the pad take the keyboard.
        p.window.set_keyboard_mode(KeyboardMode::Exclusive);
    } else {
        p.window.present();
    }
    p.editor.grab_focus();
    p.editor.set_position(-1);
    drop(guard);
    sync_keys(pad);
}

/// Closes the field, giving the keyboard back to the application; returns
/// what was being corrected.
fn stop_correcting(pad: &Shared) -> Option<(usize, String)> {
    let mut guard = pad.borrow_mut();
    let p = &mut *guard;
    let editing = p.editing.take()?;
    p.row.set_visible_child_name("candidates");
    if p.layer_shell {
        p.window.set_keyboard_mode(KeyboardMode::None);
    }
    debug!("correcting done");
    drop(guard);
    sync_keys(pad);
    Some(editing)
}

/// Commits candidate `index`, or the user's correction of it, through the
/// frontend, or copies it to the clipboard when no frontend is there to
/// take it.
/// How a click picks a candidate now: as text, or with Shift (as the
/// input method says, or the click had it) as an image.
fn pick_mode(pad: &Shared, clicked: (bool, bool)) -> Pick {
    let held = pad.borrow().held;
    Pick::of(
        held.shift || clicked.0,
        held.control || clicked.1,
        ink::images_available(),
    )
}

/// The modifiers held changed (the input method says): the candidates
/// show how a click picks them. Only their badges change: buttons replaced
/// under the pointer would lose a click.
fn set_held(pad: &Shared, held: inktex_core::Modifiers) {
    let before = pick_mode(pad, (false, false));
    pad.borrow_mut().held = held;
    let now = pick_mode(pad, (false, false));
    if now == before {
        return;
    }
    debug!(
        "pick mode {}",
        if now.name().is_empty() {
            "text"
        } else {
            now.name()
        }
    );
    let row = pad.borrow().candidates.clone();
    let mut button = row.first_child();
    while let Some(b) = button {
        if let Some(badge) = find_named(&b, "pick").and_then(|w| w.downcast::<gtk::Image>().ok()) {
            show_pick(&badge, now);
        }
        button = b.next_sibling();
    }
}

/// The badge's icon for this way of picking; invisible for text.
fn show_pick(badge: &gtk::Image, pick: Pick) {
    badge.set_icon_name(Some(match pick {
        Pick::CopyImage => "edit-copy-symbolic",
        _ => "image-x-generic-symbolic",
    }));
    badge.set_opacity(if pick == Pick::Text { 0.0 } else { 1.0 });
}

/// The descendant of `widget` with this name.
fn find_named(widget: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    let mut child = widget.first_child();
    while let Some(c) = child {
        if c.widget_name() == name {
            return Some(c);
        }
        if let Some(found) = find_named(&c, name) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

/// A click on candidate `index`: inserted, or with Shift as an image.
fn pick(pad: &Shared, index: usize) {
    let pressed = pad.borrow_mut().pressed.take();
    let mode = pressed.unwrap_or_else(|| pick_mode(pad, (false, false)));
    debug!(
        "candidate {index} clicked, {}",
        if mode.name().is_empty() {
            "text"
        } else {
            mode.name()
        }
    );
    match mode.action(index) {
        Action::Choose(i) => choose(pad, i, None),
        action @ (Action::Image(i) | Action::CopyImage(i)) => {
            choose_image(
                pad,
                i,
                inktex_core::padkeys::pastes(action, crate::settings().images.paste),
            );
        }
        _ => {}
    }
}

/// Candidate `index` as an image: drawn, put on the clipboard (PNG, SVG
/// and its LaTeX, for applications that take text only), and pasted if
/// `paste`. The clipboard is the pad's until another program takes it, so
/// the pad keeps running, hidden, until then.
fn choose_image(pad: &Shared, index: usize, paste: bool) {
    let pad = pad.clone();
    glib::MainContext::default().spawn_local(async move {
        let ink = pad.borrow().ink.clone();
        pad.borrow().status.set_text("Drawing the formula…");
        let Some((latex, drawn)) = ink::image(&ink, index).await else {
            return;
        };
        let image = match drawn {
            Ok(image) => image,
            Err(e) => {
                pad.borrow().status.set_text(&format!("Not drawn: {e}"));
                return;
            }
        };
        let mut providers = vec![gdk::ContentProvider::for_bytes(
            "image/png",
            &glib::Bytes::from_owned(image.png),
        )];
        if let Some(svg) = image.svg {
            providers.push(gdk::ContentProvider::for_bytes(
                "image/svg+xml",
                &glib::Bytes::from_owned(svg),
            ));
        }
        providers.push(gdk::ContentProvider::for_value(&latex.to_value()));
        let (window, clipboard) = {
            let p = pad.borrow();
            (p.window.clone(), p.window.clipboard())
        };
        if clipboard
            .set_content(Some(&gdk::ContentProvider::new_union(&providers)))
            .is_err()
        {
            pad.borrow()
                .status
                .set_text("The clipboard refused the image");
            return;
        }
        debug!("copied image of {latex:?}");
        keep_clipboard(&window, &clipboard);
        let pasted = paste && ink::paste(&ink).await.is_ok();
        let closes = ink::closes_after_insert(&ink);
        inserted(&pad, closes);
        pad.borrow().status.set_text(if pasted {
            "Pasted as an image"
        } else {
            "Copied as an image: paste it with Ctrl+V"
        });
    });
}

thread_local! {
    /// Keeps the program running while the clipboard holds an image it
    /// set, and whether the clipboard is watched for another program
    /// taking it.
    static CLIPBOARD_HOLD: RefCell<Option<gtk::gio::ApplicationHoldGuard>> =
        const { RefCell::new(None) };
    static CLIPBOARD_WATCHED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Keeps the program running while the clipboard holds what it set:
/// closing the window would take the image from the clipboard. Once
/// another program takes the clipboard, the program may end.
fn keep_clipboard(window: &gtk::ApplicationWindow, clipboard: &gdk::Clipboard) {
    let Some(app) = window.application() else {
        return;
    };
    CLIPBOARD_HOLD.with(|h| *h.borrow_mut() = Some(app.hold()));
    if !CLIPBOARD_WATCHED.with(|w| w.replace(true)) {
        clipboard.connect_changed(|c| {
            if !c.is_local() && CLIPBOARD_HOLD.with(|h| h.borrow_mut().take()).is_some() {
                debug!("clipboard taken by another program");
            }
        });
    }
}

fn choose(pad: &Shared, index: usize, corrected: Option<String>) {
    let pad = pad.clone();
    glib::MainContext::default().spawn_local(async move {
        let ink = pad.borrow().ink.clone();
        match ink::choose(&ink, index, corrected.as_deref()).await {
            Some((text, Err(_))) => {
                let p = pad.borrow();
                p.window.clipboard().set_text(&text);
                p.status.set_text(&format!(
                    "Copied {text} to the clipboard: no input method took it"
                ));
            }
            Some((_, Ok(()))) => inserted(&pad, ink::closes_after_insert(&ink)),
            None => {}
        }
    });
}

/// After an insert: the canvas glows and fades back; the pad fades out
/// and closes, unless pinned open.
fn inserted(pad: &Shared, closes: bool) {
    let (canvas, window) = {
        let mut p = pad.borrow_mut();
        p.inserted = Some(Instant::now());
        p.status.set_text("Inserted");
        (p.canvas.clone(), p.window.clone())
    };
    debug!(
        "inserted, {}",
        if closes { "closing" } else { "staying open" }
    );
    let start = Instant::now();
    canvas.add_tick_callback(move |canvas, _| {
        canvas.queue_draw();
        if start.elapsed() < GLOW {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
    if closes {
        // Frames animate the fade; the close does not wait for them.
        window.add_tick_callback(move |window, _| {
            let done = start.elapsed().as_secs_f64() / FADE.as_secs_f64();
            window.set_opacity((1.0 - done).max(0.0));
            if done < 1.0 {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
        glib::timeout_add_local_once(FADE, move || window.close());
    }
}

/// The descendant of `root` named `name`.
fn find(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if root.widget_name() == name {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find(&c, name) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

/// For tests: where the canvas and candidate buttons are on the output,
/// so a virtual pointer can draw and click. Only with INKTEX_DEBUG, and
/// only for layer-shell pads, whose position follows from their placement.
fn report_geometry(pad: &Shared) {
    if !debug_enabled() {
        return;
    }
    // Placed first: a layer surface's position is its placement.
    place(pad);
    let p = pad.borrow();
    if !p.layer_shell || p.placement.is_none() {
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
    let (ww, wh) = (window.width(), window.height());
    if ww == 0 || wh == 0 || p.canvas.width() == 0 {
        return; // not laid out yet; refresh reports again
    }
    // Placed at its margins once mapped; until then, bottom centre.
    let (ox, oy) = match p.placement {
        Some(pl) => (mon.x() + pl.left, mon.y() + pl.top),
        None => (
            mon.x() + (mon.width() - ww) / 2,
            mon.y() + mon.height() - wh,
        ),
    };
    let mut widgets: Vec<(String, gtk::Widget)> =
        vec![("canvas".into(), p.canvas.clone().upcast())];
    for name in ["grip", "resize", "pin", "large"] {
        if let Some(w) = find(window.upcast_ref(), name) {
            widgets.push((name.into(), w));
        }
    }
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
