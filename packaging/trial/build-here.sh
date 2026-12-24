#!/bin/sh
# The trial built on this Mac, for when GitHub had no Mac free to build
# it on. From a clone of the branch:
#
#     sh packaging/trial/build-here.sh [FOLDER]    (~/greycard-trial if none)
#
# Wants Xcode's command line tools and Rust, and says so where either is
# missing; about ten gigabytes of disk. Run again after a `git pull`, it
# builds only what changed. FOLDER is laid out as the built one is, and
# its photos, settings, and models stay.
set -eu
cd "$(dirname "$0")/../.."
out=${1:-$HOME/greycard-trial}

if ! xcode-select -p >/dev/null 2>&1; then
    echo "Xcode's command line tools are missing. Run: xcode-select --install" >&2
    exit 1
fi
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
    echo "Rust is missing. Get it from https://rustup.rs, open a new Terminal, and run this again." >&2
    exit 1
fi

export LCMS2_STATIC=1
if [ "$(rustc -vV | sed -n 's/^host: //p')" = x86_64-apple-darwin ]; then
    scripts/ort-intel-mac.sh release
    libs="libonnxruntime.dylib"
else
    scripts/ort-dylib.sh release
    libs="libonnxruntime.dylib libwebgpu_dawn.dylib"
fi
cargo build --locked --release -p greycard-ui -p greycard-cli

# As scripts/package.sh lays the app out, less the icons and the
# third-party notices: this one goes nowhere else.
build=${CARGO_TARGET_DIR:-target}/release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
mkdir -p "$out"
rm -rf "$out/greycard.app"
app="$out/greycard.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources"
cp "$build/greycard-ui" "$build/greycard" "$app/MacOS/"
for l in $libs; do cp -L "$build/$l" "$app/MacOS/"; done
sed "s/@VERSION@/$version/g" packaging/Info.plist > "$app/Info.plist"
cp LICENSE "$app/Resources/"
codesign --force --deep --sign - "$out/greycard.app"

cp packaging/trial/* "$out/"
rm -f "$out/build-here.sh"
repo=$(git remote get-url origin | sed 's|\.git$||; s|.*github\.com[:/]||')
sed -i '' "s|@REPO@|$repo|g; s|@SHA@|$(git rev-parse HEAD)|g" \
    "$out/Update.command" "$out/READ ME.txt"
chmod +x "$out"/*.command
echo "Built in $out"
open "$out"
