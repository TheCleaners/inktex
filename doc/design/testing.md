# Testing

Tests run locally with CTest; there is no CI. They fall into two suites:

| Suite | CTest label | Runs | Needs |
|---|---|---|---|
| Unit | `unit` | Every build; seconds | Only the toolchain |
| Integration | `integration` | On demand; each test has a timeout | Real daemons (D-Bus, IBus, fcitx5, sway), test models |

- **Run one suite:** `ctest -L unit` or `ctest -L integration`.
- **Missing tools:** a test whose external tool or model is missing exits
  with code 77. CTest reports it as skipped (`SKIP_RETURN_CODE 77`), not
  as failed.

## Unit tests

- **Rust:** `cargo test` in each crate, registered with CTest so that
  `ctest -L unit` runs it.
  - **Snapshot tests (`insta`):** TeX-mode conversions, layout analysis
    output, assembled LaTeX, and the IBus wire structures.
  - **Property tests (`proptest`):**
    - the TeX matcher never panics and only commits what is in the table
    - stroke normalization is idempotent
    - the document model's undo and redo round-trip
  - **Rendering:** strokes rendered to model input are compared against
    reference images, within a small tolerance.
- **C ABI:**
  - Rust unit tests in `inktex-capi` call the exported functions directly,
    including with null handles.
  - `capi_c` (`tests/capi/capi_test.c`) compiles the generated header as
    C11 and links the static library, like a real frontend. It also
    checks that a handle takes the user's settings (from a temporary
    `XDG_CONFIG_HOME`) and `inktex_tex_reload_settings` applies changes,
    but not mid-composition.
  - The unsafe code is meant to run under Miri as well.
- **C++ (fcitx5 addon):** tested inside a real fcitx5 (`fcitx5_addon`,
  below) rather than with mocks; the addon has no logic of its own to unit
  test.
- **Memory and undefined behaviour:**
  - C and C++ code (the fcitx5 addon, the C ABI test) builds with
    sanitizers when configured with `-DINKTEX_SANITIZE=address,undefined`;
    every test then runs under AddressSanitizer, LeakSanitizer and UBSan,
    and fails on the first report. Rust code linked into those programs
    allocates through `malloc`, so a handle leaked across the C ABI is
    reported with everything it owns.
  - Without sanitizers, `ctest -L memcheck` runs the same C and C++ test
    programs under Valgrind (definite and indirect leaks, invalid accesses).
  - Rust unit tests run under Valgrind with `tools/memcheck.sh`, since
    Rust's sanitizers need a nightly compiler.
  - The C ABI's unsafe code runs under Miri with `tools/miri.sh` (nightly
    with the miri component; exit 77 without it). Miri checks every
    dereference at the boundary against Rust's aliasing and lifetime rules
    and fails on leaks; its unit tests call every exported function,
    including with null handles.
  - Growth over time: `inktex-recognizer bench --repeat N` reports resident
    memory after warm-up and its change after N recognitions. Growth that
    keeps rising with N is a leak; a fixed step is allocator warm-up. `perf`
    and Valgrind's `massif` take it from there.
- **Formal models:** concurrent protocols are specified in TLA+ in
  `doc/formal/` and checked with TLC (`tools/check-models.sh`, or
  `ctest -L formal` when configured with `-DTLA2TOOLS_JAR=…`). A protocol
  that was simpler and wrong keeps a configuration that must fail.
- **Rule:** unit tests never start daemons, touch the user's session, or
  need a display. Code that only works against real services belongs in
  the integration suite, so logic is kept out of the D-Bus and framework
  glue.

## Integration tests

Integration tests are Python scripts (`python3` with `gi`/Gio) that start
the real binaries and check what they do from the outside. They share one
small helper module.

### Isolation

Each test runs fully isolated from the user's desktop:
- **D-Bus:** a private `dbus-daemon` per test. `DBUS_SESSION_BUS_ADDRESS`
  defaults to `disabled:`, so a test can never reach the real session bus.
- **Directories:** a temporary `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`,
  `XDG_RUNTIME_DIR` and IBus address directory.
- **Environment:** inherited `IBUS_ADDRESS`, `WAYLAND_DISPLAY` and `DISPLAY`
  are cleared.
- **Displays:** compositors run headless (`WLR_BACKENDS=headless`,
  `WLR_RENDERER=pixman`). A headless seat has no devices. Tests attach
  their virtual devices before any client starts and keep them for the
  whole test, as real ones would be: a device added later reaches a client
  only once it has bound it, a window refocused while the seat has no
  keyboard never gets keyboard focus, and several virtual keyboards each
  bring their own keymap, which races with their keys.
- **Cleanup:** every process a test starts is terminated when the test
  ends, including on exceptions and CTest timeouts.

### Tests

| Test | What it checks | Skips without |
|---|---|---|
| `ibus_engine` | Private bus + `ibus-daemon`; engine registered in development mode; an IBus input context (Python bindings) sends keys; `\alpha␣` commits `α`, preedit and lookup table updates are as expected, focus-out and reset behave; the pad's service (`org.inktex.Frontend1` on the session bus): `NoTarget` before any input context, a commit to the focused context, text held while no context has focus (ibus-daemon's placeholder context then has it) and committed on refocus, and held text passed to the next context when its own is destroyed; a settings file written while the engine runs (superscripts off) applies from the next focus-in | `ibus-daemon`, IBus GI bindings |
| `recognizer_dbus` | Recognizer started by D-Bus activation on a private bus, with the deterministic stub backend: `Recognize` (including scale invariance and empty ink, and `max_candidates`: the stub adds an alternative when asked for more than one), `ListBackends`, `ListModels`, `InvalidArgs` for bad input, idle exit and reactivation, a call arriving while the service decides to exit (test-only knobs widen that window), and a change to the recognition settings loading the recognizer again once, before the next formula | `dbus-daemon`, Gio GI bindings |
| `recognizer_model` | Real model on the fixture ink in `tests/data/ink`; the best candidate must equal each file's label, both for a single answer (greedy decoding with a draft) and as the best of three (beam search) (labels `integration` and `model`) | an installed model |
| `fcitx5_addon` | A real fcitx5 `Instance` in the test process, with only fcitx5's test frontend, test UI, test input method and the addon enabled, in a temporary HOME; the input context has the Preedit capability, like a real application; keys go in through the test frontend, which checks every commit; checked: plain typing passes through without preedit updates, preedit, candidates, scripts, paging with a click on the second page, Escape, and focus-out (fcitx5 commits the visible preedit) | fcitx5 development files (`Fcitx5ModuleTestFrontend`); built only with the addon |
| `fcitx5_sway`, `fcitx5_kwin` | One script, `fcitx5_wayland_test.py`, under each compositor, headless. sway: fcitx5 as its input method (input-method-v2). KWin (`--virtual`): KWin starts fcitx5 itself (`--inputmethod`), as Plasma does (input-method-v1). fcitx5 runs with only its D-Bus module, the Wayland frontends, the keyboard engine and the addon from the build tree, and at first only a plain US layout configured; a GTK4 entry is the application (text-input-v3). Input goes through the compositor as a user's would, by key code on a US layout: on sway one virtual keyboard and pointer for the whole test (`wlrinput.py`: virtual-keyboard and wlr-virtual-pointer, protocol files in `tests/integration/protocols/`, keymap from libxkbcommon), on KWin its fake input (`fakeinput.py`, protocol file from plasma-wayland-protocols), at 15 ms per key. Checked: with only the plain layout, a backslash types as itself and `org.inktex.Frontend1` commits all the same (the addon is loaded at startup); InkTeX is then added through fcitx5's D-Bus controller and selected; `\alpha` and `x^2` (Shift held, as on a real keyboard) commit, plain keys are forwarded, Escape commits the literal text. With the pad built: `inktex-pad` opens as a layer surface and typing still reaches the entry; a pointer stroke (and on KWin a touch stroke) is recognized by the stub recognizer, started by D-Bus activation, and the pad shows the answer alone, with its preview, and once the pen has rested longer the alternative after it; on sway, dragging the grip moves the pad and dragging the corner resizes its canvas, by the pointer's motion, and the placement is remembered in `$XDG_STATE_HOME/inktex/pad.json` (not on KWin: headless KWin sends the pad no frame callbacks, so GTK commits only its first frame and the pad's later changes never reach KWin); clicking the candidate commits it into the entry through `org.inktex.Frontend1`, and the entry keeps the keyboard; with ink on the pad, Ctrl+Z undoes a stroke and Ctrl+Delete clears the pad, the application not seeing either; a scribble over a stroke erases it (its turns, paced, reach the pad through GTK's motion history even when GTK merges them) and a right-button path erases what it crosses; the button held still at the canvas's right edge slides the drawing once the lean has built up, leaving no ink, and a drag with Alt held (which fcitx5 signals as `Held`) pans it back by the drag's length; 1, 2 and Enter pick candidates; with Shift held, 2 picks the second candidate as an image, drawn by stand-ins for `latex` and `dvipng` put first on the pad's `PATH` (`inktest.fake_renderer`, so no TeX is needed), and the clipboard holds the PNG and the LaTeX (checked with `wl-paste` when present), pasting nothing by default; with pasting on, Control and Shift with a click only copy, and Shift's paste is refused (fcitx5's Wayland frontends forward keys without their modifiers), the image only copied; another program taking the clipboard lets the hidden pad go; on sway, a candidate corrected in its field goes in as corrected and is recorded (not on KWin: the field takes the keyboard by a change to the layer surface, which headless KWin never sees, for the same reason); text committed while a window without text input has focus is held and committed once that window closes and the entry has the keyboard again. The test waits on the addon's debug log (category `inktex`) for fcitx5 to see focus changes. Pen capture: with `pad.pen_capture` on, the pad reads its pen from a pipe named by `INKTEX_TEST_PEN` (a line `axes <x max> <y max> <units per mm> <pressure max>`, then evdev events as `<type> <code> <value> <ms>`) instead of the tablet, so no device is created; a stroke across the middle of the tablet lands across the middle of the canvas, from a quarter to three quarters of its width, the closed pipe shows as an unplugged tablet in the pad's notice, and the mouse still clicks the candidate the stroke gives; the pad then exits cleanly, letting the pen go. `INKTEX_TEST_SCREENSHOT=file.png` saves a screenshot of the pad on sway (needs `grim`). In a sanitized build, fcitx5 runs with the ASan runtime preloaded | `sway` or `kwin_wayland`, `fcitx5`, GTK4 GI bindings, pywayland; on KWin plasma-wayland-protocols |
| `gnome_shell` | A headless GNOME Shell (`--headless --virtual-monitor`) on private session and system buses, with InkTeX as its input source (settings from a keyfile, `GSETTINGS_BACKEND=keyfile`), the extension from the source tree enabled, and a session mode without the overview, which would otherwise hold the keyboard at startup. ibus-daemon finds the engine through a component file pointing at the build tree (`IBUS_COMPONENT_PATH`): gnome-shell offers only engines IBus lists, which a runtime registration is not. A GTK4 entry is the application; keys and the pointer go in through Mutter's RemoteDesktop D-Bus API (key codes on a US layout; relative pointer motion, which needs no screen-cast stream). Checked: `\alpha` and `x^2` commit through the shell; `inktex-pad` hands over to the extension and exits; typing still reaches the entry with the pad shown; a pointer stroke goes to `inktex-pad --shell` (D-Bus activated) and the stub recognizer; dragging the grip and the corner moves the pad and resizes its canvas (through `Ink1.Adjust`, remembered with `Ink1.Remember`) and typing still reaches the entry afterwards; the extension shows the candidates' previews, and `Ink1.Preview` renders `\frac{1}{2}` as `½`; clicking the candidate commits it through the IBus engine, and the entry keeps the keyboard; with InkTeX then taken out of the input sources (IBus's own keyboard engines are offered too, from its `simple.xml`), a second candidate is inserted through the shell's input method; hiding the pad closes the ink service, and the bus rejects no reply (the test buses use the standard session policy, which rejects and logs replies nobody asked for); with recording on in the settings, the formula is saved as an ink file that `inktex-recognizer recognize` reads back with its label; the shell's `OpenExtensionPrefs` (GNOME's preferences host, D-Bus activated on the test display) runs the extension's `prefs.js`, which starts InkTeX Settings through its desktop entry (one in the test's data directory that records being started). with pen capture on, a stroke from the test pen (`INKTEX_TEST_PEN`, as for `fcitx5_sway`) read by `inktex-pad --shell` lands across the middle of the canvas, whose size the extension gave it, the pen hovering at the right edge slides the drawing, the closed pipe reaches the extension as the unplugged notice (`Ink1.PenNotice`), and the pointer still clicks the candidate. The button held still at the canvas's right edge slides the drawing (`inktex-pad --shell` decides from `Ink1.Pointer`, the extension draws the `View` it signals) and the touch leaves no ink; a drag with Alt held pans it back by the drag's length. With Shift held (the stand-in renderer again), the candidates are marked, Shift+2 copies the second candidate as an image without pasting, and with pasting on a Shift-click pastes it: the entry sees Control+V with `image/png` on the clipboard (the probe prints the clipboard's types on Control+V). Mutter's RemoteDesktop API has no pen, so the extension's pressure reading, and pen capture's grab of a real tablet, are checked by hand with a pen tablet | `gnome-shell`, `ibus-daemon`, GTK4 GI bindings |
| `eval` (unit) | `tests/tools/eval_test.py`: `tools/inkml-to-ink.py` converts the InkML samples in `tests/data/inkml` (written for the test: one with times, as MathWriting has, one without, as CROHME has, one without a label), keeping times or making them up, and taking the right label; `inktex-recognizer eval` with the stub backend reads the result, lists the misses and summarizes | Python |
| `settings` | `inktex-settings` on a headless sway, with the stub recognizer (D-Bus activated), one installed model manifest, and a settings file choosing a model that is not installed. Keys go in through `wlrinput.py`. Checked: the window lists the installed models from `Recognizer1.ListModels`; it opens on its first page with the keyboard on the first control: Space toggles superscripts and subscripts and the file is saved at once; Tab and Down lower the candidates per page; the chosen model that is not installed is kept; Ctrl+Page Down goes from page to page, the keyboard on each page's first control, where the pad, keys and tablet settings are set and saved; a second launch with `--page keys` shows that page in the open window. `INKTEX_TEST_SCREENSHOT=file.png` saves a screenshot (needs `grim`) | `sway`, pywayland |
| `gnome_firefox`, `gnome_chromium` | `gnome_apps_test.py`: the `gnome_shell` setup (`gnomesession.py`) with a browser as the application, on its own Wayland backend and with no input method flags. The browser shows a text area on a page this test serves; the page posts the text area's contents back on every change. The test clicks the window first (GNOME gives the keyboard to a window started without an activation token only when clicked), and taps Shift once: the first key from the test's virtual keyboard makes Chromium set up its keyboard and input method again, which loses that key, with or without InkTeX. Checked: `\alpha` commits α; the pad's candidate is committed through the IBus engine and the text area keeps the keyboard; with InkTeX taken out of the input sources a backslash types as itself and the pad inserts through the shell | `firefox` or `chromium` (skipped without), and what `gnome_shell` needs |

**Probe clients:** small programs that print the events they receive, one
per line, and accept commands on stdin. Examples are a Wayland text-input
client, or an IBus or fcitx5 input-context client. Tests drive them line
by line.

**Stand-ins:** services a test does not need for real are faked (the
recognizer stub backend, for example), so that each test exercises exactly
one real component boundary.

## Other distributions

`tools/container-test.sh [distro] [ctest arguments]` builds InkTeX and runs
the test suite in a container (podman or docker), from
`tests/containers/<distro>/Containerfile`. The source is mounted read-only;
the build and Cargo's downloads live in named volumes, so later runs are
incremental. `fedora` (the default) is Fedora 45 with every test
dependency, including sway and KWin.

Images may change what they install, not how InkTeX builds: a distribution
that needs a change to the build or the tests gets it in the source, so
the same tree builds everywhere. The Fedora image drops `cap_sys_nice`
from the compositors, which a container cannot grant.

## Fixtures

- **Strokes:** fixture ink in `tests/data/ink` uses the ink file format
  (JSON, carrying `STROKE_FORMAT_VERSION` and the expected LaTeX as
  `label`; see `inktex-recognizer(1)`). These fixtures also seed the
  evaluation set. `inktex-recognizer render` shows how a fixture looks to
  the model. Real handwriting comes from the pad: with recording on in the
  settings, each chosen candidate is saved in
  `$XDG_DATA_HOME/inktex/recorded/` as an ink file labelled with it (see `inktex-pad(1)`); labels are
  checked by hand before a recording becomes a fixture.
- **Models:** model weights are not committed. `recognizer_model` uses
  `INKTEX_TEST_MODEL` (a model id or directory) or the first installed
  model (`tools/fetch-texteller.sh`), and skips (exit code 77) without
  one. It looks for models before isolating the test's HOME.
- **Measuring recognition:** `inktex-recognizer eval DIR` runs a directory
  of labelled ink files and reports exact matches, matches after
  normalizing harmless LaTeX differences (`x^2` and `x^{2}`, spacing,
  `\left`), the label among the candidates, the token error rate and the
  time per formula, listing the misses. It measures recordings, fixtures,
  and public datasets: `tools/inkml-to-ink.py` converts InkML (MathWriting,
  CROHME) to ink files. Those datasets are non-commercial (CC BY-NC-SA)
  and are used only to measure, never committed; TexTeller trained on
  their test sets, so its scores there are optimistic and compare models
  rather than predict real use.
- **GPU:** which encoder runs where is a unit test (`encoder_plan` in
  `onnx.rs`). The GPU itself needs ONNX Runtime with the WebGPU provider,
  which distribution builds lack, so the suite never reaches it with them;
  with such a runtime, `recognizer_model` runs the GPU encoder, and
  `inktex-recognizer bench` says where each part ran.
