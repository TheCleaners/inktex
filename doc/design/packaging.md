# Packaging

## Principles

- **InkTeX publishes its own packages first.** It builds `.deb` and `.rpm`
  packages with CPack, plus recipes for COPR, AUR, Alpine and pkgsrc.
  Signed apt and dnf repositories are served from GitHub Pages. Inclusion
  in distribution archives is a later goal, and the build must not get in
  its way.
- **The base install links only system libraries that distributions
  already ship,** such as ONNX Runtime, GTK4, gtk4-layer-shell, IBus and
  fcitx5. Rust crates are vendored for the project's own packages. For
  Debian's archive, every crate must also be packaged. The base dependency
  set is chosen so that `ort` and `ort-sys` are the only crates missing
  there.
- **Anything heavy, vendor-specific or restrictively licensed is an
  optional, separate package.** This covers GPU and NPU runtimes, large
  models, and models trained on non-commercial data.
- **Frontends must be installed on the host system.** IBus engines and
  fcitx5 addons are loaded or launched by host processes.

## Package split

| Package | Contents | Depends on |
|---|---|---|
| `inktex-common` | Symbol tables, default config, D-Bus service files | — |
| `inktex-ibus` | IBus engine binary and component XML | ibus |
| `inktex-fcitx5` | fcitx5 addon `.so` (`$libdir/fcitx5`), addon and input method descriptors (`share/fcitx5/{addon,inputmethod}`); CMake component `fcitx5` | fcitx5 |
| `inktex-recognizer` | Recognizer service and command-line tool (bindir), D-Bus activation file, CPU backend; CMake component `recognizer` | libonnxruntime |
| `inktex-model-small` | Default small model | — |
| `inktex-pad` | GTK4 layer-shell pad (KDE, wlroots, X11) and the settings window `inktex-settings` with its desktop entry, bindir; CMake component `pad` (built when GTK 4 and gtk4-layer-shell are found, `-DINKTEX_PAD=ON\|OFF\|AUTO`); Rust crates `gtk4` 0.11 and `gtk4-layer-shell` 0.8, as in Debian | gtk4, gtk4-layer-shell |
| `gnome-shell-extension-inktex` | GNOME pad extension | gnome-shell |
| `inktex-backend-vulkan` | Vulkan or WebGPU backend | Vulkan loader |
| `inktex-backend-cuda`, `-rocm`, `-openvino` | Vendor backends | vendor runtimes (outside distribution repos) |
| `inktex-model-large` | TexTeller (or successor) weights | — |

A meta-package or desktop-specific task pulls in the right frontend and pad:
- **GNOME:** `inktex-ibus` and the Shell extension.
- **KDE and wlroots:** `inktex-fcitx5` and `inktex-pad`.

## Models

- **Size:** model weights can be large. The large model can either be
  packaged or downloaded on first use into the user's data directory, with
  checksum verification. Distribution packages may prefer the download
  route for the large model.
- **Licenses:** each model carries its own license file, and the recognizer
  shows it in `ListModels`.

## Flatpak and other sandboxes

- **The input method itself cannot be a Flatpak.** Frontends must live on
  the host, because the IBus daemon and fcitx5 load them.
- **The pad and recognizer could be packaged as Flatpaks** and talk to the
  host frontend over D-Bus. Native packages come first. Flatpak is optional
  later.

## Build

- **Top-level build:** a CMake project builds everything. It builds the
  Cargo workspace (core, IBus frontend, recognizer, pad) through corrosion,
  and builds the fcitx5 C++ addon against the core's C ABI. CPack
  components map onto the package split above.
- **Source layout:**
  - Distribution files live under `dist/`: D-Bus service files, IBus
    component XML, desktop and metainfo files, icons, man pages, distro
    recipes, and the repository scripts.
  - Desktop and app IDs use the `io.github.thecleaners.inktex` prefix.
  - D-Bus interfaces use `org.inktex.*`.
- **Offline builds:** the build must work offline from vendored crates, as
  distribution builds require.
