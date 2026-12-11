//! Model directories and their `model.toml` manifests.
//!
//! A model is a directory holding `model.toml`, its ONNX files, its
//! tokenizer, and its license. Manifests carry everything model-specific
//! (input size, normalization, special tokens, rendering overrides), so
//! code does not hard-code any one model.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use inktex_core::render::RenderOptions;
use serde::Deserialize;

use crate::Error;

/// The manifest format this build reads.
pub const MANIFEST_VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    pub id: String,
    pub name: String,
    /// SPDX expression for the weights.
    pub license: String,
    #[serde(default = "default_license_file")]
    pub license_file: String,
    /// When no model is chosen, the installed model with the highest
    /// priority is used (ties: the first id in order).
    #[serde(default)]
    pub priority: i32,
    /// The architecture, which picks the decoding code.
    pub architecture: Architecture,
    /// Block kinds this model recognizes whole (see structured-input.md).
    #[serde(default = "default_block_kinds")]
    pub block_kinds: Vec<String>,
    pub files: Files,
    pub input: Input,
    pub decoder: Decoder,
    #[serde(default)]
    pub render: RenderOverrides,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Architecture {
    /// Hugging Face VisionEncoderDecoder exported by optimum: an encoder and
    /// a merged decoder with a KV cache.
    VisionEncoderDecoder,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Files {
    pub encoder: String,
    pub decoder: String,
    pub tokenizer: String,
    /// The encoder for a GPU, in floating point (fp16): used instead of
    /// `encoder` when ONNX Runtime has a GPU execution provider. The
    /// decoder always runs on the CPU, where it is faster.
    #[serde(default)]
    pub encoder_gpu: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// Square input side, in pixels.
    pub size: u32,
    pub mean: f32,
    pub std: f32,
    /// Gray level below which a pixel counts as ink when trimming borders.
    #[serde(default = "default_trim_threshold")]
    pub trim_threshold: u8,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decoder {
    pub start_token: i64,
    pub end_token: i64,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: usize,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenderOverrides {
    pub ink_height: Option<f64>,
    pub max_ink_width: Option<f64>,
    pub stroke_width: Option<f64>,
    pub margin: Option<f64>,
}

fn default_license_file() -> String {
    "LICENSE".into()
}

fn default_block_kinds() -> Vec<String> {
    vec!["expression".into()]
}

fn default_trim_threshold() -> u8 {
    240
}

fn default_max_tokens() -> usize {
    512
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, Error> {
        let m: Manifest = toml::from_str(text).map_err(|e| Error::new(format!("manifest: {e}")))?;
        if m.format != MANIFEST_VERSION {
            return Err(Error::new(format!(
                "manifest format {} (this build reads {MANIFEST_VERSION})",
                m.format
            )));
        }
        Ok(m)
    }

    pub fn render_options(&self) -> RenderOptions {
        let d = RenderOptions::default();
        RenderOptions {
            ink_height: self.render.ink_height.unwrap_or(d.ink_height),
            max_ink_width: self.render.max_ink_width.unwrap_or(d.max_ink_width),
            stroke_width: self.render.stroke_width.unwrap_or(d.stroke_width),
            margin: self.render.margin.unwrap_or(d.margin),
        }
    }
}

/// A model found on disk.
#[derive(Clone, Debug)]
pub struct Model {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Model {
    pub fn load(dir: &Path) -> Result<Model, Error> {
        let path = dir.join("model.toml");
        let text = fs::read_to_string(&path)
            .map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
        let manifest =
            Manifest::parse(&text).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
        Ok(Model {
            dir: dir.to_owned(),
            manifest,
        })
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

/// Directories searched for models, in order: `$INKTEX_MODEL_PATH`
/// (colon-separated), `$XDG_DATA_HOME/inktex/models`, then
/// `inktex/models` under each of `$XDG_DATA_DIRS`.
pub fn search_path() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(p) = env::var_os("INKTEX_MODEL_PATH") {
        dirs.extend(env::split_paths(&p).filter(|d| !d.as_os_str().is_empty()));
    }
    let data_home = env::var_os("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
    if let Some(d) = data_home {
        dirs.push(d.join("inktex/models"));
    }
    let data_dirs = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(
        data_dirs
            .split(':')
            .filter(|d| !d.is_empty())
            .map(|d| Path::new(d).join("inktex/models")),
    );
    dirs
}

/// All models in the search path, preferred first (by priority, then id);
/// an id found twice is taken from the earlier directory.
pub fn discover() -> Vec<Model> {
    let mut models = discover_unsorted();
    sort_preferred(&mut models);
    models
}

fn sort_preferred(models: &mut [Model]) {
    models.sort_by(|a, b| {
        (b.manifest.priority, &a.manifest.id).cmp(&(a.manifest.priority, &b.manifest.id))
    });
}

fn discover_unsorted() -> Vec<Model> {
    let mut models: Vec<Model> = Vec::new();
    for dir in search_path() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut found: Vec<Model> = entries
            .flatten()
            .filter(|e| e.path().join("model.toml").is_file())
            .filter_map(|e| Model::load(&e.path()).ok())
            .collect();
        found.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        for m in found {
            if !models.iter().any(|x| x.manifest.id == m.manifest.id) {
                models.push(m);
            }
        }
    }
    models
}

/// A model by id from the search path, or by directory path.
pub fn find(spec: &str) -> Result<Model, Error> {
    let path = Path::new(spec);
    if path.join("model.toml").is_file() {
        return Model::load(path);
    }
    discover()
        .into_iter()
        .find(|m| m.manifest.id == spec)
        .ok_or_else(|| Error::new(format!("no model {spec:?} (searched {:?})", search_path())))
}

/// The model to load: `explicit` (`--model`) must exist; `preferred` (the
/// user's settings) is used when installed, otherwise the default with a
/// warning; otherwise the first in `discover()`. `None` when no model is
/// needed (the stub backend).
pub fn choose(
    explicit: Option<&str>,
    preferred: Option<&str>,
    needs_model: bool,
) -> Result<Option<Model>, Error> {
    choose_with(
        explicit,
        preferred,
        needs_model,
        find,
        || discover().into_iter().next(),
        |w| eprintln!("inktex-recognizer: {w}"),
    )
}

fn choose_with(
    explicit: Option<&str>,
    preferred: Option<&str>,
    needs_model: bool,
    find: impl Fn(&str) -> Result<Model, Error>,
    first: impl FnOnce() -> Option<Model>,
    mut warn: impl FnMut(String),
) -> Result<Option<Model>, Error> {
    if let Some(spec) = explicit {
        return find(spec).map(Some);
    }
    if !needs_model {
        return Ok(None);
    }
    if let Some(spec) = preferred {
        match find(spec) {
            Ok(m) => return Ok(Some(m)),
            Err(e) => warn(format!(
                "the model chosen in the settings: {e}; using the default"
            )),
        }
    }
    first()
        .map(Some)
        .ok_or_else(|| Error::new("no recognition model installed (see --model)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXTELLER: &str = include_str!("../../../dist/models/texteller/model.toml");

    #[test]
    fn shipped_manifest_parses() {
        let m = Manifest::parse(TEXTELLER).unwrap();
        assert_eq!(m.architecture, Architecture::VisionEncoderDecoder);
        assert_eq!(m.input.size, 448);
        assert_eq!(m.decoder.start_token, 0);
        assert_eq!(m.render_options(), RenderOptions::default());
    }

    #[test]
    fn gpu_encoder_is_optional() {
        assert_eq!(Manifest::parse(TEXTELLER).unwrap().files.encoder_gpu, None);
        let text = TEXTELLER.replace(
            "tokenizer = \"tokenizer.json\"",
            "tokenizer = \"tokenizer.json\"\nencoder_gpu = \"encoder_fp16.onnx\"",
        );
        let m = Manifest::parse(&text).unwrap();
        assert_eq!(m.files.encoder_gpu.as_deref(), Some("encoder_fp16.onnx"));
    }

    #[test]
    fn shipped_int8_manifest_parses() {
        let m = Manifest::parse(include_str!(
            "../../../dist/models/texteller-int8/model.toml"
        ))
        .unwrap();
        assert_eq!(m.id, "texteller-int8");
        assert!(m.priority > Manifest::parse(TEXTELLER).unwrap().priority);
        assert_eq!(
            m.files.encoder_gpu.as_deref(),
            Some("encoder_model_fp16.onnx")
        );
    }

    #[test]
    fn chooses_explicit_then_settings_then_default() {
        let model = |id: &str| {
            let mut manifest = Manifest::parse(TEXTELLER).unwrap();
            manifest.id = id.into();
            Model {
                dir: PathBuf::new(),
                manifest,
            }
        };
        let find = |spec: &str| match spec {
            "a" | "b" => Ok(model(spec)),
            _ => Err(Error::new(format!("no model {spec:?}"))),
        };
        let pick = |explicit, preferred, needs| {
            let mut warnings = Vec::new();
            let chosen = choose_with(
                explicit,
                preferred,
                needs,
                find,
                || Some(model("first")),
                |w| warnings.push(w),
            );
            (chosen.map(|m| m.map(|m| m.manifest.id)), warnings.len())
        };
        assert_eq!(pick(Some("a"), Some("b"), true), (Ok(Some("a".into())), 0));
        assert!(pick(Some("gone"), Some("b"), true).0.is_err());
        assert_eq!(pick(None, Some("b"), true), (Ok(Some("b".into())), 0));
        assert_eq!(
            pick(None, Some("gone"), true),
            (Ok(Some("first".into())), 1)
        );
        assert_eq!(pick(None, None, true), (Ok(Some("first".into())), 0));
        assert_eq!(pick(None, Some("b"), false), (Ok(None), 0));
    }

    #[test]
    fn prefers_priority_then_id() {
        let model = |id: &str, priority: i32| {
            let mut manifest = Manifest::parse(TEXTELLER).unwrap();
            manifest.id = id.into();
            manifest.priority = priority;
            Model {
                dir: PathBuf::new(),
                manifest,
            }
        };
        let mut models = vec![model("b", 0), model("a-int8", 1), model("a", 0)];
        sort_preferred(&mut models);
        let ids: Vec<&str> = models.iter().map(|m| m.manifest.id.as_str()).collect();
        assert_eq!(ids, ["a-int8", "a", "b"]);
    }

    #[test]
    fn rejects_unknown_format_and_fields() {
        let newer = TEXTELLER.replace("format = 1", "format = 2");
        assert!(Manifest::parse(&newer).is_err());
        let typo = format!("{TEXTELLER}\n[render]\nink_hieght = 3\n");
        assert!(Manifest::parse(&typo).is_err());
    }
}
