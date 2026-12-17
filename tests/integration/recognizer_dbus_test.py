#!/usr/bin/env python3
"""org.inktex.Recognizer1 on a private session bus.

1. The service is started by D-Bus activation from a generated .service
   file, with the stub backend, so no model is needed.
2. Recognize, ListBackends and ListModels answer; bad input is refused with
   InvalidArgs and leaves the service running.
3. With an idle timeout, the service exits on its own.

Skips (exit 77) without dbus-daemon or the Gio GI bindings.

Usage: recognizer_dbus_test.py <inktex-recognizer>
"""
import os
import sys
import time

import inktest

NAME = "org.inktex.Recognizer"
PATH = "/org/inktex/Recognizer1"
IFACE = "org.inktex.Recognizer1"


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    recognizer = os.path.abspath(sys.argv[1])
    try:
        import gi
        gi.require_version("Gio", "2.0")
        from gi.repository import Gio, GLib
    except (ImportError, ValueError) as e:
        inktest.skip(f"Gio GI bindings: {e}")

    work = inktest.isolate()
    services = os.path.join(work, "services")
    os.makedirs(services)
    log = os.path.join(work, "recognizer.log")
    # The bus starts the service; a wrapper sends its output to a log.
    wrapper = os.path.join(work, "recognizer.sh")

    def write_wrapper(stub_delay_ms=0, idle_pause_ms=0):
        # Rewritten between tests: each activation runs the current one.
        with open(wrapper + ".new", "w") as f:
            f.write("#!/bin/sh\n"
                    f"export INKTEX_TEST_STUB_DELAY_MS={stub_delay_ms}\n"
                    f"export INKTEX_TEST_IDLE_PAUSE_MS={idle_pause_ms}\n"
                    f"exec {recognizer} serve --backend stub --idle-timeout 2 "
                    f">>{log} 2>&1\n")
        os.chmod(wrapper + ".new", 0o755)
        os.replace(wrapper + ".new", wrapper)

    def idle_lines():
        with open(log) as f:
            return f.read().count("inktex-recognizer: idle")

    write_wrapper()
    with open(os.path.join(services, f"{NAME}.service"), "w") as f:
        f.write(f"[D-BUS Service]\nName={NAME}\nExec={wrapper}\n")
    inktest.private_session_bus(work, service_dirs=[services])
    inktest.show_logs_on_failure(log)

    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    checks = inktest.Checks()

    def call(method, args, reply):
        return bus.call_sync(NAME, PATH, IFACE, method, args, GLib.VariantType(reply),
                             Gio.DBusCallFlags.NONE, 30000).unpack()[0]

    def error_of(method, args):
        try:
            call(method, args, "(a(sd))")
        except GLib.Error as e:
            return Gio.DBusError.get_remote_error(e)
        return None

    def recognize(strokes, options=None):
        return GLib.Variant("(aa(dddd)a{sv})", (strokes, options or {}))

    vee = [[(0.0, 0.0, 0.0, -1.0), (10.0, 20.0, 8.0, -1.0), (20.0, 0.0, 16.0, -1.0)]]

    # Activation: the first call starts the service.
    got = call("Recognize", recognize(vee, {"format": GLib.Variant("u", 1)}), "(a(sd))")
    # The default asks for several: the stub adds an alternative, and a
    # wide one.
    checks.eq("the result and alternatives", [c[0] for c in got[1:]],
              ["\\stub{alternative}", "\\wide{" + "x+" * 80 + "x}"])
    checks.true("stub result", got and got[0][0].startswith("\\stub{"))
    one = call("Recognize", recognize(vee, {"max_candidates": GLib.Variant("u", 1)}), "(a(sd))")
    checks.eq("max_candidates 1 gives one", [c[0] for c in one], [got[0][0]])
    checks.true("activated", bus.call_sync(
        "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
        "NameHasOwner", GLib.Variant("(s)", (NAME,)), GLib.VariantType("(b)"),
        Gio.DBusCallFlags.NONE, 1000).unpack()[0])

    # The same ink at another scale renders, and so recognizes, the same.
    big = [[(x * 7, y * 7, t, p) for (x, y, t, p) in s] for s in vee]
    checks.eq("scale invariant", call("Recognize", recognize(big), "(a(sd))"), got)
    checks.eq("no ink, no candidates", call("Recognize", recognize([]), "(a(sd))"), [])
    checks.eq("empty strokes ignored", call("Recognize", recognize([[]]), "(a(sd))"), [])

    invalid = "org.freedesktop.DBus.Error.InvalidArgs"
    checks.eq("newer stroke format refused",
              error_of("Recognize", recognize(vee, {"format": GLib.Variant("u", 99)})), invalid)
    checks.eq("mistyped option refused",
              error_of("Recognize", recognize(vee, {"max_candidates": GLib.Variant("s", "3")})),
              invalid)
    checks.eq("non-finite point refused",
              error_of("Recognize", recognize([[(float("nan"), 0.0, 0.0, -1.0)]])), invalid)
    checks.eq("still serving", len(call("Recognize", recognize(vee), "(a(sd))")), 3)

    # Changed recognition settings load the recognizer again at the next
    # request, once; other settings do not.
    def loads():
        with open(log) as f:
            return f.read().count("inktex-recognizer: loaded model")
    before = loads()
    config = os.path.join(os.environ["XDG_CONFIG_HOME"], "inktex")
    os.makedirs(config, exist_ok=True)
    with open(os.path.join(config, "config.toml"), "w") as f:
        f.write("[recognition]\ngpu = false\n")
    call("Recognize", recognize(vee), "(a(sd))")
    call("Recognize", recognize(vee), "(a(sd))")
    with open(os.path.join(config, "config.toml"), "a") as f:
        f.write("[tex]\nscripts = false\n")
    call("Recognize", recognize(vee), "(a(sd))")
    checks.eq("a settings change reloads the recognizer once", loads(), before + 1)

    backends = call("ListBackends", None, "(a(ssb))")
    checks.true("stub backend listed", ("stub", ) == tuple(b[0] for b in backends if b[0] == "stub"))
    checks.eq("no models installed", call("ListModels", None, "(a(sssas))"), [])

    # Idle exit: the name goes away without anyone stopping the service.
    def gone():
        return not bus.call_sync(
            "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
            "NameHasOwner", GLib.Variant("(s)", (NAME,)), GLib.VariantType("(b)"),
            Gio.DBusCallFlags.NONE, 1000).unpack()[0]
    start = time.monotonic()
    try:
        inktest.wait_for(gone, timeout=15, step=0.2, what="idle exit")
        checks.true("idle exit", True)
    except TimeoutError:
        checks.true("idle exit", False)
    checks.true("not before the timeout", time.monotonic() - start >= 1.0)

    # And activation brings it back.
    checks.eq("reactivated", len(call("Recognize", recognize(vee), "(a(sd))")), 3)

    # A call arriving just as the service decides it is idle must still be
    # answered (doc/formal/RecognizerIdle.tla). The next instance pauses
    # between deciding and acting, and its stub takes longer than the
    # pause, so the call is in flight while the service goes away.
    inktest.wait_for(gone, timeout=15, step=0.2, what="idle exit")
    write_wrapper(stub_delay_ms=2000, idle_pause_ms=1000)
    checks.eq("slow instance answers", len(call("Recognize", recognize(vee), "(a(sd))")), 3)
    idle_before = idle_lines()
    inktest.wait_for(lambda: idle_lines() > idle_before, timeout=15, step=0.02,
                     what="idle decision")
    try:
        got = call("Recognize", recognize(vee), "(a(sd))")
        checks.eq("call during idle exit answered", len(got), 3)
    except GLib.Error as e:
        checks.true(f"call during idle exit answered ({e.message})", False)
    checks.exit()


if __name__ == "__main__":
    main()
