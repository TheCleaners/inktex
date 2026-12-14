#!/usr/bin/env python3
"""Drives pointer, touch and keyboard on KWin (org_kde_kwin_fake_input).

Prints "ready" once connected, then reads commands from stdin, one per
line, and answers each with "ok":
    move X Y        pointer to an absolute position in logical pixels
    down / up       left button
    right-down / right-up    right button
    touch-down X Y / touch-move X Y / touch-up    one finger
    key NAME        press and release a key uskeys.NAMED_KEYS names (Escape,
                    Return, Delete, End, ...)
    ctrl NAME       the same with Control held
    type TEXT       type the rest of the line
    hold NAME / release NAME    hold Shift, Control or Alt down, let it go
    quit

Needs pywayland and KWin's protocol file (plasma-wayland-protocols); the
Python bindings are generated at start into the directory given as the
only argument.
"""
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import uskeys  # noqa: E402

PROTOCOL_DIRS = ["/usr/share/plasma-wayland-protocols"]
BTN_LEFT = 0x110
BTN_RIGHT = 0x111


def keysym(ch):
    """X keysym for a character: Latin-1 as is, the rest Unicode keysyms."""
    cp = ord(ch)
    return cp if 0x20 <= cp <= 0x7e or 0xa0 <= cp <= 0xff else 0x1000000 + cp


def main():
    xml = next((os.path.join(d, "fake-input.xml") for d in PROTOCOL_DIRS
                if os.path.exists(os.path.join(d, "fake-input.xml"))), None)
    if xml is None:
        sys.exit("fakeinput: no fake-input.xml (plasma-wayland-protocols)")
    out = sys.argv[1]
    package = os.path.join(out, "kdeproto")
    subprocess.run([sys.executable, "-m", "pywayland.scanner", "-o", package,
                    "-i", "/usr/share/wayland/wayland.xml", xml], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    open(os.path.join(package, "__init__.py"), "w").close()
    sys.path.insert(0, out)
    from pywayland.client import Display
    from kdeproto.fake_input import OrgKdeKwinFakeInput

    display = Display()
    display.connect()
    found = {}

    def global_(registry, name, interface, version):
        if interface == OrgKdeKwinFakeInput.name:
            found["fake"] = registry.bind(name, OrgKdeKwinFakeInput, min(version, 6))

    registry = display.get_registry()
    registry.dispatcher["global"] = global_
    display.roundtrip()
    if "fake" not in found:
        sys.exit("fakeinput: the compositor has no fake input")
    fake = found["fake"]
    fake.authenticate("InkTeX tests", "drives the pad and the test application")
    display.roundtrip()
    print("ready", flush=True)

    def press(code):
        fake.keyboard_key(code, 1)
        fake.keyboard_key(code, 0)

    def type_char(ch):
        # Key codes, Shift as its own key, as a keyboard sends them: KWin's
        # keysym injection picks modifiers itself and can leave Shift down.
        # Keysyms only for characters a US layout (KWin's default) lacks.
        stroke = uskeys.strokes(ch)
        if stroke is None:
            fake.keyboard_keysym(keysym(ch), 1)
            fake.keyboard_keysym(keysym(ch), 0)
            return
        code, shifted = stroke
        if shifted:
            fake.keyboard_key(uskeys.KEY_LEFTSHIFT, 1)
        press(code)
        if shifted:
            fake.keyboard_key(uskeys.KEY_LEFTSHIFT, 0)

    for line in sys.stdin:
        line = line.rstrip("\n")
        cmd, _, rest = line.partition(" ")
        args = rest.split()
        if cmd == "move":
            fake.pointer_motion_absolute(float(args[0]), float(args[1]))
        elif cmd in ("down", "up"):
            fake.button(BTN_LEFT, 1 if cmd == "down" else 0)
        elif cmd in ("right-down", "right-up"):
            fake.button(BTN_RIGHT, 1 if cmd == "right-down" else 0)
        elif cmd == "touch-down":
            fake.touch_down(0, float(args[0]), float(args[1]))
            fake.touch_frame()
        elif cmd == "touch-move":
            fake.touch_motion(0, float(args[0]), float(args[1]))
            fake.touch_frame()
        elif cmd == "touch-up":
            fake.touch_up(0)
            fake.touch_frame()
        elif cmd == "key":
            press(uskeys.NAMED_KEYS[rest])
        elif cmd == "ctrl":
            fake.keyboard_key(uskeys.KEY_LEFTCTRL, 1)
            press(uskeys.KEYCODES.get(rest) or uskeys.NAMED_KEYS[rest])
            fake.keyboard_key(uskeys.KEY_LEFTCTRL, 0)
        elif cmd == "type":
            for ch in rest:
                type_char(ch)
                display.roundtrip()
                time.sleep(uskeys.KEY_INTERVAL)
        elif cmd in ("hold", "release"):
            code = {"Shift": uskeys.KEY_LEFTSHIFT, "Control": uskeys.KEY_LEFTCTRL,
                    "Alt": uskeys.KEY_LEFTALT}[rest]
            fake.keyboard_key(code, 1 if cmd == "hold" else 0)
        elif cmd == "quit":
            break
        else:
            sys.exit(f"fakeinput: unknown command {cmd!r}")
        display.roundtrip()
        print("ok", flush=True)
    display.disconnect()


if __name__ == "__main__":
    main()
