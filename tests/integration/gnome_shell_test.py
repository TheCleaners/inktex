#!/usr/bin/env python3
"""InkTeX under GNOME Shell: the IBus engine and the Shell extension pad.

1. Private session and system buses, and a private ibus-daemon that finds
   the InkTeX engine from a component file pointing at the build tree (the
   shell offers only engines IBus lists, which runtime registration is not).
2. A headless GNOME Shell with a virtual monitor, InkTeX as its only input
   source and the InkTeX extension enabled, in a session mode without the
   overview, which would otherwise hold the keyboard at startup.
3. A GTK4 window with a text entry, the "application" (text-input-v3 to
   the shell, which is IBus's client).
4. Keys and the pointer go in through Mutter's RemoteDesktop D-Bus API, by
   key code on a US layout.
5. TeX mode: \\alpha and x^2 typed into the entry.
6. The pad: `inktex-pad` asks the extension to show it; a stroke drawn with
   the pointer goes to `inktex-pad --shell` (D-Bus activated), the stub
   recognizer answers, and clicking the candidate commits it through the
   IBus engine into the entry, which keeps the keyboard throughout. With
   recording on, the formula is saved as an ink file the recognizer reads.

Skips (exit 77) without gnome-shell, ibus-daemon, dbus-daemon or the GTK4
GI bindings.

Usage: gnome_shell_test.py <inktex-ibus> <inktex-pad> <inktex-recognizer>
"""
import ast
import json
import os
import subprocess
import sys
import textwrap
import time

import gnomesession
import inktest
import uskeys
from gtkprobe import PROBE, Lines


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    ibus_bin, pad_bin, recognizer = (os.path.abspath(a) for a in sys.argv[1:4])
    try:
        import gi
        gi.require_version("Gtk", "4.0")
        from gi.repository import Gtk  # noqa: F401
    except (ImportError, ValueError) as e:
        inktest.skip(f"GTK4 GI bindings: {e}")

    session = gnomesession.Session(ibus_bin, pad_bin, recognizer)
    work, logs, keys = session.work, session.logs, session.keys
    log_has, log_lines = session.log_has, session.log_lines
    checks = inktest.Checks()

    probe_py = os.path.join(work, "probe.py")
    with open(probe_py, "w") as f:
        f.write(textwrap.dedent(PROBE))
    gtk_env = dict(os.environ, GDK_BACKEND="wayland", GTK_A11Y="none",
                   GTK_IM_MODULE="wayland", GSK_RENDERER="cairo")
    proc = inktest.start([sys.executable, "-I", probe_py], env=gtk_env,
                         stdout=subprocess.PIPE, stderr=open(logs["probe"], "a"))
    probe = Lines(proc, "the probe")
    probe.until(lambda line: line == "READY", "the probe window", timeout=30)
    # Typed keys reach the engine only once the shell's input context has
    # focus on it.
    inktest.wait_for(lambda: log_has("ibus", "(gnome-shell)"), timeout=15,
                     what="the shell's input context focused on the engine")

    def last_text():
        texts = [line for line in probe.lines if line.startswith("TEXT ")]
        return ast.literal_eval(texts[-1][5:]) if texts else ""

    def text_is(want):
        return lambda line: line.startswith("TEXT ") and ast.literal_eval(line[5:]) == want

    keys.type("\\alpha ")
    probe.until(text_is("α "), "α in the entry")
    checks.eq("\\alpha<space> commits α through the shell", last_text(), "α ")
    keys.type("x^2")
    probe.until(text_is("α x²"), "x² in the entry")
    checks.eq("x^2 (Shift held for ^) commits x²", last_text(), "α x²")

    checks.true("inktex-pad shows the pad in the extension", session.show_pad(gtk_env))

    before = last_text()
    keys.type("z")
    probe.until(text_is(before + "z"), "typing with the pad open")
    checks.eq("the pad leaves the keyboard with the application", last_text(), before + "z")

    # The grip moves the pad and the corner resizes its canvas, through
    # inktex-pad's rules, which remember the result; the entry keeps the
    # keyboard throughout.
    def near(a, b):
        return all(abs(x - y) <= 3 for x, y in zip(a, b))
    canvas = session.geometry("canvas")
    moved = session.drag("grip", -120, -200)
    checks.true(f"dragging the grip moves the pad: {canvas} to {moved}",
                near(moved, [canvas[0] - 120, canvas[1] - 200, canvas[2], canvas[3]]))
    resized = session.drag("resize", 80, 40)
    checks.true(f"dragging the corner resizes the canvas: {moved} to {resized}",
                near(resized, [moved[0], moved[1], moved[2] + 80, moved[3] + 40]))
    # A quick drag ends away from the pad, before it can follow: the
    # release still ends the drag, and the pad then stays where it is.
    composing = last_text()
    keys.type("\\al")
    flung = session.drag("grip", 0, -150, steps=1)
    checks.true(f"a quick drag moves the pad: {resized} to {flung}",
                near(flung, [resized[0], resized[1] - 150, resized[2], resized[3]]))
    cx, cy, cw, ch = flung
    reported = len(log_lines("shell", "inktex-shell: geometry canvas "))
    for i in range(10):
        keys.move(cx + cw // 2 + 4 * i, cy + ch // 2 + 3 * i)
    time.sleep(0.5)
    if len(log_lines("shell", "inktex-shell: geometry canvas ")) > reported:
        time.sleep(0.3)
    checks.eq("after the release the pad no longer follows the pointer",
              session.geometry("canvas"), flung)
    keys.type("pha ")
    probe.until(text_is(composing + "α "), "the command typed around the drag")
    checks.eq("a command typed before a drag completes after it", last_text(), composing + "α ")
    resized = flung
    with open(os.path.join(os.environ["XDG_STATE_HOME"], "inktex", "pad.json")) as f:
        saved = json.load(f)
    checks.true(f"the placement is remembered: {saved}",
                (saved["canvas_width"], saved["canvas_height"]) == (resized[2], resized[3]))

    # The large pad fills the screen but a margin, to write bigger; turned
    # off, the size left before comes back.
    def large_saved():
        with open(os.path.join(os.environ["XDG_STATE_HOME"], "inktex", "pad.json")) as f:
            return json.load(f).get("large")
    session.click("large")
    inktest.wait_for(lambda: session.geometry("canvas")[2] * session.geometry("canvas")[3]
                     > 1.5 * resized[2] * resized[3], what="the large canvas")
    big = session.geometry("canvas")
    checks.true(f"the large pad is much larger: {resized} to {big}",
                large_saved() is True and log_has("shell", "inktex-shell: large true"))
    session.click("large")
    inktest.wait_for(lambda: near(session.geometry("canvas"), resized), what="the size left")
    checks.true("turned off, the pad has the size it was left at",
                large_saved() is False and near(session.geometry("canvas"), resized))
    before = last_text()
    keys.type("y")
    probe.until(text_is(before + "y"), "typing after moving the pad")
    checks.eq("moving the pad leaves the keyboard with the application", last_text(),
              before + "y")

    session.draw_stroke()
    checks.true("the drawn stroke is recognized", "\\\\stub{" in session.candidates_ready(1))
    # Candidates show as they read: the extension asks the ink service.
    inktest.wait_for(lambda: log_lines("shell", "inktex-shell: previews "),
                     what="the candidates' previews")
    from gi.repository import Gio, GLib
    (shown,) = Gio.bus_get_sync(Gio.BusType.SESSION).call_sync(
        "org.inktex.Ink", "/org/inktex/Ink1", "org.inktex.Ink1", "Preview",
        GLib.Variant("(as)", (["\\frac{1}{2}", "x^{2}+1"],)), GLib.VariantType("(as)"),
        Gio.DBusCallFlags.NONE, 5000, None).unpack()
    checks.eq("the pad shows candidates as they read", shown, ["½", "x²+1"])

    # Clicking the candidate commits it through the IBus engine. Recording
    # is on in the settings: the formula is saved as an ink file, in a
    # directory the pad creates.
    config = os.path.join(os.environ["XDG_CONFIG_HOME"], "inktex")
    os.makedirs(config, exist_ok=True)
    with open(os.path.join(config, "config.toml"), "w") as f:
        f.write("[pad]\nrecord = true\n")
    recorded = os.path.join(os.environ["XDG_DATA_HOME"], "inktex", "recorded")
    before = last_text()
    session.click("candidate0")
    committed = before + "\\stub{"
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(committed),
                "the candidate in the entry")
    checks.true("clicking a candidate commits it", last_text().startswith(committed))
    inktest.wait_for(lambda: log_has("ink", "via frontend"), what="the commit report")
    checks.true("the commit went through the IBus engine", log_has("ink", "via frontend"))
    # The recording is an ink file the recognizer reads, labelled with the
    # chosen candidate; the stub recognizes the same strokes the same way.
    files = inktest.wait_for(lambda: os.path.isdir(recorded) and os.listdir(recorded),
                             what="the recorded formula")
    check = subprocess.run([recognizer, "recognize", "--backend", "stub", "--max", "1",
                            os.path.join(recorded, files[0])],
                           capture_output=True, text=True, timeout=30)
    checks.true("the chosen formula is recorded with its strokes as the label",
                check.returncode == 0 and check.stdout.rstrip().endswith("\tok")
                and "\\stub{" in check.stdout)
    after = last_text()
    keys.type("q")
    probe.until(text_is(after + "q"), "typing after the commit")
    checks.eq("the entry keeps the keyboard after a commit", last_text(), after + "q")

    def pad_state():
        try:
            with open(os.path.join(os.environ["XDG_STATE_HOME"], "inktex", "pad.json")) as f:
                return json.load(f)
        except (OSError, ValueError):
            return {}

    def count(name, text):
        return len(log_lines(name, text))

    # Not pinned: the pad fades out and closes after the insert.
    inktest.wait_for(lambda: count("shell", "inktex-shell: hidden") >= 1,
                     what="the pad closing after the insert")
    checks.true("unpinned, the pad closes after an insert",
                log_has("shell", "inktex-shell: inserted, closing"))
    # The pin keeps it open for more, and is remembered.
    checks.true("the pad opens again", session.show_pad(gtk_env))
    session.click("pin")
    inktest.wait_for(lambda: pad_state().get("pinned") is True, what="the pin remembered")
    checks.true("the pin is remembered", pad_state().get("pinned") is True)

    # InkTeX taken out of the input sources, leaving a plain layout: the
    # engine no longer takes the formula, and the extension inserts it
    # through the shell. The shell sees the settings file change.
    session.set_sources([("xkb", "us")])
    before = last_text()
    keys.type("\\")
    probe.until(text_is(before + "\\"), "a backslash typed with the US layout")
    checks.eq("a plain layout leaves the InkTeX engine", last_text(), before + "\\")
    session.draw_stroke()
    session.candidates_ready(2)
    before = last_text()
    session.click("candidate0")
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(before + "\\stub{"),
                "the candidate inserted through the shell")
    checks.true("with another input source the pad inserts through the shell",
                last_text().startswith(before + "\\stub{")
                and log_has("shell", "inktex-shell: inserted"))
    inktest.wait_for(lambda: log_has("shell", "inktex-shell: inserted, staying open"),
                     what="the insert shown")
    time.sleep(0.5)
    checks.true("pinned, the pad stays open after an insert",
                count("shell", "inktex-shell: hidden") == 1)

    # Opened for one formula: it closes after the insert, pinned or not.
    checks.true("inktex-pad --once opens the pad", session.show_pad(gtk_env, "--once"))
    inktest.wait_for(lambda: log_has("ink", "inktex-pad: once"), what="the pad told about once")
    session.draw_stroke()
    session.candidates_ready(3)
    before = last_text()
    session.click("candidate0")
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(before + "\\stub{"),
                "the one formula inserted")
    checks.true("opened for one formula, the pad closes after the insert",
                count("shell", "inktex-shell: inserted, closing") == 2)
    inktest.wait_for(lambda: count("shell", "inktex-shell: hidden") == 2,
                     what="the pad closing after the one formula")
    checks.true("closing keeps the pin", pad_state().get("pinned") is True)

    # Hiding the pad closes the ink service without asking for an answer:
    # the bus rejects none.
    started = count("ink", "ready shell")
    session.show_pad(gtk_env)
    inktest.wait_for(lambda: count("ink", "ready shell") > started, what="the ink service")
    closed = count("ink", "closed")
    hidden = subprocess.run(["dbus-send", "--session", "--print-reply",
                             "--dest=org.inktex.Shell", "/org/inktex/Shell1",
                             "org.inktex.Shell1.Hide"], capture_output=True, timeout=10)
    inktest.wait_for(lambda: count("ink", "closed") > closed, what="the ink service closing")
    time.sleep(0.2)
    checks.true("hiding the pad closes the ink service, and the bus rejects nothing",
                hidden.returncode == 0 and not log_has("bus", "Rejected"))

    # The extension's settings button opens InkTeX Settings, through its
    # desktop entry (here one that records being started).
    # While the pad has ink, Ctrl+Z (the default undo shortcut) undoes the
    # last stroke and the application does not see it; with an empty pad
    # the application gets it.
    started = count("ink", "ready shell")
    session.show_pad(gtk_env)
    inktest.wait_for(lambda: count("ink", "ready shell") > started, what="the ink service")
    session.draw_stroke()
    inktest.wait_for(lambda: log_has("shell", "key <Control>z held: undo"),
                     what="the undo shortcut held")
    probe.settle()
    before = last_text()
    undos = count("ink", "inktex-pad: undo")
    keys.ctrl("z")
    inktest.wait_for(lambda: count("ink", "inktex-pad: undo") > undos, what="the stroke undone")
    inktest.wait_for(lambda: log_has("shell", "key <Control>z released"),
                     what="the shortcut released with the pad empty")
    probe.settle()
    checks.true("with ink on the pad, Ctrl+Z undoes a stroke, not the application's text",
                log_has("shell", "undo by key <Control>z") and last_text() == before)
    probe.forget()
    keys.ctrl("z")
    probe.until(lambda line: line.startswith("TEXT "), "the application's undo")
    checks.true("with an empty pad, Ctrl+Z goes to the application",
                last_text() != before
                and count("ink", "inktex-pad: undo") == undos + 1)

    # Ctrl+Delete (the default clear shortcut) clears the pad while it has
    # ink; the clear button's tooltip names it.
    session.draw_stroke()
    inktest.wait_for(lambda: log_has("shell", "key <Control>Delete held: clear"),
                     what="the clear shortcut held")
    probe.settle()
    before = last_text()
    clears = count("ink", "inktex-pad: clear")
    keys.ctrl("Delete")
    inktest.wait_for(lambda: count("ink", "inktex-pad: clear") > clears, what="the pad cleared")
    inktest.wait_for(lambda: log_has("shell", "key <Control>Delete released"),
                     what="the clear shortcut released with the pad empty")
    probe.settle()
    checks.true("with ink on the pad, Ctrl+Delete clears it, not the application's text",
                log_has("shell", "clear by key <Control>Delete") and last_text() == before)
    bx, by, bw, bh = session.geometry("clear")
    keys.move(bx + bw // 2, by + bh // 2)
    inktest.wait_for(lambda: log_has("shell", "tooltip clear: Clear the pad (Ctrl+Delete)"),
                     what="the clear button's tooltip")
    checks.true("resting on the clear button shows its tooltip, with its key",
                log_has("shell", "tooltip clear: Clear the pad (Ctrl+Delete)"))

    # Scribbling over ink erases it; so does an eraser path (here the
    # right button, as a pen's side button). Undo brings the ink back.
    session.draw_stroke()
    session.scribble_over_stroke()
    inktest.wait_for(lambda: log_has("ink", "inktex-pad: scribble erased 1"),
                     what="the scribble erasing")
    checks.true("scribbling over a stroke erases it, and is not kept as ink",
                log_has("ink", "inktex-pad: scribble erased 1"))
    session.draw_stroke()
    session.erase_across_stroke()
    inktest.wait_for(lambda: log_has("ink", "inktex-pad: erased 1"), what="the eraser path")
    checks.true("a right-button path erases the stroke it crosses",
                log_has("shell", "inktex-shell: eraser stroke")
                and log_has("ink", "inktex-pad: erased 1"))
    undos = count("ink", "inktex-pad: undo")
    keys.ctrl("z")
    inktest.wait_for(lambda: count("ink", "inktex-pad: undo") > undos, what="the erasure undone")
    checks.true("after an erasure empties the pad, Ctrl+Z brings the ink back",
                count("ink", "inktex-pad: undo") > undos)
    shown = count("shell", "inktex-shell: status")
    inktest.wait_for(lambda: count("shell", "inktex-shell: status") > shown, what="new state")

    # Leaning: the button held still at the right edge builds up, then
    # slides the drawing (inktex-pad decides, the extension draws the view
    # it signals); the touch itself is no ink. Then a drag with Alt held
    # pans the drawing back.
    def views():
        return session.log_lines("ink", "inktex-pad: view at ")

    x, y, w, h = session.geometry("canvas")
    keys.move(x + w - 4, y + h // 2)
    keys.button(True)
    inktest.wait_for(lambda: log_has("ink", "inktex-pad: sliding right"), what="the slide",
                     timeout=10)
    time.sleep(0.5)
    keys.button(False)
    inktest.wait_for(lambda: views() and log_has("ink", "inktex-pad: leaned, no ink"),
                     what="the lean dropped")
    slid = float(views()[-1].split()[3])
    checks.true("held still at the right edge, the drawing slides, and nothing is drawn",
                slid > 0 and log_has("shell", "right lean, sliding"))
    keys.hold("Alt")
    keys.move(x + w // 2, y + h // 2)
    keys.button(True)
    for i in range(1, 6):
        keys.move(x + w // 2 + i * 20, y + h // 2)
    keys.button(False)
    keys.hold("Alt", False)
    inktest.wait_for(lambda: len(views()) >= 2, what="the view after panning")
    panned = float(views()[-1].split()[3])
    checks.true("dragging with Alt held pans the drawing back",
                abs(panned - (slid - 100)) < 2 and log_has("ink", "inktex-pad: panning"))

    # A candidate can be corrected before it goes in: the right button (as
    # a pen's side button) opens its LaTeX in a field that has the
    # keyboard; Enter inserts the correction, also what is recorded.
    ready = count("shell", "inktex-shell: status ready")
    session.draw_stroke()
    session.candidates_ready(ready + 1)
    session.alternatives_ready()
    # A very wide candidate (the stub's third) is cut short: the pad stays
    # as wide as its canvas.
    cx, _, cw, _ = session.geometry("canvas")
    wx, _, ww, _ = session.geometry("candidate2")
    checks.true(f"a wide candidate keeps within the canvas's width: {wx}+{ww} in {cx}+{cw}",
                wx + ww <= cx + cw + 2)
    probe.settle()
    before = last_text()
    session.right_click("candidate0")
    inktest.wait_for(lambda: log_has("shell", "inktex-shell: correcting 0 "),
                     what="the correction field")
    keys.ctrl("a")
    keys.type("3+22i")
    keys.key_code(uskeys.NAMED_KEYS["Return"])
    probe.until(text_is(before + "3+22i"), "the correction inserted")
    checks.eq("a corrected candidate goes in as corrected", last_text(), before + "3+22i")
    inktest.wait_for(lambda: any(json.load(open(os.path.join(recorded, n))).get("recognized")
                                 for n in os.listdir(recorded)),
                     what="the corrected recording")
    checks.true("the correction is recorded as the label",
                any(json.load(open(os.path.join(recorded, n))).get("label") == "3+22i"
                    for n in os.listdir(recorded)))
    keys.type("w")
    probe.until(text_is(before + "3+22iw"), "typing after the correction")
    checks.eq("the application has the keyboard again", last_text(), before + "3+22iw")

    # While candidates are shown, each is numbered and its digit inserts
    # it; pinned, Escape is left to the application.
    numbered = count("shell", 'inktex-shell: keys ["1","2","3"]')
    held = count("shell", "key 2 held: choose 1")
    escapes = count("shell", "key Escape held")
    released = count("shell", "key 2 released")
    session.draw_stroke()
    inktest.wait_for(lambda: count("shell", 'inktex-shell: keys ["1","2","3"]') > numbered,
                     timeout=30, what="the numbered candidates")
    inktest.wait_for(lambda: count("shell", "key 2 held: choose 1") > held, what="2 held")
    checks.true("pinned, the pad leaves Escape to the application",
                count("shell", "key Escape held") == escapes)
    probe.settle()
    before = last_text()
    keys.type("2")
    probe.until(text_is(before + "\\stub{alternative}"), "the second candidate inserted")
    checks.true("2 inserts the second candidate",
                last_text() == before + "\\stub{alternative}"
                and log_has("shell", "choose 1 by key 2"))
    inktest.wait_for(lambda: count("shell", "key 2 released") > released,
                     what="the keys released")
    keys.type("2")
    probe.until(text_is(before + "\\stub{alternative}2"), "a 2 typed")
    checks.eq("with no candidates, 2 goes to the application",
              last_text(), before + "\\stub{alternative}2")

    # With Shift, a candidate's key picks it as an image: inktex-pad draws
    # it (here stand-ins for latex and dvipng), the extension puts the PNG
    # on the clipboard, and by default pastes nothing. While Shift is held
    # the candidates say so.
    images = count("shell", "inktex-shell: copied image of ")
    held = count("shell", "key <Shift>2 held: image 1")
    session.draw_stroke()
    inktest.wait_for(lambda: count("shell", "key <Shift>2 held: image 1") > held,
                     timeout=30, what="Shift+2 held")
    probe.settle()
    before = last_text()
    marked = count("shell", "inktex-shell: pick mode image")
    keys.hold("Shift")
    inktest.wait_for(lambda: count("shell", "inktex-shell: pick mode image") > marked,
                     what="the candidates marked as picked as images")
    keys.type("2")
    keys.hold("Shift", False)
    inktest.wait_for(lambda: count("shell", "inktex-shell: copied image of ") > images,
                     what="the image copied")
    probe.settle()
    checks.true("Shift+2 copies the second candidate as an image, pasting nothing by default",
                log_has("shell", "image 1 by key <Shift>2") and last_text() == before
                and not any(line.startswith("PASTE") for line in probe.lines))
    with open(session.latex_log) as f:
        checks.true("the image drawn is of the second candidate",
                    "\\stub{alternative}" in f.read())

    # With pasting on, a Shift-click pastes it: Ctrl+V from the extension's
    # virtual keyboard, the clipboard holding the PNG.
    with open(os.path.join(config, "config.toml"), "w") as f:
        f.write("[pad]\nrecord = true\n[images]\npaste = true\n")
    ready = count("shell", "inktex-shell: status ready")
    session.draw_stroke()
    session.candidates_ready(ready + 1)
    session.alternatives_ready()
    keys.hold("Shift")
    inktest.wait_for(lambda: count("shell", "inktex-shell: pick mode image") > marked + 1,
                     what="the candidates marked again")
    session.click("candidate0")
    keys.hold("Shift", False)
    pasted = probe.until(lambda line: line.startswith("PASTE"), "the paste")
    checks.true("with pasting on, a Shift-click pastes the image",
                log_has("shell", "inktex-shell: pasted") and "image/png" in pasted.split())

    # Not pinned, the open pad holds Escape, and Escape closes it without
    # the application seeing the key.
    session.click("pin")
    inktest.wait_for(lambda: pad_state().get("pinned") is False, what="the pin off")
    inktest.wait_for(lambda: count("shell", "key Escape held: close") > escapes,
                     what="Escape held")
    hidden = count("shell", "inktex-shell: hidden")
    released = count("shell", "key Escape released")
    probe.settle()
    before = last_text()
    keys.key_code(uskeys.NAMED_KEYS["Escape"])
    inktest.wait_for(lambda: count("shell", "inktex-shell: hidden") > hidden,
                     what="Escape closing the pad")
    probe.settle()
    checks.true("Escape closes the pad, and the application does not see it",
                log_has("shell", "close by key Escape") and last_text() == before)
    inktest.wait_for(lambda: count("shell", "key Escape released") > released,
                     what="Escape released")
    checks.true("the closed pad holds no keys",
                count("shell", "key Escape released") > released)

    # Pen capture: inktex-pad reads the tablet's pen itself (here a pipe in
    # its place) and maps the whole tablet onto the canvas; the extension
    # draws it, and the mouse still clicks.
    with open(os.path.join(config, "config.toml"), "w") as f:
        f.write("[pad]\nrecord = true\npen_capture = true\n")
    os.mkfifo(session.pen_pipe)
    started = count("ink", "pen captured: test pen")
    checks.true("the pad opens with the pen captured", session.show_pad(gtk_env))
    inktest.wait_for(lambda: count("ink", "pen captured: test pen") > started,
                     what="the pen captured")
    x, y, w, h = session.geometry("canvas")
    ready = count("shell", "inktex-shell: status ready")
    with open(session.pen_pipe, "w") as pen:
        def report(t, *events):
            for kind, code, value in events:
                pen.write(f"{kind} {code} {value} {t}\n")
            pen.write(f"0 0 0 {t}\n")
            pen.flush()
        pen.write("axes 32000 20000 200 8191\n")
        report(0, (1, 320, 1), (3, 0, 8000), (3, 1, 10000))
        report(10, (1, 330, 1), (3, 24, 4000))
        for i in range(1, 11):
            report(10 + 10 * i, (3, 0, 8000 + 1600 * i))
        report(130, (1, 330, 0), (3, 24, 0))
        report(140, (1, 320, 0))
        inktest.wait_for(lambda: log_lines("shell", "inktex-shell: pen up "), what="the pen up")
        down = log_lines("shell", "inktex-shell: pen down ")[-1].split()[3:5]
        up = log_lines("shell", "inktex-shell: pen up ")[-1].split()[3:5]
        (dx, dy), (ux, uy) = [float(v) for v in down], [float(v) for v in up]
        checks.true(f"the whole tablet's width maps onto the canvas: {down}, {up} on {w}x{h}",
                    abs(dx - w / 4) <= 2 and abs(ux - 3 * w / 4) <= 2
                    and abs(dy - h / 2) <= 2 and abs(uy - h / 2) <= 2)
        session.candidates_ready(ready + 1)
        # The side button pressed while hovering, the pen not moving: the
        # pen shows at once that touching would erase, and again when let go.
        report(150, (1, 320, 1), (3, 0, 16000), (3, 1, 10000))
        report(160, (1, 331, 1))
        inktest.wait_for(lambda: log_has("shell", "inktex-shell: pen hovers as an eraser"),
                         what="the eraser shown while hovering")
        report(170, (1, 331, 0))
        inktest.wait_for(lambda: count("shell", "inktex-shell: pen hovers as ink") > 0,
                         what="ink shown again")
        checks.true("a side button pressed while the pen hovers shows the eraser at once",
                    log_has("shell", "inktex-shell: pen hovers as an eraser"))
        # Hovering at the right edge leans too: the drawing slides.
        slides = count("ink", "inktex-pad: sliding right")
        report(200, (1, 320, 1), (3, 0, 31900), (3, 1, 10000))
        inktest.wait_for(lambda: count("ink", "inktex-pad: sliding right") > slides,
                         what="the hovering pen's slide", timeout=10)
        report(1000, (1, 320, 0))
        inktest.wait_for(lambda: count("ink", "inktex-pad: not leaning") and float(
            session.log_lines("ink", "inktex-pad: view at ")[-1].split()[3]) > 0,
            what="the view slid")
        checks.true("the captured pen hovering at the right edge slides the drawing",
                    count("ink", "inktex-pad: sliding right") > slides)
    # The pipe closed, as an unplugged tablet would: the pad says so.
    inktest.wait_for(lambda: log_lines("shell", "inktex-shell: pen notice: Tablet unplugged"),
                     what="the unplugged notice in the extension", timeout=10)
    checks.true("an unplugged tablet shows on the pad",
                bool(log_lines("shell", "inktex-shell: pen notice: Tablet unplugged")))
    probe.settle()
    before = last_text()
    session.click("candidate0")
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(before + "\\stub{"),
                "the candidate clicked with the mouse")
    checks.true("with the pen captured, the mouse still clicks a candidate",
                last_text().startswith(before + "\\stub{"))

    if os.path.exists(gnomesession.PREFS_HOST):
        started = os.path.join(work, "settings-started")
        with open(os.path.join(session.apps, "applications", "org.inktex.Settings.desktop"),
                  "w") as f:
            f.write("[Desktop Entry]\nType=Application\nName=InkTeX Settings\n"
                    f"Exec=touch {started}\n")
        subprocess.run(["gdbus", "call", "--session", "--dest", "org.gnome.Shell",
                        "--object-path", "/org/gnome/Shell",
                        "--method", "org.gnome.Shell.Extensions.OpenExtensionPrefs",
                        gnomesession.UUID, "", "{}"],
                       capture_output=True, timeout=10)
        inktest.wait_for(lambda: os.path.exists(started), timeout=30,
                         what="InkTeX Settings started from the extension's settings")
        checks.true("the extension's settings open InkTeX Settings", os.path.exists(started))

    session.close()
    checks.exit()


if __name__ == "__main__":
    main()
