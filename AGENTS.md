# AGENTS.md: InkTeX contributor guide

This guide is for humans and LLM-driven agents working on InkTeX. Keep it
in step with the code: if a change breaks a rule here, or changes a layer
boundary or build invariant, update this file in the same commit.

The design lives in [`doc/design/`](doc/design/README.md). It is the
reference for *what* InkTeX does. This file covers *how* to work on it.

## Source layout

```
crates/inktex-core/     platform-independent core (Rust; sync, no I/O)
  src/symbols.rs        TeX command → Unicode table (data/symbols.tsv)
  src/tex.rs            TeX mode state machine
  src/ink.rs            ink document model, layout and assembly stages
  src/preview.rs        LaTeX candidate → readable Unicode line (the pads show it)
  src/placement.rs      the pad's position and size: limits, staying on screen
  src/render.rs         ink → grayscale image (what every backend sees)
  src/keysym.rs         X keysyms → core keys (IBus and fcitx5 both use them)
  src/session.rs        ink session: recognition requests, stale results, candidates
  src/shortcut.rs       accelerators (<Control>z) matched against X keysyms
  src/padkeys.rs        the keys the pad holds (undo, 1-9, Enter, Escape, Shift)
  src/erase.rs          erasing with a stroke: scribbles, eraser paths
  src/tablet.rs         pen capture: which devices, their events, the mapping
  src/formula.rs        formulas as images: the LaTeX document, what is refused
  src/view.rs           the canvas as a view of the ink: leaning on edges, panning
crates/inktex-config/   the settings file (config.toml): format, reading, writing
crates/inktex-ibus/     IBus frontend (Rust, zbus; no libibus)
  src/address.rs        finding ibus-daemon's bus
  src/wire.rs           IBus serialized objects
  src/keys.rs           keysyms → core keys
  src/engine.rs         Factory / Engine / Service objects
crates/inktex-capi/     C ABI of the core (staticlib + cbindgen header)
crates/inktex-pad/      drawing pad (GTK4, wlr-layer-shell)
  src/ink.rs            ink session, recognition and commits (both pads)
  src/window.rs         the pad as a window or layer surface
  src/shell.rs          org.inktex.Ink1 for the GNOME Shell extension
  src/dbus.rs           Recognizer1 and Frontend1 clients
  src/claims.rs         the pad's keys, claimed from the input method
  src/placement.rs      remembering where the pad was left, and the pin
  src/pen.rs            the captured pen: opening and grabbing its devices
  src/formula.rs        drawing a formula as an image (LaTeX or MathJax)
crates/inktex-settings/ settings window (GTK4), edits the settings file
crates/inktex-recognizer/  recognizer service and CLI (Rust; owns all ML code)
  src/manifest.rs       model directories and model.toml
  src/preprocess.rs     rendered region → model input tensor
  src/detok.rs          byte-level BPE token ids → text
  src/backend.rs        Backend trait, stub backend
  src/onnx.rs           ONNX Runtime backend (only module that uses ort)
  src/draft.rs          greedy decoding that checks a draft (the last answer)
  src/beam.rs           beam search (several candidates)
  src/service.rs        org.inktex.Recognizer1
  src/eval.rs           measuring recognition: normalizing, token error rate
frontends/fcitx5/       fcitx5 addon (C++20 over the C ABI) and its test
frontends/gnome-shell/  GNOME Shell extension: the pad's drawing on GNOME;
                        prefs.js opens inktex-settings
dist/                   files installed as-is or after configure_file
  models/               model manifests (weights are downloaded, not committed)
doc/design/             design documents
doc/man/                manual pages (roff), installed by CMake
doc/formal/             TLA+ models of concurrent protocols (TLC)
tests/containers/       Containerfiles for building and testing on other distributions
tests/integration/      integration tests (Python + gi) and their helpers
                        (gnomesession.py: the headless GNOME Shell setup)
  protocols/            Wayland protocol files the helpers need
tests/data/ink/         labelled ink fixtures (ink file format)
tests/capi/             the C ABI used from plain C
tests/tools/            tests of the tools (InkML conversion, eval)
tests/data/inkml/       InkML samples written for the tests
tools/                  generators (symbol table), model fetch and quantize,
                        InkML conversion
CMakeLists.txt          top-level build: Corrosion for Rust, CPack, CTest
```

## Build and test

```sh
cmake -S . -B build -G Ninja
cmake --build build
ctest --test-dir build -L unit          # fast; no daemons
ctest --test-dir build -L integration   # real daemons; exit 77 = skipped
cargo test --workspace                  # unit tests without CMake
cargo clippy --workspace --all-targets  # must be clean
ctest --test-dir build -L memcheck      # C/C++ tests under Valgrind
tools/memcheck.sh                       # Rust unit tests under Valgrind
tools/miri.sh                           # C ABI unit tests under Miri (nightly)
```

`tools/container-test.sh` runs the build and the whole suite on Fedora in
a container (see `doc/design/testing.md`); run it before changing build
files or dependencies.

A sanitizer build checks the C and C++ code with ASan, LSan and UBSan:

```sh
cmake -S . -B build-asan -G Ninja -DINKTEX_SANITIZE=address,undefined
cmake --build build-asan && ctest --test-dir build-asan
```

Run both before changing the C ABI or the fcitx5 addon, and `tools/miri.sh`
before changing the C ABI.

Concurrent protocols are modelled in TLA+ (`doc/formal/`). Changing one
(for example the recognizer's idle exit) means changing its specification
too, and checking it: `tools/check-models.sh path/to/tla2tools.jar`.

The `recognizer_model` test needs a model: run `tools/fetch-texteller.sh`
or set `INKTEX_TEST_MODEL` to a model directory; otherwise it is skipped.

To try the IBus engine by hand inside a running IBus session:

```sh
cargo run -p inktex-ibus      # registers with the running ibus-daemon
ibus engine inktex            # select it; switch back with your usual engine
```

## Rules

### Layering
- **Settings live in one file, read through inktex-config.** A new setting
  goes in its format there (with a default, so old files still work), in
  `inktex-settings`, and in `inktex-settings(1)`; programs read it again
  when the file changes rather than needing a restart.
- **inktex-core is synchronous and does no I/O.** No async, no D-Bus, no
  files, no threads. Frontends translate framework events into core calls.
  This keeps the core usable from fcitx5 (in-process C++), from future
  TSF/IMK/Android shells, and from tests.
- **Logic lives in the core; frontends are thin.** If a frontend needs a
  decision (what to commit, what to show), add it to the core and test it
  there.
- **Layout and assembly are core stages.** The recognizer always sees one
  region at a time (see `doc/design/structured-input.md`).
- **The ink document is the only copy of the strokes.**
- **ML stays in inktex-recognizer.** Rendering is in the core (every
  backend sees the same image); everything model-specific comes from the
  model's `model.toml`, not code. `ort` is used only in `onnx.rs`.

### Wire formats
- D-Bus interfaces are versioned (`org.inktex.Recognizer1`). Add optional
  fields in `a{sv}` extras; an incompatible change is a new interface
  number, never an in-place edit.
- Stroke data carries `STROKE_FORMAT_VERSION`.
- IBus structures in `wire.rs` follow IBus's own serialize functions field
  for field; their unit tests pin the signatures.

### Languages and toolchains
- **Rust:** edition 2024, toolchain pinned in `rust-toolchain.toml`,
  `rust-version` in `Cargo.toml` is the minimum supported version. `unsafe`
  is denied workspace-wide; `inktex-capi` is the one exception, and uses
  it only to dereference handles crossing the boundary.
- **C++:** C++20 or newer (`CMAKE_CXX_STANDARD 20`, no extensions).
- **JavaScript:** only the GNOME Shell extension, as GJS ES modules. It
  draws, makes D-Bus calls, and inserts what the IBus engine did not take
  through the shell's input method; its preferences (`prefs.js`) only open
  `inktex-settings`. The ink and every other decision stay in
  `inktex-pad --shell`. `shell-version` in its `metadata.json` lists only
  versions the `gnome_shell` test has run on.
- **Dependencies:** prefer crates Debian already packages, with version
  floors no higher than Debian's (see `doc/design/packaging.md`). Anything
  heavy or vendor-specific goes behind an off-by-default feature.

### Tests
- **Unit tests** (`cargo test`) cover core behaviour, including property
  tests for state machines and snapshot tests for wire formats. They never
  start daemons or touch the user's session.
- **Integration tests** (`tests/integration/*_test.py`) start real daemons,
  isolated with `inktest.py`: a temporary HOME and XDG dirs, a private
  D-Bus, no inherited display or IBus address, and every process stopped at
  exit. A missing tool means exit code 77 (skipped), never a failure.
- When debugging by hand, also isolate: never start daemons on the user's
  session bus or IBus.
- Every behaviour change comes with a test that fails without it.

### Documentation
- **User-facing docs stay current.** A change users can notice updates, in
  the same commit:
  - the man pages in `doc/man/`: `inktex(7)` for input method behaviour,
    one section 1 page per program (options, environment, files, exit
    status)
  - `README.md` (status, building, trying it)
  - the design docs
- New programs get a man page when they are added: add it to
  `INKTEX_MANPAGES` in `CMakeLists.txt` (configuring fails if a page in
  `doc/man/` is missing there). Pages are plain roff. In the source, the
  `.TH` date and version are left empty (`""` and `"InkTeX"`); the build
  stamps the installed copies. The `man_*` tests check them with
  `groff -ww` and CHECKSTYLE.
- Docs describe the design in the present tense. Keep out machine-specific
  details, quotes from discussions, and dated history ("decided on …").
  Unverified assumptions go in `doc/design/open-questions.md`.

### Data and licensing
- Code is `MIT OR Apache-2.0`. Third-party data keeps its own license file
  next to it (for example `crates/inktex-core/data/LICENSE.julia`).
- The symbol table is generated: change `tools/gen-symbols.py` or the
  overlay mechanism, not `symbols.tsv` by hand.
