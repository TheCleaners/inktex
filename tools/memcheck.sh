#!/bin/sh
# Runs the Rust unit tests under Valgrind's memcheck: leaks (definite and
# indirect) and memory errors fail the run. Rust's own sanitizers need a
# nightly compiler; Valgrind works with the pinned stable toolchain.
#
# usage: tools/memcheck.sh [cargo test arguments]
#   default: the core, the C ABI and the recognizer (about two minutes)
#
# The C and C++ test programs are checked by `ctest -L memcheck`, or with
# sanitizers in a build configured with -DINKTEX_SANITIZE=address,undefined.
set -eu
command -v valgrind >/dev/null || { echo "$0: valgrind is needed" >&2; exit 1; }
cd "$(dirname "$0")/.."
[ $# -gt 0 ] || set -- -p inktex-core -p inktex-capi -p inktex-recognizer
host=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${host}_RUNNER=valgrind -q --leak-check=full \
--show-leak-kinds=definite,indirect --errors-for-leak-kinds=definite,indirect \
--error-exitcode=99"
exec cargo test --target-dir target/memcheck "$@"
