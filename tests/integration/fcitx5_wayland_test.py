#!/usr/bin/env python3
"""The fcitx5 addon end to end under a real Wayland compositor.

1. Headless sway (no outputs, no input devices) on a private runtime dir.
2. fcitx5 as sway's input method (input-method-v2), with only the Wayland
   frontends, the keyboard engine and InkTeX loaded from the build tree.
3. A GTK4 window with a text entry, the "application" (text-input-v3).
4. Keys typed with wtype (virtual-keyboard-v1) travel through sway, are
   grabbed by fcitx5, and InkTeX's commits arrive in the entry.

Skips (exit 77) without sway, fcitx5, wtype or the GTK4 GI bindings.

Usage: fcitx5_wayland_test.py <build dir with fcitx5/> <fcitx5 addon dir>
"""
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

def activate(app):
    win = Gtk.ApplicationWindow(application=app, title="inktex-probe")
    entry = Gtk.Entry()
    entry.connect("changed", lambda e: print("TEXT", repr(e.get_text()), flush=True))
    win.set_child(entry)
    win.present()
    entry.grab_focus()
    print("READY", flush=True)

app = Gtk.Application(application_id="org.inktex.Probe")
app.connect("activate", activate)
app.run([])
"""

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
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    build, addon_dir = (os.path.abspath(a) for a in sys.argv[1:])
    inktest.require("sway", "fcitx5", "wtype")
    try:
        import gi
        gi.require_version("Gtk", "4.0")
        from gi.repository import Gtk  # noqa: F401
    except (ImportError, ValueError) as e:
        inktest.skip(f"GTK4 GI bindings: {e}")

    work = inktest.isolate()
    inktest.private_session_bus(work)
    run = os.environ["XDG_RUNTIME_DIR"]
    for var in ("WAYLAND_DISPLAY", "DISPLAY", "SWAYSOCK", "GTK_IM_MODULE",
                "QT_IM_MODULE", "XMODIFIERS"):
        os.environ.pop(var, None)

    logs = {name: os.path.join(work, f"{name}.log")
            for name in ("sway", "fcitx5", "probe", "wtype")}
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
        print("FAIL  sway exited at startup", file=sys.stderr)
        sys.exit(1)
    os.environ["WAYLAND_DISPLAY"] = display

    # fcitx5, with InkTeX as the only input method.
    profile_dir = os.path.join(os.environ["XDG_CONFIG_HOME"], "fcitx5")
    os.makedirs(profile_dir)
    with open(os.path.join(profile_dir, "profile"), "w") as f:
        f.write(PROFILE)
    fcitx_env = dict(
        os.environ,
        FCITX_ADDON_DIRS=f"{build}/fcitx5:{addon_dir}",
        XDG_DATA_DIRS=f"{build}:/usr/local/share:/usr/share")
    fcitx = inktest.start(
        ["fcitx5", "--disable=all",
         "--enable=wayland,waylandim,keyboard,inktex", "--verbose=*=4"],
        env=fcitx_env, stdout=subprocess.DEVNULL, stderr=open(logs["fcitx5"], "w"))

    def log_has(name, text):
        with open(logs[name]) as f:
            return text in f.read()
    inktest.wait_for(lambda: log_has("fcitx5", "Loaded addon inktex")
                     or fcitx.poll() is not None, timeout=20, what="fcitx5 loading InkTeX")
    if fcitx.poll() is not None:
        print("FAIL  fcitx5 exited at startup", file=sys.stderr)
        sys.exit(1)

    # The application.
    probe_py = os.path.join(work, "probe.py")
    with open(probe_py, "w") as f:
        f.write(textwrap.dedent(PROBE))
    probe = inktest.start([sys.executable, "-I", probe_py],
                          env=dict(os.environ, GDK_BACKEND="wayland", GTK_A11Y="none",
                                   GTK_IM_MODULE="wayland", GSK_RENDERER="cairo"),
                          stdout=subprocess.PIPE, stderr=open(logs["probe"], "w"))
    lines = []
    partial = [b""]

    def read_until(pred, what, timeout=15):
        # Raw reads: select() does not see data already in a file buffer.
        import select
        import time
        deadline = time.monotonic() + timeout
        fd = probe.stdout.fileno()
        while time.monotonic() < deadline:
            if any(pred(l) for l in lines):
                return True
            r, _, _ = select.select([fd], [], [], 0.1)
            if r:
                data = os.read(fd, 65536)
                if not data:
                    break
                *done, partial[0] = (partial[0] + data).split(b"\n")
                lines.extend(l.decode() for l in done)
        raise TimeoutError(f"timed out waiting for {what}; probe printed {lines!r}")

    read_until(lambda l: l == "READY", "the probe window")

    checks = inktest.Checks()

    def typed(text):
        subprocess.run(["wtype", text], check=True, timeout=10,
                       stderr=open(logs["wtype"], "a"))

    def last_text():
        texts = [l for l in lines if l.startswith("TEXT ")]
        return eval(texts[-1][5:]) if texts else ""  # repr of a str

    try:
        typed("\\alpha ")
        read_until(lambda l: l == "TEXT 'α '", "α in the entry")
        checks.eq("\\alpha commits α", last_text(), "α ")
        typed("x^2")
        read_until(lambda l: l == "TEXT 'α x²'", "x² in the entry")
        checks.eq("x^2 commits x²", last_text(), "α x²")
        # Keys TeX mode does not take are forwarded to the application.
        typed(" ab")
        read_until(lambda l: l == "TEXT 'α x² ab'", "plain keys in the entry")
        checks.eq("plain keys pass through", last_text(), "α x² ab")
        # Escape gives the literal command.
        subprocess.run(["wtype", "\\be", "-k", "Escape"], check=True, timeout=10)
        read_until(lambda l: l == "TEXT 'α x² ab\\\\be'", "the literal command")
        checks.eq("escape commits the literal text", last_text(), "α x² ab\\be")
    except TimeoutError as e:
        checks.true(str(e), False)
    checks.exit()


if __name__ == "__main__":
    main()
