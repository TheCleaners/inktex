#!/bin/sh
# Downloads the TexTeller 3 ONNX model (about 1.3 GB) and installs it with
# its InkTeX manifest, where inktex-recognizer finds it.
#
# usage: tools/fetch-texteller.sh [DEST]
#   DEST defaults to ${XDG_DATA_HOME:-~/.local/share}/inktex/models/texteller
#
# The weights are TexTeller's (https://github.com/OleehyO/TexTeller),
# Apache-2.0, pinned to one revision and checked against known hashes.
set -eu

REPO=OleehyO/TexTeller
REVISION=7b96df06b9d81cdb129c3bef68b7250bc3e2b0ea
FILES="
071afc0a0c92b2ee3847612127eb9e82b1c39413725e692f4405e5ea9e265bf0 encoder_model.onnx
8b78f10f67da98528fb507977f6d041fe0a8fb486a56b2132156f93b2d5de575 decoder_model_merged.onnx
3fd70ac72edab8213b7dd13271b3c69b6c2252ab3e04f8045939dad0847309be tokenizer.json
"

here=$(cd "$(dirname "$0")/.." && pwd)
dest=${1:-${XDG_DATA_HOME:-$HOME/.local/share}/inktex/models/texteller}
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
cp "$here/dist/models/texteller/model.toml" "$here/dist/models/texteller/LICENSE" "$dest/"
echo "installed in $dest"
