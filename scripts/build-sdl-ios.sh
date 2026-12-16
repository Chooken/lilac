#!/usr/bin/env bash
# Builds SDL3 as static libraries for iOS, one per SDK, which an `[ios]`
# section links as "sdl/{sdk}/libSDL3.a":
#
#   <output>/iphoneos/libSDL3.a          devices (arm64)
#   <output>/iphonesimulator/libSDL3.a   the Simulator (arm64 and x86_64)
#
# Needs a Mac with Xcode and CMake (`brew install cmake`). The source is an
# SDL3 release folder (3.2 or later) or a clone.
#
# Usage: scripts/build-sdl-ios.sh <SDL3 source> [output] [minimum iOS]
# The output defaults to examples/ios/sdl, the minimum to 15.0 (match
# `minimum-version` under `[ios]`).
set -euo pipefail

if [ $# -lt 1 ] || [ $# -gt 3 ]; then
    echo "usage: $0 <SDL3 source> [output] [minimum iOS]" >&2
    exit 1
fi
repo=$(cd "$(dirname "$0")/.." && pwd)
source=$(cd "$1" && pwd)
out=${2:-$repo/examples/ios/sdl}
minimum=${3:-15.0}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

build() {
    local sdk=$1 archs=$2
    echo "== SDL3 for $sdk ($archs)"
    cmake -S "$source" -B "$work/$sdk" \
        -DCMAKE_SYSTEM_NAME=iOS \
        -DCMAKE_OSX_SYSROOT="$sdk" \
        -DCMAKE_OSX_ARCHITECTURES="$archs" \
        -DCMAKE_OSX_DEPLOYMENT_TARGET="$minimum" \
        -DCMAKE_BUILD_TYPE=Release \
        -DSDL_STATIC=ON -DSDL_SHARED=OFF \
        -DSDL_TESTS=OFF -DSDL_TEST_LIBRARY=OFF -DSDL_EXAMPLES=OFF
    cmake --build "$work/$sdk" --config Release -j "$(sysctl -n hw.ncpu)"
    mkdir -p "$out/$sdk"
    find "$work/$sdk" -name libSDL3.a -print -quit | xargs -I{} cp {} "$out/$sdk/libSDL3.a"
    # What a program linking it needs, for `frameworks` and `link-args`.
    if [ -f "$work/$sdk/sdl3.pc" ]; then
        grep '^Libs.private:' "$work/$sdk/sdl3.pc" > "$out/$sdk/libs.txt" || true
    fi
}

build iphoneos arm64
build iphonesimulator "arm64;x86_64"
echo "wrote $out/iphoneos/libSDL3.a and $out/iphonesimulator/libSDL3.a"
echo "what they link (lilac.toml's frameworks):"
cat "$out/iphoneos/libs.txt" 2>/dev/null || true
