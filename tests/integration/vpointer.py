#!/usr/bin/env python3
"""Drives a virtual pointer on a wlroots compositor (wlr-virtual-pointer).

Reads commands from stdin, one per line, and answers each with "ok":
    move X Y        absolute position in output pixels
    down / up       left button
    quit

Needs pywayland; the protocol's Python bindings are generated at start
into the directory given as the only argument.
"""
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
BTN_LEFT = 0x110


def main():
    # A package: the generated module imports the core protocol relatively.
    out = sys.argv[1]
    package = os.path.join(out, "wlrproto")
    subprocess.run([sys.executable, "-m", "pywayland.scanner", "-o", package, "-i", "/usr/share/wayland/wayland.xml",
                    os.path.join(HERE, "protocols", "wlr-virtual-pointer-unstable-v1.xml")],
                   check=True)
    open(os.path.join(package, "__init__.py"), "w").close()
    sys.path.insert(0, out)
    from pywayland.client import Display
    from wlrproto.wayland import WlOutput
    from wlrproto.wlr_virtual_pointer_unstable_v1 import ZwlrVirtualPointerManagerV1

    display = Display()
    display.connect()
    found = {}
    size = {}

    def global_(registry, name, interface, version):
        if interface == ZwlrVirtualPointerManagerV1.name:
            found["manager"] = registry.bind(name, ZwlrVirtualPointerManagerV1, 1)
        elif interface == WlOutput.name and "output" not in found:
            found["output"] = registry.bind(name, WlOutput, 1)

    registry = display.get_registry()
    registry.dispatcher["global"] = global_
    display.roundtrip()
    if "manager" not in found or "output" not in found:
        sys.exit("vpointer: the compositor has no virtual pointer or no output")

    def mode(_output, flags, width, height, _refresh):
        if flags & 1:  # current
            size["w"], size["h"] = width, height
    found["output"].dispatcher["mode"] = mode
    display.roundtrip()

    pointer = found["manager"].create_virtual_pointer(None)
    t = 0
    for line in sys.stdin:
        cmd = line.split()
        t += 8
        if not cmd:
            continue
        if cmd[0] == "move":
            pointer.motion_absolute(t, int(cmd[1]), int(cmd[2]), size["w"], size["h"])
        elif cmd[0] in ("down", "up"):
            pointer.button(t, BTN_LEFT, 1 if cmd[0] == "down" else 0)
        elif cmd[0] == "quit":
            break
        pointer.frame()
        display.roundtrip()
        print("ok", flush=True)
    pointer.destroy()
    display.roundtrip()
    display.disconnect()


if __name__ == "__main__":
    main()
