#!/bin/sh
# Builds InkTeX and runs its tests in a container (Fedora by default):
#   tools/container-test.sh [distro] [ctest arguments...]
# The source is mounted read-only; the build and Cargo's downloads live in
# volumes named inktex-<distro>-*, so later runs are incremental.
# Needs docker or podman. Downloads the base image and packages on first use.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
distro=${1:-fedora}
[ $# -gt 0 ] && shift
engine=${CONTAINER_ENGINE:-$(command -v podman || command -v docker || true)}
if [ -z "$engine" ]; then
    echo "container-test: needs podman or docker" >&2
    exit 77
fi
image=inktex-test-$distro
"$engine" build -q -t "$image" -f "$here/tests/containers/$distro/Containerfile" \
    "$here/tests/containers/$distro" >/dev/null
for v in build cargo; do
    "$engine" volume create "inktex-$distro-$v" >/dev/null
done
# Volumes start owned by root: hand them to the test user once.
"$engine" run --rm --user root \
    -v "inktex-$distro-build:/build" -v "inktex-$distro-cargo:/cargo" \
    "$image" chown tester: /build /cargo
exec "$engine" run --rm --init \
    -v "$here:/src:ro" \
    -v "inktex-$distro-build:/build" -v "inktex-$distro-cargo:/cargo" \
    -e CARGO_HOME=/cargo -e INKTEX_TEST_MODEL \
    "$image" sh -c '
        set -e
        cmake -S /src -B /build -G Ninja >/dev/null
        cmake --build /build
        ctest --test-dir /build --output-on-failure "$@"' sh "$@"
