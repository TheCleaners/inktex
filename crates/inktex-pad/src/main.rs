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
pub fn settings() -> inktex_config::Config {
    inktex_config::read("inktex-pad")
}

mod dbus;
mod ink;
mod placement;
mod record;
mod shell;
mod window;

use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;

const APP_ID: &str = "org.inktex.Pad";

const USAGE: &str = "usage: inktex-pad [--shell | --window]

  (none)     open the pad: in the InkTeX GNOME Shell extension when it
             runs, otherwise as a window
  --window   open the pad as a window
  --shell    serve the ink to the GNOME Shell extension (D-Bus activated)

See inktex-pad(1).
";

fn main() -> glib::ExitCode {
    let mut mode = None;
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
            _ => {
                eprint!("inktex-pad: unexpected argument {arg}\n{USAGE}");
                return glib::ExitCode::from(2);
            }
        }
    }
    match mode.as_deref() {
        Some("--shell") => return shell::serve(),
        None if shell::show() => return glib::ExitCode::SUCCESS,
        _ => {}
    }
    let app = gtk::Application::builder().application_id(APP_ID).build();
    // A second launch (the "open pad" key) raises the running pad.
    app.connect_activate(|app| match app.active_window() {
        Some(w) => w.present(),
        None => window::build(app),
    });
    app.run_with_args::<&str>(&[])
}
