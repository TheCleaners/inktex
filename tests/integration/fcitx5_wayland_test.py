#!/usr/bin/env python3
"""The fcitx5 addon end to end under a real Wayland compositor.

1. Headless sway (no outputs, no input devices) on a private runtime dir.
2. fcitx5 as sway's input method (input-method-v2), with only the Wayland
   frontends, the keyboard engine and InkTeX loaded from the build tree.
3. A GTK4 window with a text entry, the "application" (text-input-v3).
4. Keys typed with wtype (virtual-keyboard-v1) travel through sway, are
   grabbed by fcitx5, and InkTeX's commits arrive in the entry.
5. With a pad and a recognizer given: the pad (wlr-layer-shell) opens
   without taking keyboard focus, a virtual pointer draws on it, the stub
   recognizer answers, and clicking the candidate commits it through
   fcitx5 (org.inktex.Frontend1) into the entry. Text committed while no
   entry has focus is held until the entry is focused again.

Skips (exit 77) without sway, fcitx5, wtype or the GTK4 GI bindings; the
pad part also needs pywayland.

Usage: fcitx5_wayland_test.py <build dir with fcitx5/> <fcitx5 addon dir>
                              [<inktex-pad> <inktex-recognizer>]
"""
import ast
import glob
import select
import time
import os
import subprocess
import sys
import textwrap

import inktest

PROBE = r"""
import sys
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk

plain = sys.argv[1:] == ["plain"]

def activate(app):
    # "plain": a window without text input, to take focus from the entry.
    win = Gtk.ApplicationWindow(application=app,
                                title="inktex-plain" if plain else "inktex-probe")
    if plain:
        win.set_child(Gtk.Label(label="no text input here"))
    else:
        entry = Gtk.Entry()
        entry.connect("changed", lambda e: print("TEXT", repr(e.get_text()), flush=True))
        win.set_child(entry)
    win.present()
    if not plain:
        entry.grab_focus()
    print("READY", flush=True)

app = Gtk.Application(application_id="org.inktex.Plain" if plain else "org.inktex.Probe")
app.connect("activate", activate)
app.run([])
"""


class Lines:
    """The lines a child prints, read without blocking."""

    def __init__(self, proc, name):
        self.proc, self.name = proc, name
        self.lines, self._partial = [], b""

    def until(self, pred, what, timeout=15):
        """Waits for a line matching `pred`; returns the last such line."""
        # Raw reads: select() does not see data already in a file buffer.
        deadline = time.monotonic() + timeout
        fd = self.proc.stdout.fileno()
        while True:
            matches = [line for line in self.lines if pred(line)]
            if matches:
                return matches[-1]
            if time.monotonic() >= deadline:
                break
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                data = os.read(fd, 65536)
                if not data:
                    break
                *done, self._partial = (self._partial + data).split(b"\n")
                self.lines.extend(line.decode() for line in done)
        tail = self.lines[-8:]
        raise TimeoutError(f"timed out waiting for {what}; {self.name} printed {tail!r}")

    def forget(self):
        self.lines.clear()

PROFILE = """\
[Groups/0]
Name=Default
Default Layout=us
DefaultIM=inktex

[Groups/0/Items/0]
Name=inktex
Layout=

[GroupOrder]
0=Default
"""


def main():
    if len(sys.argv) not in (3, 5):
        sys.exit(__doc__)
    build, addon_dir = (os.path.abspath(a) for a in sys.argv[1:3])
    pad_bin, recognizer = ([os.path.abspath(a) for a in sys.argv[3:5]]
                           if len(sys.argv) == 5 else (None, None))
    inktest.require("sway", "fcitx5", "wtype")
    try:
        import gi
        gi.require_version("Gtk", "4.0")
        from gi.repository import Gtk  # noqa: F401
    except (ImportError, ValueError) as e:
        inktest.skip(f"GTK4 GI bindings: {e}")
    try:
        import pywayland  # noqa: F401
    except ImportError:
        print("note  no pywayland: skipping the pad checks", file=sys.stderr)
        pad_bin = None

    work = inktest.isolate()
    services = os.path.join(work, "services")
    os.makedirs(services)
    logs = {name: os.path.join(work, f"{name}.log")
            for name in ("sway", "fcitx5", "probe", "wtype", "pad", "recognizer")}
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
    run = os.environ["XDG_RUNTIME_DIR"]
    for var in ("WAYLAND_DISPLAY", "DISPLAY", "SWAYSOCK", "GTK_IM_MODULE",
                "QT_IM_MODULE", "XMODIFIERS"):
        os.environ.pop(var, None)
    for path in logs.values():
        open(path, "a").close()
    inktest.show_logs_on_failure(*logs.values())

    # sway, headless.
    conf = os.path.join(work, "sway.conf")
    with open(conf, "w") as f:
        f.write("output * resolution 800x600\n")
    sway_env = dict(os.environ, WLR_BACKENDS="headless", WLR_RENDERER="pixman",
                    WLR_LIBINPUT_NO_DEVICES="1")
    sway = inktest.start(["sway", "-c", conf], env=sway_env,
                         stdout=subprocess.DEVNULL, stderr=open(logs["sway"], "w"))

    def socket():
        if sway.poll() is not None:
            return "exited"
        names = [n for n in os.listdir(run)
                 if n.startswith("wayland-") and not n.endswith(".lock")]
        return names[0] if names else None
    display = inktest.wait_for(socket, what="sway's Wayland socket")
    if display == "exited":
        inktest.fail("sway exited at startup")
    os.environ["WAYLAND_DISPLAY"] = display
    os.environ["SWAYSOCK"] = inktest.wait_for(
        lambda: next(iter(glob.glob(os.path.join(run, "sway-ipc.*.sock"))), None),
        what="sway's IPC socket")

    # A keyboard that stays: without devices the seat has a keyboard only
    # while some wtype runs, and a window refocused without one never gets
    # keyboard focus, so its text input stays off. A wtype that only sleeps
    # keeps one attached, as a real keyboard would be.
    inktest.start(["wtype", "-s", "3600000"], stderr=open(logs["wtype"], "a"))

    # fcitx5, with InkTeX as the only input method.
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
    fcitx = inktest.start(
        ["fcitx5", "--disable=all",
         "--enable=dbus,wayland,waylandim,keyboard,inktex", "--verbose=*=4,inktex=5"],
        env=fcitx_env, stdout=subprocess.DEVNULL, stderr=open(logs["fcitx5"], "w"))

    def log_has(name, text):
        with open(logs[name]) as f:
            return text in f.read()
    inktest.wait_for(lambda: log_has("fcitx5", "Loaded addon inktex")
                     or fcitx.poll() is not None, timeout=20, what="fcitx5 loading InkTeX")
    if fcitx.poll() is not None:
        inktest.fail("fcitx5 exited at startup")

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

    checks = inktest.Checks()

    def typed(text):
        subprocess.run(["wtype", text], check=True, timeout=10,
                       stderr=open(logs["wtype"], "a"))

    def text_is(want):
        return lambda line: line == f"TEXT {want!r}"

    def last_text():
        texts = [line for line in probe.lines if line.startswith("TEXT ")]
        return ast.literal_eval(texts[-1][5:]) if texts else ""

    try:
        typed("\\alpha ")
        probe.until(text_is("α "), "α in the entry")
        checks.eq("\\alpha commits α", last_text(), "α ")
        typed("x^2")
        probe.until(text_is("α x²"), "x² in the entry")
        checks.eq("x^2 commits x²", last_text(), "α x²")
        # Keys TeX mode does not take are forwarded to the application.
        typed(" ab")
        probe.until(text_is("α x² ab"), "plain keys in the entry")
        checks.eq("plain keys pass through", last_text(), "α x² ab")
        # Escape gives the literal command.
        subprocess.run(["wtype", "\\be", "-k", "Escape"], check=True, timeout=10)
        probe.until(text_is("α x² ab\\be"), "the literal command")
        checks.eq("escape commits the literal text", last_text(), "α x² ab\\be")
        if pad_bin:
            pad_checks(checks, work, logs, gtk_env, pad_bin, probe, typed, text_is,
                       last_text, start_probe, log_has)
    except TimeoutError as e:
        checks.true(str(e), False)
    checks.exit()


def window_rect(title):
    """Where sway shows the window with this title, as x, y, w, h."""
    import json
    tree = json.loads(subprocess.run(["swaymsg", "-t", "get_tree"], check=True,
                                     capture_output=True, text=True, timeout=10).stdout)
    nodes = [tree]
    while nodes:
        node = nodes.pop()
        if node.get("name") == title and node.get("type") == "con":
            r = node["rect"]
            return r["x"], r["y"], r["width"], r["height"]
        nodes += node.get("nodes", []) + node.get("floating_nodes", [])
    raise TimeoutError(f"no window titled {title!r}")


def pad_checks(checks, work, logs, gtk_env, pad_bin, probe, typed, text_is, last_text,
               start_probe, log_has):
    pad_proc = inktest.start([pad_bin], env=dict(gtk_env, INKTEX_DEBUG="1"),
                             stdout=subprocess.PIPE, stderr=open(logs["pad"], "w"))
    pad = Lines(pad_proc, "the pad")
    pad.until(lambda line: line == "inktex-pad: ready layer-shell=true", "the pad")

    def geometry(name):
        line = pad.until(lambda line: line.startswith(f"inktex-pad: geometry {name} "),
                         f"the position of {name}")
        return [int(v) for v in line.split()[3:]]
    canvas = geometry("canvas")

    # The entry keeps the keyboard while the pad is open.
    before = last_text()
    typed("z")
    probe.until(text_is(before + "z"), "typing with the pad open")
    checks.eq("the pad leaves keyboard focus with the application", last_text(),
              before + "z")

    vp = subprocess.Popen([sys.executable, "-I",
                           os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                        "vpointer.py"),
                           os.path.join(work, "vpointer")],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def pointer(cmd):
        vp.stdin.write(cmd + "\n")
        vp.stdin.flush()
        if vp.stdout.readline().strip() != "ok":
            raise TimeoutError(f"the virtual pointer failed on {cmd!r}")

    x, y, w, h = canvas
    # One stroke, a diagonal line across the middle of the canvas.
    pointer(f"move {x + w // 4} {y + h // 4}")
    pointer("down")
    for i in range(1, 11):
        pointer(f"move {x + w // 4 + i * w // 20} {y + h // 4 + i * h // 20}")
    pointer("up")
    pad.until(lambda line: line.startswith("inktex-pad: stroke "), "the stroke")
    status = pad.until(lambda line: line.startswith("inktex-pad: status Ready"),
                       "candidates", timeout=30)
    checks.true("the drawn stroke is recognized", "\\\\stub{" in status)
    # For looking at the pad: INKTEX_TEST_SCREENSHOT=out.png (needs grim).
    shot = os.environ.get("INKTEX_TEST_SCREENSHOT")
    if shot:
        time.sleep(0.2)
        subprocess.run(["grim", shot], check=False, timeout=10)

    # Clicking the candidate commits it to the entry through fcitx5.
    bx, by, bw, bh = geometry("candidate0")
    before = last_text()
    pointer(f"move {bx + bw // 2} {by + bh // 2}")
    pointer("down")
    pointer("up")
    committed = before + "\\stub{"
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(committed),
                "the candidate in the entry")
    checks.true("clicking a candidate commits it", last_text().startswith(committed))
    pad.until(lambda line: "via frontend" in line, "the commit report")
    checks.true("the commit went through the frontend",
                any("via frontend" in line for line in pad.lines))
    after_commit = last_text()
    typed("q")
    probe.until(text_is(after_commit + "q"), "typing after the commit")
    checks.eq("the entry keeps focus after a commit", last_text(), after_commit + "q")

    # No focused entry: the frontend holds the text for the entry used last
    # and commits it when it is focused again.
    # The plain window takes the keyboard; wait until fcitx5 knows, since
    # that travels from sway separately.
    start_probe("plain")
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
    # Back to the entry as a user goes back: a click into it, at the right
    # (the cursor stays at the end), below sway's title bar and above the
    # pad.
    x, y, w, _ = window_rect("inktex-probe")
    pointer(f"move {x + w - 10} {y + 60}")
    pointer("down")
    pointer("up")
    probe.until(text_is(before + "held"), "the held text")
    checks.eq("held text is committed on refocus", last_text(), before + "held")

    vp.stdin.write("quit\n")
    vp.stdin.close()
    vp.wait(timeout=10)


if __name__ == "__main__":
    main()
