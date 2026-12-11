#!/bin/sh
# Runs the C ABI's unit tests under Miri, which checks the unsafe code at
# the boundary for undefined behaviour (invalid or dangling pointers,
# aliasing violations) and for leaks. Miri needs a nightly toolchain with
# the miri component:
#
#   rustup toolchain install nightly --component miri
#
# usage: tools/miri.sh [cargo miri test arguments]
#   default: -p inktex-capi (a few minutes; Miri is an interpreter)
#
# Exit status 77 means nightly or miri is missing (skipped).
set -eu
cd "$(dirname "$0")/.."
if ! cargo +nightly miri --version >/dev/null 2>&1; then
    echo "$0: needs a nightly toolchain with the miri component" >&2
    exit 77
fi
[ $# -gt 0 ] || set -- -p inktex-capi
exec cargo +nightly miri test "$@"
