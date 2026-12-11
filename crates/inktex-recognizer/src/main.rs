//! `inktex-recognizer`: recognize ink from the command line, benchmark
//! backends, or serve `org.inktex.Recognizer1` on the session bus.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use inktex_core::ink::Stroke;
use inktex_core::render::{self, GrayImage};
use inktex_recognizer::manifest::{self, Model};
use inktex_recognizer::service::{self, Service};
use inktex_recognizer::strokes::InkFile;
use inktex_recognizer::{BackendChoice, Error, Recognizer, backend, default_threads};

const USAGE: &str = "usage: inktex-recognizer COMMAND [OPTIONS] [FILE…]

commands:
  recognize FILE…   recognize ink files (.json) or images (.png)
  bench FILE…       time recognition of each file
  eval FILE|DIR…    measure accuracy and speed on labelled ink files
                    (directories: every .json file in them)
  render FILE OUT   render an ink file to a PNG, as the model sees it
  models            list installed models
  backends          list backends in this build
  serve             serve org.inktex.Recognizer1 on the session bus

options:
  --model ID|DIR    model to use (default: the first installed)
  --backend NAME    auto, onnxruntime or stub (default: auto)
  --threads N       inference threads (default: cores, at most 8)
  --max N           candidates per file (default: 5)
  --all             eval: list every file, not only the misses
  --repeat N        bench: runs per file after a warm-up (default: 3)
  --idle-timeout S  serve: exit after S idle seconds, 0 = never (default: 300)
";

struct Options {
    command: String,
    files: Vec<PathBuf>,
    model: Option<String>,
    backend: BackendChoice,
    threads: usize,
    max: usize,
    repeat: usize,
    idle_timeout: u64,
    all: bool,
}

fn parse_args() -> Result<Option<Options>, Error> {
    let mut args = std::env::args().skip(1);
    let mut o = Options {
        command: String::new(),
        files: Vec::new(),
        model: None,
        backend: BackendChoice::Auto,
        threads: default_threads(),
        max: 5,
        repeat: 3,
        idle_timeout: 300,
        all: false,
    };
    let number = |flag: &str, v: Option<String>| -> Result<u64, Error> {
        v.as_deref()
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Error::new(format!("{flag} needs a number")))
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(None);
            }
            "--version" => {
                println!("inktex-recognizer {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--model" => {
                o.model = Some(
                    args.next()
                        .ok_or_else(|| Error::new("--model needs a value"))?,
                )
            }
            "--backend" => {
                o.backend = BackendChoice::parse(
                    &args
                        .next()
                        .ok_or_else(|| Error::new("--backend needs a value"))?,
                )?
            }
            "--threads" => o.threads = number("--threads", args.next())?.max(1) as usize,
            "--max" => o.max = number("--max", args.next())?.max(1) as usize,
            "--repeat" => o.repeat = number("--repeat", args.next())?.max(1) as usize,
            "--idle-timeout" => o.idle_timeout = number("--idle-timeout", args.next())?,
            "--all" => o.all = true,
            s if s.starts_with('-') => return Err(Error::new(format!("unknown option {s}"))),
            s if o.command.is_empty() => o.command = s.to_owned(),
            s => o.files.push(PathBuf::from(s)),
        }
    }
    if o.command.is_empty() {
        return Err(Error::new("no command"));
    }
    Ok(Some(o))
}

fn main() -> ExitCode {
    let options = match parse_args() {
        Ok(Some(o)) => o,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprint!("inktex-recognizer: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("inktex-recognizer: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(o: &Options) -> Result<(), Error> {
    match o.command.as_str() {
        "recognize" => recognize(o),
        "bench" => bench(o),
        "eval" => evaluate(o),
        "render" => render_file(o),
        "models" => {
            for m in manifest::discover() {
                let m2 = &m.manifest;
                println!(
                    "{}\t{}\t{}\t{}",
                    m2.id,
                    m2.name,
                    m2.license,
                    m.dir.display()
                );
            }
            Ok(())
        }
        "backends" => {
            for b in backend::backends() {
                let state = if b.available {
                    "available"
                } else {
                    "not built"
                };
                println!("{}\t{state}\t{}", b.id, b.description);
            }
            Ok(())
        }
        "serve" => serve(o),
        other => Err(Error::new(format!("unknown command {other:?}"))),
    }
}

/// The model and whether the GPU may be used, from the options and the
/// user's settings.
fn model(o: &Options) -> Result<(Option<Model>, bool), Error> {
    let settings = inktex_recognizer::settings();
    let model = manifest::choose(
        o.model.as_deref(),
        settings.recognition.model.as_deref(),
        o.backend != BackendChoice::Stub,
    )?;
    Ok((model, settings.recognition.gpu))
}

/// An input file: ink (rendered as the model expects) or an image.
enum Input {
    Ink(Vec<Stroke>, Option<String>),
    Image(GrayImage),
}

fn read_input(path: &Path) -> Result<Input, Error> {
    let err = |e: &dyn std::fmt::Display| Error::new(format!("{}: {e}", path.display()));
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        let img = image::open(path).map_err(|e| err(&e))?.to_luma8();
        let (width, height) = img.dimensions();
        return Ok(Input::Image(GrayImage {
            width,
            height,
            pixels: img.into_raw(),
        }));
    }
    let text = std::fs::read_to_string(path).map_err(|e| err(&e))?;
    let f = InkFile::parse(&text).map_err(|e| err(&e))?;
    Ok(Input::Ink(f.to_strokes().map_err(|e| err(&e))?, f.label))
}

fn run_input(
    r: &mut Recognizer,
    input: &Input,
    max: usize,
) -> Result<Vec<backend::Candidate>, Error> {
    match input {
        Input::Ink(strokes, _) => {
            let refs: Vec<&Stroke> = strokes.iter().collect();
            r.recognize_strokes(&refs, max)
        }
        Input::Image(img) => r.recognize_image(img, max),
    }
}

fn recognize(o: &Options) -> Result<(), Error> {
    let (model, gpu) = model(o)?;
    let mut r = Recognizer::load(o.backend, model.as_ref(), o.threads, gpu)?;
    let mut failed = false;
    for path in &o.files {
        let input = read_input(path)?;
        let candidates = run_input(&mut r, &input, o.max)?;
        let label = match &input {
            Input::Ink(_, label) => label.as_deref(),
            Input::Image(_) => None,
        };
        let best = candidates.first().map(|c| c.latex.as_str()).unwrap_or("");
        let mark = match label {
            Some(l) if l == best => "\tok",
            Some(_) => {
                failed = true;
                "\tMISMATCH"
            }
            None => "",
        };
        println!("{}\t{best}{mark}", path.display());
        for c in candidates.iter().skip(1) {
            println!("\t{}\t{:.3}", c.latex, c.score);
        }
        if let Some(l) = label.filter(|l| *l != best) {
            println!("\texpected: {l}");
        }
    }
    if failed {
        Err(Error::new("some results differ from their labels"))
    } else {
        Ok(())
    }
}

/// The ink files named, directories searched for .json files, sorted.
fn ink_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>, Error> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Error> {
        let entries =
            std::fs::read_dir(dir).map_err(|e| Error::new(format!("{}: {e}", dir.display())))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out)?;
            } else if path.extension().is_some_and(|e| e == "json") {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut found = Vec::new();
            walk(p, &mut found)?;
            found.sort();
            out.extend(found);
        } else {
            out.push(p.clone());
        }
    }
    Ok(out)
}

fn evaluate(o: &Options) -> Result<(), Error> {
    use inktex_recognizer::eval::{Sample, summarize};
    let files = ink_files(&o.files)?;
    if files.is_empty() {
        return Err(Error::new("no ink files given"));
    }
    let (model, gpu) = model(o)?;
    let mut r = Recognizer::load(o.backend, model.as_ref(), o.threads, gpu)?;
    let mut samples = Vec::new();
    let mut unlabelled = 0;
    let mut warmed = false;
    for path in &files {
        let input = read_input(path)?;
        let Input::Ink(_, Some(label)) = &input else {
            unlabelled += 1;
            continue;
        };
        if !warmed {
            // The first run sets up the runtime; it is not timed.
            run_input(&mut r, &input, 1)?;
            warmed = true;
        }
        let t = Instant::now();
        let candidates = run_input(&mut r, &input, o.max)?;
        let sample = Sample {
            label: label.clone(),
            candidates: candidates.into_iter().map(|c| c.latex).collect(),
            millis: t.elapsed().as_secs_f64() * 1000.0,
        };
        let mark = if sample.exact() {
            "ok"
        } else if sample.normalized() {
            "ok (normalized)"
        } else if sample.in_candidates() {
            "MISS (in candidates)"
        } else {
            "MISS"
        };
        if o.all || !sample.normalized() {
            println!("{}	{mark}", path.display());
            if !sample.exact() {
                println!(
                    "	wanted	{}
	got	{}",
                    sample.label,
                    sample.best()
                );
            }
        }
        samples.push(sample);
    }
    let s = summarize(&samples);
    let pct = |n: usize| {
        if s.count == 0 {
            0.0
        } else {
            100.0 * n as f64 / s.count as f64
        }
    };
    println!();
    println!(
        "model {} ({}, {}), {} threads",
        if r.model_id().is_empty() {
            "-"
        } else {
            r.model_id()
        },
        r.backend_id(),
        r.placement(),
        o.threads
    );
    print!("{} labelled files", s.count);
    if unlabelled > 0 {
        print!(" ({unlabelled} without a label, skipped)");
    }
    println!();
    let row = |name: &str, n: usize| println!("{name:<17}{n:>6}  {:5.1}%", pct(n));
    row("exact", s.exact);
    row("normalized", s.normalized);
    row(&format!("in {} candidates", o.max), s.in_candidates);
    println!(
        "{:<25}{:5.1}%",
        "token error rate",
        100.0 * s.token_error_rate
    );
    println!(
        "time per formula  mean {:.0} ms, median {:.0} ms, 90% within {:.0} ms",
        s.mean_ms, s.median_ms, s.p90_ms
    );
    Ok(())
}

fn bench(o: &Options) -> Result<(), Error> {
    let (model, gpu) = model(o)?;
    let t = Instant::now();
    let mut r = Recognizer::load(o.backend, model.as_ref(), o.threads, gpu)?;
    println!(
        "backend {} ({}) model {} threads {}: loaded in {} ms",
        r.backend_id(),
        r.placement(),
        if r.model_id().is_empty() {
            "-"
        } else {
            r.model_id()
        },
        o.threads,
        t.elapsed().as_millis()
    );
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    for path in &o.files {
        let input = read_input(path)?;
        run_input(&mut r, &input, o.max)?; // warm-up
        let rss_before = rss_kib();
        let mut total = Duration::ZERO;
        let mut sums = [0.0f64; 3];
        let mut tokens = 0;
        for _ in 0..o.repeat {
            let t = Instant::now();
            run_input(&mut r, &input, o.max)?;
            total += t.elapsed();
            if let Some(tm) = r.last_timings() {
                sums[0] += ms(tm.preprocess);
                sums[1] += ms(tm.encode);
                sums[2] += ms(tm.decode);
                tokens = tm.tokens;
            }
        }
        let n = o.repeat as f64;
        if let (Some(before), Some(after)) = (rss_before, rss_kib()) {
            // Steady-state recognition should not grow memory.
            println!(
                "{}\tresident {} MiB after warm-up, {:+} KiB after {} runs",
                path.display(),
                before / 1024,
                after as i64 - before as i64,
                o.repeat
            );
        }
        println!(
            "{}\t{:.0} ms total\t(preprocess {:.0}, encode {:.0}, decode {:.0} for {tokens} tokens = {:.1} ms/token)",
            path.display(),
            ms(total) / n,
            sums[0] / n,
            sums[1] / n,
            sums[2] / n,
            if tokens > 0 {
                sums[2] / n / tokens as f64
            } else {
                0.0
            },
        );
    }
    Ok(())
}

/// This process's resident memory in KiB (Linux), if known.
fn rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()
}

fn render_file(o: &Options) -> Result<(), Error> {
    let [input, output] = &o.files[..] else {
        return Err(Error::new("render needs an ink file and an output PNG"));
    };
    let opts = match &o.model {
        Some(spec) => manifest::find(spec)?.manifest.render_options(),
        None => render::RenderOptions::default(),
    };
    let Input::Ink(strokes, _) = read_input(input)? else {
        return Err(Error::new("render needs an ink (.json) file"));
    };
    let refs: Vec<&Stroke> = strokes.iter().collect();
    let img = render::render(&refs, &opts).ok_or_else(|| Error::new("no ink"))?;
    image::GrayImage::from_raw(img.width, img.height, img.pixels)
        .expect("buffer matches dimensions")
        .save(output)
        .map_err(|e| Error::new(format!("{}: {e}", output.display())))
}

fn serve(o: &Options) -> Result<(), Error> {
    let service = Service::new(service::Config {
        backend: o.backend,
        model: o.model.clone(),
        threads: o.threads,
    });
    let activity = service.activity();
    let conn = zbus::block_on(async {
        zbus::connection::Builder::session()
            .name(service::BUS_NAME)
            .serve_at(service::OBJECT_PATH, service)
            .build()
            .await
    })
    .map_err(|e| {
        Error::new(format!(
            "cannot serve {} on the session bus: {e}",
            service::BUS_NAME
        ))
    })?;
    // Requests are served by zbus's own threads; this one only watches for
    // idleness, so a large model does not stay in memory forever.
    //
    // Exiting must not lose a call already routed here
    // (doc/formal/RecognizerIdle.tla): first release the name, so the bus
    // sends new calls to a freshly activated instance; its reply comes
    // after every call routed here before the release. Then drain: exit
    // once no request runs and none has started for DRAIN_SECS, which
    // covers the delay between reading a call and starting its handler.
    const DRAIN_SECS: u64 = 2;
    let mut released_at: Option<u64> = None;
    loop {
        std::thread::sleep(Duration::from_millis(250));
        if o.idle_timeout == 0 {
            continue;
        }
        let now = service::now_secs();
        let idle = activity.idle_secs(now);
        match released_at {
            None if idle >= o.idle_timeout => {
                eprintln!("inktex-recognizer: idle");
                // Tests widen the window between deciding and acting.
                if let Some(ms) = backend::test_knob("INKTEX_TEST_IDLE_PAUSE_MS") {
                    std::thread::sleep(Duration::from_millis(ms));
                }
                if let Err(e) = zbus::block_on(conn.release_name(service::BUS_NAME)) {
                    // Without the name, nothing new can arrive anyway.
                    eprintln!("inktex-recognizer: releasing the bus name: {e}");
                }
                released_at = Some(service::now_secs());
            }
            Some(at) if idle >= DRAIN_SECS && now.saturating_sub(at) >= DRAIN_SECS => {
                return Ok(());
            }
            _ => {}
        }
    }
}
