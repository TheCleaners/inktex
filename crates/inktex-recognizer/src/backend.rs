//! Recognition backends.

use std::time::Duration;

use inktex_core::render::GrayImage;

use crate::Error;

/// One recognition result.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub latex: String,
    /// Higher is better; comparable only within one backend and model.
    pub score: f64,
}

/// Where the time of a recognition went.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timings {
    pub preprocess: Duration,
    pub encode: Duration,
    pub decode: Duration,
    pub tokens: usize,
}

/// Recognizes one rendered region. Backends own their loaded model and are
/// used from one thread at a time.
pub trait Backend: Send {
    fn id(&self) -> &'static str;
    fn recognize(
        &mut self,
        image: &GrayImage,
        max_candidates: usize,
    ) -> Result<Vec<Candidate>, Error>;
    /// Where the model runs, for people reading `bench` output.
    fn placement(&self) -> String {
        "cpu".into()
    }
    /// Timings of the last `recognize`, when the backend records them.
    fn last_timings(&self) -> Option<Timings> {
        None
    }
}

/// Description of a backend for `ListBackends`.
#[derive(Clone, Debug, PartialEq)]
pub struct BackendInfo {
    pub id: &'static str,
    pub description: &'static str,
    pub available: bool,
}

/// The backends compiled into this build.
pub fn backends() -> Vec<BackendInfo> {
    vec![
        BackendInfo {
            id: "onnxruntime",
            description: "ONNX Runtime on the CPU",
            available: cfg!(feature = "onnxruntime"),
        },
        BackendInfo {
            id: "stub",
            description: "Deterministic test backend; recognizes nothing",
            available: true,
        },
    ]
}

/// A test-only setting from the environment, in milliseconds.
pub fn test_knob(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// A deterministic backend for tests: it reports the image's size and how
/// much of it is ink, as `\stub{W}{H}{INK}`, so tests can check that the
/// right region arrived. Asked for more than one candidate, it adds
/// `\stub{alternative}`, and for more than two a very wide one
/// (`\wide{x+x+…}`), for the pads' layout.
#[derive(Debug, Default)]
pub struct StubBackend;

impl Backend for StubBackend {
    fn id(&self) -> &'static str {
        "stub"
    }

    fn recognize(&mut self, image: &GrayImage, max: usize) -> Result<Vec<Candidate>, Error> {
        // Tests slow the stub down to keep a request in flight.
        if let Some(ms) = test_knob("INKTEX_TEST_STUB_DELAY_MS") {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        let ink = image.pixels.iter().filter(|&&p| p < 128).count();
        let mut found = vec![Candidate {
            latex: format!("\\stub{{{}}}{{{}}}{{{ink}}}", image.width, image.height),
            score: 1.0,
        }];
        if max > 1 {
            found.push(Candidate {
                latex: "\\stub{alternative}".into(),
                score: 0.5,
            });
        }
        if max > 2 {
            found.push(Candidate {
                latex: format!("\\wide{{{}x}}", "x+".repeat(80)),
                score: 0.25,
            });
        }
        Ok(found)
    }
}
