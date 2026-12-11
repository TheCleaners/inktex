#!/usr/bin/env python3
"""The IBus engine against a real ibus-daemon.

1. A private ibus-daemon (no panel, no config) on a private session bus.
2. inktex-ibus in development mode registers its component with it.
3. An IBus input context, as an application would hold, selects the engine
   and sends key events; commits, preedits and lookup tables are checked.
4. Destroying the context destroys its engine, and a new context still works.
5. The drawing pad's service (org.inktex.Frontend1, on the session bus)
   commits to the focused context, holds text while none has focus, and
   commits it on refocus, or to the next context if its own is destroyed.

Skips (exit 77) without ibus-daemon, dbus-daemon or the IBus GI bindings.

Usage: ibus_engine_test.py <inktex-ibus>
"""
import os
import subprocess
import sys

import inktest

KEYSYMS = {"\\": 0x5C, " ": 0x20}
SHIFT = 1 << 0


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    engine_bin = os.path.abspath(sys.argv[1])
    inktest.require("ibus-daemon")
    try:
        import gi
        gi.require_version("IBus", "1.0")
        from gi.repository import Gio, GLib, IBus
    except (ImportError, ValueError) as e:
        inktest.skip(f"IBus GI bindings: {e}")

    work = inktest.isolate()
    inktest.private_session_bus(work)
    ibus_sock = os.path.join(work, "run", "ibus")
    ibus_addr = f"unix:path={ibus_sock}"
    os.environ["IBUS_ADDRESS"] = ibus_addr
    daemon = inktest.start(
        ["ibus-daemon", "--panel=disable", "--emoji-extension=disable",
         "--config=disable", "--cache=none", f"--address={ibus_addr}"],
        stdout=subprocess.DEVNULL, stderr=open(os.path.join(work, "ibus-daemon.log"), "w"))

    # IBus.Bus is a process-wide singleton that does not retry a failed
    # connection: create it only once the daemon is listening.
    inktest.wait_for(lambda: os.path.exists(ibus_sock) or daemon.poll() is not None,
                     what="ibus-daemon socket")
    if daemon.poll() is not None:
        inktest.fail("ibus-daemon exited at startup")
    IBus.init()
    bus = IBus.Bus()
    if not bus.is_connected():
        inktest.fail("cannot connect to ibus-daemon")

    engine_log = os.path.join(work, "inktex-ibus.log")
    engine = inktest.start([engine_bin], stderr=open(engine_log, "w"),
                           env=dict(os.environ, INKTEX_DEBUG="1"))
    inktest.show_logs_on_failure(os.path.join(work, "ibus-daemon.log"), engine_log)

    def registered():
        with open(engine_log) as f:
            return "registered" in f.read() or engine.poll() is not None
    inktest.wait_for(registered, what="engine registration")
    if engine.poll() is not None:
        inktest.fail("engine exited before registering")

    ctx = GLib.MainContext.default()

    def pump():
        while ctx.iteration(False):
            pass

    checks = inktest.Checks()
    session = Gio.bus_get_sync(Gio.BusType.SESSION)

    def pad_commit(text):
        """Commit through Frontend1, as the pad does; returns the error name."""
        try:
            session.call_sync("org.inktex.Frontend", "/org/inktex/Frontend1",
                              "org.inktex.Frontend1", "Commit",
                              GLib.Variant("(s)", (text,)), None,
                              Gio.DBusCallFlags.NONE, 5000, None)
            return None
        except GLib.Error as e:
            return Gio.DBusError.get_remote_error(e)

    inktest.wait_for(lambda: session.call_sync(
        "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
        "NameHasOwner", GLib.Variant("(s)", ("org.inktex.Frontend",)),
        GLib.VariantType("(b)"), Gio.DBusCallFlags.NONE, 5000, None).unpack()[0],
        what="the engine serving org.inktex.Frontend")
    checks.eq("pad commit without any input context fails", pad_commit("x"),
              "org.inktex.Frontend1.Error.NoTarget")

    class Client:
        """An input context plus everything the engine sent it."""

        def __init__(self):
            self.ic = bus.create_input_context("inktex-test")
            self.ic.set_capabilities(IBus.Capabilite.PREEDIT_TEXT
                                     | IBus.Capabilite.LOOKUP_TABLE
                                     | IBus.Capabilite.FOCUS)
            self.commits = []
            # libibus checks the objects it passes to handlers after they
            # return; keep them alive so PyGObject does not free them first.
            self.keep = []
            self.preedit = ("", False)
            self.table = ([], False)
            self.ic.connect("commit-text",
                            lambda _ic, t: (self.keep.append(t), self.commits.append(t.get_text())))
            self.ic.connect("update-preedit-text",
                            lambda _ic, t, _cur, vis: (self.keep.append(t),
                                                       setattr(self, "preedit", (t.get_text(), vis))))
            self.ic.connect("hide-preedit-text",
                            lambda _ic: setattr(self, "preedit", (self.preedit[0], False)))
            self.ic.connect("update-lookup-table", self._table)
            self.ic.connect("hide-lookup-table",
                            lambda _ic: setattr(self, "table", (self.table[0], False)))
            self.ic.focus_in()
            # IBus defaults to one engine for all contexts (use-global-engine),
            # selected as `ibus engine inktex` does.
            bus.set_global_engine("inktex")
            inktest.wait_for(lambda: (e := self.ic.get_engine()) and e.get_name() == "inktex",
                             what="engine selected", pump=pump)

        def _table(self, _ic, table, visible):
            self.keep.append(table)
            cands = [table.get_candidate(i).get_text()
                     for i in range(table.get_number_of_candidates())]
            self.table = (cands, visible)

        def key(self, keyval, state=0):
            handled = self.ic.process_key_event(keyval, 0, state)
            self.ic.process_key_event(keyval, 0, state | IBus.ModifierType.RELEASE_MASK)
            pump()
            return handled

        def type(self, text):
            """Types text; returns the characters the engine let through."""
            passed = ""
            for ch in text:
                if not self.key(KEYSYMS.get(ch, IBus.unicode_to_keyval(ch))):
                    passed += ch
            # Signals arrive asynchronously: settle.
            inktest.wait_for(lambda: True, timeout=0.2, pump=pump)
            pump()
            return passed

        def settle(self):
            for _ in range(10):
                pump()
                GLib.usleep(20000)

    c = Client()
    desc = bus.get_global_engine()
    checks.eq("the daemon runs the registered engine",
              (desc.get_name(), desc.get_longname(), desc.get_symbol()),
              ("inktex", "InkTeX", "∫"))

    passed = c.type("ab")
    checks.eq("plain letters pass through", passed, "ab")
    checks.eq("no commits for plain letters", c.commits, [])

    c.type("\\al")
    c.settle()
    checks.eq("preedit while composing", c.preedit, ("\\al", True))
    checks.true("lookup table shown", c.table[1])
    checks.true("α offered", any(s.startswith("α") for s in c.table[0]))

    c.type("pha ")
    c.settle()
    checks.eq("\\alpha<space> commits α and the space", c.commits, ["α "])
    checks.eq("preedit hidden after commit", c.preedit[1], False)
    checks.eq("lookup table hidden after commit", c.table[1], False)

    c.commits.clear()
    passed = c.type("x^2")
    c.settle()
    checks.eq("x passes, ^2 becomes ²", (passed, c.commits), ("x", ["²"]))

    c.commits.clear()
    c.type("\\to")
    c.key(0xFF1B)  # Escape
    c.settle()
    checks.eq("Escape commits the command unconverted", c.commits, ["\\to"])

    c.commits.clear()
    c.type("\\alp")
    c.ic.focus_out()
    c.settle()
    checks.eq("focus-out commits the unconverted preedit", c.commits, ["\\alp"])
    c.ic.focus_in()
    c.commits.clear()
    passed = c.type("q")
    checks.eq("after refocus, plain typing passes", passed, "q")

    # The drawing pad commits through the engine.
    c.commits.clear()
    checks.eq("pad commit succeeds", pad_commit("∫x"), None)
    c.settle()
    checks.eq("pad commit reaches the focused context", c.commits, ["∫x"])
    c.commits.clear()
    c.ic.focus_out()
    c.settle()
    pad_commit("held")
    c.settle()
    checks.eq("nothing is committed while no context has focus", c.commits, [])
    c.ic.focus_in()
    c.settle()
    checks.eq("held text is committed on refocus", c.commits, ["held"])

    # The window pad claims its undo shortcut while it has ink: the engine
    # takes the key from the application and signals it; the claim ends
    # when the pad leaves the bus.
    pressed = []
    session.signal_subscribe("org.inktex.Frontend", "org.inktex.Frontend1",
                             "ShortcutPressed", "/org/inktex/Frontend1", None,
                             Gio.DBusSignalFlags.NONE,
                             lambda *a: pressed.append(a[5].unpack()[0]))
    pad = Gio.DBusConnection.new_for_address_sync(
        Gio.dbus_address_get_for_bus_sync(Gio.BusType.SESSION, None),
        Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT
        | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)

    def claim(shortcuts):
        try:
            pad.call_sync("org.inktex.Frontend", "/org/inktex/Frontend1",
                          "org.inktex.Frontend1", "Claim",
                          GLib.Variant("(as)", (shortcuts,)), None,
                          Gio.DBusCallFlags.NONE, 5000, None)
            return None
        except GLib.Error as e:
            return Gio.DBusError.get_remote_error(e)

    ctrl = IBus.ModifierType.CONTROL_MASK
    checks.eq("Ctrl+Z passes while nothing claims it", c.key(ord("z"), ctrl), False)
    checks.eq("claiming a shortcut", claim(["<Control>z"]), None)
    checks.eq("a claimed shortcut is taken from the application",
              c.key(ord("z"), ctrl), True)
    inktest.wait_for(lambda: pressed, what="ShortcutPressed", pump=pump)
    checks.eq("and signalled to the pad", pressed, ["<Control>z"])
    checks.eq("other keys still pass", c.key(ord("z"), 0), False)
    checks.eq("claiming what is not a shortcut fails", claim(["<Hyper>"]),
              "org.inktex.Frontend1.Error.InvalidShortcut")
    pad.close_sync(None)
    inktest.wait_for(lambda: not c.key(ord("z"), ctrl), what="the claim ending")
    checks.true("the claim ends when the pad leaves the bus", True)

    # Held text whose context goes away goes to the next one.
    c.ic.focus_out()
    c.settle()
    pad_commit("kept")

    # Destroying the context destroys its engine; the engine process lives on.
    c.ic.destroy()
    c.settle()
    checks.true("engine process survives Destroy", engine.poll() is None)
    c2 = Client()
    c2.settle()
    checks.eq("held text goes to the next context when its own is gone",
              c2.commits, ["kept"])
    c2.commits.clear()
    c2.type("\\beta ")
    c2.settle()
    checks.eq("a new context works after Destroy", c2.commits, ["β "])

    # Settings changed while running apply from the next focus-in.
    config = os.path.join(os.environ["XDG_CONFIG_HOME"], "inktex")
    os.makedirs(config, exist_ok=True)
    with open(os.path.join(config, "config.toml"), "w") as f:
        f.write("[tex]\nscripts = false\n")
    c2.ic.focus_out()
    c2.ic.focus_in()
    c2.settle()
    c2.commits.clear()
    passed = c2.type("x^2")
    c2.settle()
    checks.eq("with scripts off in the settings, ^ is typed as is",
              (passed, c2.commits), ("x^2", []))

    daemon.terminate()
    daemon.wait(timeout=5)
    try:
        engine.wait(timeout=5)
        checks.true("engine exits when the daemon goes", True)
    except subprocess.TimeoutExpired:
        checks.true("engine exits when the daemon goes", False)
    checks.exit()


if __name__ == "__main__":
    main()
