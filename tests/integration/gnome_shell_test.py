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
import os
import re
import shutil
import subprocess
import sys
import textwrap
import time

import inktest
import uskeys
from gtkprobe import PROBE, Lines

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = os.path.dirname(os.path.dirname(HERE))
UUID = "inktex@thecleaners.github.io"
EXTENSION = os.path.join(SOURCE, "frontends", "gnome-shell", UUID)
DISPLAY = "wayland-inktex"
BTN_LEFT = 0x110

# The "user" session without the overview: at startup it would take the
# keyboard from the first window.
SESSION_MODE = '{"parentMode": "user", "hasOverview": false}'

SETTINGS = f"""\
[org/gnome/shell]
enabled-extensions=['{UUID}']
disable-user-extensions=false
welcome-dialog-last-shown-version='999'

[org/gnome/desktop/input-sources]
sources=[('ibus', 'inktex')]
"""


class RemoteDesktop:
    """Keyboard and pointer through org.gnome.Mutter.RemoteDesktop."""

    IFACE = "org.gnome.Mutter.RemoteDesktop.Session"

    def __init__(self):
        from gi.repository import Gio, GLib
        self.GLib = GLib
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        (self.session,) = self._call(
            "/org/gnome/Mutter/RemoteDesktop", "org.gnome.Mutter.RemoteDesktop",
            "CreateSession", None, "(o)").unpack()
        self._call(self.session, self.IFACE, "Start")
        self.pos = (0, 0)
        self._move_relative(-100000, -100000)  # to the top left corner

    def _call(self, path, iface, method, args=None, reply=None):
        from gi.repository import Gio
        return self.bus.call_sync(
            "org.gnome.Mutter.RemoteDesktop", path, iface, method, args,
            self.GLib.VariantType(reply) if reply else None,
            Gio.DBusCallFlags.NONE, 5000, None)

    def _notify(self, method, sig, *args):
        self._call(self.session, self.IFACE, method, self.GLib.Variant(sig, args))

    def _keycode(self, code, pressed):
        self._notify("NotifyKeyboardKeycode", "(ub)", code, pressed)

    def key_code(self, code, shifted=False):
        if shifted:
            self._keycode(uskeys.KEY_LEFTSHIFT, True)
        self._keycode(code, True)
        self._keycode(code, False)
        if shifted:
            self._keycode(uskeys.KEY_LEFTSHIFT, False)
        time.sleep(uskeys.KEY_INTERVAL)

    def type(self, text):
        for ch in text:
            stroke = uskeys.strokes(ch)
            if stroke is None:
                raise ValueError(f"{ch!r} is not on a US keyboard")
            self.key_code(*stroke)

    def _move_relative(self, dx, dy):
        self._notify("NotifyPointerMotionRelative", "(dd)", float(dx), float(dy))

    def move(self, x, y):
        # Relative motion needs no screen-cast stream; it is not accelerated.
        self._move_relative(x - self.pos[0], y - self.pos[1])
        self.pos = (x, y)
        time.sleep(0.01)

    def button(self, pressed):
        self._notify("NotifyPointerButton", "(ib)", BTN_LEFT, pressed)
        time.sleep(0.02)

    def close(self):
        try:
            self._call(self.session, self.IFACE, "Stop")
        except Exception:
            pass


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    ibus_bin, pad_bin, recognizer = (os.path.abspath(a) for a in sys.argv[1:4])
    inktest.require("gnome-shell", "ibus-daemon", "dbus-daemon", "dbus-send", "gsettings")
    try:
        import gi
        gi.require_version("Gtk", "4.0")
        from gi.repository import Gtk  # noqa: F401
    except (ImportError, ValueError) as e:
        inktest.skip(f"GTK4 GI bindings: {e}")

    work = inktest.isolate()
    logs = {name: os.path.join(work, f"{name}.log")
            for name in ("shell", "ibus", "probe", "pad", "ink", "recognizer", "bus")}
    for path in logs.values():
        open(path, "a").close()
    inktest.show_logs_on_failure(*logs.values())

    # D-Bus activated services: the stub recognizer and the pad's ink.
    services = os.path.join(work, "services")
    os.makedirs(services)
    for name, command, log in [
            ("org.inktex.Recognizer", f"{recognizer} serve --backend stub", "recognizer"),
            ("org.inktex.Ink", f"{pad_bin} --shell", "ink")]:
        wrapper = os.path.join(work, f"{name}.sh")
        with open(wrapper, "w") as f:
            f.write(f"#!/bin/sh\nINKTEX_DEBUG=1 exec {command} >>{logs[log]} 2>&1\n")
        os.chmod(wrapper, 0o755)
        with open(os.path.join(services, f"{name}.service"), "w") as f:
            f.write(f"[D-BUS Service]\nName={name}\nExec={wrapper}\n")
    for var in ("WAYLAND_DISPLAY", "DISPLAY", "GTK_IM_MODULE", "QT_IM_MODULE",
                "XMODIFIERS", "IBUS_ADDRESS"):
        os.environ.pop(var, None)
    inktest.private_session_bus(work, service_dirs=[services], log=logs["bus"])
    # gnome-shell needs a system bus to start; a private one, with nothing on it.
    system_conf = os.path.join(work, "system.conf")
    with open(os.path.join(work, "session.conf")) as f:
        conf = f.read()
    with open(system_conf, "w") as f:
        f.write(re.sub(r"\s*<servicedir>.*?</servicedir>", "", conf))
    system_bus = inktest.start(["dbus-daemon", f"--config-file={system_conf}", "--nofork",
                                "--print-address=1"], stdout=subprocess.PIPE, text=True)
    os.environ["DBUS_SYSTEM_BUS_ADDRESS"] = system_bus.stdout.readline().strip()

    # IBus, with the engine from the build tree.
    components = os.path.join(work, "ibus-components")
    os.makedirs(components)
    with open(os.path.join(SOURCE, "dist", "ibus", "inktex.xml.in")) as f:
        xml = f.read()
    with open(os.path.join(components, "inktex.xml"), "w") as f:
        f.write(xml.replace("@INKTEX_IBUS_EXEC@", ibus_bin)
                .replace("@PROJECT_VERSION@", "0"))
    # IBus's own keyboard engines, which the shell selects for a plain
    # layout, when installed.
    simple = "/usr/share/ibus/component/simple.xml"
    if os.path.exists(simple):
        shutil.copy(simple, components)
    os.environ["IBUS_ADDRESS"] = f"unix:path={work}/run/ibus"
    os.environ["IBUS_COMPONENT_PATH"] = components
    # --verbose: engines' output reaches the log.
    inktest.start(["ibus-daemon", "--verbose", "--panel=disable", "--emoji-extension=disable",
                   "--config=disable", "--cache=none", f"--address={os.environ['IBUS_ADDRESS']}"],
                  env=dict(os.environ, INKTEX_DEBUG="1"),
                  stdout=subprocess.DEVNULL, stderr=open(logs["ibus"], "w"))

    def ibus_answers():
        return subprocess.run(
            ["dbus-send", f"--bus={os.environ['IBUS_ADDRESS']}", "--print-reply",
             "--dest=org.freedesktop.IBus", "/org/freedesktop/IBus",
             "org.freedesktop.DBus.Peer.Ping"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0
    inktest.wait_for(ibus_answers, what="ibus-daemon")

    # The shell: settings, the session mode and the extension.
    data = os.path.join(work, "system-data")
    os.makedirs(os.path.join(data, "gnome-shell", "modes"))
    with open(os.path.join(data, "gnome-shell", "modes", "inktex-test.json"), "w") as f:
        f.write(SESSION_MODE)
    extensions = os.path.join(os.environ["XDG_DATA_HOME"], "gnome-shell", "extensions")
    os.makedirs(extensions)
    shutil.copytree(EXTENSION, os.path.join(extensions, UUID))
    settings = os.path.join(os.environ["XDG_CONFIG_HOME"], "glib-2.0", "settings")
    os.makedirs(settings)
    with open(os.path.join(settings, "keyfile"), "w") as f:
        f.write(SETTINGS)
    os.environ["GSETTINGS_BACKEND"] = "keyfile"
    shell_env = dict(
        os.environ, INKTEX_DEBUG="1",
        XDG_DATA_DIRS=f"{data}:{os.environ.get('XDG_DATA_DIRS', '/usr/local/share:/usr/share')}")
    shell = inktest.start(
        ["gnome-shell", "--headless", "--wayland", "--no-x11", "--mode=inktex-test",
         "--virtual-monitor", "1024x768", "--wayland-display", DISPLAY],
        env=shell_env, stdout=open(logs["shell"], "w"), stderr=subprocess.STDOUT)

    def log_has(name, text):
        with open(logs[name]) as f:
            return text in f.read()

    def log_lines(name, prefix):
        with open(logs[name]) as f:
            return [line[line.index(prefix):].strip() for line in f if prefix in line]

    inktest.wait_for(lambda: log_has("shell", "inktex-shell: enabled") or shell.poll() is not None,
                     timeout=60, what="GNOME Shell with the InkTeX extension")
    if shell.poll() is not None:
        inktest.fail("gnome-shell exited at startup")
    os.environ["WAYLAND_DISPLAY"] = DISPLAY

    keys = RemoteDesktop()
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

    # The pad: `inktex-pad` hands over to the extension and exits.
    shown = subprocess.run([pad_bin], env=dict(gtk_env, INKTEX_DEBUG="1"),
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                           timeout=30)
    with open(logs["pad"], "a") as f:
        f.write(shown.stdout)
    checks.true("inktex-pad shows the pad in the extension",
                shown.returncode == 0 and "shown by the Shell extension" in shown.stdout)

    def geometry(name):
        prefix = f"inktex-shell: geometry {name} "
        inktest.wait_for(lambda: log_lines("shell", prefix), what=f"the position of {name}")
        return [int(v) for v in log_lines("shell", prefix)[-1].split()[3:]]
    x, y, w, h = geometry("canvas")

    before = last_text()
    keys.type("z")
    probe.until(text_is(before + "z"), "typing with the pad open")
    checks.eq("the pad leaves the keyboard with the application", last_text(), before + "z")

    def draw_stroke():
        """One stroke, a diagonal across the middle of the canvas."""
        drawn = len(log_lines("shell", "inktex-shell: stroke "))
        keys.move(x + w // 4, y + h // 4)
        keys.button(True)
        for i in range(1, 11):
            keys.move(x + w // 4 + i * w // 20, y + h // 4 + i * h // 20)
        keys.button(False)
        inktest.wait_for(lambda: len(log_lines("shell", "inktex-shell: stroke ")) > drawn,
                         what="the stroke")

    def click(name):
        bx, by, bw, bh = geometry(name)
        keys.move(bx + bw // 2, by + bh // 2)
        keys.button(True)
        keys.button(False)

    draw_stroke()
    inktest.wait_for(lambda: log_lines("shell", "inktex-shell: status ready"),
                     timeout=30, what="candidates")
    checks.true("the drawn stroke is recognized",
                "\\\\stub{" in log_lines("shell", "inktex-shell: status ready")[-1])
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
    # is on (its directory exists): the formula is saved as an ink file.
    recorded = os.path.join(os.environ["XDG_DATA_HOME"], "inktex", "recorded")
    os.makedirs(recorded)
    before = last_text()
    click("candidate0")
    committed = before + "\\stub{"
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(committed),
                "the candidate in the entry")
    checks.true("clicking a candidate commits it", last_text().startswith(committed))
    inktest.wait_for(lambda: log_has("ink", "via frontend"), what="the commit report")
    checks.true("the commit went through the IBus engine", log_has("ink", "via frontend"))
    # The recording is an ink file the recognizer reads, labelled with the
    # chosen candidate; the stub recognizes the same strokes the same way.
    files = inktest.wait_for(lambda: os.listdir(recorded), what="the recorded formula")
    check = subprocess.run([recognizer, "recognize", "--backend", "stub",
                            os.path.join(recorded, files[0])],
                           capture_output=True, text=True, timeout=30)
    checks.true("the chosen formula is recorded with its strokes as the label",
                check.returncode == 0 and check.stdout.rstrip().endswith("\tok")
                and "\\stub{" in check.stdout)
    after = last_text()
    keys.type("q")
    probe.until(text_is(after + "q"), "typing after the commit")
    checks.eq("the entry keeps the keyboard after a commit", last_text(), after + "q")

    # InkTeX taken out of the input sources, leaving a plain layout: the
    # engine no longer takes the formula, and the extension inserts it
    # through the shell. The shell sees the settings file change.
    subprocess.run(["gsettings", "set", "org.gnome.desktop.input-sources", "sources",
                    "[('xkb', 'us')]"], check=True, timeout=10)
    time.sleep(0.5)
    before = last_text()
    keys.type("\\")
    probe.until(text_is(before + "\\"), "a backslash typed with the US layout")
    checks.eq("a plain layout leaves the InkTeX engine", last_text(), before + "\\")
    draw_stroke()
    inktest.wait_for(lambda: len(log_lines("shell", "inktex-shell: status ready")) >= 2,
                     timeout=30, what="candidates for the second stroke")
    before = last_text()
    click("candidate0")
    probe.until(lambda line: line.startswith("TEXT ")
                and ast.literal_eval(line[5:]).startswith(before + "\\stub{"),
                "the candidate inserted through the shell")
    checks.true("with another input source the pad inserts through the shell",
                last_text().startswith(before + "\\stub{")
                and log_has("shell", "inktex-shell: inserted"))

    # Hiding the pad closes the ink service without asking for an answer:
    # the bus rejects none.
    hidden = subprocess.run(["dbus-send", "--session", "--print-reply",
                             "--dest=org.inktex.Shell", "/org/inktex/Shell1",
                             "org.inktex.Shell1.Hide"], capture_output=True, timeout=10)
    inktest.wait_for(lambda: log_has("ink", "closed"), what="the ink service closing")
    time.sleep(0.2)
    checks.true("hiding the pad closes the ink service, and the bus rejects nothing",
                hidden.returncode == 0 and not log_has("bus", "Rejected"))

    keys.close()
    checks.exit()


if __name__ == "__main__":
    main()
