#!/usr/bin/env bash
# Builds `lilac`, `lilac-lsp` and the compiler as a library in release mode and
# assembles the install folder `package/`, which needs nothing else installed:
#
#   package/bin/lilac[.exe]            the compiler
#   package/bin/lilac-lsp[.exe]        the language server
#   package/bin/lilac_compiler.dll     the compiler as a library (elsewhere
#                                      liblilac_compiler.so or .dylib)
#   package/include/lilac_compiler.h   its header
#   package/lib/lilac/bin/lld[.exe]    the linker, from the LLVM tree (on
#                                      macOS built from its static libraries,
#                                      scripts/build-lld.sh)
#   package/lib/lilac/bin/lilac-profile[.exe]
#                                      what `lilac profile` starts, from
#                                      tools/profile, built by the new `lilac`
#   package/lib/Standard/...           the standard library
#   package/lib/Profile/...            the library that reads profiles
#   package/templates/project/...      what `lilac init` copies (templates/)
#
# `lilac` finds `lib/lilac` and `templates` relative to its own executable.
# The LLVM tree is LLVM_SYS_181_PREFIX, from the environment or
# `.cargo/config.toml`, else Homebrew's `llvm@18` on macOS.
#
# Usage: scripts/package.sh
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
out="$repo/package"
target=${CARGO_TARGET_DIR:-$repo/target}

os=$(uname -s)
case "$os" in
    MINGW* | MSYS* | CYGWIN*) exe=.exe library=lilac_compiler.dll ;;
    Darwin) exe= library=liblilac_compiler.dylib ;;
    *) exe= library=liblilac_compiler.so ;;
esac

llvm=${LLVM_SYS_181_PREFIX:-}
if [ -z "$llvm" ] && [ -f "$repo/.cargo/config.toml" ]; then
    llvm=$(sed -n "s/^LLVM_SYS_181_PREFIX *= *[\"']\(.*\)[\"'].*/\1/p" "$repo/.cargo/config.toml")
fi
if [ -z "$llvm" ] && [ "$os" = Darwin ]; then
    llvm=$(brew --prefix llvm@18 2>/dev/null || true)
fi
if [ -z "$llvm" ] || [ ! -f "$llvm/bin/lld$exe" ]; then
    echo "error: no lld; set LLVM_SYS_181_PREFIX to the LLVM 18.1.8 tree" >&2
    exit 1
fi

cargo build --release --manifest-path "$repo/Cargo.toml" -p lilac-cli -p lilac-lsp -p lilac-c-api

rm -rf "$out/bin" "$out/include" "$out/lib" "$out/templates"
mkdir -p "$out/bin" "$out/include" "$out/lib/lilac/bin"
cp "$target/release/lilac$exe" "$target/release/lilac-lsp$exe" "$target/release/$library" "$out/bin/"
cp "$repo/crates/lilac-c-api/include/lilac_compiler.h" "$out/include/"
if [ "$os" = Darwin ]; then
    "$repo/scripts/build-lld.sh" "$llvm" "$out/lib/lilac/bin/lld"
else
    cp "$llvm/bin/lld$exe" "$out/lib/lilac/bin/"
fi
if [ "$os" = Darwin ]; then
    # Its name is the folder it was built in otherwise.
    install_name_tool -id "@rpath/$library" "$out/bin/$library"
    codesign --force --sign - "$out/bin/$library"
    for binary in "$out/bin/lilac" "$out/bin/lilac-lsp" "$out/bin/$library"; do
        if otool -L "$binary" | tail -n +2 | grep -v "@rpath/$library" | grep -v '^[[:space:]]*/usr/lib/' >&2; then
            echo "error: $binary loads a library outside macOS (above)" >&2
            exit 1
        fi
    done
fi
cp -R "$repo/lib/Standard" "$repo/lib/Profile" "$out/lib/"
# With the linker and the libraries that are in the package.
"$out/bin/lilac$exe" build -q --release --build-dir="$target/lilac-tools" \
    -o "$out/lib/lilac/bin/lilac-profile$exe" "$repo/tools/profile"
cp -R "$repo/templates" "$out/"
echo "packaged into $out"
