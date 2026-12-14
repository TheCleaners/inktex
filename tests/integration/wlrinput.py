#!/usr/bin/env python3
"""Drives a pointer and a keyboard on a wlroots compositor, as one seat's
devices: wlr-virtual-pointer and virtual-keyboard, with a US keymap.

Prints "ready" once both are on the seat, then reads commands from stdin,
one per line, and answers each with "ok":
    move X Y        pointer to an absolute position in output pixels
    down / up       left button
    right-down / right-up    right button
    key NAME        press and release a key uskeys.NAMED_KEYS names (Escape,
                    Return, Delete, End, ...)
    ctrl NAME       the same with Control held
    type TEXT       type the rest of the line (US layout characters only)
    hold NAME / release NAME    hold Shift, Control or Alt down, let it go
    quit

One keyboard for the whole test, as a seat has: keys from several virtual
keyboards each carry their own keymap, and switching between them races
with the keys. Needs pywayland and libxkbcommon; the protocols' Python
bindings are generated at start into the directory given as the only
argument.
"""
import ctypes
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import uskeys  # noqa: E402

BTN_LEFT = 0x110
BTN_RIGHT = 0x111
SHIFT_MASK = 1  # the Shift modifier's bit in an xkb keymap
CONTROL_MASK = 4  # and Control's
ALT_MASK = 8  # and Alt's (Mod1)


def us_keymap():
    """A US keymap as text, compiled by libxkbcommon."""
    xkb = ctypes.CDLL("libxkbcommon.so.0")

    class RuleNames(ctypes.Structure):
        _fields_ = [(f, ctypes.c_char_p)
                    for f in ("rules", "model", "layout", "variant", "options")]
    xkb.xkb_context_new.restype = ctypes.c_void_p
    xkb.xkb_keymap_new_from_names.restype = ctypes.c_void_p
    xkb.xkb_keymap_new_from_names.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_int]
    xkb.xkb_keymap_get_as_string.restype = ctypes.c_void_p
    xkb.xkb_keymap_get_as_string.argtypes = [ctypes.c_void_p, ctypes.c_int]
    ctx = xkb.xkb_context_new(0)
    names = RuleNames(b"evdev", b"pc105", b"us", b"", b"")
    keymap = xkb.xkb_keymap_new_from_names(ctx, ctypes.byref(names), 0)
    if not keymap:
        sys.exit("wlrinput: cannot compile a US keymap")
    return ctypes.string_at(xkb.xkb_keymap_get_as_string(keymap, 1))  # text v1


def main():
    # A package: the generated modules import the core protocol relatively.
    out = sys.argv[1]
    package = os.path.join(out, "wlrproto")
    subprocess.run([sys.executable, "-m", "pywayland.scanner", "-o", package,
                    "-i", "/usr/share/wayland/wayland.xml",
                    os.path.join(HERE, "protocols", "wlr-virtual-pointer-unstable-v1.xml"),
                    os.path.join(HERE, "protocols", "virtual-keyboard-unstable-v1.xml")],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    open(os.path.join(package, "__init__.py"), "w").close()
    sys.path.insert(0, out)
    from pywayland.client import Display
    from wlrproto.virtual_keyboard_unstable_v1 import ZwpVirtualKeyboardManagerV1
    from wlrproto.wayland import WlOutput, WlSeat
    from wlrproto.wlr_virtual_pointer_unstable_v1 import ZwlrVirtualPointerManagerV1

    display = Display()
    display.connect()
    found = {}
    size = {}
    wanted = {ZwlrVirtualPointerManagerV1.name: ("pointers", ZwlrVirtualPointerManagerV1),
              ZwpVirtualKeyboardManagerV1.name: ("keyboards", ZwpVirtualKeyboardManagerV1),
              WlOutput.name: ("output", WlOutput), WlSeat.name: ("seat", WlSeat)}

    def global_(registry, name, interface, version):
        if interface in wanted and wanted[interface][0] not in found:
            key, cls = wanted[interface]
            found[key] = registry.bind(name, cls, 1)

    registry = display.get_registry()
    registry.dispatcher["global"] = global_
    display.roundtrip()
    missing = {k for k, _ in wanted.values()} - found.keys()
    if missing:
        sys.exit(f"wlrinput: the compositor lacks {', '.join(sorted(missing))}")

    def mode(_output, flags, width, height, _refresh):
        if flags & 1:  # current
            size["w"], size["h"] = width, height
    found["output"].dispatcher["mode"] = mode
    display.roundtrip()

    pointer = found["pointers"].create_virtual_pointer(None)
    keyboard = found["keyboards"].create_virtual_keyboard(found["seat"])
    keymap = us_keymap() + b"\0"
    fd = os.memfd_create("inktex-keymap")
    os.write(fd, keymap)
    keyboard.keymap(1, fd, len(keymap))  # 1: xkb v1
    os.close(fd)
    display.roundtrip()
    print("ready", flush=True)

    t = 0
    # Modifiers held down by "hold", until "release".
    held = 0
    modifier_keys = {"Shift": (uskeys.KEY_LEFTSHIFT, SHIFT_MASK),
                     "Control": (uskeys.KEY_LEFTCTRL, CONTROL_MASK),
                     "Alt": (uskeys.KEY_LEFTALT, ALT_MASK)}

    def press(code, shifted=False):
        nonlocal t
        if shifted:
            keyboard.key(t, uskeys.KEY_LEFTSHIFT, 1)
            keyboard.modifiers(held | SHIFT_MASK, 0, 0, 0)
        keyboard.key(t, code, 1)
        keyboard.key(t, code, 0)
        if shifted:
            keyboard.key(t, uskeys.KEY_LEFTSHIFT, 0)
            keyboard.modifiers(held, 0, 0, 0)
        display.roundtrip()
        time.sleep(uskeys.KEY_INTERVAL)

    for line in sys.stdin:
        line = line.rstrip("\n")
        cmd, _, rest = line.partition(" ")
        args = rest.split()
        t += 8
        if cmd == "move":
            pointer.motion_absolute(t, int(args[0]), int(args[1]), size["w"], size["h"])
            pointer.frame()
        elif cmd in ("down", "up"):
            pointer.button(t, BTN_LEFT, 1 if cmd == "down" else 0)
            pointer.frame()
        elif cmd in ("right-down", "right-up"):
            pointer.button(t, BTN_RIGHT, 1 if cmd == "right-down" else 0)
            pointer.frame()
        elif cmd == "key":
            press(uskeys.NAMED_KEYS[rest])
        elif cmd == "ctrl":
            keyboard.key(t, uskeys.KEY_LEFTCTRL, 1)
            keyboard.modifiers(CONTROL_MASK, 0, 0, 0)
            press(uskeys.KEYCODES.get(rest) or uskeys.NAMED_KEYS[rest])
            keyboard.key(t, uskeys.KEY_LEFTCTRL, 0)
            keyboard.modifiers(0, 0, 0, 0)
        elif cmd == "type":
            for ch in rest:
                stroke = uskeys.strokes(ch)
                if stroke is None:
                    sys.exit(f"wlrinput: {ch!r} is not on a US keyboard")
                press(*stroke)
        elif cmd in ("hold", "release"):
            code, mask = modifier_keys[rest]
            held = held | mask if cmd == "hold" else held & ~mask
            keyboard.key(t, code, 1 if cmd == "hold" else 0)
            keyboard.modifiers(held, 0, 0, 0)
        elif cmd == "quit":
            break
        else:
            sys.exit(f"wlrinput: unknown command {cmd!r}")
        display.roundtrip()
        print("ok", flush=True)
    pointer.destroy()
    keyboard.destroy()
    display.roundtrip()
    display.disconnect()


if __name__ == "__main__":
    main()
