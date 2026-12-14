//! The D-Bus services the pad talks to.

use std::collections::HashMap;
use std::time::Duration;

use inktex_core::ink::{Recognized, STROKE_FORMAT_VERSION};
use inktex_core::session::RecognitionRequest;

/// How long a recognition may take before the pad gives up on it. A cold
/// start loads the model first.
pub const RECOGNIZE_TIMEOUT: Duration = Duration::from_secs(60);

#[zbus::proxy(
    interface = "org.inktex.Recognizer1",
    default_service = "org.inktex.Recognizer",
    default_path = "/org/inktex/Recognizer1"
)]
pub trait Recognizer {
    fn recognize(
        &self,
        strokes: Vec<Vec<(f64, f64, f64, f64)>>,
        options: HashMap<&str, zbus::Variant<'_>>,
    ) -> zbus::Result<Vec<(String, f64)>>;
}

#[zbus::proxy(
    interface = "org.inktex.Frontend1",
    default_service = "org.inktex.Frontend",
    default_path = "/org/inktex/Frontend1"
)]
pub trait Frontend {
    /// Commits `text` to the input context the user is typing into.
    fn commit(&self, text: &str) -> zbus::Result<()>;
    /// Pastes into it: sends it Control+V.
    fn paste(&self) -> zbus::Result<()>;
}

/// Sends one region to the recognizer.
pub async fn recognize(
    conn: &zbus::Connection,
    req: &RecognitionRequest,
) -> Result<Vec<Recognized>, String> {
    let proxy = RecognizerProxy::new(conn)
        .await
        .map_err(|e| e.to_string())?;
    let strokes = req
        .strokes
        .iter()
        .map(|s| {
            s.points
                .iter()
                .map(|p| (p.x, p.y, p.t_ms, p.pressure))
                .collect()
        })
        .collect();
    let mut options = HashMap::new();
    options.insert("format", zbus::Variant::from(STROKE_FORMAT_VERSION));
    let max = u32::try_from(req.max_candidates).unwrap_or(u32::MAX);
    options.insert("max_candidates", zbus::Variant::from(max));
    let call = proxy.recognize(strokes, options);
    let timeout = async {
        futures_timer(RECOGNIZE_TIMEOUT).await;
        Err::<Vec<(String, f64)>, _>(zbus::Error::Failure("the recognizer timed out".into()))
    };
    let answer = race(call, timeout).await.map_err(|e| match e {
        zbus::Error::MethodError(name, Some(msg), _) => format!("{msg} ({name})"),
        e => e.to_string(),
    })?;
    Ok(answer
        .into_iter()
        .map(|(latex, score)| Recognized { latex, score })
        .collect())
}

/// Commits through the active frontend.
pub async fn commit(conn: &zbus::Connection, text: &str) -> Result<(), String> {
    let proxy = FrontendProxy::new(conn).await.map_err(|e| e.to_string())?;
    proxy.commit(text).await.map_err(|e| e.to_string())
}

/// Pastes the clipboard into the input context the user is typing into.
pub async fn paste(conn: &zbus::Connection) -> Result<(), String> {
    let proxy = FrontendProxy::new(conn).await.map_err(|e| e.to_string())?;
    proxy.paste().await.map_err(|e| e.to_string())
}

/// Resolves after `d`, on GLib's main loop.
async fn futures_timer(d: Duration) {
    gtk4::glib::timeout_future(d).await;
}

/// The first of two futures to finish.
async fn race<T>(
    a: impl std::future::Future<Output = T>,
    b: impl std::future::Future<Output = T>,
) -> T {
    use std::pin::pin;
    use std::task::Poll;
    let mut a = pin!(a);
    let mut b = pin!(b);
    std::future::poll_fn(|cx| {
        if let Poll::Ready(v) = a.as_mut().poll(cx) {
            return Poll::Ready(v);
        }
        b.as_mut().poll(cx)
    })
    .await
}
