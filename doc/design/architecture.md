# Architecture

## Components

```
                ┌───────────────────────────────┐
                │          inktex-core           │   Rust library, C ABI
                │  TeX→Unicode table & matcher   │
                │  preedit / candidate state     │
                │  ink model (strokes, render)   │
                └──────────────┬────────────────┘
                               │ linked into
          ┌────────────────────┼─────────────────────┐
          ▼                    ▼                     ▼
   inktex-ibus           inktex-fcitx5         (future frontends:
   IBus engine           fcitx5 addon           TSF, IMK, Android,
   (Rust, zbus)          (thin C++ over C ABI)  iOS)
          │                    │
          └─────────┬──────────┘
                    │ D-Bus (session bus)
        ┌───────────┴──────────────┐
        ▼                          ▼
  inktex-recognizer           drawing pad
  (separate service;          (layer-shell GTK4 app, or
   pluggable backends)         GNOME Shell extension)
```

### inktex-core
- A Rust library with no dependency on any platform or framework.
- It contains:
  - the TeX→Unicode symbol table and the matcher that drives it (prefix
    search, superscripts and subscripts, combining accents)
  - the preedit and candidate state machine shared by all frontends
  - stroke data types and normalization, and rendering strokes to an image
    for recognition
  - the client side of the recognizer protocol
- It is reached from other languages through a C ABI, the `inktex-capi`
  crate: a static library plus a header generated with cbindgen
  (`inktex.h`, functions `inktex_tex_*`). The C++, Swift and Kotlin
  frontends link against it. uniffi bindings can be added later for Kotlin
  and Swift.
- The C ABI hands out opaque handles (`InktexTex *`), one per input
  context, freed by the caller. Strings it returns are owned by the handle
  and valid until the next call that changes it. Null handles are accepted
  and do nothing. It is the one crate allowed `unsafe`.
- Decisions frontends would otherwise each make live in the core: keysym
  translation (`keysym.rs`), the candidate label format, and which page of
  candidates is visible (`page_start`, `select_on_page`; candidate lists
  report clicks relative to the visible page).

### Frontends
- Each frontend is a thin adapter. It turns framework events (key press, focus
  in/out, candidate selection) into core calls, and turns core output into
  framework calls (update preedit, show candidates, commit text).
- **inktex-ibus** is written in Rust. It speaks the IBus engine D-Bus protocol
  directly using zbus, with no GObject or libibus dependency. librush, an
  existing Rust IBus engine, is the reference for the protocol details.
- **inktex-fcitx5** is a C++ `InputMethodEngineV2` addon
  (`frontends/fcitx5/`), built as a shared object that fcitx5 loads into its
  own process; fcitx5 has no out-of-process engines. It calls the core
  through the C ABI, keeps one handle per input context as an
  `InputContextProperty`, and shows only the visible page of candidates,
  since paging belongs to TeX mode. The Rust library's symbols stay private
  to the module.

### inktex-recognizer
- A separate process, started on demand through D-Bus activation. It loads
  its model on the first request and exits after a stretch of idleness
  (5 minutes by default), so the model's memory is not held all session.
- Exiting never loses a call: the service first releases its bus name, so
  new calls activate a fresh instance, then drains the calls routed to it
  before the release, and exits when none runs or has started for 2 s.
  The protocol is specified and model-checked in
  [`doc/formal/RecognizerIdle.tla`](../formal/README.md).
- Recognition runs on one worker thread that owns the loaded model; D-Bus
  requests queue for it, so the bus side never blocks.
- The same program is the command-line tool for trying models and backends
  (`recognize`, `bench`, `render`; see `inktex-recognizer(1)`).
- Recognition does not run inside the frontend process because:
  - ML runtimes, GPU drivers and model weights are large. Some backends are
    unstable, and a crash there must not take down the input method.
  - Backends can be packaged and installed independently (see
    [inference-backends.md](inference-backends.md)).
  - The same service can serve any frontend on the desktop.

### Drawing pad
- The surface the user draws on. Its implementation depends on the desktop,
  because the pad must not take keyboard focus away from the target
  application (see [desktop-integration.md](desktop-integration.md)).
- The pad only collects and displays ink. It never commits text itself.

## Ink-mode data flow

1. The user opens the pad from the frontend (hotkey or menu property). The
   frontend records which input context is the target.
2. The pad streams finished strokes to the active frontend over D-Bus.
3. On pen-up after a pause, or on an explicit "recognize" action, the core
   runs layout analysis (see [structured-input.md](structured-input.md)),
   and the frontend asks the recognizer for candidates for each dirty region.
4. The candidates appear in the pad, and optionally in the framework's
   candidate list. Each candidate can be committed as LaTeX source or as
   Unicode (converted through TeX mode).
5. The frontend commits the chosen text to the target input context. If that
   context has lost focus, the frontend holds the text and commits it on the
   next focus-in (see the fallback in desktop-integration.md).

## D-Bus interfaces

`org.inktex.Recognizer1` is implemented; `org.inktex.Frontend1` is a sketch
and its names and signatures are provisional.

```
org.inktex.Recognizer1          (bus name org.inktex.Recognizer,
                                 object /org/inktex/Recognizer1)
  Recognize(aa(dddd) strokes, a{sv} options) -> (a(sd) candidates)
      recognizes one region (layout analysis happens in the core)
      stroke  = array of points (x, y, t_ms, pressure); y grows downwards,
                any unit; pressure -1 when unknown
      options = format (u, STROKE_FORMAT_VERSION), max_candidates (u);
                later: block_kind, …; unknown keys are ignored
      returns (latex, score) pairs, best first; no ink gives no candidates
      errors: InvalidArgs for a newer stroke format, a mistyped option, a
              non-finite coordinate or too much ink; Failed when no model
              can be loaded
  ListBackends() -> (a(ssb))    id, description, available
  ListModels()   -> (a(sssas))  id, name, license, supported block kinds

org.inktex.Frontend1            (owned by whichever frontend is active)
  OpenPad(), ClosePad()
  AddStroke(a(dddd) points, a{sv} extras) -> (u stroke_id)
  EraseStrokes(au ids), Clear(), Undo(), Redo()
  SetStructure(a{sv} hint)      matrix template, line guides, alignment marker, split/merge
  Recognize()                   re-recognizes dirty regions only
  Commit(u block_id, u candidate, s form)
                                form = "latex" | "unicode"
  signal Layout(v document)     blocks, regions and their bounding boxes
  signal Candidates(u block_id, a(sd))
  signal TargetChanged(b has_target)
```

## Shared conventions

- Stroke coordinates are logical pixels with the origin at the pad's top-left
  corner. Time is milliseconds since the first point of the session. Pressure
  is in 0..1, or −1 when the device does not report it.
- Strokes are always kept in full, never just the rendered image. This
  allows stroke-based models later and lets users contribute evaluation data.
