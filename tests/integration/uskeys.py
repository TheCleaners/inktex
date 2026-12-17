"""Typing as a keyboard does: evdev key codes on a US layout.

Shared by the input helpers. Characters a US keyboard lacks have no code.
"""
KEY_LEFTSHIFT = 42
KEY_LEFTCTRL = 29
KEY_LEFTALT = 56
# Seconds between typed characters: faster than any typist, slow enough
# that the input method sees the application acknowledge each change
# before the next key, as with real typing.
KEY_INTERVAL = 0.015
_ROWS = [("1234567890-=", 2), ("qwertyuiop[]", 16), ("asdfghjkl;'`", 30),
         ("\\zxcvbnm,./", 43)]
KEYCODES = {ch: base + i for row, base in _ROWS for i, ch in enumerate(row)}
KEYCODES[" "] = 57
SHIFTED = dict(zip('~!@#$%^&*()_+{}|:"<>?', "`1234567890-=[]\\;',./"))
NAMED_KEYS = {"Escape": 1, "BackSpace": 14, "Tab": 15, "Return": 28, "space": 57,
              "Up": 103, "Down": 108, "Left": 105, "Right": 106, "Delete": 111,
              "Page_Up": 104, "Page_Down": 109, "End": 107}


def strokes(ch):
    """(key code, with Shift) for a character, or None if the layout lacks it."""
    shifted = ch in SHIFTED or "A" <= ch <= "Z"
    base = SHIFTED.get(ch) or ch.lower()
    code = KEYCODES.get(base)
    return None if code is None else (code, shifted)
