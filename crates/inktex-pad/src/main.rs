//! `inktex-pad`: the surface the user draws formulas on.
//!
//! The pad holds the ink (the core's `InkSession`), asks the recognizer
//! for candidates, and hands the chosen one to the active frontend, which
//! commits it to the application. The application keeps typing focus while
//! the user draws: the pad is a layer surface on KDE Plasma and wlroots
//! compositors, and on GNOME the InkTeX Shell extension draws it, with this
//! program serving the ink (`--shell`).

/// Debug output (`INKTEX_DEBUG`), which the integration tests read.
pub fn debug_enabled() -> bool {
    std::env::var_os("INKTEX_DEBUG").is_some()
}

macro_rules! debug {
    ($($arg:tt)*) => {
        if $crate::debug_enabled() {
            println!("inktex-pad: {}", format_args!($($arg)*));
        }
    };
}

/// The user's settings, read each time (the file is small and read
/// rarely); problems with it are reported on stderr, and defaults used.
/// The user's settings, read again only when the file changed: the pad
/// asks on every pen event, so a check costs one stat, not a parse.
pub fn settings() -> inktex_config::Config {
    thread_local! {
        static SETTINGS: std::cell::RefCell<(inktex_config::Watch, inktex_config::Config)> =
            std::cell::RefCell::new((
                inktex_config::Watch::new("inktex-pad"),
                inktex_config::Config::default(),
            ));
    }
    SETTINGS.with(|s| {
        let (watch, config) = &mut *s.borrow_mut();
        if let Some(changed) = watch.changed() {
            *config = changed;
        }
        config.clone()
    })
}

mod claims;
mod dbus;
mod formula;
mod ink;
mod pen;
mod placement;
mod record;
mod shell;
mod window;

use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;

const APP_ID: &str = "org.inktex.Pad";

const USAGE: &str = "usage: inktex-pad [--once] [--window] | --shell

  (none)     open the pad: in the InkTeX GNOME Shell extension when it
             runs, otherwise as a window
  --once     for one formula: the pad closes once it is inserted, even
             when pinned open
  --window   open the pad as a window
  --shell    serve the ink to the GNOME Shell extension (D-Bus activated)

See inktex-pad(1).
";

fn main() -> glib::ExitCode {
    let mut mode = None;
    let mut once = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{USAGE}");
                return glib::ExitCode::SUCCESS;
            }
            "--version" => {
                println!("inktex-pad {}", env!("CARGO_PKG_VERSION"));
                return glib::ExitCode::SUCCESS;
            }
            "--shell" | "--window" if mode.is_none() => mode = Some(arg),
            "--once" => once = true,
            _ => {
                eprint!("inktex-pad: unexpected argument {arg}\n{USAGE}");
                return glib::ExitCode::from(2);
            }
        }
    }
    match mode.as_deref() {
        Some("--shell") if once => {
            eprint!("inktex-pad: --once opens a pad; --shell serves one\n{USAGE}");
            return glib::ExitCode::from(2);
        }
        Some("--shell") => return shell::serve(),
        None if shell::show() => {
            return if !once || shell::once() {
                glib::ExitCode::SUCCESS
            } else {
                glib::ExitCode::FAILURE
            };
        }
        _ => {}
    }
    let app = gtk::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|app| {
        let action = gtk::gio::SimpleAction::new("once", None);
        action.connect_activate(|_, _| window::once());
        app.add_action(&action);
    });
    // A second launch (the "open pad" key) raises the running pad.
    app.connect_activate(|app| match app.active_window() {
        Some(w) => w.present(),
        None => window::build(app),
    });
    if once {
        // The running pad, or this one, takes the action.
        if app.register(gtk::gio::Cancellable::NONE).is_err() {
            return glib::ExitCode::FAILURE;
        }
        app.activate();
        app.activate_action("once", None);
        if app.is_remote() {
            return glib::ExitCode::SUCCESS;
        }
    }
    app.run_with_args::<&str>(&[])
}
