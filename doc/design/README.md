# InkTeX design

InkTeX is an input method for entering mathematics. It has two modes:

- **Ink mode**: the user draws a formula with a stylus, a touchscreen or a
  mouse, and InkTeX recognizes it as LaTeX.
- **TeX mode**: the user types LaTeX commands such as `\alpha` or `\to`, and
  InkTeX converts them to Unicode (`α`, `→`), with a preedit and candidates.

Both modes commit text into whatever application has focus, through the
platform's normal input method machinery.

## Requirements

- **Linux desktops:** GNOME, KDE Plasma and wlroots-based compositors (sway,
  Hyprland, river and others) are all first-class targets. X11 sessions should
  work but are not the design driver.
- **Local recognition:** works offline, with no cloud dependency.
- **Inference is the user's choice:** a quantized CPU model by default;
  GPU and NPU acceleration and larger models are optional.
- **Distribution packaging:** the base install depends only on libraries that
  distributions already ship.
- **Portable core:** Windows, macOS, Android and iOS frontends can be added
  later on the same core without rewriting it.

## Non-goals (for now)

- Cloud recognition services.
- Full document editing. InkTeX produces formulas and symbols, not documents.
- Recognizing general handwriting (non-math text).

## Documents

| Document | Contents |
|---|---|
| [architecture.md](architecture.md) | Components, process model, IPC |
| [input-modes.md](input-modes.md) | How the user interacts with TeX mode and ink mode |
| [structured-input.md](structured-input.md) | Matrices, multi-line derivations, long proofs and e-ink |
| [../formal/](../formal/README.md) | TLA+ models of concurrent protocols, checked with TLC |
| [extensions.md](extensions.md) | How others extend InkTeX: data, D-Bus services, sandboxed scripts |
| [desktop-integration.md](desktop-integration.md) | IBus and fcitx5 frontends, and how the drawing pad avoids taking focus on each desktop |
| [recognition.md](recognition.md) | Ink-to-LaTeX models, datasets and licensing |
| [inference-backends.md](inference-backends.md) | CPU, GPU and NPU backends, and how one is selected |
| [packaging.md](packaging.md) | How InkTeX is split into packages, and what each depends on |
| [platforms.md](platforms.md) | Notes for future Windows, macOS, Android and iOS frontends |
| [testing.md](testing.md) | Unit and integration test suites, isolation and fixtures |
| [open-questions.md](open-questions.md) | Unverified assumptions and the risks they carry |

## Milestones

1. **Core and IBus engine:** the Rust core and TeX mode, behind an IBus
   engine, working on GNOME. The core includes the ink document model with
   its structure extension points (see
   [structured-input.md](structured-input.md#staging)).
2. **Recognizer service:** a command-line tool and D-Bus service that turns
   strokes into LaTeX. It runs an existing open model on the CPU and on the GPU
   (through Vulkan), and records how long recognition takes on each.
   In place: `inktex-recognizer` with TexTeller through ONNX Runtime, D-Bus
   activation, and `bench`; the encoder runs on the GPU when ONNX Runtime
   has the WebGPU provider, which distribution builds lack.
3. **fcitx5 addon:** the same core behind fcitx5, tested on KDE Plasma and
   sway. The addon is in place and tested inside fcitx5 and end to end
   under headless sway and headless KWin, on Debian and Fedora.
4. **Drawing pads:** a layer-shell pad for KDE and wlroots, a GNOME Shell
   extension pad for GNOME, and the commit-on-refocus fallback.
   In place: the layer-shell pad with fcitx5, tested under headless sway
   and KWin, and the GNOME Shell extension pad with IBus, tested under
   headless GNOME Shell.
5. **InkTeX's own model:** a small recognition model trained for CPU use and
   shaped so that it can also run on an NPU.
6. **Structured input:** layout analysis, assembly and pad structure
   hints, built on the extension points from milestone 1.
7. **Evaluation set:** formulas, matrices and multi-line derivations drawn
   with pen, touch, mouse and touchpad,
   used to measure accuracy across all of these.
