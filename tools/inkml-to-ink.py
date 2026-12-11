#!/usr/bin/env python3
"""Converts InkML handwriting (MathWriting, CROHME) to InkTeX ink files.

usage: tools/inkml-to-ink.py [--label KIND] OUT_DIR INKML_FILE|DIR...

Each .inkml file becomes OUT_DIR/<name>.json, an ink file (see
inktex-recognizer(1)) labelled with the file's LaTeX, ready for
`inktex-recognizer eval OUT_DIR`. Directories are searched for .inkml files.

The label is the first annotation present of, by default: normalizedLabel
and label (MathWriting), truth (CROHME, without its $ signs). --label KIND
takes that annotation only. Points keep their timestamps when the traces
have a third channel (MathWriting, in milliseconds); otherwise they are
spaced 8 ms apart, with 100 ms between strokes. Pressure is unknown (-1).

Files that cannot be converted are reported and skipped; the exit status
is 1 if any were.

The datasets keep their own licenses (MathWriting and CROHME: CC BY-NC-SA,
non-commercial); this tool only converts copies you have.
"""
import json
import os
import sys
import xml.etree.ElementTree as ET

LABELS = ("normalizedLabel", "label", "truth")
POINT_MS = 8.0
STROKE_GAP_MS = 100.0


def local(tag):
    return tag.rsplit("}", 1)[-1]


def label_of(root, kinds):
    found = {}
    for el in root.iter():
        if local(el.tag) == "annotation" and el.get("type") in kinds and el.text:
            found.setdefault(el.get("type"), el.text.strip())
    for kind in kinds:
        text = found.get(kind)
        if text:
            if kind == "truth":
                text = text.strip().strip("$").strip()
            return text
    return None


def strokes_of(root):
    strokes = []
    t_next = 0.0
    for el in root.iter():
        if local(el.tag) != "trace" or not el.text:
            continue
        points = []
        for chunk in el.text.replace("\n", " ").split(","):
            values = chunk.split()
            if not values:
                continue
            if any(v[0] in "'\"!?*" for v in values):
                raise ValueError("differential trace encoding is not supported")
            nums = [float(v) for v in values]
            if len(nums) < 2:
                raise ValueError(f"a point with {len(nums)} value(s)")
            points.append(nums)
        if not points:
            continue
        timed = all(len(p) >= 3 for p in points)
        stroke = []
        for i, p in enumerate(points):
            t = p[2] if timed else t_next + i * POINT_MS
            stroke.append([p[0], p[1], t, -1])
        t_next = stroke[-1][2] + STROKE_GAP_MS
        strokes.append(stroke)
    return strokes


def inkml_files(paths):
    for p in paths:
        if os.path.isdir(p):
            for dirpath, _, names in sorted(os.walk(p)):
                for name in sorted(names):
                    if name.endswith(".inkml"):
                        yield os.path.join(dirpath, name)
        else:
            yield p


def main():
    args = sys.argv[1:]
    kinds = LABELS
    if args[:1] == ["--label"]:
        if len(args) < 2:
            sys.exit(__doc__)
        kinds = (args[1],)
        args = args[2:]
    if len(args) < 2 or args[0].startswith("-"):
        sys.exit(__doc__)
    out, inputs = args[0], args[1:]
    os.makedirs(out, exist_ok=True)
    converted = failed = 0
    for path in inkml_files(inputs):
        name = os.path.splitext(os.path.basename(path))[0]
        try:
            root = ET.parse(path).getroot()
            label = label_of(root, kinds)
            if label is None:
                raise ValueError(f"no {' or '.join(kinds)} annotation")
            strokes = strokes_of(root)
            if not strokes:
                raise ValueError("no traces")
        except (ET.ParseError, ValueError, OSError) as e:
            print(f"{path}: {e}", file=sys.stderr)
            failed += 1
            continue
        with open(os.path.join(out, name + ".json"), "w") as f:
            json.dump({"format": 1, "label": label, "strokes": strokes}, f,
                      separators=(",", ":"))
            f.write("\n")
        converted += 1
    print(f"{converted} converted, {failed} skipped")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
