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
- **Loaded at startup:** the addon is not on-demand, so fcitx5 loads it
  even when InkTeX is not among the user's input methods. The pad's
  commits then work whatever the input method; TeX mode still needs
  InkTeX selected.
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
- **The pad extension** (`frontends/gnome-shell/`):
  - Adds the pad (an `St.DrawingArea`, candidate buttons and tool
    buttons) as top chrome through `Main.layoutManager`, at the bottom of
    the primary monitor.
  - Never calls `grab_key_focus()` or `pushModal()`, takes no stage grab,
    and its buttons cannot take focus, so focus stays with the
    application.
  - Sends each finished stroke to `inktex-pad --shell` (`org.inktex.Ink1`,
    D-Bus activated), which holds the ink session, recognizes, and commits
    the chosen candidate through the IBus engine. The engine does the
    commit, which also reaches XWayland and IM-module clients.
  - When the engine does not take the candidate (InkTeX is not the input
    source), inserts it through the shell's input method
    (`Main.inputMethod.commit`), as the on-screen keyboard does with a
    plain layout. That reaches Wayland clients using text-input, whatever
    the input source; with no such client focused, the candidate goes to
    the clipboard.
  - Serves `org.inktex.Shell1` so that `inktex-pad` shows it.
- **Focus on GNOME is one input context:** gnome-shell is IBus's only
  client and talks to it through a single input context for all
  applications, so "the context used last" is the shell's, whichever
  application had it.
- **The engine must be installed:** gnome-shell offers only engines that
  IBus lists, and IBus lists only engines from component files. An engine
  registered at run time (`inktex-ibus` by hand) works with `ibus engine`
  but cannot be picked as a GNOME input source.
- **Costs:**
  - The extension API changes with GNOME releases, so the extension needs
    maintenance for each supported GNOME version.
  - Publishing on extensions.gnome.org requires review.
- **Candidate previews:** the extension asks `inktex-pad --shell` for
  each candidate's preview (`Ink1.Preview`) and shows it above the LaTeX,
  as the window pad does; the rendering is the core's.
- **Undo shortcut:** the application keeps the keyboard, so the pad cannot
  take keys itself. While it has ink, its undo shortcut (a setting,
  `<Control>z` by default) undoes the last stroke, and after an erasure
  that emptied the pad it brings the ink back. Otherwise, with an empty
  pad (the last stroke undone, or cleared by an insert), the application
  gets the key, so its own undo still works (`wants_undo_key` in the
  core). A clear shortcut (`<Control>Delete` by default) works the same
  way while the pad has ink, and is undone as one step. Because the
  application gets these keys whenever the pad does not hold them, a
  tablet button mapped to one should use a key no application uses. The
  toolbar's tooltips name each button's key (`padkeys::tooltips`, so
  both pads say the same); St has no tooltips, so the extension shows a
  label when the pointer rests on a button. On GNOME the
  extension grabs the key from the display while the pad has ink
  (`grab_accelerator`, as GNOME Shell's `GrabAccelerator` does); on
  wlroots and Plasma the window pad claims it from the input method
  (`Frontend1.Claim`), which sees every key: fcitx5 before any input
  method, IBus while its engine is active. A claim ends with the pad's
  bus connection, so a pad that dies leaves no key taken. Shortcut
  matching is the core's (`shortcut.rs`), the same for both input
  methods.
- **Keys that pick candidates:** held the same way, and decided by the
  core with the undo shortcut (`padkeys.rs`): while candidates are shown,
  1 to 9 insert the candidate with that number and Enter the first; while
  the pad is open and not pinned, Escape closes it. Each candidate shows
  its key. While a candidate is being corrected the pad has the keyboard
  and holds no keys. A setting (`pick_keys`) turns them off. Aiming a pen
  at small buttons is hard, and a tablet's buttons can be mapped to these
  keys by the desktop, so they also give the tablet's buttons something
  to do without InkTeX reading the tablet.
- **Formulas as images:** with Shift, a click or a pick key takes a
  candidate as an image; Control and Shift copy it only. The keys are
  claimed like the others, matched by the key's position (its evdev
  code) because Shift changes the symbol a digit types. The pad draws
  the image (`inktex-pad/src/formula.rs`): LaTeX with dvipng and
  dvisvgm in a private directory, without shell escape, with file access
  limited to that directory and TeX's trees and a time limit; MathJax
  under node otherwise. The core builds the document and refuses
  formulas that could leave it (`formula.rs`). The window pad puts PNG,
  SVG and the LaTeX on the clipboard and stays running, hidden, until
  another program takes it; the extension puts the PNG on GNOME Shell's
  clipboard. Pasting (a setting) is Control+V: from the extension's
  virtual keyboard on GNOME, through `Frontend1.Paste` elsewhere, which
  fcitx5's Wayland frontends cannot do (input-method-v1 and v2 forward
  keys without their modifiers), so with fcitx5 on Wayland the image is
  only copied.
- **What Shift does, shown:** the window pad has no keyboard, so while it
  claims keys the frontend signals Shift and Control
  (`Frontend1.Modifiers`); the extension reads the keyboard's state now
  and then while candidates are shown. A small icon on each candidate
  appears; the buttons are never rebuilt for it, since a button
  replaced under the pointer loses the click.
- **Room for long formulas:** the canvas is a view of the ink, which is
  kept in document coordinates. A pen resting at the left or right edge
  leans on it: hovering (a pen's hover; a mouse pointer never leans, or
  one left at the edge would slide on and on) or touching and held still.
  The edge glows more and more for 0.6 s, then the view slides that way,
  faster the longer the pen stays, no further than keeps the ink in
  sight. A touch that slid the view draws no more, and is dropped unless
  it drew before resting. Dragging with the pan key held (Alt by default)
  pans the view. The lean's rules are the core's (`view.rs`); on GNOME
  the extension reports the pointer to `inktex-pad --shell`, which runs
  them and signals the view back. The window pad has no keyboard, so the
  frontend signals every modifier held while it claims keys
  (`Frontend1.Held`); the extension tells `inktex-pad --shell` what is
  held, for the captured pen.
- **Stroke points:** GTK delivers pointer motion once a frame, merging
  the events in between; the pad takes the merged positions from each
  event's history, so a stroke keeps every point the compositor sent,
  however fast the pen and however late the frames.
- **Erasing:** a scribble over ink erases what it covers, and an eraser
  path (a pen's eraser end, a side button held, a mouse's right or middle
  button) erases every stroke it passes near; both are settings, except
  the eraser end. Each erasure is one undoable edit. Detection is the
  core's (`erase.rs`): a scribble turns back along its longer side at
  least four times, each time by a third of its length, and covers
  strokes most of whose points lie in its area. Over nothing it is ink.
  On the MathWriting test set no written stroke counts as erasing ink.
- **Correcting a candidate:** a candidate pressed with a side button (or
  held, on the window pad), or the pencil button, opens its LaTeX in a
  field. Only while that is open does the pad take the keyboard: the
  layer surface's keyboard mode becomes exclusive, and the extension
  makes the pad modal. Enter gives the keyboard back, then inserts. The
  window pad's field does not use the input method (`im-module` is GTK's
  simple one), or the input method would insert there. The correction
  is the recording's label, which keeps recordings of misread formulas
  usable for measuring.
- **After an insert:** the pad closes unless pinned open; opened with
  `inktex-pad --once` it closes whatever the pin. The rule is the core's
  (`closes_after_insert`); the pin is remembered with the placement. Both
  pads glow green over the canvas for a moment and fade out when closing,
  so the insert is seen without a message to read.
- **Full-screen windows:** a full-screen window is normally sent straight
  to the display, above the shell's chrome. While the pad is shown the
  extension turns that off (`global.compositor.disable_unredirect()`, as
  the on-screen keyboard does), so the pad shows over it. The headless
  test session composites everything, so the test cannot check this.
- **Moving and resizing:** the grip along the top moves the pad and the
  corner at the bottom right resizes the canvas. Over an application
  window the pointer's events go to the application, so while the button
  is down a transparent shield of shell chrome covers the screen and the
  extension sees every motion and the release. A grab would do the same
  but take the keyboard from the application, ending a command being
  typed. A motion with no button held also ends the drag. Each motion asks
  `inktex-pad --shell` for the resulting placement (`Ink1.Adjust`), and
  the release remembers it (`Ink1.Remember`). The rules (staying on the
  monitor, size limits) are the core's, shared with the layer-shell pad.
- **Large pad:** a toggle beside the pin makes the canvas fill the
  monitor except a margin (`Placement::large_in`), and gives back the
  placement the user left when turned off; moves and resizes while large
  are not remembered. With a tablet mapped to the whole screen the pad's
  size is how much of the tablet it uses: on a small pad the writing is
  cramped into a strip of the tablet and the hand's jitter is large beside
  the strokes. Mapping the tablet onto the pad itself would do better, but
  only the compositor can: sway (`map_to_region`) and KWin (`outputArea`)
  can, mutter cannot for external tablets.
- **Pen capture** (`pad.pen_capture`): so that every desktop can map the
  tablet onto the pad, the pad reads the tablet's pen devices itself
  (evdev) and takes them with an exclusive grab (`EVIOCGRAB`) while it is
  open. The whole tablet maps onto the canvas through a band of the
  canvas's shape, centred, so writing is not stretched. Only the pen
  devices are grabbed: the mouse and keyboard stay with the compositor,
  so the pad's buttons and the candidates still take clicks. The kernel
  ends the grab when the device is closed, so the pen comes back to the
  desktop when the pad closes or its process dies. Every pen device of
  the chosen tablet is grabbed, since some tablets report the pen through
  more than one; screen tablets (`INPUT_PROP_DIRECT`) never are. Choosing
  the devices, reading their events and the mapping are the core's
  (`tablet.rs`); the pad opens the devices (`pen.rs`). The layer-shell pad
  draws captured strokes as its own; under GNOME `inktex-pad --shell`
  holds the devices and adds the strokes to the ink, and the extension
  draws them live from `Ink1.Pen` signals and tells it the canvas size
  (`Ink1.SetCanvas`). Opening the devices needs read access to
  `/dev/input/event*`, which file permissions, a security module or a
  sandbox may refuse.
- **When the pen is not captured** it stays the desktop's and works as
  without capture; the pad says why in its status line while empty: no
  tablet, no access, held by another program, or unplugged
  (`CaptureState`, decided in the core from what opening each device
  gave). One pen device of the tablet captured is enough. While open, the
  pad tries again every two seconds, so a tablet plugged back in or
  access given takes effect at once. InkTeX Settings opens the devices
  the same way (without taking them) to say whether the pad can.
- **Settings:** the extension's settings button (`prefs.js`, run by GNOME's
  preferences host) starts InkTeX Settings (`inktex-settings`) through its
  desktop entry and closes; the settings themselves are not repeated in the
  extension.
- **Keep the extension small:** canvas, candidate strip, D-Bus calls and
  the shell insertion fallback only. No recognition logic lives in it, and it keeps no strokes of its
  own beyond the one being drawn.
- **Supported versions:** the extension declares the GNOME Shell versions
  the `gnome_shell` test has run on (51).

### KDE Plasma and wlroots: layer-shell pad
- **The surface:** both KWin and wlroots implement `wlr-layer-shell`. A
  layer surface with `keyboard_interactivity = none` takes pointer and touch
  input but never keyboard focus.
- **The app:** `inktex-pad`, one GTK4 app using gtk4-layer-shell, covers
  both desktops. It sits on the overlay layer, anchored to the bottom edge;
  its buttons never take focus either. Moving it by dragging is not done
  yet.
- **Verified on sway and KWin:** the `fcitx5_sway` and `fcitx5_kwin` tests
  draw on the pad (on KWin also with a finger) and check that typing still
  reaches the application before and after a candidate is committed.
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

1. When the user picks a candidate and an input context has focus, the
   frontend commits to it at once (the layer-shell case).
2. Otherwise the frontend holds the text for the input context used last.
   Further candidates are appended to it.
3. On the next focus-in of that context (when the pad closes or the user
   clicks back), the frontend commits the held text.
   - On Wayland, any context counts as the target, because a client may
     get a new context on refocus. So does any context once the target is
     gone, so held text is never dropped silently.
4. When no frontend owns `org.inktex.Frontend`, the pad copies the result
   to the clipboard. The pad has focus at this moment, so it is allowed to
   set the clipboard on Wayland.

IBus's own emoji picker uses this same strategy.

## Approaches that do not work

- **Virtual keyboard injection** (libei, the RemoteDesktop portal, the
  virtual-keyboard protocol). These send keycodes, not text. Arbitrary
  Unicode and LaTeX strings cannot be typed reliably that way, and several
  compositors refuse keysyms that are not in the current keymap.
- **Committing from the pad process directly.** Only the input method
  frontend holds the input context. The pad has to go through it.
