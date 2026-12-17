//! Pen capture (the `pen_capture` setting): while the pad is open it reads
//! the pens of a drawing tablet itself and takes them from the desktop
//! (an exclusive grab, `EVIOCGRAB`), so the whole tablet maps onto the
//! canvas. Other devices, the mouse among them, are left alone. The grab
//! ends when the devices are closed: when the pad closes, or the moment
//! its process ends, however it ends.
//!
//! The devices are chosen from what sysfs says of them, which needs no
//! permission; opening them needs read access to `/dev/input/event*`.
//! Which devices, the events' meaning and the mapping are the core's
//! (`inktex_core::tablet`).
//!
//! For tests, `INKTEX_TEST_PEN` names a pipe to read instead: a first line
//! `axes <x max> <y max> <units per mm> <pressure max>`, then one event a
//! line, `<type> <code> <value> <ms>`.

use std::cell::{Cell, RefCell};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use gtk4::glib;
use inktex_core::tablet::{self, Axis, CaptureState, Opened, PenAxes, PenEvent, PenReader};

/// What the pad does with each pen event: the event, and the axes of the
/// device it came from.
type Handler = Rc<dyn Fn(PenEvent, &PenAxes)>;

/// How often a pen not captured is tried again: a tablet plugged in, or
/// access given, while the pad is open.
const RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// Pen capture while the pad is open. Dropping it releases the pens.
pub struct Capture {
    inner: Rc<RefCell<Inner>>,
    retry: Option<glib::SourceId>,
}

struct Inner {
    watches: Vec<Watch>,
    state: Option<CaptureState>,
    tablet: String,
    /// The test's pipe (`INKTEX_TEST_PEN`) in place of the tablet: opened
    /// once, and gone when the test closes it.
    test_pipe: Option<PathBuf>,
    handler: Handler,
    on_state: Rc<dyn Fn(CaptureState)>,
}

/// A device being read, until it is gone (unplugged, or the pipe closed):
/// its watch has then ended and must not be removed again.
struct Watch {
    source: glib::SourceId,
    ended: Rc<Cell<bool>>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(retry) = self.retry.take() {
            retry.remove();
        }
        for watch in self.inner.borrow_mut().watches.drain(..) {
            if !watch.ended.get() {
                watch.source.remove();
            }
        }
        debug!("pen released");
    }
}

/// Watches `fd`, calling `read` when it has events until `read` says the
/// device is gone.
fn watch(fd: std::os::fd::RawFd, mut read: impl FnMut() -> glib::ControlFlow + 'static) -> Watch {
    let ended = Rc::new(Cell::new(false));
    let flag = ended.clone();
    let source = glib_unix::unix_fd_add_local(
        fd,
        glib::IOCondition::IN | glib::IOCondition::ERR | glib::IOCondition::HUP,
        move |_, _| {
            let flow = read();
            if flow == glib::ControlFlow::Break {
                flag.set(true);
            }
            flow
        },
    );
    Watch { source, ended }
}

/// Captures the pens the settings choose, if capture is on: each event
/// goes to `handler`, and `on_state` hears where capture is, at once and
/// at each change (the pad shows its notice). A pen it cannot take stays
/// the desktop's; it is tried again while the pad is open. `None` when
/// capture is off.
pub fn start(
    handler: impl Fn(PenEvent, &PenAxes) + 'static,
    on_state: impl Fn(CaptureState) + 'static,
) -> Option<Capture> {
    let settings = crate::settings().pad;
    if !settings.pen_capture {
        return None;
    }
    let inner = Rc::new(RefCell::new(Inner {
        watches: Vec::new(),
        state: None,
        tablet: settings.pen_tablet,
        test_pipe: std::env::var_os("INKTEX_TEST_PEN").map(PathBuf::from),
        handler: Rc::new(handler),
        on_state: Rc::new(on_state),
    }));
    let pipe = inner.borrow().test_pipe.clone();
    match pipe {
        Some(pipe) => {
            let handler = inner.borrow().handler.clone();
            let opened = match watch_pipe(&pipe, handler) {
                Ok(w) => {
                    inner.borrow_mut().watches.push(w);
                    Opened::Captured
                }
                Err(o) => o,
            };
            report(&inner, &[opened]);
        }
        None => attempt(&inner),
    }
    let weak = Rc::downgrade(&inner);
    let retry = glib::timeout_add_local(RETRY, move || match weak.upgrade() {
        Some(inner) => {
            attempt(&inner);
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    Some(Capture {
        inner,
        retry: Some(retry),
    })
}

/// Takes the chosen pens unless one is still held.
fn attempt(inner: &Rc<RefCell<Inner>>) {
    let opened = {
        let mut i = inner.borrow_mut();
        i.watches.retain(|w| !w.ended.get());
        if !i.watches.is_empty() {
            return;
        }
        if i.test_pipe.is_some() {
            Vec::new()
        } else {
            let handler = i.handler.clone();
            let mut opened = Vec::new();
            for path in chosen(&i.tablet) {
                match watch_device(&path, handler.clone()) {
                    Ok(w) => {
                        i.watches.push(w);
                        opened.push(Opened::Captured);
                    }
                    Err(o) => opened.push(o),
                }
            }
            opened
        }
    };
    report(inner, &opened);
}

/// Tells `on_state` of a change of state.
fn report(inner: &Rc<RefCell<Inner>>, opened: &[Opened]) {
    let (state, on_state) = {
        let mut i = inner.borrow_mut();
        let state = CaptureState::after(opened, i.state);
        if i.state == Some(state) {
            return;
        }
        i.state = Some(state);
        (state, i.on_state.clone())
    };
    debug!("pen capture: {}", state.name());
    on_state(state);
}

/// The device files of the pens to capture.
fn chosen(tablet_id: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .filter(|e| {
            let dir = e.path().join("device");
            let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
            let device = tablet::Device::from_sysfs(
                &read("name"),
                &read("id/vendor"),
                &read("id/product"),
                &read("capabilities/abs"),
                &read("capabilities/key"),
                &read("properties"),
            );
            tablet::capturable(&device, tablet_id)
        })
        .map(|e| Path::new("/dev/input").join(e.file_name()))
        .collect();
    paths.sort();
    paths
}

/// Why a device could not be opened or taken.
fn why(e: &std::io::Error) -> Opened {
    match e.raw_os_error() {
        // Permissions, a security module (SELinux, AppArmor), or a sandbox
        // without the device: all refuse the same way.
        Some(libc::EACCES | libc::EPERM) => Opened::NoAccess,
        Some(libc::EBUSY) => Opened::Busy,
        _ => Opened::Failed,
    }
}

/// Opens and grabs one pen device, and reads it.
fn watch_device(path: &Path, handler: Handler) -> Result<Watch, Opened> {
    let mut device = match evdev::Device::open(path) {
        Ok(d) => d,
        Err(e) => {
            debug!("cannot open {}: {e}", path.display());
            return Err(why(&e));
        }
    };
    let name = device.name().unwrap_or("?").to_owned();
    let axis = |info: Option<evdev::AbsInfo>| {
        info.map(|i| Axis {
            min: i.minimum(),
            max: i.maximum(),
            resolution: i.resolution(),
        })
    };
    let absinfo: Vec<(evdev::AbsoluteAxisCode, evdev::AbsInfo)> = device
        .get_absinfo()
        .map(|i| i.collect())
        .unwrap_or_default();
    let find = |code: evdev::AbsoluteAxisCode| {
        axis(absinfo.iter().find(|(c, _)| *c == code).map(|&(_, i)| i))
    };
    let (Some(x), Some(y)) = (
        find(evdev::AbsoluteAxisCode::ABS_X),
        find(evdev::AbsoluteAxisCode::ABS_Y),
    ) else {
        debug!("{name}: no x and y");
        return Err(Opened::Failed);
    };
    let axes = PenAxes {
        x,
        y,
        pressure: find(evdev::AbsoluteAxisCode::ABS_PRESSURE),
    };
    if let Err(e) = device.grab() {
        debug!("cannot capture {name}: {e}");
        return Err(why(&e));
    }
    if let Err(e) = device.set_nonblocking(true) {
        debug!("{name}: {e}");
        return Err(Opened::Failed);
    }
    debug!("pen captured: {name} ({})", path.display());
    let fd = device.as_raw_fd();
    let mut reader = PenReader::new(axes);
    let start = SystemTime::now();
    Ok(watch(fd, move || {
        let events = match device.fetch_events() {
            Ok(events) => events,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                return glib::ControlFlow::Continue;
            }
            Err(e) => {
                // Unplugged: the pen is gone.
                debug!("{name}: {e}");
                return glib::ControlFlow::Break;
            }
        };
        reader.set_threshold(press_threshold());
        for ev in events {
            let t_ms = ev
                .timestamp()
                .duration_since(start)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
            if let Some(pen) = reader.feed(ev.event_type().0, ev.code(), ev.value(), t_ms) {
                handler(pen, &axes);
            }
        }
        glib::ControlFlow::Continue
    }))
}

/// How hard the pen presses before it draws (the `press_threshold`
/// setting, read again when it changes), as 0..1 of its range.
fn press_threshold() -> f64 {
    f64::from(crate::settings().pad.press_threshold) / 100.0
}

/// The test stand-in: events from a pipe, in text.
fn watch_pipe(path: &Path, handler: Handler) -> Result<Watch, Opened> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| {
            debug!("cannot open {}: {e}", path.display());
            why(&e)
        })?;
    debug!("pen captured: test pen ({})", path.display());
    let fd = file.as_raw_fd();
    let state = RefCell::new((file, String::new(), None::<(PenAxes, PenReader)>));
    Ok(watch(fd, move || {
        let (file, buffer, pen) = &mut *state.borrow_mut();
        let mut chunk = [0u8; 4096];
        match file.read(&mut chunk) {
            Ok(0) => return glib::ControlFlow::Break,
            Ok(n) => buffer.push_str(&String::from_utf8_lossy(&chunk[..n])),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                return glib::ControlFlow::Continue;
            }
            Err(_) => return glib::ControlFlow::Break,
        }
        while let Some(end) = buffer.find('\n') {
            let line: String = buffer.drain(..=end).collect();
            let words: Vec<&str> = line.split_whitespace().collect();
            let num = |i: usize| words.get(i).and_then(|w| w.parse::<f64>().ok());
            match (words.first(), pen.as_mut()) {
                (Some(&"axes"), _) => {
                    let (Some(x), Some(y), Some(res), Some(p)) = (num(1), num(2), num(3), num(4))
                    else {
                        continue;
                    };
                    let axis = |max: f64, resolution: f64| Axis {
                        min: 0,
                        max: max as i32,
                        resolution: resolution as i32,
                    };
                    let axes = PenAxes {
                        x: axis(x, res),
                        y: axis(y, res),
                        pressure: Some(axis(p, 0.0)),
                    };
                    *pen = Some((axes, PenReader::new(axes)));
                }
                (_, Some((axes, reader))) => {
                    let (Some(kind), Some(code), Some(value), Some(t)) =
                        (num(0), num(1), num(2), num(3))
                    else {
                        continue;
                    };
                    reader.set_threshold(press_threshold());
                    if let Some(ev) = reader.feed(kind as u16, code as u16, value as i32, t) {
                        handler(ev, axes);
                    }
                }
                _ => {}
            }
        }
        glib::ControlFlow::Continue
    }))
}
