//! Finding ibus-daemon's private bus, as `ibus_get_address()` does.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// The daemon's D-Bus address, from (in order) `$IBUS_ADDRESS`, the file
/// named by `$IBUS_ADDRESS_FILE`, or the per-display address file under
/// `$XDG_CONFIG_HOME/ibus/bus/`.
pub fn ibus_address() -> Result<String, String> {
    if let Some(addr) = env::var("IBUS_ADDRESS").ok().filter(|a| !a.is_empty()) {
        return Ok(addr);
    }
    let file = match env::var_os("IBUS_ADDRESS_FILE") {
        Some(f) if !f.is_empty() => PathBuf::from(f),
        _ => socket_file()?,
    };
    let text = fs::read_to_string(&file)
        .map_err(|e| format!("cannot read IBus address file {}: {e}", file.display()))?;
    parse_address_file(&text).ok_or_else(|| format!("no IBUS_ADDRESS in {}", file.display()))
}

/// `IBUS_ADDRESS=` from an address file; `#` lines are comments.
pub fn parse_address_file(text: &str) -> Option<String> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| l.strip_prefix("IBUS_ADDRESS="))
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty())
}

fn socket_file() -> Result<PathBuf, String> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| Path::new(&h).join(".config")))
        .ok_or("neither XDG_CONFIG_HOME nor HOME is set")?;
    let machine_id = ["/var/lib/dbus/machine-id", "/etc/machine-id"]
        .iter()
        .find_map(|p| fs::read_to_string(p).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or("no machine id")?;
    let (host, display) = display_parts(
        env::var("WAYLAND_DISPLAY").ok().as_deref(),
        env::var("DISPLAY").ok().as_deref(),
    );
    Ok(config
        .join("ibus/bus")
        .join(format!("{machine_id}-{host}-{display}")))
}

/// The host and display parts of the address file name.
fn display_parts(wayland: Option<&str>, x11: Option<&str>) -> (String, String) {
    if let Some(w) = wayland.filter(|w| !w.is_empty()) {
        return ("unix".into(), w.into());
    }
    let x = x11.filter(|x| !x.is_empty()).unwrap_or(":0");
    let (host, rest) = x.split_once(':').unwrap_or((x, ""));
    let display = rest.split('.').next().unwrap_or("");
    let host = if host.is_empty() { "unix" } else { host };
    (host.into(), display.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_file() {
        let text = "# This file is created by ibus-daemon\n\
                    IBUS_ADDRESS=unix:path=/tmp/x,guid=abc\nIBUS_DAEMON_PID=42\n";
        assert_eq!(
            parse_address_file(text).as_deref(),
            Some("unix:path=/tmp/x,guid=abc")
        );
        assert_eq!(parse_address_file("#IBUS_ADDRESS=x\n"), None);
    }

    #[test]
    fn display_names() {
        let p = |w, x| display_parts(w, x);
        assert_eq!(
            p(Some("wayland-0"), Some(":0")),
            ("unix".into(), "wayland-0".into())
        );
        assert_eq!(p(None, Some(":1.0")), ("unix".into(), "1".into()));
        assert_eq!(p(None, Some("host:2")), ("host".into(), "2".into()));
        assert_eq!(p(Some(""), None), ("unix".into(), "0".into()));
    }
}
