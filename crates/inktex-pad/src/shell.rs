//! The pad on GNOME. GNOME has no layer-shell, so the InkTeX Shell extension
//! draws the pad inside gnome-shell, where it never takes the keyboard from
//! the application. The extension only draws: this program, started as
//! `inktex-pad --shell` by D-Bus activation, holds the ink behind
//! `org.inktex.Ink1` and does everything else, as the window does.

use gtk4::glib;
use inktex_core::ink::Point;
use inktex_core::placement::Placement;
use zbus::message::Type;
use zbus::{Connection, Message};

use crate::ink::{self, SharedInk};

pub const BUS_NAME: &str = "org.inktex.Ink";
pub const OBJECT_PATH: &str = "/org/inktex/Ink1";
pub const INTERFACE: &str = "org.inktex.Ink1";

/// What the extension serves, to show and hide its pad.
const EXTENSION_NAME: &str = "org.inktex.Shell";
const EXTENSION_PATH: &str = "/org/inktex/Shell1";
const EXTENSION_INTERFACE: &str = "org.inktex.Shell1";

/// Asks the Shell extension to show its pad. False when it is not running
/// (not GNOME, or the extension is off): the caller opens a window.
pub fn show() -> bool {
    let shown = zbus::block_on(async {
        let conn = Connection::session().await?;
        conn.call_method(
            Some(EXTENSION_NAME),
            EXTENSION_PATH,
            Some(EXTENSION_INTERFACE),
            "Show",
            &(),
        )
        .await
        .map(|_| ())
    });
    match shown {
        Ok(()) => {
            debug!("shown by the Shell extension");
            true
        }
        Err(e) => {
            debug!("no Shell extension ({e}): opening a window");
            false
        }
    }
}

/// Tells the ink service that the pad was opened for one formula (it
/// starts the service if needed).
pub fn once() -> bool {
    let told = zbus::block_on(async {
        let conn = Connection::session().await?;
        conn.call_method(Some(BUS_NAME), OBJECT_PATH, Some(INTERFACE), "Once", &())
            .await
            .map(|_| ())
    });
    if let Err(e) = &told {
        eprintln!("inktex-pad: cannot open the pad for one formula: {e}");
    }
    told.is_ok()
}

/// Serves `org.inktex.Ink1` until `Close`, or until the bus goes.
pub fn serve() -> glib::ExitCode {
    let main_loop = glib::MainLoop::new(None, false);
    let failed = std::rc::Rc::new(std::cell::Cell::new(false));
    {
        let (main_loop, failed) = (main_loop.clone(), failed.clone());
        glib::MainContext::default().spawn_local(async move {
            if let Err(e) = run().await {
                eprintln!("inktex-pad: {e}");
                failed.set(true);
            }
            main_loop.quit();
        });
    }
    main_loop.run();
    if failed.get() {
        glib::ExitCode::FAILURE
    } else {
        glib::ExitCode::SUCCESS
    }
}

async fn run() -> Result<(), String> {
    let conn = Connection::session()
        .await
        .map_err(|e| format!("no session bus: {e}"))?;
    let ink = ink::new(Some(conn.clone()));
    {
        let conn = conn.clone();
        let weak = std::rc::Rc::downgrade(&ink);
        ink::set_listener(&ink, move || {
            let Some(ink) = weak.upgrade() else { return };
            let state = ink::state(&ink);
            debug!("status {} candidates {:?}", state.0, state.2);
            let undo_key = ink::undo_key(&ink).unwrap_or_default();
            let keys = shell_keys(&ink);
            let conn = conn.clone();
            glib::MainContext::default().spawn_local(async move {
                let sent = conn
                    .emit_signal(None::<()>, OBJECT_PATH, INTERFACE, "Changed", &state)
                    .await;
                let sent = match sent {
                    Ok(()) => {
                        conn.emit_signal(None::<()>, OBJECT_PATH, INTERFACE, "UndoKey", &undo_key)
                            .await
                    }
                    e => e,
                };
                let sent = match sent {
                    Ok(()) => {
                        conn.emit_signal(None::<()>, OBJECT_PATH, INTERFACE, "Keys", &keys)
                            .await
                    }
                    e => e,
                };
                if let Err(e) = sent {
                    debug!("cannot send Changed: {e}");
                }
            });
        });
    }
    // The pen, when captured (the pen_capture setting): kept until the
    // service ends, which releases it.
    let _capture = capture_pen(&conn, &ink);
    // Calls are read before the name is owned, so none is missed.
    let mut calls = zbus::MessageStream::from(&conn);
    conn.request_name(BUS_NAME)
        .await
        .map_err(|e| format!("cannot own {BUS_NAME}: {e}"))?;
    debug!("ready shell");
    while let Some(msg) = next(&mut calls).await {
        let Ok(msg) = msg else { continue };
        if msg.message_type() != Type::MethodCall {
            continue;
        }
        if dispatch(&conn, &ink, msg).await == Flow::Close {
            debug!("closed");
            break;
        }
    }
    Ok(())
}

/// The keys the extension holds, with their actions' names (`Ink1.Keys`).
/// The extension holds none while correcting a candidate.
fn shell_keys(ink: &SharedInk) -> Vec<(String, String)> {
    ink::keys(ink, false)
        .into_iter()
        .map(|(key, action)| (key, action.name()))
        .collect()
}

thread_local! {
    /// The canvas size the extension was last given (`Place`, `Adjust`,
    /// `Remember`): the captured pen maps the tablet onto it.
    static CANVAS: std::cell::Cell<(i32, i32)> =
        const { std::cell::Cell::new(inktex_core::placement::DEFAULT_CANVAS) };
}

thread_local! {
    /// Why the pen is not captured (`CaptureState::notice`), or empty.
    static PEN_NOTICE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

fn set_canvas(p: &Placement) {
    CANVAS.with(|c| c.set((p.canvas_width, p.canvas_height)));
}

/// Captures the pen, if the settings say to. Strokes go into the ink as
/// the extension's do; the extension draws the pen live from `Pen`
/// signals: (kind, (x, y), eraser) with kind `hover`, `down`, `move`,
/// `up` or `leave`, in canvas coordinates, and whether the stroke erases.
fn capture_pen(conn: &Connection, ink: &SharedInk) -> Option<crate::pen::Capture> {
    use inktex_core::tablet::{Mapping, PenEvent};
    // The stroke being drawn, and whether it erases (as `eraser()` says).
    type Stroke = (Vec<Point>, Option<bool>);
    let stroke: std::rc::Rc<std::cell::RefCell<Option<Stroke>>> = Default::default();
    let conn_notice = conn.clone();
    let conn = conn.clone();
    let weak = std::rc::Rc::downgrade(ink);
    let on_event = move |event, axes: &inktex_core::tablet::PenAxes| {
        let Some(ink) = weak.upgrade() else { return };
        let (w, h) = CANVAS.with(|c| c.get());
        let mapping = Mapping::new(axes, (f64::from(w), f64::from(h)));
        let mut current = stroke.borrow_mut();
        let looks_erasing = |eraser: Option<bool>| {
            eraser == Some(true) || (eraser.is_some() && crate::settings().pad.button_erases)
        };
        let signal = match event {
            PenEvent::Hover { x, y } if mapping.on_canvas(x, y) => {
                Some(("hover", mapping.canvas_point(x, y), false))
            }
            PenEvent::Hover { .. } | PenEvent::Leave => Some(("leave", (0.0, 0.0), false)),
            PenEvent::Down {
                x,
                y,
                pressure,
                t_ms,
                eraser,
            } => {
                let (x, y) = mapping.canvas_point(x, y);
                debug!("pen down {x:.0} {y:.0}");
                ink::pen_down(&ink);
                *current = Some((
                    vec![Point {
                        x,
                        y,
                        t_ms,
                        pressure,
                    }],
                    eraser,
                ));
                Some(("down", (x, y), looks_erasing(eraser)))
            }
            PenEvent::Move {
                x,
                y,
                pressure,
                t_ms,
            } => current.as_mut().map(|(points, eraser)| {
                let (x, y) = mapping.canvas_point(x, y);
                points.push(Point {
                    x,
                    y,
                    t_ms,
                    pressure,
                });
                ("move", (x, y), looks_erasing(*eraser))
            }),
            PenEvent::Up => current.take().map(|(points, eraser)| {
                let last = points.last().map_or((0.0, 0.0), |p| (p.x, p.y));
                debug!("pen up {:.0} {:.0}", last.0, last.1);
                match eraser {
                    Some(end) => ink::eraser_stroke(&ink, points, end),
                    None => ink::add_stroke(&ink, points),
                }
                ("up", last, false)
            }),
        };
        if let Some((kind, at, erasing)) = signal {
            let conn = conn.clone();
            glib::MainContext::default().spawn_local(async move {
                let _ = conn
                    .emit_signal(
                        None::<()>,
                        OBJECT_PATH,
                        INTERFACE,
                        "Pen",
                        &(kind, at, erasing),
                    )
                    .await;
            });
        }
    };
    let conn = conn_notice;
    let on_state = move |state: inktex_core::tablet::CaptureState| {
        let notice = state.notice().unwrap_or_default();
        PEN_NOTICE.with(|n| n.set(notice));
        let conn = conn.clone();
        glib::MainContext::default().spawn_local(async move {
            let _ = conn
                .emit_signal(None::<()>, OBJECT_PATH, INTERFACE, "PenNotice", &(notice,))
                .await;
        });
    };
    crate::pen::start(on_event, on_state)
}

#[derive(PartialEq, Eq)]
enum Flow {
    Continue,
    Close,
}

type StrokePoints = Vec<(f64, f64, f64, f64)>;

fn to_points(points: StrokePoints) -> Vec<Point> {
    points
        .into_iter()
        .map(|(x, y, t, pressure)| {
            let mut p = Point::new(x, y, t);
            p.pressure = pressure;
            p
        })
        .collect()
}
/// `Adjust`'s arguments: "move" or "resize", the placement the drag
/// started from, the drag so far, the area and the chrome.
type Adjust = (
    String,
    (i32, i32, i32, i32),
    (i32, i32),
    (i32, i32),
    (i32, i32),
);

async fn dispatch(conn: &Connection, ink: &SharedInk, msg: Message) -> Flow {
    let header = msg.header();
    let ours = header.path().is_some_and(|p| p.as_str() == OBJECT_PATH)
        && header.interface().is_none_or(|i| i.as_str() == INTERFACE);
    let member = header.member().map(|m| m.to_string()).unwrap_or_default();
    if !ours {
        // Peer pings and the like: the bus sends them to everyone.
        if header
            .interface()
            .is_some_and(|i| i == "org.freedesktop.DBus.Peer")
            && member == "Ping"
        {
            let _ = reply(conn, &header, &()).await;
        } else {
            let _ = conn
                .reply_error(
                    &header,
                    "org.freedesktop.DBus.Error.UnknownObject",
                    &format!("no {member} here"),
                )
                .await;
        }
        return Flow::Continue;
    }
    let body = msg.body();
    let answered = match member.as_str() {
        "AddStroke" => match body.deserialize::<StrokePoints>() {
            Ok(points) => {
                ink::add_stroke(ink, to_points(points));
                reply(conn, &header, &()).await
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "EraseStroke" => match body.deserialize::<(StrokePoints, bool)>() {
            Ok((points, eraser_end)) => {
                ink::eraser_stroke(ink, to_points(points), eraser_end);
                reply(conn, &header, &()).await
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "Undo" => {
            ink::undo(ink);
            reply(conn, &header, &()).await
        }
        "Clear" => {
            ink::clear(ink);
            reply(conn, &header, &()).await
        }
        "GetState" => reply(conn, &header, &ink::state(ink)).await,
        "Preview" => match body.deserialize::<Vec<String>>() {
            Ok(candidates) => {
                let shown: Vec<String> = candidates
                    .iter()
                    .map(|latex| inktex_core::preview::preview(latex))
                    .collect();
                reply(conn, &header, &shown).await
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        // Pick: Choose, and whether the pad closes now.
        "Choose" | "Pick" | "PickCorrected" => match if member == "PickCorrected" {
            body.deserialize::<(u32, String)>()
                .map(|(i, t)| (i, Some(t)))
        } else {
            body.deserialize::<u32>().map(|i| (i, None))
        } {
            // The commit takes a round trip to the frontend: answer when
            // it is done, without holding up other calls.
            Ok((index, corrected)) => {
                let (conn, ink, msg) = (conn.clone(), ink.clone(), msg.clone());
                let pick = member != "Choose";
                glib::MainContext::default().spawn_local(async move {
                    let chosen = ink::choose(&ink, index as usize, corrected.as_deref()).await;
                    let (text, sent) = match chosen {
                        Some((text, sent)) => (text, sent.is_ok()),
                        None => (String::new(), false),
                    };
                    let header = msg.header();
                    let _ = if pick {
                        let closes = !text.is_empty() && ink::closes_after_insert(&ink);
                        reply(&conn, &header, &(text, sent, closes)).await
                    } else {
                        reply(&conn, &header, &(text, sent)).await
                    };
                });
                Ok(())
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        // A candidate as an image: drawn here, put on the clipboard (and
        // pasted, if `paste`) by the extension, which owns the clipboard.
        "PickImage" => match body.deserialize::<(u32, bool)>() {
            Ok((index, copy_only)) => {
                let (conn, ink, msg) = (conn.clone(), ink.clone(), msg.clone());
                glib::MainContext::default().spawn_local(async move {
                    let drawn = ink::image(&ink, index as usize).await;
                    let header = msg.header();
                    let empty = Vec::new();
                    let answer = match &drawn {
                        Some((latex, Ok(image))) => {
                            let paste = !copy_only && crate::settings().images.paste;
                            let closes = ink::closes_after_insert(&ink);
                            (
                                latex.as_str(),
                                &image.png,
                                image.svg.as_ref().unwrap_or(&empty),
                                paste,
                                closes,
                                String::new(),
                            )
                        }
                        Some((latex, Err(e))) => {
                            (latex.as_str(), &empty, &empty, false, false, e.clone())
                        }
                        None => (
                            "",
                            &empty,
                            &empty,
                            false,
                            false,
                            "no such candidate".to_owned(),
                        ),
                    };
                    let _ = reply(&conn, &header, &answer).await;
                });
                Ok(())
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "GetImages" => reply(conn, &header, &ink::images_available()).await,
        // Placement: the extension measures, the rules are here.
        "Place" => match body.deserialize::<((i32, i32), (i32, i32))>() {
            Ok((area, chrome)) => {
                let p = crate::placement::load(area, chrome);
                set_canvas(&p);
                reply(
                    conn,
                    &header,
                    &(p.left, p.top, p.canvas_width, p.canvas_height),
                )
                .await
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "Adjust" => match body.deserialize::<Adjust>() {
            Ok((kind, (left, top, canvas_width, canvas_height), (dx, dy), area, chrome)) => {
                let from = Placement {
                    left,
                    top,
                    canvas_width,
                    canvas_height,
                };
                let p = match kind.as_str() {
                    "move" => Some(from.moved(dx, dy, area, chrome)),
                    "resize" => Some(from.resized(dx, dy, area, chrome)),
                    _ => None,
                };
                match p {
                    Some(p) => {
                        set_canvas(&p);
                        reply(
                            conn,
                            &header,
                            &(p.left, p.top, p.canvas_width, p.canvas_height),
                        )
                        .await
                    }
                    None => invalid(conn, &header, format!("no adjustment {kind:?}")).await,
                }
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "Remember" => match body.deserialize::<(i32, i32, i32, i32)>() {
            Ok((left, top, canvas_width, canvas_height)) => {
                let p = Placement {
                    left,
                    top,
                    canvas_width,
                    canvas_height,
                };
                set_canvas(&p);
                crate::placement::save(p);
                reply(conn, &header, &()).await
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "Once" => {
            ink::set_once(ink);
            reply(conn, &header, &()).await
        }
        "GetButtonErases" => reply(conn, &header, &crate::settings().pad.button_erases).await,
        "GetUndoKey" => reply(conn, &header, &ink::undo_key(ink).unwrap_or_default()).await,
        "GetKeys" => reply(conn, &header, &shell_keys(ink)).await,
        "GetTooltips" => reply(conn, &header, &ink::tooltips()).await,
        "GetPinned" => reply(conn, &header, &crate::placement::pinned()).await,
        "GetPenNotice" => reply(conn, &header, &PEN_NOTICE.with(|n| n.get())).await,
        "SetCanvas" => match body.deserialize::<(i32, i32)>() {
            Ok((canvas_width, canvas_height)) => {
                CANVAS.with(|c| c.set((canvas_width, canvas_height)));
                reply(conn, &header, &()).await
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "GetLarge" => reply(conn, &header, &crate::placement::large()).await,
        "SetLarge" => match body.deserialize::<bool>() {
            Ok(large) => {
                crate::placement::set_large(large);
                reply(conn, &header, &()).await
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "SetPinned" => match body.deserialize::<bool>() {
            Ok(pinned) => {
                crate::placement::set_pinned(pinned);
                // Escape is held or not with the pin.
                ink::changed(ink);
                reply(conn, &header, &()).await
            }
            Err(e) => invalid(conn, &header, e).await,
        },
        "Close" => {
            let _ = reply(conn, &header, &()).await;
            return Flow::Close;
        }
        _ => {
            conn.reply_error(
                &header,
                "org.freedesktop.DBus.Error.UnknownMethod",
                &format!("no method {member}"),
            )
            .await
        }
    };
    if let Err(e) = answered {
        debug!("cannot reply to {member}: {e}");
    }
    Flow::Continue
}

/// Answers a call, unless the caller asked for no answer: the bus would
/// reject it.
async fn reply(
    conn: &Connection,
    header: &zbus::message::Header<'_>,
    body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
) -> zbus::Result<()> {
    if wants_reply(header) {
        conn.reply(header, body).await
    } else {
        Ok(())
    }
}

fn wants_reply(header: &zbus::message::Header<'_>) -> bool {
    !header
        .primary()
        .flags()
        .contains(zbus::message::Flags::NO_REPLY_EXPECTED)
}

async fn invalid(
    conn: &Connection,
    header: &zbus::message::Header<'_>,
    e: impl std::fmt::Display,
) -> zbus::Result<()> {
    if !wants_reply(header) {
        return Ok(());
    }
    conn.reply_error(
        header,
        "org.freedesktop.DBus.Error.InvalidArgs",
        &e.to_string(),
    )
    .await
}

async fn next(stream: &mut zbus::MessageStream) -> Option<zbus::Result<Message>> {
    std::future::poll_fn(|cx| futures_core::Stream::poll_next(std::pin::Pin::new(&mut *stream), cx))
        .await
}
