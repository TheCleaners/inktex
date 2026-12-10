# InkTeX

Draw math, get LaTeX.

InkTeX is an input method for entering mathematics. It works in any application
that accepts text input.

- **Ink mode:** draw a formula with a stylus, a touchscreen or even a mouse,
  and InkTeX recognizes it as LaTeX. You can insert the result as LaTeX
  source or as Unicode.
- **TeX mode:** type LaTeX commands and get Unicode as you go: `\alpha` → `α`,
  `\to` → `→`, `x^2` → `x²`.

Recognition runs locally. It uses the CPU by default, with optional GPU and
NPU backends.

## Status

InkTeX is at the design stage. There is no usable release yet.

## Platforms

- **Linux, first:**
  - GNOME, through IBus.
  - KDE Plasma and wlroots compositors (sway, Hyprland, …), through fcitx5.
- **Planned:** Windows, macOS, Android and iOS, built on the same core.

## Design

The design documents are in [`doc/design/`](doc/design/README.md):

- [Architecture](doc/design/architecture.md)
- [Input modes](doc/design/input-modes.md)
- [Desktop integration](doc/design/desktop-integration.md)
- [Recognition](doc/design/recognition.md)
- [Inference backends](doc/design/inference-backends.md)
- [Packaging](doc/design/packaging.md)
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
