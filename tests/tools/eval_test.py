#!/usr/bin/env python3
"""tools/inkml-to-ink.py and `inktex-recognizer eval`, end to end.

The InkML samples in tests/data/inkml (MathWriting style, with times;
CROHME style, without; one without a label) convert to ink files; eval
reads them with the stub backend and reports the counts.

Usage: eval_test.py <inktex-recognizer>
"""
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(SOURCE, "tests", "integration"))
import inktest  # noqa: E402


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    recognizer = sys.argv[1]
    checks = inktest.Checks()
    with tempfile.TemporaryDirectory() as out:
        conv = subprocess.run(
            [sys.executable, os.path.join(SOURCE, "tools", "inkml-to-ink.py"), out,
             os.path.join(SOURCE, "tests", "data", "inkml")],
            capture_output=True, text=True, timeout=60)
        checks.eq("the unlabelled file is reported and skipped",
                  (conv.returncode, conv.stdout.strip(), "broken.inkml" in conv.stderr),
                  (1, "2 converted, 1 skipped", True))
        checks.eq("ink files written", sorted(os.listdir(out)), ["timed.json", "untimed.json"])

        def load(name):
            with open(os.path.join(out, name)) as f:
                return json.load(f)
        timed, untimed = load("timed.json"), load("untimed.json")
        checks.eq("MathWriting's normalized label is preferred", timed["label"], "x^{2}")
        checks.eq("CROHME's label loses its $ signs", untimed["label"], "a+b")
        checks.eq("times are kept", [p[2] for p in timed["strokes"][1]], [200, 208, 216, 224])
        checks.eq("missing times are made up, strokes apart",
                  [p[2] for p in untimed["strokes"][1]], [116, 124])

        ev = subprocess.run([recognizer, "eval", "--backend", "stub", "--all", out],
                            capture_output=True, text=True, timeout=60)
        checks.true("eval runs and summarizes",
                    ev.returncode == 0 and "2 labelled files" in ev.stdout
                    and "token error rate" in ev.stdout)
        checks.true("eval lists the misses with what was wanted",
                    "\twanted\tx^{2}" in ev.stdout and "MISS" in ev.stdout)
        empty = subprocess.run([recognizer, "eval", "--backend", "stub",
                                os.path.join(out, "nothing")],
                               capture_output=True, text=True, timeout=60)
        checks.true("eval with nothing to read fails", empty.returncode != 0)
    checks.exit()


if __name__ == "__main__":
    main()
