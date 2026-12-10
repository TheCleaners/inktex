# Desktop integration (Linux)

GNOME, KDE Plasma and wlroots compositors are all required targets. They
differ in two ways: which input method framework they support, and how a
window can accept pointer or touch input without taking keyboard focus.

## Summary

| Desktop | Framework | Frontend | Pad host | Pad focus mechanism |
|---|---|---|---|---|
| GNOME (Mutter) | IBus (built into gnome-shell) | inktex-ibus | GNOME Shell extension | Drawn as shell chrome, so it never takes focus |
| KDE Plasma (KWin) | fcitx5 via input-method-v1 (IBus also works) | inktex-fcitx5 | GTK4 + gtk4-layer-shell app | Layer surface with `keyboard_interactivity = none` |
| wlroots (sway, Hyprland, …) | fcitx5 via input-method-v2 | inktex-fcitx5 | GTK4 + gtk4-layer-shell app | Layer surface with `keyboard_interactivity = none` |
| X11 | IBus or fcitx5 | either | GTK app | X11 input hint false (`accept-focus = false`) |
| Anything else | — | — | ordinary window | Commit on refocus, plus copy to clipboard |

The table needs two frontends and two pad hosts, all backed by one core.

## Frontends

### IBus (GNOME)
- **GNOME needs IBus.** On Wayland, Mutter only supports IBus: gnome-shell
  itself is the IBus client and speaks text-input-v3 to applications. A
  GNOME frontend must therefore be an IBus engine.
- **How the engine is registered:**
  - An engine is a separate process. ibus-daemon starts it from a
    component XML file in the system IBus data directory. There is no
    per-user component directory.
  - For development, the engine can register its component at runtime
    when started by hand. `ibus engine inktex` then selects it, without
    installing anything system-wide.

### fcitx5 (KDE Plasma, wlroots)
- **fcitx5 reaches both desktops:**
  - On KDE Plasma Wayland, KWin launches fcitx5 as its "virtual keyboard"
    over input-method-v1.
  - On wlroots compositors, fcitx5 speaks input-method-v2.
- **How engines are loaded:** fcitx5 engines are C++ addons loaded into the
  fcitx5 process. inktex-fcitx5 is therefore a small C++ layer over the core's
  C ABI, following the same pattern as fcitx5-mozc and fcitx5-rime.
- **IBus on Plasma:** IBus also runs on Plasma Wayland, so inktex-ibus is a
  fallback there. fcitx5 is the primary path on KDE because it is the
  framework Plasma users already run.

### Direct input-method-v2 (optional, later)
A standalone input-method-v2 client could serve wlroots users who run no
framework at all. It is not planned, because fcitx5 already covers wlroots.

## The drawing pad and keyboard focus

- **The problem:** the pad is a surface the user clicks or touches. On
  Wayland, an ordinary toplevel window takes keyboard focus when it is
  clicked. When that happens, the target application's input context focuses
  out, and committed text has nowhere to go.
- **The solution:** each desktop has its own way to make a surface that
  takes pointer and touch input but never takes keyboard focus. Every pad
  host uses that mechanism, and the commit-on-refocus fallback covers
  everything else.

### GNOME: Shell extension pad
- **Mutter supports none of the usual mechanisms:** there is no
  layer-shell, no input-method-v2, no input-panel surface, and no
  virtual-keyboard protocol.
- **How the on-screen keyboard does it:** GNOME's own on-screen keyboard
  avoids the problem by being a Clutter actor inside gnome-shell. InkTeX
  does the same.
- **The pad extension:**
  - Adds an `St.DrawingArea` as chrome through `Main.layoutManager`.
  - Never calls `grab_key_focus()` or `pushModal()`, so focus stays with
    the application.
  - Sends strokes to the active frontend over D-Bus. The engine does the
    commit, which also reaches XWayland and IM-module clients.
- **Costs:**
  - The extension API changes with GNOME releases, so the extension needs
    maintenance for each supported GNOME version.
  - Publishing on extensions.gnome.org requires review.
- **Keep the extension small:** canvas, candidate strip and D-Bus calls
  only. No recognition logic lives in it.

### KDE Plasma and wlroots: layer-shell pad
- **The surface:** both KWin and wlroots implement `wlr-layer-shell`. A
  layer surface with `keyboard_interactivity = none` takes pointer and touch
  input but never keyboard focus.
- **The app:** one GTK4 app using gtk4-layer-shell covers both desktops.
  It anchors to an edge or floats, and the user can drag to move it.
- **Alternative on KDE:** a `zwp_input_panel_v1` surface owned by the input
  method process. This is the path fcitx5-osk uses. It is only available to
  the process KWin launched, so it would mean drawing the pad inside fcitx5.
  The layer-shell app is preferred because the same code serves wlroots.

### X11
- Set the window's input hint to false (`gtk_window_set_accept_focus(FALSE)`
  in GTK3, `Qt::WindowDoesNotAcceptFocus` in Qt). This is how X11 on-screen
  keyboards work.
- GTK4 has no accept-focus property, so the X11 pad may need GTK3 or raw
  Xlib hints.

### Fallback everywhere: commit on refocus
For hosts where none of the above apply, or when they fail at runtime:

1. When the pad opens, the frontend records the target input context.
2. When the user picks a candidate, the frontend queues the text instead of
   committing it immediately.
3. On the next focus-in (when the pad closes or the user clicks back), the
   frontend commits the queued text after a short delay.
   - On Wayland, any context counts as the target, because some compositors
     allocate a new context on refocus.
4. "Copy LaTeX" puts the result on the clipboard. The pad has focus at this
   moment, so it is allowed to set the clipboard on Wayland.

IBus's own emoji picker uses this same strategy.

## Approaches that do not work

- **Virtual keyboard injection** (libei, the RemoteDesktop portal, the
  virtual-keyboard protocol). These send keycodes, not text. Arbitrary
  Unicode and LaTeX strings cannot be typed reliably that way, and several
  compositors refuse keysyms that are not in the current keymap.
- **Committing from the pad process directly.** Only the input method
  frontend holds the input context. The pad has to go through it.
