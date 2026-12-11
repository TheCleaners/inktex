//! `org.inktex.Recognizer1` on the session bus.
//!
//! Recognition runs on a worker thread that owns the loaded model, so the
//! D-Bus side never blocks. The model loads on the first request, keeping
//! D-Bus activation fast.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use inktex_config::Recognition;
use inktex_core::ink::{STROKE_FORMAT_VERSION, Stroke};
use zbus::{OwnedVariant, Variant, fdo, interface};

use crate::backend::{self, Candidate};
use crate::manifest::{self, Model};
use crate::{BackendChoice, Error, Recognizer, strokes};

pub const BUS_NAME: &str = "org.inktex.Recognizer";
pub const OBJECT_PATH: &str = "/org/inktex/Recognizer1";

/// What to load when the first request arrives.
#[derive(Clone, Debug)]
pub struct Config {
    pub backend: BackendChoice,
    /// A model id or directory; `None` picks the first model found.
    pub model: Option<String>,
    pub threads: usize,
}

struct Job {
    strokes: Vec<Stroke>,
    max_candidates: usize,
    reply: async_channel::Sender<Result<Vec<Candidate>, Error>>,
}

pub struct Service {
    jobs: mpsc::Sender<Job>,
    activity: Arc<Activity>,
}

/// Seconds since the epoch.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Tracks requests, so the service can exit when idle but never during a
/// request, however long it takes.
#[derive(Debug)]
pub struct Activity {
    last: AtomicU64,
    busy: AtomicUsize,
}

impl Activity {
    pub fn new(now: u64) -> Activity {
        Activity {
            last: AtomicU64::new(now),
            busy: AtomicUsize::new(0),
        }
    }

    /// Marks a request as running until the guard drops. Starting counts
    /// as activity too, for the drain after the name is released.
    pub fn begin(self: &Arc<Activity>) -> Busy {
        self.busy.fetch_add(1, Ordering::SeqCst);
        self.last.store(now_secs(), Ordering::SeqCst);
        Busy(self.clone())
    }

    /// Seconds without requests; 0 while one runs.
    pub fn idle_secs(&self, now: u64) -> u64 {
        if self.busy.load(Ordering::SeqCst) > 0 {
            0
        } else {
            now.saturating_sub(self.last.load(Ordering::SeqCst))
        }
    }
}

pub struct Busy(Arc<Activity>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.last.store(now_secs(), Ordering::SeqCst);
        self.0.busy.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Service {
    /// Starts the worker thread.
    pub fn new(config: Config) -> Service {
        let (jobs, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("inktex-recognize".into())
            .spawn(move || worker(config, rx))
            .expect("spawning the recognition thread");
        Service {
            jobs,
            activity: Arc::new(Activity::new(now_secs())),
        }
    }

    /// Request tracking, for idle exit.
    pub fn activity(&self) -> Arc<Activity> {
        self.activity.clone()
    }
}

fn worker(config: Config, jobs: mpsc::Receiver<Job>) {
    // The recognizer, loaded for the recognition settings it was loaded
    // with: the settings are read for each request (a small file), and a
    // change loads the recognizer again, so it applies at once.
    let mut loaded: Option<(Recognition, Result<Recognizer, Error>)> = None;
    for job in jobs {
        let wanted = crate::settings().recognition;
        if loaded.as_ref().is_none_or(|(had, _)| *had != wanted) {
            let r = load(&config, &wanted);
            match &r {
                Ok(r) => eprintln!(
                    "inktex-recognizer: loaded model {} ({}, {})",
                    if r.model_id().is_empty() {
                        "-"
                    } else {
                        r.model_id()
                    },
                    r.backend_id(),
                    r.placement()
                ),
                Err(e) => eprintln!("inktex-recognizer: {e}"),
            }
            loaded = Some((wanted, r));
        }
        let (_, r) = loaded.as_mut().expect("loaded above");
        let result = match r {
            Ok(r) => {
                let refs: Vec<&Stroke> = job.strokes.iter().collect();
                r.recognize_strokes(&refs, job.max_candidates)
            }
            Err(e) => Err(e.clone()),
        };
        let _ = job.reply.send_blocking(result);
    }
}

fn load(config: &Config, settings: &Recognition) -> Result<Recognizer, Error> {
    let model: Option<Model> = manifest::choose(
        config.model.as_deref(),
        settings.model.as_deref(),
        config.backend != BackendChoice::Stub,
    )?;
    Recognizer::load(config.backend, model.as_ref(), config.threads, settings.gpu)
}

fn option_u32(options: &HashMap<String, OwnedVariant>, key: &str) -> fdo::Result<Option<u32>> {
    match options.get(key).map(|v| &**v) {
        None => Ok(None),
        Some(Variant::U32(n)) => Ok(Some(*n)),
        Some(other) => Err(fdo::Error::InvalidArgs(format!(
            "option {key} must be a u32, not {}",
            other.value_signature()
        ))),
    }
}

#[interface(name = "org.inktex.Recognizer1")]
impl Service {
    /// Recognizes one region: strokes of (x, y, t_ms, pressure) points.
    /// Options: `format` (u32, the stroke format version), `max_candidates`
    /// (u32). Returns (LaTeX, score) pairs, best first.
    async fn recognize(
        &self,
        strokes: Vec<Vec<(f64, f64, f64, f64)>>,
        options: HashMap<String, OwnedVariant>,
    ) -> fdo::Result<Vec<(String, f64)>> {
        let _busy = self.activity.begin();
        if let Some(format) = option_u32(&options, "format")?
            && format != STROKE_FORMAT_VERSION
        {
            return Err(fdo::Error::InvalidArgs(format!(
                "stroke format {format} (this service reads {STROKE_FORMAT_VERSION})"
            )));
        }
        let max_candidates = option_u32(&options, "max_candidates")?.unwrap_or(5).max(1) as usize;
        let strokes =
            strokes::to_strokes(strokes).map_err(|e| fdo::Error::InvalidArgs(e.to_string()))?;
        let (reply, answer) = async_channel::bounded(1);
        self.jobs
            .send(Job {
                strokes,
                max_candidates,
                reply,
            })
            .map_err(|_| fdo::Error::Failed("recognition thread stopped".into()))?;
        let result = answer
            .recv()
            .await
            .map_err(|_| fdo::Error::Failed("recognition thread stopped".into()))?;
        result
            .map(|c| c.into_iter().map(|c| (c.latex, c.score)).collect())
            .map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    /// (id, description, available) for each backend in this build.
    fn list_backends(&self) -> Vec<(String, String, bool)> {
        backend::backends()
            .into_iter()
            .map(|b| (b.id.into(), b.description.into(), b.available))
            .collect()
    }

    /// (id, name, license, block kinds) for each installed model.
    fn list_models(&self) -> Vec<(String, String, String, Vec<String>)> {
        manifest::discover()
            .into_iter()
            .map(|m| {
                let m = m.manifest;
                (m.id, m.name, m.license, m.block_kinds)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_idle_during_a_request() {
        let a = Arc::new(Activity::new(100));
        assert_eq!(a.idle_secs(130), 30);
        let busy = a.begin();
        let nested = a.begin();
        assert_eq!(a.idle_secs(10_000), 0);
        drop(busy);
        assert_eq!(a.idle_secs(10_000), 0);
        drop(nested);
        // The request just ended: idle time restarts from now.
        assert!(a.idle_secs(now_secs()) <= 1);
    }
}
