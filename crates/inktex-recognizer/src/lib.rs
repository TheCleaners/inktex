//! The InkTeX recognizer: one rendered ink region in, LaTeX candidates out.
//!
//! Layout analysis and assembly happen in inktex-core; the recognizer only
//! ever sees single regions (see `doc/design/structured-input.md`).

pub mod backend;
pub mod beam;
pub mod detok;
pub mod draft;
pub mod eval;
pub mod manifest;
#[cfg(feature = "onnxruntime")]
pub mod onnx;
pub mod preprocess;
pub mod service;
pub mod strokes;

use std::fmt;

use backend::{Backend, Candidate, StubBackend};
use inktex_core::ink::Stroke;
use inktex_core::render::{self, GrayImage, RenderOptions};
use manifest::Model;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub fn new(msg: impl Into<String>) -> Error {
        Error(msg.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Normalizes a model's raw output: whitespace trimmed, and display-math
/// delimiters the model may add (`\[…\]`, `$$…$$`, `$…$`) removed, since
/// the commit form decides how a formula is wrapped.
pub fn postprocess(raw: &str) -> String {
    let mut s = raw.trim();
    for (open, close) in [("\\[", "\\]"), ("$$", "$$"), ("$", "$")] {
        if let Some(inner) = s.strip_prefix(open).and_then(|r| r.strip_suffix(close)) {
            s = inner.trim();
            break;
        }
    }
    s.to_owned()
}

/// Which backend to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendChoice {
    /// The best backend available for the model.
    Auto,
    OnnxRuntime,
    Stub,
}

impl BackendChoice {
    pub fn parse(s: &str) -> Result<BackendChoice, Error> {
        match s {
            "auto" => Ok(BackendChoice::Auto),
            "onnxruntime" => Ok(BackendChoice::OnnxRuntime),
            "stub" => Ok(BackendChoice::Stub),
            _ => Err(Error::new(format!(
                "unknown backend {s:?} (auto, onnxruntime, stub)"
            ))),
        }
    }
}

/// A loaded backend plus the rendering its model expects.
pub struct Recognizer {
    backend: Box<dyn Backend>,
    render: RenderOptions,
    model_id: String,
}

impl Recognizer {
    /// Loads `model` (required except for the stub backend) on `choice`;
    /// `gpu`: whether the GPU may be used.
    pub fn load(
        choice: BackendChoice,
        model: Option<&Model>,
        threads: usize,
        gpu: bool,
    ) -> Result<Recognizer, Error> {
        let render = model
            .map(|m| m.manifest.render_options())
            .unwrap_or_default();
        let model_id = model.map(|m| m.manifest.id.clone()).unwrap_or_default();
        let backend: Box<dyn Backend> = match choice {
            BackendChoice::Stub => Box::new(StubBackend),
            BackendChoice::Auto | BackendChoice::OnnxRuntime => {
                let model = model.ok_or_else(|| Error::new("no model given or installed"))?;
                load_onnx(model, threads, gpu)?
            }
        };
        Ok(Recognizer {
            backend,
            render,
            model_id,
        })
    }

    pub fn backend_id(&self) -> &'static str {
        self.backend.id()
    }

    /// Where the model runs (for example "encoder on webgpu, decoder on cpu").
    pub fn placement(&self) -> String {
        self.backend.placement()
    }

    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Renders and recognizes one region. No ink, no candidates.
    pub fn recognize_strokes(
        &mut self,
        strokes: &[&Stroke],
        max_candidates: usize,
    ) -> Result<Vec<Candidate>, Error> {
        match render::render(strokes, &self.render) {
            Some(image) => self.recognize_image(&image, max_candidates),
            None => Ok(Vec::new()),
        }
    }

    pub fn recognize_image(
        &mut self,
        image: &GrayImage,
        max_candidates: usize,
    ) -> Result<Vec<Candidate>, Error> {
        self.backend.recognize(image, max_candidates)
    }

    /// Timings of the last recognition, when the backend records them.
    pub fn last_timings(&self) -> Option<backend::Timings> {
        self.backend.last_timings()
    }
}

#[cfg(feature = "onnxruntime")]
fn load_onnx(model: &Model, threads: usize, gpu: bool) -> Result<Box<dyn Backend>, Error> {
    Ok(Box::new(onnx::OnnxBackend::load(model, threads, gpu)?))
}

#[cfg(not(feature = "onnxruntime"))]
fn load_onnx(_model: &Model, _threads: usize, _gpu: bool) -> Result<Box<dyn Backend>, Error> {
    Err(Error::new("this build has no onnxruntime backend"))
}

/// The user's settings (`$XDG_CONFIG_HOME/inktex/config.toml`); problems
/// with the file are reported on stderr, and defaults used.
pub fn settings() -> inktex_config::Config {
    inktex_config::read("inktex-recognizer")
}

/// Default inference threads: the available cores, at most 8.
pub fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().min(8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_display_delimiters() {
        assert_eq!(postprocess("  \\[ x^{2} \\] "), "x^{2}");
        assert_eq!(postprocess("$$a+b$$"), "a+b");
        assert_eq!(postprocess("$x$"), "x");
        assert_eq!(postprocess("\\frac{a}{b}"), "\\frac{a}{b}");
        // Only one outer pair, and only a matching one.
        assert_eq!(postprocess("\\[x\\] = \\[y\\]"), "x\\] = \\[y");
        assert_eq!(postprocess("$x"), "$x");
    }

    #[test]
    fn stub_recognizes_strokes() {
        use inktex_core::ink::{Point, StrokeId};
        let mut r = Recognizer::load(BackendChoice::Stub, None, 1, true).unwrap();
        let s = Stroke {
            id: StrokeId(0),
            points: vec![Point::new(0.0, 0.0, 0.0), Point::new(10.0, 10.0, 8.0)],
        };
        let c = r.recognize_strokes(&[&s], 1).unwrap();
        assert!(c[0].latex.starts_with("\\stub{"));
        assert!(r.recognize_strokes(&[], 1).unwrap().is_empty());
    }
}
