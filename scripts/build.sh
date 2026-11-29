#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release
build=${CARGO_TARGET_DIR:-target}/release
contents=dist/MacPack.app/Contents
helpers="$contents/Helpers"
mkdir -p "$contents/MacOS" "$helpers"
cp app/Info.plist "$contents/"
xcrun clang -mmacosx-version-min=12.0 -Os -fobjc-arc -Wall -Wextra -Wno-unused-parameter app/MacPack.m -framework AppKit -o "$contents/MacOS/MacPack"
strip -x "$contents/MacOS/MacPack"
for name in Joule WheelGlide; do
    lower=$(echo "$name" | tr '[:upper:]' '[:lower:]')
    nested="$helpers/$name.app/Contents"
    mkdir -p "$nested/MacOS" "$nested/Resources"
    cp "utilities/$lower/Info.plist" "$nested/"
    cp utilities/"$lower"/assets/*.icns "$nested/Resources/"
    exe=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$nested/Info.plist")
    cp "$build/$lower" "$nested/MacOS/$exe"
    codesign --force --sign - "$helpers/$name.app"
done
cp "$build/fan-control" "$helpers/"
codesign --force --sign - "$helpers/fan-control"
codesign --force --sign - dist/MacPack.app
codesign --verify --deep --strict dist/MacPack.app
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
root="$stage/root"
mkdir -p "$root/Applications" "$root/Library/PrivilegedHelperTools"
ditto dist/MacPack.app "$root/Applications/MacPack.app"
install -m 755 "$build/fan-helper" "$root/Library/PrivilegedHelperTools/local.fan-control.helper"
pkgbuild --analyze --root "$root" "$stage/components.plist"
/usr/libexec/PlistBuddy -c 'Set :0:BundleIsRelocatable false' "$stage/components.plist"
pkgbuild --root "$root" --component-plist "$stage/components.plist" --identifier dev.shadrous.macpack.installer --version 0.1.0 --ownership recommended dist/MacPack.pkg
