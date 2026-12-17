//! `inktex-settings`: the settings window.
//!
//! It edits the user's settings file (`$XDG_CONFIG_HOME/inktex/config.toml`,
//! see `inktex-config`), saving each change at once. The other programs
//! read the file again when it changes: TeX typing from the next text
//! field focused, recognition from the next formula.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use inktex_config::{Config, PanKey, Renderer};

const APP_ID: &str = "org.inktex.Settings";

const USAGE: &str = "usage: inktex-settings [--page NAME]

Opens the InkTeX settings window, on page NAME if given (typing,
recognition, pad, keys, tablet). See inktex-settings(1).
";

/// Debug output (`INKTEX_DEBUG`), which the integration tests read.
fn debug(args: std::fmt::Arguments<'_>) {
    if std::env::var_os("INKTEX_DEBUG").is_some() {
        println!("inktex-settings: {args}");
    }
}

/// One choice in the model list: the id to save (`None`: automatic) and
/// what the list shows.
#[derive(Clone, Debug, PartialEq)]
struct ModelEntry {
    id: Option<String>,
    label: String,
}

/// The model list: automatic first, then the installed models
/// (`(id, name)`), and the chosen model when it is not installed, so the
/// setting shows as it is rather than silently changing.
fn model_entries(installed: &[(String, String)], chosen: Option<&str>) -> Vec<ModelEntry> {
    let mut entries = vec![ModelEntry {
        id: None,
        label: "Automatic".into(),
    }];
    entries.extend(installed.iter().map(|(id, name)| ModelEntry {
        id: Some(id.clone()),
        label: format!("{name} ({id})"),
    }));
    if let Some(chosen) = chosen
        && !installed.iter().any(|(id, _)| id == chosen)
    {
        entries.push(ModelEntry {
            id: Some(chosen.to_owned()),
            label: format!("{chosen} (not installed)"),
        });
    }
    entries
}

/// The entry showing `chosen`.
fn selected(entries: &[ModelEntry], chosen: Option<&str>) -> usize {
    entries
        .iter()
        .position(|e| e.id.as_deref() == chosen)
        .unwrap_or(0)
}

struct State {
    config: Config,
    path: Option<PathBuf>,
    models: Vec<ModelEntry>,
    /// Set while the model list is refilled, so that is not a choice.
    filling: bool,
}

impl State {
    fn save(&self) {
        let Some(path) = &self.path else {
            eprintln!("inktex-settings: neither XDG_CONFIG_HOME nor HOME is set; not saved");
            return;
        };
        match inktex_config::write(&self.config, path) {
            Ok(()) => debug(format_args!("saved {}", path.display())),
            Err(e) => eprintln!("inktex-settings: {}: {e}", path.display()),
        }
    }
}

type Shared = Rc<RefCell<State>>;

/// Changes the settings with `change` and saves them.
fn update(state: &Shared, change: impl FnOnce(&mut Config)) {
    let mut s = state.borrow_mut();
    change(&mut s.config);
    s.save();
}

fn heading(text: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .margin_top(12)
        .build();
    label.add_css_class("heading");
    label
}

/// A setting: its title and explanation, and the control at the end.
/// Returns where the text is, to add a note under it: a row of its own
/// would be a row without a control, where Tab loses its way.
fn row(
    list: &gtk::ListBox,
    title: &str,
    subtitle: &str,
    control: &impl IsA<gtk::Widget>,
) -> gtk::Box {
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_hexpand(true);
    let title = gtk::Label::builder().label(title).xalign(0.0).build();
    let subtitle = gtk::Label::builder()
        .label(subtitle)
        .xalign(0.0)
        .wrap(true)
        .build();
    subtitle.add_css_class("dim-label");
    subtitle.add_css_class("caption");
    text.append(&title);
    text.append(&subtitle);
    control.set_valign(gtk::Align::Center);
    let control = control.upcast_ref::<gtk::Widget>();
    control.update_relation(&[
        gtk::accessible::Relation::LabelledBy(&[title.upcast_ref()]),
        gtk::accessible::Relation::DescribedBy(&[subtitle.upcast_ref()]),
    ]);
    let line = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    line.append(&text);
    line.append(control);
    let row = gtk::ListBoxRow::builder()
        .child(&line)
        .activatable(false)
        // The keyboard goes to the controls, not the rows around them.
        .focusable(false)
        .build();
    list.append(&row);
    text
}

fn list() -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list.add_css_class("frame");
    list
}

fn switch(active: bool, state: &Shared, set: fn(&mut Config, bool)) -> gtk::Switch {
    let switch = gtk::Switch::builder().active(active).build();
    let state = state.clone();
    switch.connect_active_notify(move |s| update(&state, |c| set(c, s.is_active())));
    switch
}

/// The tablets the system has, from sysfs (no permission needed): id and
/// name (`inktex_core::tablet::tablets`).
fn tablets() -> Vec<(String, String)> {
    let devices: Vec<_> = input_devices().into_iter().map(|(_, d)| d).collect();
    inktex_core::tablet::tablets(&devices)
}

/// The input devices sysfs lists, with their device files.
fn input_devices() -> Vec<(std::path::PathBuf, inktex_core::tablet::Device)> {
    std::fs::read_dir("/sys/class/input")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .map(|e| {
            let dir = e.path().join("device");
            let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
            let device = inktex_core::tablet::Device::from_sysfs(
                &read("name"),
                &read("id/vendor"),
                &read("id/product"),
                &read("capabilities/abs"),
                &read("capabilities/key"),
                &read("properties"),
            );
            (
                std::path::Path::new("/dev/input").join(e.file_name()),
                device,
            )
        })
        .collect()
}

/// Whether the pad could take the chosen tablet's pen: its devices opened
/// for reading, as the pad opens them (not taken, so a pen another
/// program holds reads as ready).
fn pen_access(chosen: &str) -> String {
    use inktex_core::tablet::{CaptureState, Opened, capturable};
    let opened: Vec<Opened> = input_devices()
        .iter()
        .filter(|(_, d)| capturable(d, chosen))
        .map(|(path, _)| match std::fs::File::open(path) {
            Ok(_) => Opened::Captured,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Opened::NoAccess,
            Err(_) => Opened::Failed,
        })
        .collect();
    match CaptureState::after(&opened, None) {
        CaptureState::Captured => "The pad can read this tablet's pen".to_owned(),
        state => state.notice().unwrap_or_default().to_owned(),
    }
}

/// Which program draws images with this setting, or that none can.
fn renderer_notice(choice: Renderer) -> String {
    let latex = on_path("latex") && on_path("dvipng");
    let mathjax = on_path("node")
        && std::env::var_os("INKTEX_MATHJAX")
            .map(std::path::PathBuf::from)
            .into_iter()
            .chain(
                [
                    "/usr/share/nodejs/mathjax-full",
                    "/usr/lib/node_modules/mathjax-full",
                ]
                .map(std::path::PathBuf::from),
            )
            .any(|d| d.join("js/mathjax.js").exists());
    let drawn = match choice {
        Renderer::Latex => latex.then_some("LaTeX"),
        Renderer::MathJax => mathjax.then_some("MathJax"),
        Renderer::Auto if latex => Some("LaTeX"),
        Renderer::Auto => mathjax.then_some("MathJax"),
    };
    match drawn {
        Some(name) => format!("Images are drawn with {name}."),
        None => "Nothing can draw images: install LaTeX (latex and dvipng) or MathJax \
                 (node and mathjax-full). Until then, Shift picks as usual."
            .to_owned(),
    }
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// The tablet whose pen is captured: any external one, or one of those
/// connected; a chosen one not connected now stays chosen.
fn tablet_control(chosen: &str, state: &Shared) -> gtk::DropDown {
    let mut entries = vec![(String::new(), "Any external tablet".to_owned())];
    entries.extend(tablets());
    if !chosen.is_empty() && !entries.iter().any(|(id, _)| id == chosen) {
        entries.push((chosen.to_owned(), format!("{chosen} (not connected)")));
    }
    let names: Vec<&str> = entries.iter().map(|(_, n)| n.as_str()).collect();
    let list = gtk::DropDown::from_strings(&names);
    list.set_valign(gtk::Align::Center);
    let selected = entries.iter().position(|(id, _)| id == chosen).unwrap_or(0);
    list.set_selected(selected as u32);
    let state = state.clone();
    list.connect_selected_notify(move |l| {
        if let Some((id, _)) = entries.get(l.selected() as usize) {
            let id = id.clone();
            update(&state, |c| c.pad.pen_tablet = id);
        }
    });
    list
}

/// The window's pages, as the sidebar lists them and `--page` names them.
const PAGES: &[(&str, &str)] = &[
    ("typing", "Typing TeX"),
    ("recognition", "Recognition"),
    ("pad", "Drawing pad"),
    ("keys", "Keys"),
    ("tablet", "Tablet"),
    ("images", "Images"),
];

/// A page: its settings, one list after another, scrolling when long.
fn page(stack: &gtk::Stack, name: &str, lists: &[&gtk::ListBox]) {
    let title = PAGES
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(name, |(_, t)| t);
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();
    content.append(&heading(title));
    for list in lists {
        content.append(*list);
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&content)
        .build();
    stack.add_titled(&scrolled, Some(name), title);
}

/// Shows page `name` with the keyboard on its first control. False when
/// there is no such page.
fn show_page(stack: &gtk::Stack, name: &str) -> bool {
    let Some(child) = stack.child_by_name(name) else {
        return false;
    };
    stack.set_visible_child(&child);
    debug(format_args!("page {name}"));
    // Once the page is shown: a widget not yet mapped would take the
    // focus, and the keys with it.
    glib::idle_add_local_once(move || {
        if let Some(control) = first_control(&child) {
            control.grab_focus();
        }
    });
    true
}

/// The first control a page's keyboard focus goes to.
fn first_control(widget: &gtk::Widget) -> Option<gtk::Widget> {
    let mut child = widget.first_child();
    while let Some(w) = child {
        if w.is_visible() && w.is_sensitive() {
            if w.is_focusable() && !w.is::<gtk::ListBoxRow>() && !w.is::<gtk::ListBox>() {
                return Some(w);
            }
            if let Some(found) = first_control(&w) {
                return Some(found);
            }
        }
        child = w.next_sibling();
    }
    None
}

/// The page after (or before) the one shown, wrapping around.
fn step_page(stack: &gtk::Stack, forward: bool) {
    let shown = stack.visible_child_name().unwrap_or_default();
    let at = PAGES.iter().position(|(n, _)| *n == shown).unwrap_or(0);
    let n = PAGES.len();
    let next = if forward {
        (at + 1) % n
    } else {
        (at + n - 1) % n
    };
    show_page(stack, PAGES[next].0);
}

fn build(app: &gtk::Application, first_page: &str) {
    let config = inktex_config::read("inktex-settings");
    let path = inktex_config::user_path();
    let models = model_entries(&[], config.recognition.model.as_deref());
    let state: Shared = Rc::new(RefCell::new(State {
        config: config.clone(),
        path: path.clone(),
        models,
        filling: false,
    }));

    let stack = gtk::Stack::builder().hexpand(true).build();

    let tex = list();
    row(
        &tex,
        "Superscripts and subscripts",
        "^2 types ², _2 types ₂; off, ^ and _ are typed as they are",
        &switch(config.tex.scripts, &state, |c, on| c.tex.scripts = on),
    );
    let page_size = gtk::SpinButton::with_range(1.0, 9.0, 1.0);
    page_size.set_value(config.tex.page_size as f64);
    {
        let state = state.clone();
        page_size.connect_value_changed(move |p| {
            update(&state, |c| {
                c.tex.page_size = p.value_as_int().clamp(1, 9) as usize
            })
        });
    }
    row(
        &tex,
        "Candidates per page",
        "How many matches the list shows at once",
        &page_size,
    );
    page(&stack, "typing", &[&tex]);

    let recognition = list();
    let labels = gtk::StringList::new(&[]);
    let model = gtk::DropDown::builder().model(&labels).build();
    fill_models(&state, &labels, &model);
    {
        let state = state.clone();
        model.connect_selected_notify(move |d| {
            if state.borrow().filling {
                return;
            }
            let id = state
                .borrow()
                .models
                .get(d.selected() as usize)
                .and_then(|e| e.id.clone());
            update(&state, |c| c.recognition.model = id);
        });
    }
    row(
        &recognition,
        "Model",
        "Automatic uses the best installed model",
        &model,
    );
    row(
        &recognition,
        "Use the GPU",
        "When ONNX Runtime can use it; the CPU otherwise",
        &switch(config.recognition.gpu, &state, |c, on| {
            c.recognition.gpu = on
        }),
    );
    page(&stack, "recognition", &[&recognition]);

    let pad = list();
    row(
        &pad,
        "Save formulas for testing",
        "Each formula you pick is saved with its ink in ~/.local/share/inktex/recorded",
        &switch(config.pad.record, &state, |c, on| c.pad.record = on),
    );
    page(&stack, "pad", &[&pad]);

    let keys = list();
    row(
        &keys,
        "Undo shortcut",
        "Undoes the last stroke while the pad has ink; otherwise the application gets the key",
        &shortcut_control(&UNDO_SHORTCUT, &state),
    );
    row(
        &keys,
        "Clear shortcut",
        "Clears the pad while it has ink (undo brings the ink back); otherwise the application \
         gets the key. For a tablet button, pick a key no application uses",
        &shortcut_control(&CLEAR_SHORTCUT, &state),
    );
    row(
        &keys,
        "Keys pick candidates",
        "While the pad shows candidates, 1 to 9 insert one and Enter the first; \
         Escape closes the pad unless it is pinned",
        &switch(config.pad.pick_keys, &state, |c, on| c.pad.pick_keys = on),
    );
    page(&stack, "keys", &[&keys]);
    let pad = &pad;
    row(
        pad,
        "Scribble to erase",
        "Scribbling back and forth over ink erases it",
        &switch(config.pad.scribble_erases, &state, |c, on| {
            c.pad.scribble_erases = on
        }),
    );
    row(
        pad,
        "Side buttons erase",
        "Drawing with a pen's side button, or the right mouse button, erases what it touches; \
         a pen's eraser end always erases",
        &switch(config.pad.button_erases, &state, |c, on| {
            c.pad.button_erases = on
        }),
    );
    row(
        pad,
        "Slide at the edges",
        "Resting the pen at the left or right edge of the pad (hovering, or touching and held \
         still) slides the drawing that way, for more room: the edge glows, then it slides",
        &switch(config.pad.edge_slide, &state, |c, on| c.pad.edge_slide = on),
    );
    let pan_keys = gtk::DropDown::from_strings(&["Alt", "Super", "None"]);
    pan_keys.set_selected(
        PanKey::ALL
            .iter()
            .position(|k| *k == config.pad.pan_key)
            .unwrap_or(0) as u32,
    );
    {
        let state = state.clone();
        pan_keys.connect_selected_notify(move |d| {
            let chosen = PanKey::ALL[(d.selected() as usize).min(PanKey::ALL.len() - 1)];
            update(&state, |c| c.pad.pan_key = chosen);
        });
    }
    row(
        pad,
        "Pan key",
        "Dragging on the pad with this key held moves the drawing",
        &pan_keys,
    );
    let tablet_list = list();
    row(
        &tablet_list,
        "Capture the tablet's pen",
        "While the pad is open it takes a drawing tablet's pen from the desktop, so the whole \
         tablet maps onto the canvas; the mouse keeps working. Needs read access to the tablet \
         (/dev/input)",
        &switch(config.pad.pen_capture, &state, |c, on| {
            c.pad.pen_capture = on
        }),
    );
    let access = gtk::Label::builder()
        .label(pen_access(&config.pad.pen_tablet))
        .xalign(0.0)
        .wrap(true)
        .name("pen-access")
        .build();
    access.add_css_class("dim-label");
    let tablet = tablet_control(&config.pad.pen_tablet, &state);
    {
        let state = state.clone();
        let access = access.clone();
        tablet.connect_selected_notify(move |_| {
            access.set_label(&pen_access(&state.borrow().config.pad.pen_tablet));
        });
    }
    row(&tablet_list, "Tablet", "Whose pen the pad takes", &tablet).append(&access);
    let press = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 80.0, 5.0);
    press.set_widget_name("press-threshold");
    press.set_value(f64::from(config.pad.press_threshold));
    press.set_draw_value(true);
    press.set_value_pos(gtk::PositionType::Left);
    press.set_format_value_func(|_, v| {
        if v < 1.0 {
            "tablet".to_owned()
        } else {
            format!("{v:.0}%")
        }
    });
    press.add_mark(0.0, gtk::PositionType::Bottom, Some("Light"));
    press.add_mark(80.0, gtk::PositionType::Bottom, Some("Firm"));
    press.set_size_request(220, -1);
    {
        let state = state.clone();
        press.connect_value_changed(move |s| {
            let v = (s.value() / 5.0).round() * 5.0;
            update(&state, |c| c.pad.press_threshold = v.clamp(0.0, 80.0) as u8)
        });
    }
    row(
        &tablet_list,
        "Pressure to draw",
        "How hard the captured pen presses before ink starts; at the left, the tablet's own touch",
        &press,
    );
    page(&stack, "tablet", &[&tablet_list]);

    let images = list();
    let renderers = gtk::DropDown::from_strings(&[
        "Automatic",
        "LaTeX (latex and dvipng)",
        "MathJax (node and mathjax-full)",
    ]);
    let renderer_note = gtk::Label::builder()
        .label(renderer_notice(config.images.renderer))
        .xalign(0.0)
        .wrap(true)
        .name("renderer-notice")
        .build();
    renderer_note.add_css_class("dim-label");
    renderers.set_selected(
        Renderer::ALL
            .iter()
            .position(|r| *r == config.images.renderer)
            .unwrap_or(0) as u32,
    );
    {
        let state = state.clone();
        let note = renderer_note.clone();
        renderers.connect_selected_notify(move |d| {
            let chosen = Renderer::ALL[(d.selected() as usize).min(Renderer::ALL.len() - 1)];
            update(&state, |c| c.images.renderer = chosen);
            note.set_label(&renderer_notice(chosen));
        });
    }
    row(
        &images,
        "Drawn with",
        "With Shift, clicking a candidate or pressing its key picks it as an image (PNG and \
         SVG, with its LaTeX as text); with Control and Shift too, it is only copied. Automatic \
         uses LaTeX when installed, MathJax otherwise",
        &renderers,
    )
    .append(&renderer_note);
    row(
        &images,
        "Paste images",
        "Shift-picking also pastes the image into the application; off, it is only copied, to \
         paste where you choose",
        &switch(config.images.paste, &state, |c, on| c.images.paste = on),
    );
    page(&stack, "images", &[&images]);

    let where_ = path.map_or_else(
        || "Settings cannot be saved: neither XDG_CONFIG_HOME nor HOME is set.".to_owned(),
        |p| format!("Changes are saved at once, in {}.", p.display()),
    );
    let footer = gtk::Label::builder()
        .label(where_)
        .xalign(0.0)
        .wrap(true)
        .margin_top(6)
        .margin_bottom(12)
        .margin_start(18)
        .margin_end(18)
        .build();
    footer.add_css_class("dim-label");
    footer.add_css_class("caption");

    let sidebar = gtk::StackSidebar::builder()
        .stack(&stack)
        .width_request(160)
        .build();
    let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
    main.append(&stack);
    main.append(&footer);
    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.append(&sidebar);
    body.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    body.append(&main);

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("InkTeX Settings")
        .default_width(760)
        .default_height(520)
        .child(&body)
        .build();
    // Ctrl+Page Down and Ctrl+Page Up: the next and previous page.
    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Global);
    // Before the focused control: a spin button would take Ctrl+Page Down.
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    for (accel, forward) in [("<Control>Page_Down", true), ("<Control>Page_Up", false)] {
        let stack = stack.clone();
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(accel),
            Some(gtk::CallbackAction::new(move |_, _| {
                step_page(&stack, forward);
                glib::Propagation::Stop
            })),
        ));
    }
    window.add_controller(keys);
    {
        // `--page`, also from a second launch while the window is open.
        let stack = stack.clone();
        let action = gio::SimpleAction::new("page", Some(glib::VariantTy::STRING));
        action.connect_activate(move |_, name| {
            if let Some(name) = name.and_then(|n| n.str()) {
                show_page(&stack, name);
            }
        });
        app.add_action(&action);
    }
    window.present();
    show_page(&stack, first_page);
    load_models(state, labels, model);
}

/// The shortcut a key press sets: written as GTK writes accelerators
/// (`<Control>z`), `None` for keys that cannot be one. A key that types
/// needs Control, Alt or Super, or the pad would take it from typing.
fn shortcut_for(key: gdk::Key, mods: gdk::ModifierType) -> Option<String> {
    let name = key.to_lower().name()?;
    let mut text = String::new();
    let command = [
        (gdk::ModifierType::CONTROL_MASK, "<Control>"),
        (gdk::ModifierType::ALT_MASK, "<Alt>"),
        (gdk::ModifierType::SUPER_MASK, "<Super>"),
    ];
    for (mask, written) in command {
        if mods.contains(mask) {
            text.push_str(written);
        }
    }
    let has_command = !text.is_empty();
    if mods.contains(gdk::ModifierType::SHIFT_MASK) {
        text.push_str("<Shift>");
    }
    text.push_str(&name);
    inktex_core::shortcut::Shortcut::parse(&text)?;
    let types = key.to_unicode().is_some_and(|c| !c.is_control());
    (has_command || !types).then_some(text)
}

/// How a shortcut reads (`Ctrl+Z`), or that there is none.
fn shortcut_label(text: &str) -> String {
    match gtk::accelerator_parse(text) {
        Some((key, mods)) if !text.is_empty() => gtk::accelerator_get_label(key, mods).into(),
        _ => "None".to_owned(),
    }
}

/// A button showing the shortcut: pressed, the next key pressed becomes
/// the shortcut (Escape keeps the old one). Beside it, one to have none.
/// Which shortcut a control edits: its name (for the log and the "none"
/// button) and where it is in the settings.
struct ShortcutSetting {
    name: &'static str,
    get: fn(&Config) -> &String,
    set: fn(&mut Config, String),
}

const UNDO_SHORTCUT: ShortcutSetting = ShortcutSetting {
    name: "undo",
    get: |c| &c.pad.undo_shortcut,
    set: |c, s| c.pad.undo_shortcut = s,
};

const CLEAR_SHORTCUT: ShortcutSetting = ShortcutSetting {
    name: "clear",
    get: |c| &c.pad.clear_shortcut,
    set: |c, s| c.pad.clear_shortcut = s,
};

fn shortcut_control(setting: &'static ShortcutSetting, state: &Shared) -> gtk::Box {
    let current = (setting.get)(&state.borrow().config).clone();
    let button = gtk::ToggleButton::builder()
        .label(shortcut_label(&current))
        .tooltip_text("Press, then press the new shortcut")
        .name(format!("{}-shortcut", setting.name))
        .build();
    let clear = gtk::Button::builder()
        .icon_name("edit-clear-symbolic")
        .tooltip_text(format!("No {} shortcut", setting.name))
        .build();
    let keys = gtk::EventControllerKey::new();
    {
        let (button, state) = (button.clone(), state.clone());
        keys.connect_key_pressed(move |_, key, _, mods| {
            if !button.is_active() {
                return glib::Propagation::Proceed;
            }
            if key == gdk::Key::Escape {
                button.set_active(false);
                return glib::Propagation::Stop;
            }
            if let Some(text) = shortcut_for(key, mods) {
                debug(format_args!("{} shortcut {text}", setting.name));
                update(&state, |c| (setting.set)(c, text));
                button.set_active(false);
            }
            // Modifiers alone, or a key that cannot be a shortcut: wait.
            glib::Propagation::Stop
        });
    }
    button.add_controller(keys);
    {
        let state = state.clone();
        button.connect_toggled(move |b| {
            b.set_label(&if b.is_active() {
                "Press a shortcut…".to_owned()
            } else {
                shortcut_label((setting.get)(&state.borrow().config))
            });
        });
    }
    {
        let (button, state) = (button.clone(), state.clone());
        clear.connect_clicked(move |_| {
            update(&state, |c| (setting.set)(c, String::new()));
            button.set_active(false);
            button.set_label(&shortcut_label(""));
        });
    }
    let control = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    control.append(&button);
    control.append(&clear);
    control
}

/// Shows `state.models` in the list, selecting the chosen model.
fn fill_models(state: &Shared, labels: &gtk::StringList, model: &gtk::DropDown) {
    state.borrow_mut().filling = true;
    {
        let s = state.borrow();
        let shown: Vec<&str> = s.models.iter().map(|e| e.label.as_str()).collect();
        labels.splice(0, labels.n_items(), &shown);
        model.set_selected(selected(&s.models, s.config.recognition.model.as_deref()) as u32);
    }
    state.borrow_mut().filling = false;
}

/// Asks the recognizer for the installed models (`ListModels`; the bus
/// starts it, without loading a model) and fills the list with them.
fn load_models(state: Shared, labels: gtk::StringList, model: gtk::DropDown) {
    glib::spawn_future_local(async move {
        let reply = async {
            let bus = gio::bus_get_future(gio::BusType::Session).await?;
            bus.call_future(
                Some("org.inktex.Recognizer"),
                "/org/inktex/Recognizer1",
                "org.inktex.Recognizer1",
                "ListModels",
                None,
                Some(glib::VariantTy::new("(a(sssas))").expect("valid type")),
                gio::DBusCallFlags::NONE,
                30_000,
            )
            .await
        }
        .await;
        let installed: Vec<(String, String)> = match reply {
            Ok(v) => v
                .get::<(Vec<(String, String, String, Vec<String>)>,)>()
                .map(|(models,)| {
                    models
                        .into_iter()
                        .map(|(id, name, ..)| (id, name))
                        .collect()
                })
                .unwrap_or_default(),
            Err(e) => {
                eprintln!("inktex-settings: cannot list the installed models: {e}");
                Vec::new()
            }
        };
        debug(format_args!(
            "models: {}",
            installed
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        ));
        {
            let mut s = state.borrow_mut();
            let chosen = s.config.recognition.model.clone();
            s.models = model_entries(&installed, chosen.as_deref());
        }
        fill_models(&state, &labels, &model);
    });
}

fn main() -> glib::ExitCode {
    let mut first_page = PAGES[0].0.to_owned();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{USAGE}");
                return glib::ExitCode::SUCCESS;
            }
            "--version" => {
                println!("inktex-settings {}", env!("CARGO_PKG_VERSION"));
                return glib::ExitCode::SUCCESS;
            }
            "--page" => match args.next() {
                Some(name) if PAGES.iter().any(|(n, _)| *n == name) => first_page = name,
                _ => {
                    eprint!("inktex-settings: --page needs one of the pages\n{USAGE}");
                    return glib::ExitCode::from(2);
                }
            },
            _ => {
                eprint!("inktex-settings: unexpected argument {arg}\n{USAGE}");
                return glib::ExitCode::from(2);
            }
        }
    }
    let app = gtk::Application::builder().application_id(APP_ID).build();
    if app.register(None::<&gio::Cancellable>).is_ok() && app.is_remote() {
        // The window is open in another process: show the page there.
        app.activate();
        app.activate_action("page", Some(&first_page.to_variant()));
        return glib::ExitCode::SUCCESS;
    }
    // A second launch raises the open window.
    app.connect_activate(move |app| match app.active_window() {
        Some(w) => w.present(),
        None => build(app, &first_page),
    });
    app.run_with_args::<&str>(&[])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed() -> Vec<(String, String)> {
        vec![
            ("texteller-int8".into(), "TexTeller 3 (int8)".into()),
            ("texteller".into(), "TexTeller 3".into()),
        ]
    }

    #[test]
    fn automatic_first_then_installed() {
        let e = model_entries(&installed(), None);
        let ids: Vec<_> = e.iter().map(|e| e.id.as_deref()).collect();
        assert_eq!(ids, [None, Some("texteller-int8"), Some("texteller")]);
        assert_eq!(e[1].label, "TexTeller 3 (int8) (texteller-int8)");
        assert_eq!(selected(&e, None), 0);
        assert_eq!(selected(&e, Some("texteller")), 2);
    }

    #[test]
    fn a_chosen_model_that_is_gone_still_shows() {
        let e = model_entries(&installed(), Some("other"));
        assert_eq!(e.len(), 4);
        assert_eq!(e[3].label, "other (not installed)");
        assert_eq!(selected(&e, Some("other")), 3);
        assert_eq!(model_entries(&[], Some("x")).len(), 2);
    }

    #[test]
    fn shortcuts_from_key_presses() {
        let ctrl = gdk::ModifierType::CONTROL_MASK;
        let shift = gdk::ModifierType::SHIFT_MASK;
        assert_eq!(
            shortcut_for(gdk::Key::z, ctrl).as_deref(),
            Some("<Control>z")
        );
        // Caps Lock or Shift give the upper case key.
        assert_eq!(
            shortcut_for(gdk::Key::Z, ctrl | shift).as_deref(),
            Some("<Control><Shift>z")
        );
        assert_eq!(
            shortcut_for(gdk::Key::BackSpace, gdk::ModifierType::ALT_MASK).as_deref(),
            Some("<Alt>BackSpace")
        );
        assert_eq!(
            shortcut_for(gdk::Key::F2, gdk::ModifierType::empty()).as_deref(),
            Some("F2")
        );
        // A key that types, without Control, Alt or Super, would be taken
        // from typing.
        assert_eq!(shortcut_for(gdk::Key::z, gdk::ModifierType::empty()), None);
        assert_eq!(shortcut_for(gdk::Key::Z, shift), None);
        // Modifiers alone are not a shortcut yet.
        assert_eq!(shortcut_for(gdk::Key::Control_L, ctrl), None);
    }
}
