# InkTeX

Draw math, get LaTeX.

InkTeX is an input method for entering mathematics. It works in any application
that accepts text input.

- **TeX mode:** type LaTeX commands and get Unicode as you go: `\alpha` → `α`,
  `\to` → `→`, `x^2` → `x²`. *Available with IBus.*
- **Ink mode:** draw a formula with a stylus, a touchscreen or even a mouse,
  and insert it as LaTeX, or as Unicode where possible. *Works with IBus
  and fcitx5, on GNOME, KDE Plasma and wlroots compositors.*

Recognition runs locally, on the CPU, and the encoder on the GPU when ONNX
Runtime has the WebGPU provider (distribution builds do not yet); NPU
backends are planned.
Ink never leaves the machine.

## Status

Early development; there is no release yet. TeX mode works as an IBus
engine and as a fcitx5 addon. The recognizer turns ink into LaTeX from the
command line and over D-Bus, on the CPU. The drawing pad (`inktex-pad`)
works with fcitx5 and with IBus, and never takes the keyboard from the
application: on GNOME a Shell extension draws it, on KDE Plasma and
wlroots compositors it is a layer surface. Tested headless under GNOME
Shell (with a GTK entry, Firefox and Chromium), KWin and sway (see the
[milestones](doc/design/README.md#milestones)).

## Building

Requirements: CMake 3.25+, Corrosion, a Rust toolchain (the version is
pinned in `rust-toolchain.toml`), IBus for the IBus engine, and ONNX Runtime
(`libonnxruntime-dev` on Debian) for the recognizer. The fcitx5 addon needs
fcitx5's development files (`libfcitx5core-dev`, `fcitx5-modules-dev`) and
cbindgen, and is built when they are found (`-DINKTEX_FCITX5=ON|OFF|AUTO`).
The drawing pad needs GTK 4 and gtk4-layer-shell (`libgtk-4-dev`,
`libgtk4-layer-shell-dev`) and is built when they are found
(`-DINKTEX_PAD=ON|OFF|AUTO`).
Configure with `-DINKTEX_ONNXRUNTIME=OFF` to build without ONNX Runtime.
Debian unstable and Fedora 45 are tested; `tools/container-test.sh` builds
and tests on Fedora in a container.

```sh
cmake -S . -B build -G Ninja
cmake --build build
ctest --test-dir build -L unit
ctest --test-dir build -L integration
```

To try TeX mode in a running IBus session, without installing:

```sh
cargo run -p inktex-ibus    # registers with the running ibus-daemon
ibus engine inktex          # then type \alpha, x^2, \hat{x}, …
```

To try the fcitx5 addon, install it (`cmake --install build`, to the same
prefix as fcitx5, usually `/usr`) and restart fcitx5. The drawing pad
then works whatever the input method; for TeX mode, add InkTeX in
`fcitx5-configtool`.

To try the drawing pad with InkTeX installed for fcitx5 or IBus,
and a model fetched as below, run `inktex-pad` (or `cargo run -p inktex-pad`)
from a text field, draw, and click a candidate: it is inserted and the
pad closes. Its pin button keeps it open for several formulas, and
`inktex-pad --once` opens it for one whatever the pin. Bind it to a
shortcut to open it from anywhere. While the pad has ink, Ctrl+Z (a
setting) undoes the last stroke and Ctrl+Delete (a setting) clears it; while it shows candidates, 1 to 9 insert
one (each is numbered) and Enter the first, and Escape closes it unless
pinned. Scribble over ink, or draw with the pen's
side button or eraser end, to erase it. Right-click a candidate (or use
the pen's side button) to correct its LaTeX before it goes in. Hold Shift
while clicking a candidate (or pressing its number) to copy it as an
image, drawn by LaTeX or MathJax if either is installed; a setting pastes
it too. For a long formula, rest the pen at the pad's left or right edge
until the edge glows: the drawing slides that way. Or drag with Alt held
to move it. Drag the grip along its top to move it
and its bottom right corner to resize it; it remembers where you left it.
Its large-pad button fills most of the screen, to write bigger. With a
drawing tablet, "Capture the tablet's pen" in InkTeX Settings maps the
whole tablet onto the pad while it is open (the pad needs read access to
`/dev/input`; see `inktex-pad(1)`). To collect your handwriting as test data, turn on
"Save formulas for testing" in InkTeX Settings (`inktex-settings`): the
pad saves each formula you pick in `~/.local/share/inktex/recorded/` (see
`inktex-pad(1)`). On GNOME, install InkTeX (GNOME lists only
installed IBus engines), enable the extension with
`gnome-extensions enable inktex@thecleaners.github.io`, and log in again.
The pad then works with any input source; for TeX mode, add InkTeX under
Settings, Keyboard, Input Sources.

InkTeX Settings (`inktex-settings`, in the application list; on GNOME also
the extension's settings button) sets TeX mode's superscripts and
subscripts and candidates per page, the recognition model, the GPU, and
recording. Changes apply at once (see `inktex-settings(1)`).

To try recognition, fetch the TexTeller model (int8, about 540 MB,
Apache-2.0) and recognize the sample ink:

```sh
tools/fetch-texteller.sh    # installs to ~/.local/share/inktex/models
cargo run --release -p inktex-recognizer -- recognize tests/data/ink/*.json
```

The model is TexTeller converted to int8, with an fp16 encoder for the GPU,
published at [TheCleaners/texteller-int8-onnx](https://huggingface.co/TheCleaners/texteller-int8-onnx).
`tools/fetch-texteller.sh --fp32` installs TexTeller's original fp32 model
(about 1.3 GB) instead, from which `tools/quantize-model.py` makes the
int8 one.

To measure recognition on your own recordings (or any labelled ink),
`inktex-recognizer eval ~/.local/share/inktex/recorded` reports how many
come out right, the token error rate and the time per formula, and lists
the misses. `tools/inkml-to-ink.py` converts public InkML datasets
(MathWriting, CROHME) for it.

Contributors: see [AGENTS.md](AGENTS.md).

## Usage

The manual pages describe how to use InkTeX:

- [`inktex(7)`](doc/man/inktex.7): the input method, its modes and keys
- [`inktex-ibus(1)`](doc/man/inktex-ibus.1): the IBus engine program
- [`inktex-recognizer(1)`](doc/man/inktex-recognizer.1): the recognizer
  service and command-line tool

From a source checkout: `man -l doc/man/inktex.7`.

## Platforms

- **Linux, first:**
  - GNOME, through IBus.
  - KDE Plasma and wlroots compositors (sway, Hyprland, …), through fcitx5.
- **Planned:** Windows, macOS, Android and iOS, built on the same core.

## Design

The design documents are in [`doc/design/`](doc/design/README.md):

- [Architecture](doc/design/architecture.md)
- [Input modes](doc/design/input-modes.md)
- [Structured input](doc/design/structured-input.md)
- [Desktop integration](doc/design/desktop-integration.md)
- [Recognition](doc/design/recognition.md)
- [Inference backends](doc/design/inference-backends.md)
- [Packaging](doc/design/packaging.md)
- [Testing](doc/design/testing.md)
- [Extensions](doc/design/extensions.md)
- [Future platforms](doc/design/platforms.md)
- [Open questions](doc/design/open-questions.md)

## License

You can use InkTeX's code under either of these licenses, at your option:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

**Recognition models are licensed separately.** Each model ships with its
own license file. Some models trained on non-commercial datasets carry
non-commercial terms and are distributed as optional packages.

### Contribution

Unless you explicitly state otherwise, any contribution you intentionally
submit for inclusion in InkTeX will be dual licensed as above, without any
additional terms or conditions. This follows the Apache-2.0 definition of a
contribution.
