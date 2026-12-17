#!/usr/bin/env python3
"""The fcitx5 addon end to end under a real Wayland compositor.

1. A headless compositor on a private runtime dir: sway (wlroots; fcitx5
   speaks input-method-v2 to it) or KWin (Plasma's; it starts fcitx5
   itself, which speaks input-method-v1 to it).
2. fcitx5 with only its D-Bus module, the Wayland frontends, the keyboard
   engine and InkTeX loaded from the build tree. At first only a plain US
   layout is configured: the pad's commits work all the same. Then InkTeX
   is added and selected.
3. A GTK4 window with a text entry, the "application" (text-input-v3).
4. Keys go in as a user's would, through the compositor, by key code on a
   US layout: from one virtual keyboard and pointer for the whole test on
   sway (wlrinput.py), through KWin's fake input on KWin (fakeinput.py).
   fcitx5 grabs them, and InkTeX's commits arrive in the entry.
5. With a pad and a recognizer given: the pad (wlr-layer-shell) opens
   without taking keyboard focus, a pointer draws on it (and on KWin a
   finger), the stub recognizer answers, and clicking the candidate
   commits it through fcitx5 (org.inktex.Frontend1) into the entry. Text
   committed while no entry has focus is held until the entry is focused
   again. With Shift, a candidate is picked as an image, drawn by stand-ins
   for latex and dvipng (so the test needs no TeX) and copied; fcitx5
   cannot paste it on Wayland, and the pad says so.

Skips (exit 77) when the compositor, fcitx5, the GTK4 GI bindings or
pywayland are missing, and on KWin without its fake-input.xml
(plasma-wayland-protocols).

Usage: fcitx5_wayland_test.py sway|kwin <build dir with fcitx5/> <fcitx5 addon dir>
                              [<inktex-pad> <inktex-recognizer>]
"""
import ast
import glob
import json
import os
import re
import select
import shutil
import subprocess
import sys
import textwrap
import time

import inktest
from gtkprobe import PROBE, Lines

HERE = os.path.dirname(os.path.abspath(__file__))
FCITX5_ARGS = ["--disable=all", "--enable=dbus,wayland,waylandim,keyboard,inktex",
               "--verbose=*=4,inktex=5"]

PROFILE = """\
[Groups/0]
Name=Default
Default Layout=us
DefaultIM=keyboard-us

[Groups/0/Items/0]
Name=keyboard-us
Layout=

[GroupOrder]
0=Default
"""


class Input:
    """Keys, pointer and touch, sent through the compositor."""

    def __init__(self, compositor, work, log):
        self.compositor, self.work, self.log = compositor, work, log
        self.helper = None
        self.has_touch = compositor == "kwin"
        self.script = "fakeinput.py" if compositor == "kwin" else "wlrinput.py"

    def attach(self):
        """Adds the devices to the seat, before the clients start, as real
        devices would be: a device added later reaches a client only once it
        has bound it, events before that are lost, and a window refocused
        while the seat has no keyboard never gets keyboard focus."""
        self.helper = inktest.start(
            [sys.executable, "-I", os.path.join(HERE, self.script),
             os.path.join(self.work, "input-protocols")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(self.log, "a"),
            text=True)
        if self.helper.stdout.readline().strip() != "ready":
            raise TimeoutError("the input helper did not start")

    def send(self, cmd):
        self.helper.stdin.write(cmd + "\n")
        self.helper.stdin.flush()
        if self.helper.stdout.readline().strip() != "ok":
            raise TimeoutError(f"the input helper failed on {cmd!r}")

    def type(self, text):
        self.send(f"type {text}")

    def key(self, name):
        self.send(f"key {name}")

    def close(self):
        if self.helper is not None:
            self.helper.stdin.write("quit\n")
            self.helper.stdin.close()
            self.helper.wait(timeout=10)


def protocol_file(name):
    path = os.path.join("/usr/share/plasma-wayland-protocols", name)
    return path if os.path.exists(path) else None


def start_sway(work, logs, fcitx_env):
    """Headless sway, then fcitx5 as its input method."""
    run = os.environ["XDG_RUNTIME_DIR"]
    conf = os.path.join(work, "sway.conf")
    with open(conf, "w") as f:
        f.write("output * resolution 800x600\n")
    sway_env = dict(os.environ, WLR_BACKENDS="headless", WLR_RENDERER="pixman",
                    WLR_LIBINPUT_NO_DEVICES="1")
    sway = inktest.start(["sway", "-c", conf], env=sway_env,
                         stdout=subprocess.DEVNULL, stderr=open(logs["compositor"], "w"))
    wait_for_socket(sway, "sway")
    os.environ["SWAYSOCK"] = inktest.wait_for(
        lambda: next(iter(glob.glob(os.path.join(run, "sway-ipc.*.sock"))), None),
        what="sway's IPC socket")
    env = dict(fcitx_env, WAYLAND_DISPLAY=os.environ["WAYLAND_DISPLAY"])
    return inktest.start(["fcitx5", *FCITX5_ARGS], env=env,
                         stdout=subprocess.DEVNULL, stderr=open(logs["fcitx5"], "w"))


def start_kwin(work, logs, fcitx_env):
    """Headless KWin, which starts fcitx5 as its input method, as Plasma does."""
    im = os.path.join(work, "fcitx5-im.sh")
    with open(im, "w") as f:
        f.write("#!/bin/sh\n")
        for var in ("FCITX_ADDON_DIRS", "XDG_DATA_DIRS", "LD_PRELOAD", "ASAN_OPTIONS"):
            if var in fcitx_env:
                f.write(f"export {var}='{fcitx_env[var]}'\n")
        f.write(f"exec fcitx5 {' '.join(repr(a) for a in FCITX5_ARGS)} "
                f">/dev/null 2>>{logs['fcitx5']}\n")
    os.chmod(im, 0o755)
    kwin = inktest.start(
        ["kwin_wayland", "--virtual", "--width", "800", "--height", "600",
         "--socket", "wayland-inktex", "--no-lockscreen", "--no-global-shortcuts",
         "--inputmethod", im],
        env=dict(os.environ, KWIN_COMPOSE="Q"),
        stdout=subprocess.DEVNULL, stderr=open(logs["compositor"], "w"))
    wait_for_socket(kwin, "KWin")
    return kwin  # fcitx5 lives and dies with it


def wait_for_socket(proc, name):
    run = os.environ["XDG_RUNTIME_DIR"]

    def socket():
        if proc.poll() is not None:
            return "exited"
        names = [n for n in os.listdir(run)
                 if n.startswith("wayland-") and not n.endswith(".lock")]
        return names[0] if names else None
    display = inktest.wait_for(socket, what=f"{name}'s Wayland socket")
    if display == "exited":
        inktest.fail(f"{name} exited at startup")
    os.environ["WAYLAND_DISPLAY"] = display


def main():
    if len(sys.argv) not in (4, 6) or sys.argv[1] not in ("sway", "kwin"):
        sys.exit(__doc__)
    compositor = sys.argv[1]
    build, addon_dir = (os.path.abspath(a) for a in sys.argv[2:4])
    pad_bin, recognizer = ([os.path.abspath(a) for a in sys.argv[4:6]]
                           if len(sys.argv) == 6 else (None, None))
    try:
        import gi
        gi.require_version("Gtk", "4.0")
        from gi.repository import Gtk  # noqa: F401
    except (ImportError, ValueError) as e:
        inktest.skip(f"GTK4 GI bindings: {e}")
    try:
        import pywayland  # noqa: F401
    except ImportError:
        inktest.skip("no pywayland, for the input devices")
    if compositor == "sway":
        inktest.require("sway", "fcitx5")
    else:
        inktest.require("kwin_wayland", "fcitx5")
        if not protocol_file("fake-input.xml"):
            inktest.skip("no fake-input.xml (plasma-wayland-protocols)")

    work = inktest.isolate()
    services = os.path.join(work, "services")
    os.makedirs(services)
    logs = {name: os.path.join(work, f"{name}.log")
            for name in ("compositor", "fcitx5", "probe", "input", "pad", "recognizer")}
    if pad_bin:
        # The stub recognizer, started by D-Bus activation like the real one.
        wrapper = os.path.join(work, "recognizer.sh")
        with open(wrapper, "w") as f:
            f.write(f"#!/bin/sh\nexec {recognizer} serve --backend stub "
                    f">>{logs['recognizer']} 2>&1\n")
        os.chmod(wrapper, 0o755)
        with open(os.path.join(services, "org.inktex.Recognizer.service"), "w") as f:
            f.write(f"[D-BUS Service]\nName=org.inktex.Recognizer\nExec={wrapper}\n")
    inktest.private_session_bus(work, service_dirs=[services])
    for var in ("WAYLAND_DISPLAY", "DISPLAY", "SWAYSOCK", "GTK_IM_MODULE",
                "QT_IM_MODULE", "XMODIFIERS"):
        os.environ.pop(var, None)
    for path in logs.values():
        open(path, "a").close()
    inktest.show_logs_on_failure(*logs.values())

    # fcitx5's configuration: only a plain US layout. InkTeX is added later.
    profile_dir = os.path.join(os.environ["XDG_CONFIG_HOME"], "fcitx5")
    os.makedirs(profile_dir)
    with open(os.path.join(profile_dir, "profile"), "w") as f:
        f.write(PROFILE)
    fcitx_env = dict(
        os.environ,
        FCITX_ADDON_DIRS=f"{build}/fcitx5:{addon_dir}",
        XDG_DATA_DIRS=f"{build}:/usr/local/share:/usr/share")
    # Sanitized builds: the addon needs the sanitizer runtime in fcitx5.
    # fcitx5's own allocations at exit are not the addon's to check.
    preload = os.environ.get("INKTEX_TEST_FCITX5_PRELOAD")
    if preload:
        fcitx_env.update(LD_PRELOAD=preload, ASAN_OPTIONS="detect_leaks=0")

    start = start_sway if compositor == "sway" else start_kwin
    fcitx = start(work, logs, fcitx_env)

    def log_has(name, text):
        with open(logs[name]) as f:
            return text in f.read()
    inktest.wait_for(lambda: log_has("fcitx5", "Loaded addon inktex")
                     or fcitx.poll() is not None, timeout=20, what="fcitx5 loading InkTeX")
    if fcitx.poll() is not None:
        inktest.fail("fcitx5 exited at startup")

    keys = Input(compositor, work, logs["input"])
    keys.attach()

    # The application.
    probe_py = os.path.join(work, "probe.py")
    with open(probe_py, "w") as f:
        f.write(textwrap.dedent(PROBE))
    gtk_env = dict(os.environ, GDK_BACKEND="wayland", GTK_A11Y="none",
                   GTK_IM_MODULE="wayland", GSK_RENDERER="cairo")

    def start_probe(*args):
        proc = inktest.start([sys.executable, "-I", probe_py, *args], env=gtk_env,
                             stdout=subprocess.PIPE, stderr=open(logs["probe"], "a"))
        out = Lines(proc, "the probe")
        out.until(lambda line: line == "READY", "the probe window")
        return out
    probe = start_probe()
    inktest.wait_for(lambda: log_has("fcitx5", "focus in org.inktex.Probe"), timeout=15,
                     what="fcitx5 seeing the entry focused")

    checks = inktest.Checks()

    def text_is(want):
        return lambda line: line == f"TEXT {want!r}"

    def last_text():
        texts = [line for line in probe.lines if line.startswith("TEXT ")]
        return ast.literal_eval(texts[-1][5:]) if texts else ""

    from gi.repository import Gio, GLib
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    try:
        # Only the plain layout is configured: keys go through untouched, yet
        # the addon is loaded and takes the pad's commits.
        keys.type("\\a")
        probe.until(text_is("\\a"), "a backslash typed with the plain layout")
        checks.eq("the plain layout types a backslash", last_text(), "\\a")
        # A person reaches for the pad some time after the last key: commits
        # microseconds after one can be lost (see open-questions.md).
        time.sleep(0.2)
        bus.call_sync("org.inktex.Frontend", "/org/inktex/Frontend1", "org.inktex.Frontend1",
                      "Commit", GLib.Variant("(s)", ("1 ",)), None,
                      Gio.DBusCallFlags.NONE, 5000, None)
        probe.until(text_is("\\a1 "), "the pad's text with the plain layout")
        checks.eq("the pad commits with InkTeX not among the input methods", last_text(), "\\a1 ")
        # InkTeX added to the input methods, as in the settings, and
        # selected: fcitx5's second input method is its "active" one.
        def controller(method, args=None, reply=None):
            return bus.call_sync(
                "org.fcitx.Fcitx5", "/controller", "org.fcitx.Fcitx.Controller1", method,
                args, GLib.VariantType(reply) if reply else None,
                Gio.DBusCallFlags.NONE, 5000, None)
        controller("SetInputMethodGroupInfo", GLib.Variant(
            "(ssa(ss))", ("Default", "us", [("keyboard-us", ""), ("inktex", "")])))
        controller("Activate")
        inktest.wait_for(
            lambda: controller("CurrentInputMethod", reply="(s)").unpack()[0] == "inktex",
            what="InkTeX selected")
        time.sleep(0.2)
        p = "\\a1 "
        keys.type("\\alpha ")
        probe.until(text_is(p + "α "), "α in the entry")
        checks.eq("\\alpha commits α", last_text(), p + "α ")
        keys.type("x^2")
        probe.until(text_is(p + "α x²"), "x² in the entry")
        checks.eq("x^2 commits x²", last_text(), p + "α x²")
        # Keys TeX mode does not take are forwarded to the application.
        keys.type(" ab")
        probe.until(text_is(p + "α x² ab"), "plain keys in the entry")
        checks.eq("plain keys pass through", last_text(), p + "α x² ab")
        # Escape gives the literal command.
        keys.type("\\be")
        keys.key("Escape")
        probe.until(text_is(p + "α x² ab\\be"), "the literal command")
        checks.eq("escape commits the literal text", last_text(), p + "α x² ab\\be")
        if pad_bin:
            pad_checks(checks, compositor, logs, gtk_env, pad_bin, probe, keys, text_is,
                       last_text, start_probe, log_has)
    except TimeoutError as e:
        checks.true(str(e), False)
    keys.close()
    checks.exit()


def pad_checks(checks, compositor, logs, gtk_env, pad_bin, probe, keys, text_is,
               last_text, start_probe, log_has):
    fake_bin, latex_log = inktest.fake_renderer(os.path.dirname(logs["pad"]))
    gtk_env = dict(gtk_env, PATH=fake_bin + os.pathsep + gtk_env.get("PATH", ""))
    pad_proc = inktest.start([pad_bin], env=dict(gtk_env, INKTEX_DEBUG="1"),
                             stdout=subprocess.PIPE, stderr=open(logs["pad"], "w"))
    pad = Lines(pad_proc, "the pad")
    pad.until(lambda line: line == "inktex-pad: ready layer-shell=true", "the pad")

    def pad_state():
        try:
            with open(os.path.join(os.environ["XDG_STATE_HOME"], "inktex", "pad.json")) as f:
                return json.load(f)
        except (OSError, ValueError):
            return {}

    def geometry(name):
        line = pad.until(lambda line: line.startswith(f"inktex-pad: geometry {name} "),
                         f"the position of {name}")
        return [int(v) for v in line.split()[3:]]
    canvas = geometry("canvas")

    # The grip moves the pad and the corner resizes its canvas; where it
    # was left is remembered. Only on sway: headless KWin sends the pad no
    # frame callbacks, so GTK never commits again after its first frame and
    # no change to the layer surface reaches KWin (a real Plasma session
    # does send them).
    if compositor == "sway":
        def drag(name, dx, dy):
            gx, gy, gw, gh = geometry(name)
            sx, sy = gx + gw // 2, gy + gh // 2
            pad.forget()
            keys.send(f"move {sx} {sy}")
            keys.send("down")
            for i in range(1, 11):
                keys.send(f"move {sx + i * dx // 10} {sy + i * dy // 10}")
            keys.send("up")
            try:
                pad.until(lambda line: line.startswith("inktex-pad: placement "), f"the {name} drag")
            except TimeoutError:
                print("pad output:", [line for line in pad.lines if "geometry" not in line],
                      file=sys.stderr)
                raise
            return geometry("canvas")

        def near(a, b):
            return all(abs(x - y) <= 3 for x, y in zip(a, b))
        moved = drag("grip", -50, -200)
        checks.true(f"dragging the grip moves the pad: {canvas} to {moved}",
                    near(moved, [canvas[0] - 50, canvas[1] - 200, canvas[2], canvas[3]]))
        resized = drag("resize", 80, 40)
        checks.true(f"dragging the corner resizes the canvas: {moved} to {resized}",
                    near(resized, [moved[0], moved[1], moved[2] + 80, moved[3] + 40]))
        with open(os.path.join(os.environ["XDG_STATE_HOME"], "inktex", "pad.json")) as f:
            saved = json.load(f)
        checks.true(f"the placement is remembered: {saved}",
                    abs(saved["canvas_width"] - resized[2]) <= 3
                    and abs(saved["canvas_height"] - resized[3]) <= 3)
        canvas = resized

        # The large pad fills the screen but a margin, to write bigger;
        # turned off, the size left before comes back.
        def toggle_large():
            bx, by, bw, bh = geometry("large")
            pad.forget()
            keys.send(f"move {bx + bw // 2} {by + bh // 2}")
            keys.send("down")
            keys.send("up")

        toggle_large()
        line = pad.until(lambda line: line.startswith("inktex-pad: large true: "), "the large pad")
        size = re.search(r"canvas_width: (\d+), canvas_height: (\d+)", line).groups()
        big = pad.until(lambda line: line.startswith("inktex-pad: geometry canvas ")
                        and line.split()[5:7] == list(size), "the large canvas")
        big = [int(v) for v in big.split()[3:]]
        checks.true(f"the large pad is much larger: {canvas} to {big}",
                    big[2] * big[3] > 1.5 * canvas[2] * canvas[3]
                    and pad_state().get("large") is True)
        toggle_large()
        pad.until(lambda line: line.startswith("inktex-pad: large false: "), "the pad back")
        back = pad.until(lambda line: line == "inktex-pad: geometry canvas "
                         + " ".join(map(str, canvas)), "the size left before")
        checks.true("turned off, the pad has the size it was left at",
                    pad_state().get("large") is False and back is not None)

    # The entry keeps the keyboard while the pad is open.
    before = last_text()
    keys.type("z")
    probe.until(text_is(before + "z"), "typing with the pad open")
    checks.eq("the pad leaves keyboard focus with the application", last_text(),
              before + "z")

    # One stroke, a diagonal line across the middle of the canvas.
    x, y, w, h = canvas
    keys.send(f"move {x + w // 4} {y + h // 4}")
    keys.send("down")
    for i in range(1, 11):
        keys.send(f"move {x + w // 4 + i * w // 20} {y + h // 4 + i * h // 20}")
    keys.send("up")
    pad.until(lambda line: line.startswith("inktex-pad: stroke "), "the stroke")
    status = pad.until(lambda line: line.startswith("inktex-pad: status Ready"),
                       "candidates", timeout=30)
    checks.true("the drawn stroke is recognized", "\\\\stub{" in status)
    checks.true("the first answer comes alone", "alternative" not in status)
    previews = pad.until(lambda line: line.startswith("inktex-pad: previews "), "the previews")
    checks.true("the candidates are shown with their previews", "\\\\stub{" in previews)
    # With the pen at rest a while longer, alternatives follow the answer.
    more = pad.until(lambda line: line.startswith("inktex-pad: status Ready")
                     and "alternative" in line, "the alternatives", timeout=30)
    shown = re.findall(r"\\\\stub\{(\w+)\}", more)
    checks.eq("the answer stays first, the alternative after it",
              [shown[0].isdigit(), shown[1:]], [True, ["alternative"]])
    # A very wide candidate (the stub's third) is cut short: the pad stays
    # as wide as its canvas.
    pad.until(lambda line: line.startswith("inktex-pad: geometry candidate2 "),
              "the wide candidate laid out")
    time.sleep(0.3)
    pad.settle()
    cx, _, cw, _ = geometry("canvas")
    wx, _, ww, _ = geometry("candidate2")
    checks.true(f"a wide candidate keeps within the canvas's width: {wx}+{ww} in {cx}+{cw}",
                wx + ww <= cx + cw + 2 and cw == w)
    # Leaning: the button held still at the right edge builds up, then
    # slides the drawing left, for more room; the touch itself is no ink.
    def views():
        return [line for line in pad.lines if line.startswith("inktex-pad: view at ")]

    keys.send(f"move {x + w - 4} {y + h // 2}")
    keys.send("down")
    pad.until(lambda line: line == "inktex-pad: sliding right", "the slide", timeout=10)
    time.sleep(0.5)
    keys.send("up")
    pad.until(lambda line: line == "inktex-pad: leaned, no ink", "the lean dropped")
    slid = float(pad.until(lambda line: len(views()) == 1 and line in views(),
                           "where the slide left the view").split()[3])
    checks.true("held still at the right edge, the pad slides its drawing, drawing nothing",
                slid > 0 and "inktex-pad: leaning right" in pad.lines)
    # Panning: a drag with Alt held (as fcitx5 tells the pad) moves the
    # drawing with it.
    keys.send("hold Alt")
    time.sleep(0.3)
    keys.send(f"move {x + w // 2} {y + h // 2}")
    keys.send("down")
    for i in range(1, 6):
        keys.send(f"move {x + w // 2 + i * 20} {y + h // 2}")
    keys.send("up")
    keys.send("release Alt")
    panned = float(pad.until(lambda line: len(views()) == 2 and line == views()[1],
                             "the view after panning").split()[3])
    checks.true("dragging with Alt held pans the drawing back",
                abs(panned - (slid - 100)) < 2 and "inktex-pad: panning" in pad.lines)
    # For looking at the pad: INKTEX_TEST_SCREENSHOT=out.png (sway; needs grim).
    shot = os.environ.get("INKTEX_TEST_SCREENSHOT")
    if shot and compositor == "sway":
        time.sleep(0.2)
        subprocess.run(["grim", shot], check=False, timeout=10)

    def click(name):
        bx, by, bw, bh = geometry(name)
        keys.send(f"move {bx + bw // 2} {by + bh // 2}")
        keys.send("down")
        keys.send("up")

    # The pin keeps the pad open after an insert, and is remembered.
    click("pin")
    inktest.wait_for(lambda: pad_state().get("pinned") is True, what="the pin remembered")
    checks.true("the pin is remembered", pad_state().get("pinned") is True)

    # Clicking the candidate commits it to the entry through fcitx5.
    bx, by, bw, bh = geometry("candidate0")
    before = last_text()
    keys.send(f"move {bx + bw // 2} {by + bh // 2}")
    keys.send("down")
    keys.send("up")
    committed = before + "\\stub{"
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(committed),
                "the candidate in the entry")
    checks.true("clicking a candidate commits it", last_text().startswith(committed))
    pad.until(lambda line: "via frontend" in line, "the commit report")
    checks.true("the commit went through the frontend",
                any("via frontend" in line for line in pad.lines))
    pad.until(lambda line: line.startswith("inktex-pad: inserted"), "the insert shown")
    checks.true("pinned, the pad stays open after an insert",
                any(line == "inktex-pad: inserted, staying open" for line in pad.lines)
                and pad_proc.poll() is None)
    after_commit = last_text()
    keys.type("q")
    probe.until(text_is(after_commit + "q"), "typing after the commit")
    checks.eq("the entry keeps focus after a commit", last_text(), after_commit + "q")

    # While the pad has ink, Ctrl+Z (the default undo shortcut) undoes the
    # last stroke: the pad claims it from fcitx5, which keeps it from the
    # application. With an empty pad the application gets it.
    pad.forget()
    keys.send(f"move {x + w // 2} {y + h // 4}")
    keys.send("down")
    for i in range(1, 11):
        keys.send(f"move {x + w // 2 + i * w // 40} {y + h // 4 + i * h // 40}")
    keys.send("up")
    pad.until(lambda line: line == 'inktex-pad: claimed ["<Control>z", "<Control>Delete"]',
              "the undo and clear shortcuts claimed")
    probe.settle()
    before = last_text()
    keys.send("ctrl z")
    pad.until(lambda line: line == "inktex-pad: undo by key <Control>z", "the stroke undone")
    pad.until(lambda line: line == "inktex-pad: claimed []", "the shortcut released")
    probe.settle()
    checks.eq("with ink on the pad, Ctrl+Z undoes a stroke, not the application's text",
              last_text(), before)
    probe.forget()
    keys.send("ctrl z")
    probe.until(lambda line: line.startswith("TEXT "), "the application's undo")
    checks.true("with an empty pad, Ctrl+Z goes to the application",
                last_text() != before
                and sum(line == "inktex-pad: undo by key <Control>z" for line in pad.lines) == 1)

    # Scribbling over ink erases it, and the shortcut stays claimed so Ctrl+Z
    # brings it back; a right-button path erases what it crosses.
    def stroke_across():
        keys.send(f"move {x + w // 4} {y + h // 4}")
        keys.send("down")
        for i in range(1, 11):
            keys.send(f"move {x + w // 4 + i * w // 20} {y + h // 4 + i * h // 40}")
        keys.send("up")
        pad.until(lambda line: line.startswith("inktex-pad: stroke "), "the stroke")

    pad.forget()
    stroke_across()
    keys.send(f"move {x + w // 4 - 10} {y + h // 4}")
    keys.send("down")
    # Paced, with a point midway, so that GTK does not merge the turns.
    left, right = x + w // 4 - 10, x + 3 * w // 4 + 10
    for i in range(1, 11):
        a, b = (left, right) if i % 2 else (right, left)
        for j in (1, 2):
            keys.send(f"move {a + (b - a) * j // 2} {y + h // 4 + (2 * i + j - 2) * h // 80}")
            time.sleep(0.03)
    keys.send("up")
    pad.until(lambda line: line.startswith("inktex-pad: scribble erased"), "the scribble")
    checks.true("scribbling over a stroke erases it",
                "inktex-pad: scribble erased 1" in pad.lines)
    probe.settle()
    before = last_text()
    keys.send("ctrl z")
    pad.until(lambda line: line == "inktex-pad: undo by key <Control>z", "the erasure undone")
    probe.settle()
    checks.eq("after an erasure empties the pad, Ctrl+Z undoes it, not the application's text",
              last_text(), before)
    pad.forget()
    keys.send(f"move {x + w // 2 + 20} {y + h // 4 - 10}")
    keys.send("right-down")
    for i in range(1, 11):
        keys.send(f"move {x + w // 2 + 20 - i * 4} {y + h // 4 - 10 + i * h // 30}")
    keys.send("right-up")
    pad.until(lambda line: line.startswith("inktex-pad: erased"), "the eraser path")
    # It found the stroke the undo brought back.
    checks.true("a right-button path erases the stroke it crosses",
                "inktex-pad: eraser stroke (button)" in pad.lines
                and "inktex-pad: erased 1" in pad.lines)
    keys.send("ctrl z")
    pad.until(lambda line: line == "inktex-pad: undo by key <Control>z", "the second erasure undone")
    keys.send("ctrl z")
    pad.until(lambda line: line == "inktex-pad: claimed []", "the shortcut released")

    # Ctrl+Delete (the default clear shortcut) clears the pad while it has
    # ink, the application not seeing it, and undo brings the ink back.
    pad.forget()
    stroke_across()
    pad.until(lambda line: line.startswith('inktex-pad: claimed ["<Control>z", "<Control>Delete"'),
              "the clear shortcut claimed")
    probe.settle()
    before = last_text()
    keys.send("ctrl Delete")
    pad.until(lambda line: line == "inktex-pad: clear by key <Control>Delete", "the pad cleared")
    pad.until(lambda line: line == 'inktex-pad: claimed ["<Control>z"]',
              "the clear shortcut released, undo kept")
    probe.settle()
    checks.eq("with ink on the pad, Ctrl+Delete clears it, not the application's text",
              last_text(), before)
    pad.forget()
    keys.send("ctrl z")
    # The undo, and the clear shortcut claimed again (in either order).
    undone = "inktex-pad: undo by key <Control>z"
    back = 'inktex-pad: claimed ["<Control>z", "<Control>Delete"'
    pad.until(lambda line: line == undone, "the clear undone")
    pad.until(lambda line: line.startswith(back), "the clear shortcut claimed again")
    checks.true("undo brings the cleared ink back",
                undone in pad.lines and any(line.startswith(back) for line in pad.lines))
    keys.send("ctrl z")
    pad.until(lambda line: line == "inktex-pad: claimed []", "the shortcuts released")
    pad.until(lambda line: line.startswith("inktex-pad: status Empty"), "the pad empty")

    # While candidates are shown, each is numbered and its digit inserts
    # it (Enter the first); pinned, the pad leaves Escape to the
    # application.
    pad.forget()
    stroke_across()
    pad.until(lambda line: line.startswith("inktex-pad: status Ready")
              and "alternative" in line, "the alternatives", timeout=30)
    pad.until(lambda line: line == 'inktex-pad: keys ["1", "2", "3"]', "the numbered candidates")
    claimed = pad.until(lambda line: line.startswith("inktex-pad: claimed [")
                        and '"3"' in line, "the candidate keys claimed")
    checks.eq("the pad claims the undo and clear shortcuts, 1 to 3, and Enter, alone and with "
              "Shift (as an image) or Control and Shift (copied)",
              claimed, 'inktex-pad: claimed ["<Control>z", "<Control>Delete", "1", "2", "3", '
              '"Return", "<Shift>1", "<Shift>2", "<Shift>3", "<Shift>Return", '
              '"<Control><Shift>1", "<Control><Shift>2", "<Control><Shift>3", '
              '"<Control><Shift>Return"]')
    probe.settle()
    before = last_text()
    keys.type("2")
    probe.until(text_is(before + "\\stub{alternative}"), "the second candidate inserted")
    pad.until(lambda line: line == "inktex-pad: choose 1 by key 2", "the key's action")
    checks.eq("2 inserts the second candidate", last_text(), before + "\\stub{alternative}")
    pad.until(lambda line: line == "inktex-pad: claimed []", "the keys released")
    keys.type("2")
    probe.until(text_is(before + "\\stub{alternative}2"), "a 2 typed")
    checks.eq("with no candidates, 2 goes to the application",
              last_text(), before + "\\stub{alternative}2")

    # With Shift, a candidate's key picks it as an image: drawn, put on
    # the clipboard, and by default not pasted. While Shift is held the
    # candidates say so.
    pad.forget()
    stroke_across()
    pad.until(lambda line: line.startswith("inktex-pad: claimed [") and '"<Shift>2"' in line,
              "the image keys claimed", timeout=30)
    probe.settle()
    before = last_text()
    keys.send("hold Shift")
    pad.until(lambda line: line == "inktex-pad: pick mode image",
              "the candidates marked as picked as images")
    keys.type("2")
    keys.send("release Shift")
    pad.until(lambda line: line == "inktex-pad: image 1 by key <Shift>2", "Shift+2's action")
    pad.until(lambda line: line.startswith("inktex-pad: copied image of "), "the image copied")
    probe.settle()
    checks.eq("Shift+2 copies the second candidate as an image, pasting nothing by default",
              last_text(), before)
    with open(latex_log) as f:
        checks.true("the image drawn is of the second candidate",
                    "\\stub{alternative}" in f.read())
    if shutil.which("wl-paste"):
        listed = subprocess.run(["wl-paste", "--list-types"], env=gtk_env, timeout=10,
                                capture_output=True, text=True).stdout.split()
        checks.true("the clipboard holds the PNG and the LaTeX as text",
                    "image/png" in listed and any(t.startswith("text/plain") for t in listed))
    pad.until(lambda line: line == "inktex-pad: claimed []", "the keys released")

    # With pasting on, Control and Shift with a click copy only, whatever
    # the setting; Shift would paste, through the input method.
    config = os.path.join(os.environ["XDG_CONFIG_HOME"], "inktex", "config.toml")
    os.makedirs(os.path.dirname(config), exist_ok=True)
    with open(config, "w") as f:
        f.write("[images]\npaste = true\n")
    pad.forget()
    stroke_across()
    pad.until(lambda line: line.startswith("inktex-pad: claimed [") and '"<Shift>1"' in line,
              "the image keys claimed again", timeout=30)
    probe.settle()
    before = last_text()
    keys.send("hold Shift")
    keys.send("hold Control")
    pad.until(lambda line: line == "inktex-pad: pick mode copy image",
              "the candidates marked as copied")
    click("candidate0")
    pad.until(lambda line: line == "inktex-pad: candidate 0 clicked, copy image", "the click")
    keys.send("release Control")
    keys.send("release Shift")
    pad.until(lambda line: line.startswith("inktex-pad: copied image of "), "the click's image")
    probe.settle()
    checks.eq("Control and Shift with a click copy the image, never pasting",
              last_text(), before)
    pad.forget()
    stroke_across()
    pad.until(lambda line: line.startswith("inktex-pad: claimed [") and '"<Shift>1"' in line,
              "candidates to paste", timeout=30)
    keys.send("hold Shift")
    keys.type("1")
    keys.send("release Shift")
    # fcitx5's Wayland frontends forward keys without modifiers: no
    # Control+V, so the image is only copied, and the pad says so.
    pad.until(lambda line: line.startswith("inktex-pad: not pasted: "), "the paste refused")
    pad.until(lambda line: line.startswith("inktex-pad: copied image of "), "the image")
    probe.settle()
    checks.true("where the input method cannot send Control+V, the image is only copied",
                last_text() == before and not any(line.startswith("PASTE")
                                                  for line in probe.lines))
    os.remove(config)
    pad.until(lambda line: line == "inktex-pad: claimed []", "the keys released after")

    # The pad keeps running while the clipboard holds its image, closed or
    # not; another program taking the clipboard lets it go.
    keys.send("ctrl a")
    keys.send("ctrl c")
    pad.until(lambda line: line == "inktex-pad: clipboard taken by another program",
              "the clipboard taken")
    keys.key("End")  # the entry's cursor back where it was

    # A candidate can be corrected before it goes in: the right button (as
    # a pen's side button) opens its LaTeX in a field that has the
    # keyboard; Enter inserts the correction, which is also what is
    # recorded, with the candidate kept as what was recognized.
    # Only on sway: the field takes the keyboard by a change to the layer
    # surface, which headless KWin never sees (no frame callbacks, so GTK
    # does not commit it); the keys go on to the application.
    if compositor == "sway":
        config = os.path.join(os.environ["XDG_CONFIG_HOME"], "inktex", "config.toml")
        os.makedirs(os.path.dirname(config), exist_ok=True)
        with open(config, "w") as f:
            f.write("[pad]\nrecord = true\n")
        pad.forget()
        stroke_across()
        pad.until(lambda line: line.startswith("inktex-pad: status Ready"), "candidates",
                  timeout=30)
        bx, by, bw, bh = geometry("candidate0")
        probe.settle()
        before = last_text()
        keys.send(f"move {bx + bw // 2} {by + bh // 2}")
        keys.send("right-down")
        keys.send("right-up")
        pad.until(lambda line: line.startswith("inktex-pad: correcting 0 "),
                  "the correction field")
        time.sleep(0.3)  # the keyboard reaching the field
        keys.send("ctrl a")
        keys.type("3+22i")
        keys.key("Return")
        probe.until(text_is(before + "3+22i"), "the correction inserted")
        checks.eq("a corrected candidate goes in as corrected", last_text(), before + "3+22i")
        recorded = os.path.join(os.environ["XDG_DATA_HOME"], "inktex", "recorded")
        files = inktest.wait_for(lambda: os.path.isdir(recorded) and os.listdir(recorded),
                                 what="the recording")
        with open(os.path.join(recorded, files[0])) as f:
            saved = json.load(f)
        checks.true("the correction is recorded as the label, the candidate as recognized",
                    saved["label"] == "3+22i" and saved["recognized"].startswith("\\stub{"))
        keys.type("w")
        probe.until(text_is(before + "3+22iw"), "typing after the correction")
        checks.eq("the application has the keyboard again", last_text(), before + "3+22iw")

    if keys.has_touch:
        # A finger draws too.
        pad.forget()
        keys.send(f"touch-down {x + w // 4} {y + h // 2}")
        for i in range(1, 11):
            keys.send(f"touch-move {x + w // 4 + i * w // 20} {y + h // 2}")
        keys.send("touch-up")
        pad.until(lambda line: line.startswith("inktex-pad: status Ready"),
                  "candidates for the touch stroke", timeout=30)
        checks.true("a touch stroke is recognized", True)

    # Opened for one formula (a second launch reaches the running pad):
    # it closes after the insert, pinned or not.
    once = subprocess.run([pad_bin, "--once"], env=dict(gtk_env, INKTEX_DEBUG="1"),
                          timeout=10, capture_output=True, text=True)
    checks.eq("inktex-pad --once reaches the open pad", once.returncode, 0)
    pad.until(lambda line: line == "inktex-pad: once", "the pad told it is for one formula")
    pad.forget()
    keys.send(f"move {x + w // 3} {y + h // 3}")
    keys.send("down")
    for i in range(1, 11):
        keys.send(f"move {x + w // 3 + i * w // 30} {y + h // 3 + i * h // 30}")
    keys.send("up")
    pad.until(lambda line: line.startswith("inktex-pad: status Ready"), "candidates again",
              timeout=30)
    before = last_text()
    click("candidate0")
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(before + "\\stub{"),
                "the one formula in the entry")
    pad.until(lambda line: line.startswith("inktex-pad: inserted"), "the insert shown")
    inktest.wait_for(lambda: pad_proc.poll() is not None, what="the pad closing")
    checks.true("opened for one formula, the pad closes after the insert",
                any(line == "inktex-pad: inserted, closing" for line in pad.lines))
    checks.true("closing keeps the pin", pad_state().get("pinned") is True)

    # Not pinned, the pad holds Escape while it is open, and Escape closes
    # it; the application does not see the key.
    pad_proc = inktest.start([pad_bin], env=dict(gtk_env, INKTEX_DEBUG="1"),
                             stdout=subprocess.PIPE, stderr=open(logs["pad"], "a"))
    pad = Lines(pad_proc, "the pad")
    pad.until(lambda line: line == "inktex-pad: ready layer-shell=true", "the pad again")
    # Where it was left: until it is there, the pin is somewhere else.
    pad.until(lambda line: line == "inktex-pad: geometry canvas " + " ".join(map(str, canvas)),
              "the pad where it was left")
    pad.settle()  # the rest of that report, the pin's place among it
    click("pin")
    pad.until(lambda line: line == 'inktex-pad: claimed ["Escape"]', "Escape claimed")
    checks.true("unpinned, the open pad claims Escape", pad_state().get("pinned") is False)
    probe.settle()
    before = last_text()
    keys.key("Escape")
    pad.until(lambda line: line == "inktex-pad: close by key Escape", "Escape pressed")
    inktest.wait_for(lambda: pad_proc.poll() is not None, what="Escape closing the pad")
    probe.settle()
    checks.eq("Escape closes the pad, and the application does not see it",
              last_text(), before)

    # Pen capture: the pad reads the tablet's pen itself (here a pipe in
    # its place) and maps the whole tablet onto the canvas; the mouse
    # still clicks.
    config = os.path.join(os.environ["XDG_CONFIG_HOME"], "inktex", "config.toml")
    os.makedirs(os.path.dirname(config), exist_ok=True)
    with open(config, "w") as f:
        f.write("[pad]\npen_capture = true\npress_threshold = 30\n")
    pipe = os.path.join(os.environ["XDG_RUNTIME_DIR"], "test-pen")
    os.mkfifo(pipe)
    pad_proc = inktest.start([pad_bin], env=dict(gtk_env, INKTEX_DEBUG="1", INKTEX_TEST_PEN=pipe),
                             stdout=subprocess.PIPE, stderr=open(logs["pad"], "a"))
    pad = Lines(pad_proc, "the pad")
    pad.until(lambda line: line.startswith("inktex-pad: pen captured: test pen"), "the pen")
    pad.until(lambda line: line == "inktex-pad: geometry canvas " + " ".join(map(str, canvas)),
              "the pad where it was left")
    w, h = canvas[2], canvas[3]
    with open(pipe, "w") as pen:
        def report(t, *events):
            for kind, code, value in events:
                pen.write(f"{kind} {code} {value} {t}\n")
            pen.write(f"0 0 0 {t}\n")
            pen.flush()
        # The H640P: 160 x 100 mm. Hover, then touch at a quarter of the
        # width, draw to three quarters along the middle, and lift.
        pen.write("axes 32000 20000 200 8191\n")
        # A light touch first, elsewhere: under the press_threshold set
        # above (30%), it draws nothing.
        report(0, (1, 320, 1), (3, 0, 3000), (3, 1, 10000))
        report(2, (1, 330, 1), (3, 24, 1000))
        report(4, (3, 0, 3200))
        report(6, (1, 330, 0), (3, 24, 0))
        report(8, (3, 0, 8000))
        report(10, (1, 330, 1), (3, 24, 4000))
        for i in range(1, 11):
            report(10 + 10 * i, (3, 0, 8000 + 1600 * i))
        report(130, (1, 330, 0), (3, 24, 0))
        report(140, (1, 320, 0))
        down = pad.until(lambda line: line.startswith("inktex-pad: pen down "), "the pen down")
        up = pad.until(lambda line: line.startswith("inktex-pad: pen up "), "the pen up")
        dx, dy = (float(v) for v in down.split()[3:5])
        ux, uy = (float(v) for v in up.split()[3:5])
        checks.true(f"the whole tablet's width maps onto the canvas: {down}, {up} on {w}x{h}",
                    abs(dx - w / 4) <= 2 and abs(ux - 3 * w / 4) <= 2
                    and abs(dy - h / 2) <= 2 and abs(uy - h / 2) <= 2)
        pad.until(lambda line: line.startswith("inktex-pad: status Ready"),
                  "the pen's stroke recognized", timeout=30)
        # The side button pressed while hovering, the pen not moving: the
        # pen shows at once that touching would erase.
        report(150, (1, 320, 1), (3, 0, 8000), (3, 1, 10000))
        report(152, (1, 331, 1))
        pad.until(lambda line: line == "inktex-pad: pen hovers as an eraser",
                  "the eraser shown while hovering")
        report(154, (1, 331, 0))
        pad.until(lambda line: line == "inktex-pad: pen hovers as ink", "ink shown again")
        checks.true("a side button pressed while the pen hovers shows the eraser at once", True)
        report(156, (1, 320, 0))
    # The pipe closed, as an unplugged tablet would: the pad says so, and
    # takes it again when it is back.
    notice = pad.until(lambda line: line.startswith("inktex-pad: pen notice: Tablet unplugged"),
                       "the unplugged notice", timeout=10)
    checks.true(f"an unplugged tablet shows on the pad: {notice}", bool(notice))
    probe.settle()
    before = last_text()
    click("candidate0")
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(before + "\\stub{"),
                "the candidate clicked with the mouse")
    checks.true("with the pen captured, the mouse still clicks a candidate",
                last_text().startswith(before + "\\stub{"))
    # The pad still closes cleanly, letting the pen go.
    inktest.wait_for(lambda: pad_proc.poll() is not None, what="the pad closing after the insert")
    pad.until(lambda line: line == "inktex-pad: pen released", "the pen released")
    checks.eq("the pad with the pen captured exits cleanly", pad_proc.returncode, 0)

    # No focused entry: the frontend holds the text for the entry used last
    # and commits it when it is focused again. A window without text input
    # takes the keyboard; wait until fcitx5 knows, since that travels from
    # the compositor separately.
    plain = start_probe("plain")
    inktest.wait_for(lambda: log_has("fcitx5", "focus out org.inktex.Probe"),
                     what="fcitx5 seeing the entry lose focus")
    before = last_text()
    from gi.repository import Gio, GLib
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    bus.call_sync("org.inktex.Frontend", "/org/inktex/Frontend1", "org.inktex.Frontend1",
                  "Commit", GLib.Variant("(s)", ("held",)), None,
                  Gio.DBusCallFlags.NONE, 5000, None)
    time.sleep(0.3)
    checks.eq("nothing is committed while no entry has focus", last_text(), before)
    # Closing that window gives the keyboard back to the entry.
    plain.proc.terminate()
    probe.until(text_is(before + "held"), "the held text")
    checks.eq("held text is committed on refocus", last_text(), before + "held")


if __name__ == "__main__":
    main()
