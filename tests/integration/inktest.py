"""Shared helpers for InkTeX integration tests.

Every test runs isolated from the user's desktop: a temporary HOME and XDG
directories, a private D-Bus where one is needed, and no inherited display
or IBus address. Processes a test starts are stopped when it ends, however
it ends (including a CTest timeout's SIGTERM).

Exit code SKIP (77) tells CTest a required tool is missing.
"""
import atexit
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time

SKIP = 77

# Never reach the user's session, whatever the test does.
for var in ("IBUS_ADDRESS", "IBUS_ADDRESS_FILE", "WAYLAND_DISPLAY", "DISPLAY",
            "GTK_IM_MODULE", "QT_IM_MODULE", "XMODIFIERS"):
    os.environ.pop(var, None)
os.environ["DBUS_SESSION_BUS_ADDRESS"] = "disabled:"

_procs = []


def _reap():
    for proc in reversed(_procs):
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def _on_sigterm(signum, frame):
    sys.exit(128 + signum)  # unwinds: finally blocks, then atexit


atexit.register(_reap)
signal.signal(signal.SIGTERM, _on_sigterm)


def start(args, **popen):
    """Starts a process that is stopped when the test ends."""
    proc = subprocess.Popen(args, **popen)
    _procs.append(proc)
    return proc


def skip(reason):
    print(f"SKIP: {reason}", file=sys.stderr)
    sys.exit(SKIP)


def require(*tools):
    for tool in tools:
        if shutil.which(tool) is None:
            skip(f"{tool} not found")


def isolate():
    """A fresh HOME and XDG directories; returns the work directory."""
    work = tempfile.mkdtemp(prefix="inktex-test-")

    def cleanup():
        # Stop the processes first: daemons watch files in here.
        _reap()
        shutil.rmtree(work, ignore_errors=True)
    atexit.register(cleanup)
    dirs = {
        "HOME": "home",
        "XDG_CONFIG_HOME": "config",
        "XDG_DATA_HOME": "data",
        "XDG_CACHE_HOME": "cache",
        "XDG_STATE_HOME": "state",
        "XDG_RUNTIME_DIR": "run",
    }
    for var, sub in dirs.items():
        path = os.path.join(work, sub)
        os.makedirs(path, mode=0o700)
        os.environ[var] = path
    os.environ["GSETTINGS_BACKEND"] = "memory"
    return work


_BUS_CONFIG = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={dir}</listen>
{servicedirs}  <auth>EXTERNAL</auth>
  <!-- The standard session bus policy: among other things, replies nobody
       asked for are rejected, and logged. -->
  <policy context="default">
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>
"""


def private_session_bus(work, service_dirs=(), log=None):
    """Starts a private session bus and makes it this process's session bus.

    D-Bus activation finds services only in `service_dirs`. The bus's own
    messages (for example rejected replies) go to the file `log`, if given."""
    require("dbus-daemon")
    conf = os.path.join(work, "session.conf")
    dirs = "".join(f"  <servicedir>{d}</servicedir>\n" for d in service_dirs)
    with open(conf, "w") as f:
        f.write(_BUS_CONFIG.format(dir=os.environ["XDG_RUNTIME_DIR"], servicedirs=dirs))
    bus = start(["dbus-daemon", f"--config-file={conf}", "--nofork", "--print-address=1"],
                stdout=subprocess.PIPE, text=True,
                stderr=open(log, "a") if log else None)
    address = bus.stdout.readline().strip()
    if not address:
        raise RuntimeError("dbus-daemon printed no address")
    os.environ["DBUS_SESSION_BUS_ADDRESS"] = address
    return address


def wait_for(cond, timeout=10.0, step=0.02, what="condition", pump=None):
    """Polls `cond` (calling `pump` between polls) until true or timeout."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if pump:
            pump()
        value = cond()
        if value:
            return value
        time.sleep(step)
    raise TimeoutError(f"timed out waiting for {what}")


_logs = []


def show_logs_on_failure(*paths):
    """Prints these files' contents if the test fails or errors."""
    if not _logs:
        def dump():
            if getattr(sys, "last_type", None) is None and not _failed[0]:
                return
            for path in _logs:
                print(f"----- {path}", file=sys.stderr)
                try:
                    with open(path) as f:
                        sys.stderr.write(f.read())
                except OSError as e:
                    print(f"(unreadable: {e})", file=sys.stderr)
        atexit.register(dump)
        sys.excepthook = _excepthook
    _logs.extend(paths)


_failed = [False]


def fail(message):
    """Fails the test at once, printing the logs registered so far."""
    _failed[0] = True
    print(f"FAIL  {message}", file=sys.stderr)
    sys.exit(1)


def _excepthook(kind, value, tb):
    _failed[0] = True
    sys.__excepthook__(kind, value, tb)


class Checks:
    """Collects failures, so one run reports all of them."""

    def __init__(self):
        self.failures = 0

    def eq(self, what, got, want):
        if got == want:
            print(f"ok    {what}")
        else:
            self.failures += 1
            _failed[0] = True
            print(f"FAIL  {what}: got {got!r}, want {want!r}")

    def true(self, what, cond):
        self.eq(what, bool(cond), True)

    def exit(self):
        _failed[0] = _failed[0] or self.failures > 0
        sys.exit(1 if self.failures else 0)
