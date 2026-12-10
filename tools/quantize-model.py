#!/usr/bin/env python3
"""Makes an int8 variant of an InkTeX model directory.

Weights of MatMul and Gemm nodes (including those inside the merged
decoder's If branches) are quantized to int8 with ONNX Runtime's dynamic
quantization; activations stay float and are quantized per call. The
result is a new model directory whose manifest has "-int8" appended to its
id and a higher priority, so it is preferred when no model is chosen; the
tokenizer and license are copied.

usage: tools/quantize-model.py SRC [DEST]
  SRC   a model directory (with model.toml), e.g. the one
        tools/fetch-texteller.sh installs
  DEST  defaults to SRC with "-int8" appended

Needs Python 3.11+ with the onnx and onnxruntime modules.
"""
import os
import re
import shutil
import sys
import tomllib


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    src = os.path.abspath(sys.argv[1])
    dest = os.path.abspath(sys.argv[2]) if len(sys.argv) == 3 else src.rstrip("/") + "-int8"
    try:
        from onnxruntime.quantization import QuantType, quantize_dynamic
    except ImportError as e:
        sys.exit(f"{sys.argv[0]}: needs the onnx and onnxruntime Python modules ({e})")

    with open(os.path.join(src, "model.toml"), "rb") as f:
        manifest_text = f.read().decode()
    manifest = tomllib.loads(manifest_text)
    if manifest["format"] != 1:
        sys.exit(f"{sys.argv[0]}: manifest format {manifest['format']} is not supported")
    if manifest["id"].endswith("-int8"):
        sys.exit(f"{sys.argv[0]}: {manifest['id']} is already quantized")

    os.makedirs(dest, exist_ok=True)
    files = manifest["files"]
    for key in ("encoder", "decoder"):
        name = files[key]
        print(f"{name}: quantizing", flush=True)
        quantize_dynamic(os.path.join(src, name), os.path.join(dest, name),
                         weight_type=QuantType.QInt8,
                         op_types_to_quantize=["MatMul", "Gemm"],
                         extra_options={"EnableSubgraph": True})
    for name in (files["tokenizer"], manifest.get("license_file", "LICENSE")):
        shutil.copyfile(os.path.join(src, name), os.path.join(dest, name))

    def replace(key, value, text):
        new, n = re.subn(rf'^{key} = ".*"$', f'{key} = "{value}"', text, count=1, flags=re.M)
        if n != 1:
            sys.exit(f"{sys.argv[0]}: cannot find {key} in the manifest")
        return new
    text = replace("id", manifest["id"] + "-int8", manifest_text)
    text = replace("name", manifest["name"] + " (int8)", text)
    # Preferred over its source when no model is chosen.
    priority = f'priority = {manifest.get("priority", 0) + 1}'
    if "priority" in manifest:
        text = re.sub(r"^priority = .*$", priority, text, count=1, flags=re.M)
    else:
        text = re.sub(r'^(name = ".*")$', rf"\1\n{priority}", text, count=1, flags=re.M)
    with open(os.path.join(dest, "model.toml"), "w") as f:
        f.write(text)
    print(f"installed in {dest}")


if __name__ == "__main__":
    main()
