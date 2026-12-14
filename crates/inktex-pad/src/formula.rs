//! Drawing a candidate as an image (Shift-picking): LaTeX with dvipng and
//! dvisvgm, or MathJax under node, whichever the `images.renderer` setting
//! asks for and is installed. Each run happens in a fresh private
//! directory, with a time limit; LaTeX runs without shell escape and may
//! read and write only there and in its own trees. The document and the
//! checks on the formula are the core's (`inktex_core::formula`).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use inktex_config::Renderer;
use inktex_core::formula;

/// How long a renderer may take.
const LIMIT: Duration = Duration::from_secs(15);

/// dvipng's resolution: a formula at 12pt comes out about 50 pixels high
/// per line, sharp on screens and in documents.
const DPI: &str = "300";

/// Pixels to MathJax's ex, for about the same size as LaTeX's.
const PX_PER_EX: f64 = 28.0;

/// A formula drawn: PNG, and SVG when the renderer makes one.
pub struct Image {
    pub png: Vec<u8>,
    pub svg: Option<Vec<u8>>,
    /// Which renderer drew it: `latex` or `mathjax`.
    pub renderer: &'static str,
}

/// The renderer the setting picks among those installed, if any.
pub fn available(choice: Renderer) -> Option<Renderer> {
    let latex = || on_path("latex") && on_path("dvipng");
    let mathjax = || on_path("node") && mathjax_dir().is_some();
    match choice {
        Renderer::Latex => latex().then_some(Renderer::Latex),
        Renderer::MathJax => mathjax().then_some(Renderer::MathJax),
        Renderer::Auto if latex() => Some(Renderer::Latex),
        Renderer::Auto => mathjax().then_some(Renderer::MathJax),
    }
}

/// Draws `latex` with the renderer `choice` picks. Blocking: run it off
/// the main loop.
pub fn render(latex: &str, choice: Renderer) -> Result<Image, String> {
    if !formula::safe(latex) {
        return Err("the formula has commands that cannot be drawn".to_owned());
    }
    match available(choice) {
        Some(Renderer::MathJax) => mathjax(latex),
        Some(_) => with_dir(|dir| latex_image(latex, dir)),
        None => Err(match choice {
            Renderer::Latex => "LaTeX (latex and dvipng) is not installed".to_owned(),
            Renderer::MathJax => "MathJax (node and mathjax-full) is not installed".to_owned(),
            Renderer::Auto => "neither LaTeX nor MathJax is installed".to_owned(),
        }),
    }
}

fn latex_image(latex: &str, dir: &Path) -> Result<Image, String> {
    std::fs::write(dir.join("formula.tex"), formula::latex_document(latex))
        .map_err(|e| format!("cannot write the formula: {e}"))?;
    let tex = |program: &str, args: &[&str]| {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(dir)
            // TeX may open files only here and in its own trees.
            .env("openin_any", "p")
            .env("openout_any", "p")
            .env("shell_escape", "f");
        cmd
    };
    let out = run(
        tex(
            "latex",
            &[
                "-interaction=nonstopmode",
                "-halt-on-error",
                "-no-shell-escape",
                "formula.tex",
            ],
        ),
        None,
    )?;
    if !dir.join("formula.dvi").exists() {
        // TeX's own message: the line starting with "!".
        let text = String::from_utf8_lossy(&out);
        let why = text
            .lines()
            .find(|l| l.starts_with('!'))
            .map_or("LaTeX failed", |l| l.trim_start_matches("! "));
        return Err(format!("LaTeX: {why}"));
    }
    run(
        tex(
            "dvipng",
            &[
                "-q",
                "-D",
                DPI,
                "-T",
                "tight",
                "-bg",
                "Transparent",
                "-z",
                "9",
                "-o",
                "formula.png",
                "formula.dvi",
            ],
        ),
        None,
    )?;
    let png = std::fs::read(dir.join("formula.png")).map_err(|e| format!("dvipng: {e}"))?;
    // SVG as well, when dvisvgm is there: it scales in documents.
    let svg = on_path("dvisvgm")
        .then(|| {
            run(
                tex(
                    "dvisvgm",
                    &[
                        "--no-fonts",
                        "--exact-bbox",
                        "-o",
                        "formula.svg",
                        "formula.dvi",
                    ],
                ),
                None,
            )
            .ok()?;
            std::fs::read(dir.join("formula.svg")).ok()
        })
        .flatten();
    Ok(Image {
        png,
        svg,
        renderer: "latex",
    })
}

/// MathJax's TeX input and SVG output, in node: the formula on standard
/// input, the SVG on standard output.
const MATHJAX_SCRIPT: &str = r#"
const {mathjax} = require('mathjax-full/js/mathjax.js');
const {TeX} = require('mathjax-full/js/input/tex-full.js');
const {SVG} = require('mathjax-full/js/output/svg.js');
const {liteAdaptor} = require('mathjax-full/js/adaptors/liteAdaptor.js');
const {RegisterHTMLHandler} = require('mathjax-full/js/handlers/html.js');
const adaptor = liteAdaptor();
RegisterHTMLHandler(adaptor);
const doc = mathjax.document('', {
  InputJax: new TeX({packages: ['base', 'ams', 'newcommand', 'noerrors', 'noundefined']}),
  OutputJax: new SVG({fontCache: 'none'}),
});
let input = '';
process.stdin.on('data', d => { input += d; });
process.stdin.on('end', () => {
  const node = doc.convert(input, {display: true});
  process.stdout.write(adaptor.innerHTML(node));
});
"#;

fn mathjax(latex: &str) -> Result<Image, String> {
    let dir = mathjax_dir().ok_or("MathJax is not installed")?;
    let mut cmd = Command::new("node");
    cmd.arg("-e")
        .arg(MATHJAX_SCRIPT)
        .env("NODE_PATH", dir.parent().unwrap_or(&dir));
    let out = run(cmd, Some(latex.as_bytes()))?;
    let svg = String::from_utf8(out).map_err(|_| "MathJax: not text".to_owned())?;
    if !svg.contains("<svg") {
        return Err("MathJax made no image".to_owned());
    }
    let sized = formula::mathjax_svg_in_pixels(&svg, PX_PER_EX)
        .ok_or("MathJax: an image without a size")?;
    let png = svg_to_png(sized.as_bytes())?;
    Ok(Image {
        png,
        svg: Some(svg.into_bytes()),
        renderer: "mathjax",
    })
}

fn svg_to_png(svg: &[u8]) -> Result<Vec<u8>, String> {
    use gtk4::gdk_pixbuf::Pixbuf;
    use gtk4::{gio, glib};
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(svg));
    let pixbuf = Pixbuf::from_stream(&stream, None::<&gio::Cancellable>)
        .map_err(|e| format!("cannot read the SVG: {e}"))?;
    pixbuf
        .save_to_bufferv("png", &[])
        .map_err(|e| format!("cannot write the PNG: {e}"))
}

/// Where MathJax is: `INKTEX_MATHJAX` (its directory), or where Debian and
/// Fedora install `mathjax-full` for node.
fn mathjax_dir() -> Option<PathBuf> {
    std::env::var_os("INKTEX_MATHJAX")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            [
                "/usr/share/nodejs/mathjax-full",
                "/usr/lib/node_modules/mathjax-full",
            ]
            .map(PathBuf::from),
        )
        .find(|d| d.join("js/mathjax.js").exists())
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// Runs `cmd` with `input` on its standard input, within the time limit;
/// its standard output, or why it failed.
fn run(mut cmd: Command, input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin
            .write_all(input)
            .map_err(|e| format!("{program}: {e}"))?;
    }
    // Output is read on a thread, so a full pipe cannot stall the child.
    let mut stdout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut out);
        out
    });
    let deadline = Instant::now() + LIMIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} took too long"));
            }
            Err(e) => return Err(format!("{program}: {e}")),
        }
    };
    let out = reader.join().unwrap_or_default();
    // LaTeX's failures are read from its output by the caller.
    if !status.success() && program != "latex" {
        return Err(format!("{program} failed ({status})"));
    }
    Ok(out)
}

/// Runs `f` in a fresh directory of its own, removed afterwards.
fn with_dir<T>(f: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join(format!(
        "inktex-formula-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let result = f(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latex_draws_a_formula_when_installed() {
        if available(Renderer::Latex).is_none() {
            eprintln!("skipped: no latex and dvipng");
            return;
        }
        let image = render("\\frac{a}{b} + \\sqrt{x^2}", Renderer::Latex).unwrap();
        assert!(image.png.starts_with(b"\x89PNG"), "a PNG");
        assert_eq!(image.renderer, "latex");
        if let Some(svg) = image.svg {
            assert!(String::from_utf8_lossy(&svg).contains("<svg"));
        }
        let wrong = render("\\frac{a}", Renderer::Latex).err().unwrap();
        assert!(wrong.starts_with("LaTeX"), "{wrong}");
        let refused = render("\\input{/etc/passwd}", Renderer::Latex)
            .err()
            .unwrap();
        assert!(refused.contains("cannot be drawn"), "{refused}");
    }

    #[test]
    fn mathjax_draws_a_formula_when_installed() {
        if available(Renderer::MathJax).is_none() {
            eprintln!("skipped: no MathJax");
            return;
        }
        let image = render("\\frac{a}{b}", Renderer::MathJax).unwrap();
        assert!(image.png.starts_with(b"\x89PNG"), "a PNG");
        assert_eq!(image.renderer, "mathjax");
    }
}
