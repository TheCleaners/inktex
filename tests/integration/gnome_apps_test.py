#!/usr/bin/env python3
"""InkTeX in real applications under GNOME Shell: browsers.

The same headless GNOME Shell as `gnome_shell_test.py` (gnomesession.py),
with a browser as the application instead of a GTK4 entry. The browser
shows a page with a text area, served by this test, and the page posts
the text area's contents back on every change, so the test sees what the
application holds.

1. TeX mode: \\alpha typed into the text area.
2. The pad: a stroke drawn on it, the candidate clicked, committed through
   the IBus engine; the text area keeps the keyboard.
3. InkTeX taken out of the input sources: a backslash types as itself, and
   the pad inserts through the shell's input method.

Skips (exit 77) when the browser, gnome-shell, ibus-daemon or dbus-daemon
is missing.

Usage: gnome_apps_test.py firefox|chromium <inktex-ibus> <inktex-pad> <inktex-recognizer>
"""
import http.server
import os
import shutil
import subprocess
import sys
import threading
import time

import gnomesession
import inktest
import uskeys

PAGE = b"""<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>InkTeX probe</title></head>
<body style="margin:0">
<textarea id="t" autofocus style="width:100vw;height:50vh;font-size:24px"></textarea>
<script>
const t = document.getElementById("t");
const send = kind => fetch("/" + kind, {method: "POST", body: t.value});
// "focus" once the window has the keyboard and the text area has focus.
const focused = () => {
  if (document.hasFocus() && document.activeElement === t)
    send("focus");
  else
    send("nofocus");
};
t.addEventListener("input", () => send("text"));
t.addEventListener("focus", focused);
window.addEventListener("focus", () => { t.focus(); focused(); });
window.addEventListener("load", () => { t.focus(); send("ready"); focused(); });
</script>
</body></html>
"""

FIREFOX_PREFS = """\
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.aboutwelcome.enabled", false);
user_pref("trailhead.firstrun.didSeeAboutWelcome", true);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("datareporting.policy.firstRunURL", "");
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("app.update.enabled", false);
user_pref("browser.safebrowsing.malware.enabled", false);
user_pref("browser.safebrowsing.phishing.enabled", false);
user_pref("network.captive-portal-service.enabled", false);
user_pref("network.connectivity-service.enabled", false);
user_pref("browser.sessionstore.resume_from_crash", false);
"""


class Page:
    """Serves the probe page and records what it posts back."""

    def __init__(self):
        self.events = []
        self.lock = threading.Lock()
        page = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                with page.lock:
                    page.events.append(("get", self.path))
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.end_headers()
                self.wfile.write(PAGE)

            def do_POST(self):
                length = int(self.headers.get("Content-Length", 0))
                body = self.rfile.read(length).decode("utf-8")
                with page.lock:
                    page.events.append((self.path.strip("/"), body))
                self.send_response(204)
                self.end_headers()

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}/"

    def seen(self, kind):
        with self.lock:
            return any(k == kind for k, _ in self.events)

    def text(self):
        with self.lock:
            texts = [body for kind, body in self.events if kind in ("text", "ready")]
        return texts[-1] if texts else ""

    def until(self, cond, what, timeout=10):
        try:
            inktest.wait_for(lambda: cond(self.text()), timeout=timeout, what=what)
        except TimeoutError as e:
            raise TimeoutError(f"{e}; the text area holds {self.text()!r}") from None


def start_browser(name, work, page, log, env):
    profile = os.path.join(work, f"{name}-profile")
    os.makedirs(profile)
    if name == "firefox":
        with open(os.path.join(profile, "user.js"), "w") as f:
            f.write(FIREFOX_PREFS)
        args = ["firefox", "--no-remote", "--new-instance", "--profile", profile, page.url]
        env = dict(env, MOZ_ENABLE_WAYLAND="1", GDK_BACKEND="wayland",
                   GTK_IM_MODULE="wayland")
    else:
        args = [name, f"--user-data-dir={profile}", "--no-first-run",
                "--no-default-browser-check", "--disable-sync", "--password-store=basic",
                # Wayland, with no input method flags: as installed.
                "--ozone-platform=wayland", f"--app={page.url}"]
    return inktest.start(args, env=env, stdout=log, stderr=subprocess.STDOUT)


def main():
    if len(sys.argv) != 5 or sys.argv[1] not in ("firefox", "chromium"):
        sys.exit(__doc__)
    browser = sys.argv[1]
    ibus_bin, pad_bin, recognizer = (os.path.abspath(a) for a in sys.argv[2:5])
    if shutil.which(browser) is None:
        inktest.skip(f"{browser} not found")

    session = gnomesession.Session(ibus_bin, pad_bin, recognizer, extra_logs=("browser",))
    keys, log_has = session.keys, session.log_has
    checks = inktest.Checks()
    page = Page()
    proc = start_browser(browser, session.work, page, open(session.logs["browser"], "w"),
                         dict(os.environ))
    try:
        inktest.wait_for(lambda: page.seen("ready"), timeout=60,
                         what=f"{browser} showing the page")
        # GNOME gives the keyboard to a window started without an activation
        # token only when clicked, as a person would.
        if not page.seen("focus"):
            keys.move(512, 300)
            keys.button(True)
            keys.button(False)
        inktest.wait_for(lambda: page.seen("focus"), timeout=10,
                         what="the text area focused")
    except TimeoutError as e:
        inktest.fail(f"{e} (page requested: {page.seen('get')}, "
                     f"{browser} exit status: {proc.poll()}, events: {page.events})")
    inktest.wait_for(lambda: log_has("ibus", "(gnome-shell)"), timeout=15,
                     what="the shell's input context focused on the engine")
    # The first key from the test's virtual keyboard makes Chromium set up
    # its keyboard and input method again, which loses that key, with or
    # without InkTeX. A Shift tap, which types nothing, gets that done.
    keys._keycode(uskeys.KEY_LEFTSHIFT, True)
    keys._keycode(uskeys.KEY_LEFTSHIFT, False)
    time.sleep(1.0)

    try:
        # TeX mode.
        keys.type("\\alpha ")
        page.until(lambda t: t == "α ", "α in the text area")
        checks.eq("\\alpha<space> commits α", page.text(), "α ")

        # The pad, through the IBus engine.
        checks.true("inktex-pad shows the pad", session.show_pad(dict(os.environ)))
        session.draw_stroke()
        session.candidates_ready(1)
        session.click("candidate0")
        page.until(lambda t: t.startswith("α \\stub{"), "the candidate in the text area")
        checks.true("clicking a candidate commits it", page.text().startswith("α \\stub{"))
        checks.true("the commit went through the IBus engine",
                    log_has("ink", "via frontend"))
        before = page.text()
        keys.type("q")
        page.until(lambda t: t == before + "q", "typing after the commit")
        checks.eq("the text area keeps the keyboard", page.text(), before + "q")

        # A plain layout: the pad inserts through the shell.
        session.set_sources([("xkb", "us")])
        before = page.text()
        keys.type("\\")
        page.until(lambda t: t == before + "\\", "a backslash typed with the US layout")
        checks.eq("a plain layout types a backslash", page.text(), before + "\\")
        time.sleep(0.2)
        before = page.text()
        # The pad closed after the insert; open it again.
        inktest.wait_for(lambda: log_has("shell", "inktex-shell: hidden"),
                         what="the pad closing after the insert")
        checks.true("the pad opens again", session.show_pad(dict(os.environ)))
        session.draw_stroke()
        session.candidates_ready(2)
        session.click("candidate0")
        page.until(lambda t: t.startswith(before + "\\stub{"),
                   "the candidate inserted through the shell")
        checks.true("with a plain layout the pad inserts through the shell",
                    page.text().startswith(before + "\\stub{")
                    and log_has("shell", "inktex-shell: inserted"))
    except TimeoutError as e:
        checks.true(str(e), False)
    session.close()
    checks.exit()


if __name__ == "__main__":
    main()
