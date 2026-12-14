"""The "application" of the desktop tests: a GTK4 window with a text entry
that prints its text on every change, and a reader for what children print.
"""
import os
import select
import time

PROBE = r"""
import sys
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, GLib, Gtk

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
        # Ctrl+V: what the clipboard offers, before the entry pastes.
        keys = Gtk.EventControllerKey()
        keys.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        def pressed(_c, keyval, _code, state):
            if keyval in (Gdk.KEY_v, Gdk.KEY_V) and state & Gdk.ModifierType.CONTROL_MASK:
                formats = win.get_clipboard().get_formats().get_mime_types() or []
                print("PASTE", " ".join(sorted(formats)), flush=True)
            return False
        keys.connect("key-pressed", pressed)
        win.add_controller(keys)
    # Maximized, like most windows people work in: whatever is not the pad
    # is the application.
    win.maximize()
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

    def settle(self, seconds=0.3):
        """Reads what the child prints for `seconds`, so `lines` is current."""
        try:
            self.until(lambda line: False, "nothing", timeout=seconds)
        except TimeoutError:
            pass

    def forget(self):
        self.lines.clear()
