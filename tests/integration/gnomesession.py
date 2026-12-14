"""A headless GNOME Shell with InkTeX, for the integration tests.

Private session and system buses; a private ibus-daemon that finds the
InkTeX engine (and IBus's own keyboard engines) from component files; a
headless GNOME Shell with a virtual monitor, InkTeX as its input source,
the InkTeX extension from the source tree enabled, settings from a keyfile,
and a session mode without the overview, which would otherwise hold the
keyboard at startup. Keys and the pointer go in through Mutter's
RemoteDesktop D-Bus API, by key code on a US layout.
"""
import os
import re
import shutil
import subprocess
import time

import inktest
import uskeys

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = os.path.dirname(os.path.dirname(HERE))
UUID = "inktex@thecleaners.github.io"
EXTENSION = os.path.join(SOURCE, "frontends", "gnome-shell", UUID)
DISPLAY = "wayland-inktex"
# GNOME's host for extensions' preferences windows (D-Bus activated).
PREFS_HOST = "/usr/share/gnome-shell/org.gnome.Shell.Extensions"
BTN_LEFT = 0x110
BTN_RIGHT = 0x111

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

    def hold(self, name, pressed=True):
        """Holds Shift, Control or Alt down (pressed), or lets it go."""
        code = {"Shift": uskeys.KEY_LEFTSHIFT, "Control": uskeys.KEY_LEFTCTRL,
                "Alt": uskeys.KEY_LEFTALT}[name]
        self._keycode(code, pressed)
        time.sleep(uskeys.KEY_INTERVAL)

    def ctrl(self, ch):
        """Ctrl and the key for `ch` (a character, or a name: Delete)."""
        code = uskeys.KEYCODES.get(ch) or uskeys.NAMED_KEYS[ch]
        self._keycode(uskeys.KEY_LEFTCTRL, True)
        self._keycode(code, True)
        self._keycode(code, False)
        self._keycode(uskeys.KEY_LEFTCTRL, False)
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

    def right_button(self, pressed):
        self._notify("NotifyPointerButton", "(ib)", BTN_RIGHT, pressed)
        time.sleep(0.02)

    def close(self):
        try:
            self._call(self.session, self.IFACE, "Stop")
        except Exception:
            pass



class Session:
    """The shell, IBus, the D-Bus activated InkTeX services, and input."""

    def __init__(self, ibus_bin, pad_bin, recognizer, extra_logs=()):
        inktest.require("gnome-shell", "ibus-daemon", "dbus-daemon", "dbus-send", "gsettings")
        self.pad_bin = pad_bin
        work = inktest.isolate()
        logs = {name: os.path.join(work, f"{name}.log")
                for name in ("shell", "ibus", "probe", "pad", "ink", "recognizer", "bus",
                             "prefs", *extra_logs)}
        for path in logs.values():
            open(path, "a").close()
        inktest.show_logs_on_failure(*logs.values())

        # D-Bus activated services: the stub recognizer and the pad's ink.
        services = os.path.join(work, "services")
        os.makedirs(services)
        # The pad reads its captured pen from here (once there is a pipe,
        # and the settings turn capture on).
        self.pen_pipe = os.path.join(work, "test-pen")
        # Formulas picked as images are drawn by stand-ins for latex and
        # dvipng; self.latex_log has what they were given.
        fake_bin, self.latex_log = inktest.fake_renderer(work)
        for name, command, log in [
                ("org.inktex.Recognizer", f"{recognizer} serve --backend stub", "recognizer"),
                ("org.inktex.Ink", f"{pad_bin} --shell", "ink")]:
            wrapper = os.path.join(work, f"{name}.sh")
            with open(wrapper, "w") as f:
                f.write(f"#!/bin/sh\nINKTEX_DEBUG=1 INKTEX_TEST_PEN={self.pen_pipe} "
                        f"PATH={fake_bin}:\"$PATH\" "
                        f"exec {command} >>{logs[log]} 2>&1\n")
            os.chmod(wrapper, 0o755)
            with open(os.path.join(services, f"{name}.service"), "w") as f:
                f.write(f"[D-BUS Service]\nName={name}\nExec={wrapper}\n")
        # GNOME's host for extension preferences, on the test's display,
        # finding applications in self.apps first.
        self.apps = os.path.join(work, "apps")
        os.makedirs(os.path.join(self.apps, "applications"))
        if os.path.exists(PREFS_HOST):
            wrapper = os.path.join(work, "prefs.sh")
            with open(wrapper, "w") as f:
                f.write("#!/bin/sh\n"
                        f"export WAYLAND_DISPLAY={DISPLAY} GDK_BACKEND=wayland GTK_A11Y=none "
                        f"GSK_RENDERER=cairo XDG_DATA_DIRS={self.apps}:/usr/local/share:/usr/share\n"
                        f"exec gjs -m {PREFS_HOST} >>{logs['prefs']} 2>&1\n")
            os.chmod(wrapper, 0o755)
            with open(os.path.join(services, "org.gnome.Shell.Extensions.service"), "w") as f:
                f.write(f"[D-BUS Service]\nName=org.gnome.Shell.Extensions\nExec={wrapper}\n")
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
        self.shell = shell = inktest.start(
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

        self.work = work
        self.logs = logs
        self.keys = RemoteDesktop()

    def log_has(self, name, text):
        with open(self.logs[name]) as f:
            return text in f.read()

    def log_lines(self, name, prefix):
        with open(self.logs[name]) as f:
            return [line[line.index(prefix):].strip() for line in f if prefix in line]

    def set_sources(self, sources):
        """Sets the input sources, as the settings would; the shell sees the
        settings file change."""
        value = "[" + ", ".join(f"({kind!r}, {name!r})" for kind, name in sources) + "]"
        subprocess.run(["gsettings", "set", "org.gnome.desktop.input-sources", "sources",
                        value], check=True, timeout=10)
        time.sleep(0.5)

    def show_pad(self, env, *args):
        """Runs `inktex-pad`, which hands over to the extension and exits."""
        shown = subprocess.run([self.pad_bin, *args], env=dict(env, INKTEX_DEBUG="1"),
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                               timeout=30)
        with open(self.logs["pad"], "a") as f:
            f.write(shown.stdout)
        return shown.returncode == 0 and "shown by the Shell extension" in shown.stdout

    def geometry(self, name):
        """Where the pad's `name` (canvas, candidate0, ...) is on the screen."""
        prefix = f"inktex-shell: geometry {name} "
        inktest.wait_for(lambda: self.log_lines("shell", prefix), what=f"the position of {name}")
        return [int(v) for v in self.log_lines("shell", prefix)[-1].split()[3:]]

    def drag(self, name, dx, dy, steps=10):
        """Drags the pad's `name` (grip, resize) by (dx, dy) in `steps`
        motions; returns where the canvas is once inktex-pad has remembered
        the result."""
        x, y, w, h = self.geometry(name)
        saved = len(self.log_lines("ink", "inktex-pad: placement "))
        self.keys.move(x + w // 2, y + h // 2)
        self.keys.button(True)
        for i in range(1, steps + 1):
            self.keys.move(x + w // 2 + i * dx // steps, y + h // 2 + i * dy // steps)
        self.keys.button(False)
        inktest.wait_for(lambda: len(self.log_lines("ink", "inktex-pad: placement ")) > saved,
                         what=f"the {name} drag remembered")
        reported = len(self.log_lines("shell", "inktex-shell: geometry canvas "))
        inktest.wait_for(
            lambda: len(self.log_lines("shell", "inktex-shell: geometry canvas ")) > reported,
            what="the canvas reported again")
        return self.geometry("canvas")

    def draw_stroke(self):
        """One stroke, a diagonal across the middle of the canvas."""
        x, y, w, h = self.geometry("canvas")
        keys = self.keys
        drawn = len(self.log_lines("shell", "inktex-shell: stroke "))
        keys.move(x + w // 4, y + h // 4)
        keys.button(True)
        for i in range(1, 11):
            keys.move(x + w // 4 + i * w // 20, y + h // 4 + i * h // 20)
        keys.button(False)
        inktest.wait_for(lambda: len(self.log_lines("shell", "inktex-shell: stroke ")) > drawn,
                         what="the stroke")

    def scribble_over_stroke(self):
        """Scribbles back and forth over the stroke `draw_stroke` draws."""
        x, y, w, h = self.geometry("canvas")
        keys = self.keys
        left, right = x + w // 4 - 10, x + 3 * w // 4 + 10
        top, bottom = y + h // 4, y + 3 * h // 4
        keys.move(left, top)
        keys.button(True)
        # Paced, so that every turn arrives as a motion of its own.
        for i in range(1, 11):
            for j in (1, 2):
                a, b = (left, right) if i % 2 else (right, left)
                keys.move(a + (b - a) * j // 2, top + (2 * i + j - 2) * (bottom - top) // 20)
                time.sleep(0.03)
        keys.button(False)

    def erase_across_stroke(self):
        """Drags the right button across the stroke `draw_stroke` draws."""
        x, y, w, h = self.geometry("canvas")
        keys = self.keys
        keys.move(x + w // 2 + 40, y + h // 4)
        keys.right_button(True)
        for i in range(1, 11):
            keys.move(x + w // 2 + 40 - i * 8, y + h // 4 + i * h // 20)
        keys.right_button(False)

    def candidates_ready(self, count):
        """Waits until candidates have been shown `count` times, and laid
        out: the extension reports their geometry after the next layout
        (a click on a button added a moment before can miss it)."""
        inktest.wait_for(
            lambda: len(self.log_lines("shell", "inktex-shell: status ready")) >= count,
            timeout=30, what="candidates")

        def laid_out():
            with open(self.logs["shell"]) as f:
                lines = f.read().splitlines()
            ready = max(i for i, line in enumerate(lines)
                        if "inktex-shell: status ready" in line)
            return any("inktex-shell: geometry candidate0 " in line for line in lines[ready:])
        inktest.wait_for(laid_out, what="the candidates laid out")
        return self.log_lines("shell", "inktex-shell: status ready")[-1]

    def alternatives_ready(self):
        """Waits for a stroke's candidates with the alternatives that follow
        its first answer, laid out: clicked before they come, a candidate
        could be replaced under the pointer."""
        inktest.wait_for(
            lambda: any("alternative" in line for line in
                        self.log_lines("shell", "inktex-shell: status ready")[-1:]),
            timeout=30, what="the alternatives")
        self.candidates_ready(len(self.log_lines("shell", "inktex-shell: status ready")))

    def click(self, name):
        bx, by, bw, bh = self.geometry(name)
        self.keys.move(bx + bw // 2, by + bh // 2)
        self.keys.button(True)
        self.keys.button(False)

    def right_click(self, name):
        bx, by, bw, bh = self.geometry(name)
        self.keys.move(bx + bw // 2, by + bh // 2)
        self.keys.right_button(True)
        self.keys.right_button(False)

    def close(self):
        self.keys.close()
