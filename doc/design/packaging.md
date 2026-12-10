# Packaging

## Principles

- **The base install depends only on libraries that distributions already
  ship.** It must be acceptable to Debian, Fedora and Arch packaging as is.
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
| `inktex-fcitx5` | fcitx5 addon `.so` and addon config | fcitx5 |
| `inktex-recognizer` | Recognizer service, CPU backend | libonnxruntime |
| `inktex-model-small` | Default small model | — |
| `inktex-pad` | GTK4 layer-shell pad (KDE, wlroots, X11) | gtk4, gtk4-layer-shell |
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

- **Workspace:** a single Cargo workspace for the core, IBus frontend,
  recognizer and pad, plus a CMake project for the fcitx5 addon that links
  the core's C ABI.
- **Offline builds:** the build must work offline from vendored crates, as
  distribution builds require.
