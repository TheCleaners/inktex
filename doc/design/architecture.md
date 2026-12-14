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
                    │ org.inktex.Frontend1: Commit
                    ▼
              drawing pad  ──── org.inktex.Recognizer1 ───▶  inktex-recognizer
   (inktex-pad: GTK4, layer-shell;              (separate service;
    on GNOME a Shell extension that draws,       pluggable backends)
    with inktex-pad --shell holding the ink;
    links inktex-core for the ink session)
```

### inktex-core
- A Rust library with no dependency on any platform or framework.
- It contains:
  - the TeX→Unicode symbol table and the matcher that drives it (prefix
    search, superscripts and subscripts, combining accents)
  - the preedit and candidate state machine shared by all frontends
  - candidate previews: a LaTeX candidate as one readable line of Unicode
    (`½`, `x²+1`, `√(x+1)`), with anything that has no Unicode form left as
    LaTeX; the pads show it, and commit the LaTeX
  - stroke data types and normalization, and rendering strokes to an image
    for recognition
  - the ink session (`session.rs`): the ink document, which region to send
    for recognition next, and which candidates to show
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
  It serves `org.inktex.Frontend1` for the pad on the session bus, beside
  its connection to IBus's own bus. IBus can run one engine for several
  input contexts (its global-engine mode), so the engine tracks focus by
  the input context paths `FocusInId` reports, and treats ibus-daemon's
  placeholder context (client `fake`, focused when no application is) as
  no focus.
- **inktex-fcitx5** is a C++ `InputMethodEngineV2` addon
  (`frontends/fcitx5/`), built as a shared object that fcitx5 loads into its
  own process; fcitx5 has no out-of-process engines. It calls the core
  through the C ABI, keeps one handle per input context as an
  `InputContextProperty`, and shows only the visible page of candidates,
  since paging belongs to TeX mode. The Rust library's symbols stay private
  to the module. It serves `org.inktex.Frontend1` for the pad through
  fcitx5's own D-Bus connection (its `dbus` addon, an optional dependency:
  without it typing works and the pad falls back to the clipboard).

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
- **inktex-pad** is a GTK4 program (`crates/inktex-pad`). It is a layer
  surface that never takes the keyboard where the compositor has
  wlr-layer-shell, and an ordinary window elsewhere.
- **On GNOME** the InkTeX Shell extension (`frontends/gnome-shell/`) draws
  the pad as shell chrome. It only draws: `inktex-pad --shell`, started by
  D-Bus activation, holds the ink session behind `org.inktex.Ink1`, runs
  recognition and commits, with the same code as the window. The strokes
  the extension draws come back from it in `Changed`, so the session stays
  the only copy. `inktex-pad` asks the extension to show the pad
  (`org.inktex.Shell1.Show`) and opens a window only when the extension
  is not running, so one shortcut opens the pad on every desktop.
- The pad holds the ink session from the core, which is the only copy of
  the strokes. It asks the recognizer for candidates itself and shows them.
- It never commits text itself: only the input method frontend holds the
  input context. The pad hands the chosen candidate to the frontend
  (`org.inktex.Frontend1.Commit`). With no frontend on the bus it copies the
  candidate to the clipboard and says so.
- Keeping the ink in the pad keeps the frontends thin: a frontend only
  commits text, and needs no stroke handling or recognizer client.

### Settings
- One file, `$XDG_CONFIG_HOME/inktex/config.toml`, holds the user's
  settings for every program: TeX mode (`[tex]`), recognition
  (`[recognition]`: model, GPU) and the pad (`[pad]`: recording).
- **inktex-config** (`crates/inktex-config`) owns the format: parsing,
  writing, the path, and noticing changes. Missing keys keep their
  defaults; unknown keys and invalid values are warnings, not errors, so a
  file written by a newer InkTeX works with an older one. The core takes
  the result (`TexConfig`) and does no I/O.
- **No restarts:** each program reads the file again when it changes, at a
  point where nothing is in progress. The IBus engine checks at focus-in;
  the fcitx5 addon before each key between compositions
  (`inktex_tex_reload_settings`); the recognizer before each formula,
  loading the model again when the recognition settings changed; the pad
  when it saves a formula. Checking is one `stat`.
- **inktex-settings** (`crates/inktex-settings`) is a GTK4 window that
  edits the file, saving each change at once and replacing the file in one
  step. It asks the recognizer for the installed models
  (`Recognizer1.ListModels`). It is plain GTK so it fits every desktop; on
  GNOME the extension's settings button (`prefs.js`) opens it rather than
  repeating the settings in JavaScript.

## Ink-mode data flow

1. The user opens the pad (`inktex-pad`, typically bound to a shortcut;
   running it again raises the open pad).
2. Each finished stroke goes into the pad's ink session. When the pen rests
   (350 ms), the core runs layout analysis (see
   [structured-input.md](structured-input.md)) and the pad sends the next
   dirty region to the recognizer, one request at a time, asking for one
   candidate.
3. Results can arrive after the ink they describe has changed. A region id
   names a fixed set of strokes, so such a result is never shown; it is kept
   by stroke set (up to 64), and undoing back to that ink shows it at once.
4. The candidates appear in the pad, best first, without duplicates. Once
   every region has its answer and the pen has rested another 400 ms, the
   pad asks for three candidates for each region, once per stroke set.
   They are appended after the answer shown, so nothing moves under the
   user's pen, and a failure there is not shown. Asking only after that
   rest keeps the second round from holding up the next stroke's
   recognition.
5. A click hands the candidate to the frontend, which commits it to the
   focused input context. Without one, the frontend holds the text and
   commits it on the next focus-in (see the fallback in
   desktop-integration.md). The canvas clears, undoably.

## D-Bus interfaces

`org.inktex.Recognizer1` is implemented. `org.inktex.Frontend1` has its
first method, `Commit`, implemented by the fcitx5 addon and the IBus
engine; the rest of it is a
sketch and its names and signatures are provisional.

```
org.inktex.Recognizer1          (bus name org.inktex.Recognizer,
                                 object /org/inktex/Recognizer1)
  Recognize(aa(dddd) strokes, a{sv} options) -> (a(sd) candidates)
      recognizes one region (layout analysis happens in the core)
      stroke  = array of points (x, y, t_ms, pressure); y grows downwards,
                any unit; pressure -1 when unknown
      options = format (u, STROKE_FORMAT_VERSION), max_candidates (u,
                default 5; 1 decodes greedily, the fastest);
                later: block_kind, …; unknown keys are ignored
      returns (latex, score) pairs, best first; no ink gives no candidates
      errors: InvalidArgs for a newer stroke format, a mistyped option, a
              non-finite coordinate or too much ink; Failed when no model
              can be loaded
  ListBackends() -> (a(ssb))    id, description, available
  ListModels()   -> (a(sssas))  id, name, license, supported block kinds

org.inktex.Frontend1            (bus name org.inktex.Frontend, object
                                 /org/inktex/Frontend1; the frontend that
                                 started last owns the name)
  Commit(s text)
      commits text to the focused input context; without one, holds it for
      the input context used last and commits it on the next focus-in
      errors: org.inktex.Frontend1.Error.NoTarget when no input context
              was ever used
  Claim(as shortcuts)
      the caller takes these shortcuts (`<Control>z`) from the
      application: the frontend keeps them from every input context,
      whichever input method is active, and signals them. Replaces what
      the caller claimed before; none releases them; they are released
      too when the caller leaves the bus. The window pad claims the keys
      inktex-core's padkeys gives: its undo shortcut while it has ink (or
      after an erasure emptied it), its clear shortcut while it has ink,
      the keys that pick candidates, Escape.
      errors: org.inktex.Frontend1.Error.InvalidShortcut
  signal ShortcutPressed(s shortcut)
      a claimed shortcut was pressed (as the caller wrote it). Digits and
      Enter match by their key's position (its evdev code), so
      `<Shift>1` is the 1 key with Shift whatever the layout makes of it
      (inktex-core's Shortcut::matches_key)
  signal Modifiers(b shift, b control)
      Shift or Control was pressed or released, while the caller has
      claims (inktex-core's padkeys::held_after); the window pad, which
      has no keyboard, shows from it that a click picks a candidate as an
      image. When the claims end, the frontend forgets what it said
  signal Held(u modifiers)
      sent with Modifiers, for any modifier pressed or released while the
      caller has claims: all the modifiers held, as bits (Shift 1,
      Control 2, Alt or Meta 4, Super 8; inktex-core's Modifiers::bits).
      The window pad pans its drawing with the pan key
  Paste()
      presses Control+V for the focused input context (the window pad
      pastes an image it put on the clipboard)
      errors: org.inktex.Frontend1.Error.NoTarget when no input context
              has focus; org.inktex.Frontend1.Error.NotSupported when its
              connection cannot send modifiers (fcitx5's Wayland frontends)
  sketch, for later:
  signal TargetChanged(b has_target)
  OpenPad()                     the frontend's hotkey or menu opens the pad

org.inktex.Ink1                 (bus name org.inktex.Ink, object
                                 /org/inktex/Ink1; inktex-pad --shell, for
                                 the GNOME Shell extension)
  AddStroke(a(dddd) points)     a finished stroke: (x, y, t_ms, pressure),
                                in the document (the canvas point plus
                                the view's corner, View); a scribble over
                                ink erases what it covers instead (when
                                the settings say so). After a touch that
                                only leaned on an edge, it is dropped
  Pointer(s kind, d x, d y)     where the pointer is on the canvas, for
                                leaning on its edges (inktex-core's
                                view::Lean): `hover` (a pen above it),
                                `pointer` (a mouse, which never leans),
                                `pressed` (drawing), `lift` (the touch
                                ended; sent before its AddStroke), `leave`
  Pan(s phase, d x, d y)        a drag with the pan key held: `start`,
                                `move` or `end`, on the canvas; the
                                drawing follows it
  SetHeld(u modifiers)          the modifiers held, as Frontend1.Held's
                                bits: the captured pen pans with the pan key
  GetView() -> (d x, d y, s pan_key)
  signal View(d x, d y, s edge, d glow, b sliding)
      the document point at the canvas's top left corner; the edge leaned
      on (`left`, `right`, or empty), how far the lean has built up (0 to
      1), and whether the drawing slides. Sent as they change, each frame
      while a lean builds up or slides. The extension draws the ink
      shifted by the view, the lean's glow, and stops adding points to a
      stroke once the view slides under it. pan_key is the setting
      (`alt`, `super` or `none`)
  EraseStroke(a(dddd) points, b eraser_end)
      a stroke drawn with an eraser: a pen's eraser end (true), or a side
      button (false), which erases only when the settings say so and is
      ink otherwise; erases every stroke it passes near
  GetButtonErases() -> (b)      whether side buttons erase (the setting),
                                for drawing their path as an eraser's
  Undo()
  Clear()
  Choose(u index) -> (s text, b committed)
      takes candidate index and commits it through org.inktex.Frontend1;
      committed is false when no frontend took it (the extension then
      inserts text through the shell's input method, or copies it to the
      clipboard)
  Pick(u index) -> (s text, b committed, b closes)
      Choose, and whether the pad closes after the insert (opened for one
      formula, or not pinned; inktex-core's closes_after_insert)
  PickCorrected(u index, s text) -> (s text, b committed, b closes)
      Pick, inserting the user's correction of the candidate instead (the
      field the extension shows); recorded with the correction as label
      and the candidate as recognized. Nothing happens for an empty text
  Once()                        the pad was opened for one formula
                                (inktex-pad --once)
  GetKeys() -> (a(ss) keys)
  signal Keys(a(ss) keys)
      the keys the extension holds now, each an accelerator with its
      action (inktex-core's padkeys): `undo` (the undo shortcut, while the
      pad has ink or after an erasure that emptied it), `clear` (the clear
      shortcut, while the pad has ink), `choose N` (1 to 9
      and Return, while candidates are shown), `image N` and `copy image N`
      (the same keys with Shift, or Control and Shift, when a renderer is
      installed), `close` (Escape, while the
      pad is not pinned). Pressed, the extension calls Undo or Clear, inserts
      candidate N as a click does, picks it as an image (PickImage), or
      closes the pad; it holds none while
      a candidate is being corrected. Sent with each Changed, and when the
      pin changes
  PickImage(u index, b copy_only)
      -> (s latex, ay png, ay svg, b paste, b closes, s error)
      draws candidate index as an image (LaTeX or MathJax, the setting)
      and takes it as Pick does; the extension puts the PNG on the
      clipboard, and presses Ctrl+V when paste (not copy_only, and the
      setting on). svg is empty when none was made; error says why
      nothing was drawn, and the ink stays
  GetImages() -> (b)             whether a renderer is installed: Shift
                                 then picks candidates as images
  GetUndoKey() -> (s shortcut)
  signal UndoKey(s shortcut)
      the undo shortcut alone, or empty, for an extension from before Keys;
      sent with each Changed
  GetPinned() -> (b pinned)
  SetPinned(b pinned)           remembered in pad.json with the placement
  GetLarge() -> (b large)
  SetLarge(b large)             the large pad, remembered in pad.json; Place
                                then gives the large placement, or the one
                                the user left
  GetTooltips() -> (a(ss) tooltips)
      each toolbar button's tooltip, by name (correct, undo, clear, pin,
      large, close), naming its key as the settings have it
      (inktex-core's padkeys::tooltips); the extension shows them when the
      pointer rests on a button
  GetPenNotice() -> (s notice)
  signal PenNotice(s notice)
      why the pen is not captured, while pen capture is on (inktex-core's
      CaptureState::notice), or empty; the extension shows it in the empty
      pad's status line
  SetCanvas(i width, i height)  the canvas's size, which the captured pen
                                maps the tablet onto (Place, Adjust and
                                Remember also set it)
  signal Pen(s kind, (dd) at, b erasing)
      the captured pen (pad.pen_capture), in canvas coordinates: kind is
      hover, down, move, up or leave. The extension draws the stroke and a
      ring where the pen is; the stroke itself goes into the ink without
      the extension
  GetState() -> (s status, s message, as candidates, aa(dd) strokes)
  Preview(as candidates) -> (as previews)
      each candidate as the pad shows it (inktex-core's preview)
  Place((ii) area, (ii) chrome) -> (i left, i top, i width, i height)
      where the pad was left, fitted to the monitor (area) given the size
      of everything but the canvas (chrome); the default when nothing is
      remembered (inktex-core's placement)
  Adjust(s kind, (iiii) from, (ii) delta, (ii) area, (ii) chrome)
      -> (i left, i top, i width, i height)
      the placement a drag makes: kind is move (the grip) or resize (the
      corner); not remembered
  Remember(i left, i top, i width, i height)
      remembers the placement ($XDG_STATE_HOME/inktex/pad.json)
  Close()                       the pad closed: the ink goes, the service exits
                                (called without asking for an answer)
  signal Changed(s status, s message, as candidates, aa(dd) strokes)
      status is empty, recognizing, ready or failed (message says why)

org.inktex.Shell1               (bus name org.inktex.Shell, object
                                 /org/inktex/Shell1; the GNOME Shell
                                 extension)
  Show()
  Hide()
```

## Shared conventions

- Stroke coordinates are logical pixels in the document: the origin is the
  pad's top-left corner as it first opens, and the canvas shows the
  document from the view's corner on (inktex-core's `view.rs`). Time is milliseconds since the first point of the session. Pressure
  is in 0..1, or −1 when the device does not report it.
- Strokes are always kept in full, never just the rendered image. This
  allows stroke-based models later and lets users contribute evaluation data.
