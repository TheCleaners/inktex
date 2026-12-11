//! `inktex-ibus`: the InkTeX engine for IBus.
//!
//! Started by ibus-daemon with `--ibus` (installed: the component XML names
//! this binary), or by hand without it for development: it then registers
//! its component with the running daemon itself, and `ibus engine inktex`
//! selects it.

mod address;
mod engine;
mod frontend;
mod keys;
mod wire;

use std::process::ExitCode;

use zbus::{Connection, MessageStream};

/// The engine name, as `ibus engine` and the component XML use it.
pub const ENGINE_NAME: &str = "inktex";
/// The bus name the process owns on IBus's bus when started by the daemon.
pub const COMPONENT_NAME: &str = "org.inktex.IBus";

const FACTORY_PATH: &str = "/org/freedesktop/IBus/Factory";

fn component(exec: String) -> wire::ComponentInfo {
    wire::ComponentInfo {
        name: COMPONENT_NAME,
        description: "InkTeX input method",
        version: env!("CARGO_PKG_VERSION"),
        license: env!("CARGO_PKG_LICENSE"),
        author: "The InkTeX contributors",
        homepage: env!("CARGO_PKG_REPOSITORY"),
        exec,
        engines: vec![wire::EngineInfo {
            name: ENGINE_NAME,
            longname: "InkTeX",
            description: "Type LaTeX, get Unicode; draw math, get LaTeX",
            language: "other",
            license: env!("CARGO_PKG_LICENSE"),
            author: "The InkTeX contributors",
            icon: "",
            layout: "default",
            rank: 0,
            symbol: "∫",
            version: env!("CARGO_PKG_VERSION"),
        }],
    }
}

/// Debug output to stderr when `INKTEX_DEBUG` is set.
pub fn debug(args: std::fmt::Arguments<'_>) {
    if std::env::var_os("INKTEX_DEBUG").is_some() {
        eprintln!("inktex-ibus: {args}");
    }
}

const USAGE: &str = "usage: inktex-ibus [--ibus]

  --ibus     started by ibus-daemon (from the installed component XML)
  (none)     development mode: register with the running ibus-daemon
";

fn main() -> ExitCode {
    let mut launched_by_daemon = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--ibus" => launched_by_daemon = true,
            "--version" => {
                println!("inktex-ibus {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            _ => {
                eprint!("inktex-ibus: unknown argument {arg}\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    match zbus::block_on(run(launched_by_daemon)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("inktex-ibus: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(launched_by_daemon: bool) -> Result<(), String> {
    let addr = address::ibus_address()?;
    debug(format_args!("connecting to {addr}"));
    let focus = frontend::SharedFocus::default();
    let conn = zbus::connection::Builder::address(addr.as_str())
        .serve_at(FACTORY_PATH, engine::Factory::new(focus.clone()))
        .build()
        .await
        .map_err(|e| format!("cannot connect to ibus-daemon at {addr}: {e}"))?;

    if launched_by_daemon {
        conn.request_name(COMPONENT_NAME)
            .await
            .map_err(|e| format!("cannot own {COMPONENT_NAME}: {e}"))?;
    } else {
        let exe = std::env::current_exe()
            .map(|p| format!("{} --ibus", p.display()))
            .unwrap_or_default();
        register(&conn, exe).await?;
        eprintln!("inktex-ibus: registered; select it with `ibus engine {ENGINE_NAME}`");
    }

    // The drawing pad's service. Without a session bus typing still works;
    // the pad then copies to the clipboard.
    let _session = match export_frontend(&conn, focus).await {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("inktex-ibus: the drawing pad cannot commit: {e}");
            None
        }
    };

    // Serve until the daemon goes away.
    let mut stream = MessageStream::from(&conn);
    while std::future::poll_fn(|cx| {
        futures_core::Stream::poll_next(std::pin::Pin::new(&mut stream), cx)
    })
    .await
    .is_some()
    {}
    debug(format_args!("ibus-daemon disconnected"));
    Ok(())
}

/// Serves `org.inktex.Frontend1` on the session bus. The frontend that
/// started last owns the name, as with fcitx5.
async fn export_frontend(
    ibus: &Connection,
    focus: frontend::SharedFocus,
) -> zbus::Result<Connection> {
    use zbus::fdo::RequestNameFlags;
    let session = zbus::connection::Builder::session()
        .serve_at(
            frontend::OBJECT_PATH,
            frontend::Frontend {
                focus,
                ibus: ibus.clone(),
            },
        )
        .build()
        .await?;
    session
        .request_name_with_flags(
            frontend::BUS_NAME,
            RequestNameFlags::REPLACE_EXISTING | RequestNameFlags::ALLOW_REPLACEMENT,
        )
        .await?;
    debug(format_args!(
        "serving {} on the session bus",
        frontend::BUS_NAME
    ));
    Ok(session)
}

async fn register(conn: &Connection, exec: String) -> Result<(), String> {
    conn.call_method(
        Some("org.freedesktop.IBus"),
        "/org/freedesktop/IBus",
        Some("org.freedesktop.IBus"),
        "RegisterComponent",
        &(wire::component(&component(exec)),),
    )
    .await
    .map(|_| ())
    .map_err(|e| format!("RegisterComponent failed: {e}"))
}

#[cfg(test)]
mod tests {
    /// The installed component XML and the runtime registration describe the
    /// same component and engine.
    #[test]
    fn component_xml_matches() {
        let xml = include_str!("../../../dist/ibus/inktex.xml.in");
        let c = super::component(String::new());
        let e = &c.engines[0];
        for (tag, value) in [
            ("name", c.name),
            ("description", c.description),
            ("author", c.author),
            ("license", c.license),
            ("homepage", c.homepage),
            ("name", e.name),
            ("longname", e.longname),
            ("description", e.description),
            ("language", e.language),
            ("layout", e.layout),
            ("symbol", e.symbol),
        ] {
            let element = format!("<{tag}>{value}</{tag}>");
            assert!(
                xml.contains(&element),
                "{element} missing from inktex.xml.in"
            );
        }
    }
}
