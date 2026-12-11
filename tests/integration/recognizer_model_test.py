#!/usr/bin/env python3
"""Recognition accuracy with a real model, on the ink in tests/data/ink.

Every file there carries its expected LaTeX; `inktex-recognizer recognize`
compares and fails on any mismatch, both for a single answer and as the
best of three candidates.

Skips (exit 77) when no model is installed: set INKTEX_TEST_MODEL to a model
id or directory, or install one (tools/fetch-texteller.sh).

Usage: recognizer_model_test.py <inktex-recognizer> <ink dir>
"""
import glob
import os
import subprocess
import sys

import inktest


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    recognizer, ink = os.path.abspath(sys.argv[1]), sys.argv[2]
    # Find the model before isolating, which hides the user's data dirs.
    model = os.environ.get("INKTEX_TEST_MODEL")
    if not model:
        listed = subprocess.run([recognizer, "models"], capture_output=True, text=True)
        rows = [line.split("\t") for line in listed.stdout.splitlines() if line]
        if not rows:
            inktest.skip("no recognition model installed (see tools/fetch-texteller.sh)")
        model = rows[0][3]
    inktest.isolate()
    files = sorted(glob.glob(os.path.join(ink, "*.json")))
    if not files:
        sys.exit(f"no ink files in {ink}")
    # One answer (greedy decoding, each file's answer the draft for the
    # next), then three candidates (beam search): the pad's two rounds.
    failed = 0
    for n in ("1", "3"):
        result = subprocess.run([recognizer, "recognize", "--model", model, "--max", n, *files],
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        print(f"--max {n}")
        sys.stdout.write(result.stdout)
        if result.returncode != 0:
            # The model's own log noise is long; show only our lines.
            errors = [l for l in result.stderr.splitlines() if l.startswith("inktex-recognizer")]
            print("\n".join(errors), file=sys.stderr)
            failed = result.returncode
    sys.exit(failed)


if __name__ == "__main__":
    main()
