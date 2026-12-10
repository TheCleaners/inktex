#!/bin/sh
# Model-checks the TLA+ specifications in doc/formal with TLC.
#
# usage: tools/check-models.sh [path/to/tla2tools.jar]
#   or set TLA2TOOLS_JAR. Needs Java and the TLA+ tools (1.8 or newer,
#   https://github.com/tlaplus/tlaplus/releases); they are not in Debian.
#
# Each NAME.cfg must pass; each NAME*Old.cfg models a protocol known to be
# wrong and must fail, so the specification keeps reproducing the bug it
# guards against.
set -eu
jar=${1:-${TLA2TOOLS_JAR:-}}
[ -n "$jar" ] && [ -f "$jar" ] || { echo "$0: give the path to tla2tools.jar" >&2; exit 2; }
command -v java >/dev/null || { echo "$0: java is needed" >&2; exit 2; }
src=$(cd "$(dirname "$0")/../doc/formal" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$src"/*.tla "$src"/*.cfg "$work"/
cd "$work"
status=0
for cfg in *.cfg; do
    name=${cfg%.cfg}
    spec=${name%Old}.tla
    if java -XX:+UseParallelGC -cp "$jar" tlc2.TLC -workers auto \
            -config "$cfg" "$spec" >"$name.log" 2>&1; then
        result=pass
    else
        result=fail
    fi
    case $name in
        *Old) want=fail ;;
        *) want=pass ;;
    esac
    if [ "$result" = "$want" ]; then
        echo "ok    $cfg ($result, as expected)"
    else
        echo "FAIL  $cfg: $result, expected $want"
        cat "$name.log"
        status=1
    fi
done
exit $status
