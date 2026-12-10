# InkTeX

Draw math, get LaTeX.

InkTeX is an input method for entering mathematics. It works in any application
that accepts text input.

- **TeX mode:** type LaTeX commands and get Unicode as you go: `\alpha` → `α`,
  `\to` → `→`, `x^2` → `x²`. *Available with IBus.*
- **Ink mode:** draw a formula with a stylus, a touchscreen or even a mouse,
  and insert it as LaTeX, or as Unicode where possible. *In development.*

Recognition will run locally, on the CPU by default, with optional GPU and
NPU backends.

## Status

Early development; there is no release yet. TeX mode works as an IBus
engine. Ink mode, the fcitx5 frontend and the drawing pads are next (see the
[milestones](doc/design/README.md#milestones)).

## Building

Requirements: CMake 3.25+, Corrosion, a Rust toolchain (the version is
pinned in `rust-toolchain.toml`), and IBus for the IBus engine.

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

Contributors: see [AGENTS.md](AGENTS.md).

## Usage

The manual pages describe how to use InkTeX:

- [`inktex(7)`](doc/man/inktex.7): the input method, its modes and keys
- [`inktex-ibus(1)`](doc/man/inktex-ibus.1): the IBus engine program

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
