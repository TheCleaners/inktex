//! The user's settings: `$XDG_CONFIG_HOME/inktex/config.toml`.
//!
//! Every InkTeX program reads the same file; `inktex-settings` writes it.
//! Missing keys keep their defaults. Unknown keys and wrong values are
//! reported as warnings and ignored, so a file written by a newer InkTeX
//! still works with an older one.
//!
//! ```toml
//! [tex]
//! scripts = true      # ^ and _ make superscripts and subscripts
//! page_size = 9       # candidates per page, 1 to 9
//!
//! [recognition]
//! model = ""          # a model id; empty: the installed one with the highest priority
//! gpu = true          # use the GPU when ONNX Runtime can
//!
//! [pad]
//! record = false      # save chosen formulas as ink files
//! undo_shortcut = "<Control>z"  # undoes a stroke while the pad has ink; "" for none
//! clear_shortcut = "<Control>Delete"  # clears the pad while it has ink; "" for none
//! pick_keys = true   # 1 to 9 and Enter insert a candidate, Escape closes the pad
//! scribble_erases = true  # scribbling over ink erases it
//! button_erases = true    # drawing with a pen's side button (or the right button) erases
//! pen_capture = false # the open pad takes a tablet's pen: the whole tablet maps onto it
//! pen_tablet = ""     # the tablet whose pen it takes (256c:0064); "": any external one
//! press_threshold = 0 # how hard the captured pen presses to draw, 0 to 80 (% of its range)
//! edge_slide = true   # a pen resting at the pad's left or right edge slides the drawing
//! pan_key = "alt"     # held while dragging, pans the drawing: alt, super or none
//!
//! [images]
//! renderer = "auto"   # draws formulas as images: auto, latex, mathjax
//! paste = false       # Shift-picking pastes the image too, not only copies it
//! ```

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use inktex_core::TexConfig;
use inktex_core::shortcut::Shortcut;

/// The file's path relative to `$XDG_CONFIG_HOME` (`~/.config`).
pub const RELATIVE_PATH: &str = "inktex/config.toml";

/// The file's path, from the values of `XDG_CONFIG_HOME` and `HOME`.
pub fn path(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let base = xdg_config_home
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .or_else(|| {
            home.filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })?;
    Some(base.join(RELATIVE_PATH))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub tex: TexConfig,
    pub recognition: Recognition,
    pub pad: Pad,
    pub images: Images,
}

/// What draws a formula as an image, when a candidate is picked as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Renderer {
    /// LaTeX when it is installed, MathJax otherwise.
    #[default]
    Auto,
    Latex,
    MathJax,
}

impl Renderer {
    pub const ALL: [Renderer; 3] = [Renderer::Auto, Renderer::Latex, Renderer::MathJax];

    pub fn name(self) -> &'static str {
        match self {
            Renderer::Auto => "auto",
            Renderer::Latex => "latex",
            Renderer::MathJax => "mathjax",
        }
    }

    pub fn parse(name: &str) -> Option<Renderer> {
        Renderer::ALL.into_iter().find(|r| r.name() == name)
    }
}

/// The key that, held while dragging on the pad, pans its drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PanKey {
    #[default]
    Alt,
    Super,
    None,
}

impl PanKey {
    pub const ALL: [PanKey; 3] = [PanKey::Alt, PanKey::Super, PanKey::None];

    pub fn name(self) -> &'static str {
        match self {
            PanKey::Alt => "alt",
            PanKey::Super => "super",
            PanKey::None => "none",
        }
    }

    pub fn parse(name: &str) -> Option<PanKey> {
        PanKey::ALL.into_iter().find(|k| k.name() == name)
    }

    /// Whether it is held among `held`.
    pub fn held(self, held: inktex_core::Modifiers) -> bool {
        match self {
            PanKey::Alt => held.alt,
            PanKey::Super => held.super_,
            PanKey::None => false,
        }
    }
}

/// Candidates picked as images (Shift with a click or a key).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Images {
    pub renderer: Renderer,
    /// Whether picking with Shift also pastes the image into the
    /// application; Control and Shift only copies it either way.
    pub paste: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Recognition {
    /// A model id; `None`: the installed model with the highest priority.
    pub model: Option<String>,
    /// Whether to use the GPU when ONNX Runtime can.
    pub gpu: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pad {
    /// Whether to save chosen formulas as ink files.
    pub record: bool,
    /// The key that undoes the last stroke while the pad has ink (the
    /// application gets it otherwise), as an accelerator (`<Control>z`);
    /// empty for none. Always a valid shortcut or empty.
    pub undo_shortcut: String,
    /// Clears the pad while it has ink, taken from the application then
    /// (an accelerator, as `undo_shortcut`); empty for none.
    pub clear_shortcut: String,
    /// Whether the pad takes 1 to 9 and Enter from the application while
    /// it shows candidates (they insert one), and Escape while it is open
    /// and not pinned (it closes the pad).
    pub pick_keys: bool,
    /// Whether scribbling over ink erases it.
    pub scribble_erases: bool,
    /// Whether drawing with a pen's side button held (or a mouse's right
    /// or middle button) erases what it touches. A pen's eraser end always
    /// erases.
    pub button_erases: bool,
    /// Whether the open pad reads a drawing tablet's pen itself and takes
    /// it from the desktop, so the whole tablet maps onto the canvas.
    pub pen_capture: bool,
    /// The tablet whose pen the pad takes, as `vendor:product` in hex
    /// (`256c:0064`); empty for any external tablet.
    pub pen_tablet: String,
    /// How hard the captured pen presses before it draws, in percent of
    /// its pressure range (0 to 80); 0: when the tablet says it touches.
    pub press_threshold: u8,
    /// Whether a pen resting at the left or right edge of the canvas
    /// slides the drawing that way.
    pub edge_slide: bool,
    /// The key that, held while dragging, pans the drawing.
    pub pan_key: PanKey,
}

pub const DEFAULT_UNDO_SHORTCUT: &str = "<Control>z";
pub const DEFAULT_CLEAR_SHORTCUT: &str = "<Control>Delete";

impl Default for Pad {
    fn default() -> Pad {
        Pad {
            record: false,
            undo_shortcut: DEFAULT_UNDO_SHORTCUT.to_owned(),
            clear_shortcut: DEFAULT_CLEAR_SHORTCUT.to_owned(),
            pick_keys: true,
            scribble_erases: true,
            button_erases: true,
            pen_capture: false,
            pen_tablet: String::new(),
            press_threshold: 0,
            edge_slide: true,
            pan_key: PanKey::Alt,
        }
    }
}

impl Default for Config {
    fn default() -> Config {
        Config {
            tex: TexConfig::default(),
            recognition: Recognition {
                model: None,
                gpu: true,
            },
            pad: Pad::default(),
            images: Images::default(),
        }
    }
}

impl Config {
    /// Parses the file's text. Returns the settings, and warnings about
    /// what was ignored.
    pub fn parse(text: &str) -> (Config, Vec<String>) {
        let mut config = Config::default();
        let mut warnings = Vec::new();
        let table = match text.parse::<toml::Table>() {
            Ok(table) => table,
            Err(e) => {
                warnings.push(format!("not read: {}", e.message()));
                return (config, warnings);
            }
        };
        for (section, value) in &table {
            let Some(keys) = value.as_table() else {
                warnings.push(format!("{section}: not a section"));
                continue;
            };
            for (key, value) in keys {
                let name = format!("{section}.{key}");
                let ok = match (section.as_str(), key.as_str()) {
                    ("tex", "scripts") => set_bool(value, &mut config.tex.scripts),
                    ("tex", "page_size") => match value.as_integer() {
                        Some(n @ 1..=9) => {
                            config.tex.page_size = n as usize;
                            true
                        }
                        _ => false,
                    },
                    ("recognition", "model") => match value.as_str() {
                        Some(id) => {
                            config.recognition.model =
                                Some(id.trim().to_owned()).filter(|id| !id.is_empty());
                            true
                        }
                        None => false,
                    },
                    ("recognition", "gpu") => set_bool(value, &mut config.recognition.gpu),
                    ("images", "renderer") => match value.as_str().and_then(Renderer::parse) {
                        Some(r) => {
                            config.images.renderer = r;
                            true
                        }
                        None => false,
                    },
                    ("images", "paste") => set_bool(value, &mut config.images.paste),
                    ("pad", "record") => set_bool(value, &mut config.pad.record),
                    ("pad", "scribble_erases") => set_bool(value, &mut config.pad.scribble_erases),
                    ("pad", "button_erases") => set_bool(value, &mut config.pad.button_erases),
                    ("pad", "pick_keys") => set_bool(value, &mut config.pad.pick_keys),
                    ("pad", "pen_capture") => set_bool(value, &mut config.pad.pen_capture),
                    ("pad", "press_threshold") => match value.as_integer() {
                        Some(n @ 0..=80) => {
                            config.pad.press_threshold = n as u8;
                            true
                        }
                        _ => false,
                    },
                    ("pad", "edge_slide") => set_bool(value, &mut config.pad.edge_slide),
                    ("pad", "pan_key") => match value.as_str().and_then(PanKey::parse) {
                        Some(k) => {
                            config.pad.pan_key = k;
                            true
                        }
                        None => false,
                    },
                    ("pad", "pen_tablet") => match value.as_str().map(str::trim) {
                        Some(t) if t.is_empty() || is_tablet_id(t) => {
                            config.pad.pen_tablet = t.to_ascii_lowercase();
                            true
                        }
                        _ => false,
                    },
                    ("pad", "undo_shortcut") => match value.as_str().map(str::trim) {
                        Some(s) if s.is_empty() || Shortcut::parse(s).is_some() => {
                            config.pad.undo_shortcut = s.to_owned();
                            true
                        }
                        _ => false,
                    },
                    ("pad", "clear_shortcut") => match value.as_str().map(str::trim) {
                        Some(s) if s.is_empty() || Shortcut::parse(s).is_some() => {
                            config.pad.clear_shortcut = s.to_owned();
                            true
                        }
                        _ => false,
                    },
                    _ => {
                        warnings.push(format!("{name}: unknown, ignored"));
                        continue;
                    }
                };
                if !ok {
                    warnings.push(format!(
                        "{name}: invalid value ({}), ignored",
                        value.type_str()
                    ));
                }
            }
        }
        (config, warnings)
    }

    /// The file's text for these settings.
    pub fn to_toml(&self) -> String {
        let model = self.recognition.model.as_deref().unwrap_or("");
        format!(
            "# InkTeX settings, written by inktex-settings; see inktex(7).\n\
             \n\
             [tex]\n\
             scripts = {}\n\
             page_size = {}\n\
             \n\
             [recognition]\n\
             model = {}\n\
             gpu = {}\n\
             \n\
             [pad]\n\
             record = {}\n\
             undo_shortcut = {}\n\
             clear_shortcut = {}\n\
             pick_keys = {}\n\
             scribble_erases = {}\n\
             button_erases = {}\n\
             pen_capture = {}\n\
             pen_tablet = {}\n\
             press_threshold = {}\n\
             edge_slide = {}\n\
             pan_key = {}\n\
             \n\
             [images]\n\
             renderer = {}\n\
             paste = {}\n",
            self.tex.scripts,
            self.tex.page_size,
            toml_string(model),
            self.recognition.gpu,
            self.pad.record,
            toml_string(&self.pad.undo_shortcut),
            toml_string(&self.pad.clear_shortcut),
            self.pad.pick_keys,
            self.pad.scribble_erases,
            self.pad.button_erases,
            self.pad.pen_capture,
            toml_string(&self.pad.pen_tablet),
            self.pad.press_threshold,
            self.pad.edge_slide,
            toml_string(self.pad.pan_key.name()),
            toml_string(self.images.renderer.name()),
            self.images.paste,
        )
    }
}

/// Whether `text` names a tablet: `vendor:product`, four hex digits each.
fn is_tablet_id(text: &str) -> bool {
    let hex4 = |s: &str| s.len() == 4 && s.chars().all(|c| c.is_ascii_hexdigit());
    text.split_once(':')
        .is_some_and(|(v, p)| hex4(v) && hex4(p))
}

/// The file's path for this process.
pub fn user_path() -> Option<PathBuf> {
    path(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

/// Reads the user's settings. A missing file is the defaults; problems
/// with it are reported on stderr (`program: path: problem`), and what
/// could not be read keeps its default.
pub fn read(program: &str) -> Config {
    Watch::new(program).changed().unwrap_or_default()
}

/// Reads the user's settings again when the file changes.
pub struct Watch {
    program: String,
    path: Option<PathBuf>,
    /// The file's modification time and length when last read; `None`
    /// inside when there was no file, `None` outside before the first read.
    seen: Option<Option<(SystemTime, u64)>>,
}

impl Watch {
    pub fn new(program: &str) -> Watch {
        Watch {
            program: program.to_owned(),
            path: user_path(),
            seen: None,
        }
    }

    /// The settings, when the file changed (or appeared, or went) since
    /// the last call; the first call always reads.
    pub fn changed(&mut self) -> Option<Config> {
        let Some(path) = &self.path else {
            return self.seen.replace(None).is_none().then(Config::default);
        };
        let stamp = std::fs::metadata(path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if self.seen == Some(stamp) {
            return None;
        }
        self.seen = Some(stamp);
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                eprintln!("{}: {}: {e}", self.program, path.display());
                String::new()
            }
        };
        let (config, warnings) = Config::parse(&text);
        for w in warnings {
            eprintln!("{}: {}: {w}", self.program, path.display());
        }
        Some(config)
    }
}

/// Writes `config` to `path`, replacing the file in one step: programs
/// reading it meanwhile see the old settings or the new, never half.
pub fn write(config: &Config, path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, config.to_toml())
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

fn set_bool(value: &toml::Value, target: &mut bool) -> bool {
    match value.as_bool() {
        Some(b) => {
            *target = b;
            true
        }
        None => false,
    }
}

/// A TOML basic string.
fn toml_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_follows_the_base_directory_spec() {
        let p = |x: Option<&str>, h: Option<&str>| path(x.map(Into::into), h.map(Into::into));
        assert_eq!(
            p(Some("/x"), Some("/h")),
            Some("/x/inktex/config.toml".into())
        );
        assert_eq!(
            p(Some(""), Some("/h")),
            Some("/h/.config/inktex/config.toml".into())
        );
        assert_eq!(
            p(Some("rel"), Some("/h")),
            Some("/h/.config/inktex/config.toml".into())
        );
        assert_eq!(p(None, None), None);
    }

    #[test]
    fn empty_file_is_the_defaults() {
        assert_eq!(Config::parse(""), (Config::default(), vec![]));
    }

    #[test]
    fn reads_every_key() {
        let (c, warnings) = Config::parse(
            "[tex]\nscripts = false\npage_size = 5\n\
             [recognition]\nmodel = \"texteller\"\ngpu = false\n\
             [pad]\nrecord = true\nundo_shortcut = \"<Alt>BackSpace\"\n\
             clear_shortcut = \"\"\n\
             scribble_erases = false\nbutton_erases = false\npick_keys = false\n\
             pen_capture = true\npen_tablet = \"256C:0064\"\npress_threshold = 25\n",
        );
        assert_eq!(c.pad.press_threshold, 25);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!c.pad.scribble_erases && !c.pad.button_erases && !c.pad.pick_keys);
        assert!(c.pad.pen_capture);
        assert_eq!(c.pad.pen_tablet, "256c:0064");
        assert_eq!(c.pad.undo_shortcut, "<Alt>BackSpace");
        assert_eq!(c.pad.clear_shortcut, "");
        assert!(!c.tex.scripts);
        assert_eq!(c.tex.page_size, 5);
        assert_eq!(c.recognition.model.as_deref(), Some("texteller"));
        assert!(!c.recognition.gpu);
        assert!(c.pad.record);
    }

    #[test]
    fn ignores_what_it_does_not_know_and_says_so() {
        let (c, warnings) = Config::parse(
            "[tex]\npage_size = 40\nscripts = \"yes\"\nfuture = 1\n[later]\nx = 1\n\
             [recognition]\nmodel = \"  \"\n[pad]\nundo_shortcut = \"<Hyper>\"\npen_tablet = \"huion\"\n\
             clear_shortcut = \"<Hyper>x\"\npan_key = \"space\"\npress_threshold = 95\n[images]\nrenderer = \"mathml\"\n",
        );
        assert_eq!(c, Config::default());
        assert_eq!(warnings.len(), 10, "{warnings:?}");
        assert!(
            warnings
                .iter()
                .any(|w| w.starts_with("pad.press_threshold"))
        );
        assert!(warnings.iter().any(|w| w.starts_with("pad.pan_key")));
        assert!(warnings.iter().any(|w| w.starts_with("images.renderer")));
        assert!(warnings.iter().any(|w| w.starts_with("pad.clear_shortcut")));
        assert!(warnings.iter().any(|w| w.starts_with("pad.pen_tablet")));
        assert!(warnings.iter().any(|w| w.starts_with("pad.undo_shortcut")));
        assert!(warnings.iter().any(|w| w.starts_with("tex.page_size")));
        assert!(warnings.iter().any(|w| w.starts_with("later.x")));
    }

    #[test]
    fn broken_file_is_the_defaults_with_a_warning() {
        let (c, warnings) = Config::parse("[tex\nscripts = ");
        assert_eq!(c, Config::default());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn write_replaces_the_file() {
        let dir = std::env::temp_dir().join(format!("inktex-config-test-{}", std::process::id()));
        let path = dir.join("inktex").join("config.toml");
        let mut c = Config::default();
        c.pad.record = true;
        write(&c, &path).unwrap();
        c.tex.page_size = 4;
        write(&c, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let entries = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(Config::parse(&text), (c, vec![]));
        assert_eq!(entries, 1, "no temporary file left");
    }

    #[test]
    fn writes_what_it_reads() {
        let mut c = Config::default();
        c.tex.scripts = false;
        c.tex.page_size = 3;
        c.recognition.model = Some("odd \"id\" \\ name".into());
        c.recognition.gpu = false;
        c.pad.record = true;
        c.pad.undo_shortcut = String::new();
        c.pad.clear_shortcut = "<Shift><Control>BackSpace".into();
        c.pad.scribble_erases = false;
        c.pad.button_erases = false;
        c.pad.pick_keys = false;
        c.pad.pen_capture = true;
        c.pad.pen_tablet = "256c:0064".into();
        c.pad.edge_slide = false;
        c.pad.press_threshold = 40;
        c.pad.pan_key = PanKey::Super;
        c.images.renderer = Renderer::MathJax;
        c.images.paste = true;
        assert_eq!(Config::parse(&c.to_toml()), (c, vec![]));
        assert_eq!(
            Config::parse(&Config::default().to_toml()),
            (Config::default(), vec![])
        );
    }
}
