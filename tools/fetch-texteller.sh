#!/bin/sh
# Downloads the TexTeller 3 model and installs it with its InkTeX manifest,
# where inktex-recognizer finds it.
#
# usage: tools/fetch-texteller.sh [--fp32] [DEST]
#   By default: the int8 model with an fp16 encoder for the GPU (about
#   540 MB), converted from TexTeller by tools/quantize-model.py and
#   published at https://huggingface.co/TheCleaners/texteller-int8-onnx.
#   DEST defaults to ${XDG_DATA_HOME:-~/.local/share}/inktex/models/texteller-int8.
#   --fp32: TexTeller's own fp32 model instead (about 1.3 GB), from
#   https://huggingface.co/OleehyO/TexTeller; DEST defaults to .../texteller.
#
# The weights are TexTeller's (https://github.com/OleehyO/TexTeller),
# Apache-2.0, pinned to one revision and checked against known hashes.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
models=${XDG_DATA_HOME:-$HOME/.local/share}/inktex/models

if [ "${1:-}" = "--fp32" ]; then
    shift
    REPO=OleehyO/TexTeller
    REVISION=7b96df06b9d81cdb129c3bef68b7250bc3e2b0ea
    MANIFEST=texteller
    FILES="
071afc0a0c92b2ee3847612127eb9e82b1c39413725e692f4405e5ea9e265bf0 encoder_model.onnx
8b78f10f67da98528fb507977f6d041fe0a8fb486a56b2132156f93b2d5de575 decoder_model_merged.onnx
3fd70ac72edab8213b7dd13271b3c69b6c2252ab3e04f8045939dad0847309be tokenizer.json
"
else
    REPO=TheCleaners/texteller-int8-onnx
    REVISION=fc984a23cf38c6134268e8ca35fd4ecc6205bd75
    MANIFEST=texteller-int8
    FILES="
0d7c15a1997b95ff9e2f60c831d2f27c1bc6599337bd0e708db0bdf1d6843e5d encoder_model.onnx
241558979f3289ee12b7e881190ab2882a606e6a59527231b4dbb9839447d38d encoder_model.onnx.data
ee50478373f6940459b6bcd21bb879206ff43e49ad5ace74e40adb69bba41818 encoder_model_fp16.onnx
e2cb295d1df89a477f8017dc63d6d9c0977b3e8102fdea87b4758855e262fb00 decoder_model_merged.onnx
c359cf19ef4a7782187169497155554f868f216f0afe2b799ff81c7964201ccb decoder_model_merged.onnx.data
3fd70ac72edab8213b7dd13271b3c69b6c2252ab3e04f8045939dad0847309be tokenizer.json
"
fi
case "${1:-}" in -*) echo "usage: $0 [--fp32] [DEST]" >&2; exit 2 ;; esac
dest=${1:-$models/$MANIFEST}
command -v curl >/dev/null || { echo "$0: curl is needed" >&2; exit 1; }
command -v sha256sum >/dev/null || { echo "$0: sha256sum is needed" >&2; exit 1; }

mkdir -p "$dest"
echo "$FILES" | while read -r sum name; do
    [ -n "$name" ] || continue
    if [ -f "$dest/$name" ] && echo "$sum  $dest/$name" | sha256sum -c --status; then
        echo "$name: present"
        continue
    fi
    echo "$name: downloading"
    curl -fL --retry 3 -C - -o "$dest/$name.part" \
        "https://huggingface.co/$REPO/resolve/$REVISION/$name"
    if ! echo "$sum  $dest/$name.part" | sha256sum -c --status; then
        rm -f "$dest/$name.part"
        echo "$0: $name: checksum mismatch" >&2
        exit 1
    fi
    mv "$dest/$name.part" "$dest/$name"
done
cp "$here/dist/models/$MANIFEST/model.toml" "$dest/"
cp "$here/dist/models/texteller/LICENSE" "$dest/"
echo "installed in $dest"
