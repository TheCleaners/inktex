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
use gtk::{gio, glib};
use gtk4 as gtk;
use inktex_config::Config;

const APP_ID: &str = "org.inktex.Settings";

const USAGE: &str = "usage: inktex-settings

Opens the InkTeX settings window. See inktex-settings(1).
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
fn row(list: &gtk::ListBox, title: &str, subtitle: &str, control: &impl IsA<gtk::Widget>) {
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

fn build(app: &gtk::Application) {
    let config = inktex_config::read("inktex-settings");
    let path = inktex_config::user_path();
    let models = model_entries(&[], config.recognition.model.as_deref());
    let state: Shared = Rc::new(RefCell::new(State {
        config: config.clone(),
        path: path.clone(),
        models,
        filling: false,
    }));

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(12)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();

    content.append(&heading("Typing TeX"));
    let tex = list();
    row(
        &tex,
        "Superscripts and subscripts",
        "^2 types ², _2 types ₂; off, ^ and _ are typed as they are",
        &switch(config.tex.scripts, &state, |c, on| c.tex.scripts = on),
    );
    let page = gtk::SpinButton::with_range(1.0, 9.0, 1.0);
    page.set_value(config.tex.page_size as f64);
    {
        let state = state.clone();
        page.connect_value_changed(move |p| {
            update(&state, |c| {
                c.tex.page_size = p.value_as_int().clamp(1, 9) as usize
            })
        });
    }
    row(
        &tex,
        "Candidates per page",
        "How many matches the list shows at once",
        &page,
    );
    content.append(&tex);

    content.append(&heading("Recognition"));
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
    content.append(&recognition);

    content.append(&heading("Drawing pad"));
    let pad = list();
    row(
        &pad,
        "Save formulas for testing",
        "Each formula you pick is saved with its ink in ~/.local/share/inktex/recorded",
        &switch(config.pad.record, &state, |c, on| c.pad.record = on),
    );
    content.append(&pad);

    let where_ = path.map_or_else(
        || "Settings cannot be saved: neither XDG_CONFIG_HOME nor HOME is set.".to_owned(),
        |p| format!("Changes are saved at once, in {}.", p.display()),
    );
    let footer = gtk::Label::builder()
        .label(where_)
        .xalign(0.0)
        .wrap(true)
        .margin_top(12)
        .build();
    footer.add_css_class("dim-label");
    footer.add_css_class("caption");
    content.append(&footer);

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("InkTeX Settings")
        .default_width(520)
        .child(&content)
        .build();
    window.present();
    load_models(state, labels, model);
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
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{USAGE}");
                return glib::ExitCode::SUCCESS;
            }
            "--version" => {
                println!("inktex-settings {}", env!("CARGO_PKG_VERSION"));
                return glib::ExitCode::SUCCESS;
            }
            _ => {
                eprint!("inktex-settings: unexpected argument {arg}\n{USAGE}");
                return glib::ExitCode::from(2);
            }
        }
    }
    let app = gtk::Application::builder().application_id(APP_ID).build();
    // A second launch raises the open window.
    app.connect_activate(|app| match app.active_window() {
        Some(w) => w.present(),
        None => build(app),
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
}
