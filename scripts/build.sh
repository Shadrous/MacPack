#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release --workspace --exclude joule
cargo build --locked --release -p joule --no-default-features --bin joule-monitor
build=${CARGO_TARGET_DIR:-target}/release
contents=dist/MacPack.app/Contents
helpers="$contents/Helpers"
resources="$contents/Resources"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$contents/MacOS" "$helpers"
cp app/Info.plist "$contents/"
xcrun clang -mmacosx-version-min=12.0 -Os -fobjc-arc -Wall -Wextra -Wno-unused-parameter app/MacPack.m -framework AppKit -o "$contents/MacOS/MacPack"
strip -x "$contents/MacOS/MacPack"
rm -rf "$helpers/Joule.app"
cp "$build/joule-monitor" "$helpers/"
codesign --force --sign - "$helpers/joule-monitor"
nested="$helpers/WheelGlide.app/Contents"
mkdir -p "$nested/MacOS" "$nested/Resources"
cp utilities/wheelglide/Info.plist "$nested/"
cp utilities/wheelglide/assets/WheelGlide.icns "$nested/Resources/"
cp "$build/wheelglide" "$nested/MacOS/"
codesign --force --sign - "$helpers/WheelGlide.app"
cp "$build/fan-control" "$helpers/"
codesign --force --sign - "$helpers/fan-control"
if [ "$(/usr/bin/uname -m)" = arm64 ]; then
    chargeRoot="$stage/charge"
    mkdir -p "$resources" "$chargeRoot/usr/local/bin" "$chargeRoot/Library/LaunchDaemons"
    cli="$chargeRoot/usr/local/bin/chargelimit"
    rustc --edition 2021 --crate-name chargelimit -C opt-level=s -C lto -C codegen-units=1 \
        -C panic=abort vendor/chargelimit/src/main.rs -o "$cli"
    strip -x "$cli"
    codesign --force --sign - "$cli"
    install -m 644 packaging/chargelimit/local.chargelimit.plist "$chargeRoot/Library/LaunchDaemons/"
    xattr -cr "$chargeRoot"
    COPYFILE_DISABLE=1 pkgbuild --root "$chargeRoot" --scripts packaging/chargelimit/scripts \
        --ownership recommended --identifier local.chargelimit --version 0.1.0 \
        --install-location / "$resources/chargelimit.pkg"
    cp app/InstallChargeLimit.applescript "$resources/"
    cp vendor/chargelimit/LICENSE "$resources/LICENSE-chargelimit"
else
    rm -f "$resources/chargelimit.pkg" "$resources/InstallChargeLimit.applescript" "$resources/LICENSE-chargelimit"
fi
codesign --force --sign - dist/MacPack.app
codesign --verify --deep --strict dist/MacPack.app
root="$stage/root"
mkdir -p "$root/Applications" "$root/Library/PrivilegedHelperTools"
ditto dist/MacPack.app "$root/Applications/MacPack.app"
install -m 755 "$build/fan-helper" "$root/Library/PrivilegedHelperTools/local.fan-control.helper"
pkgbuild --analyze --root "$root" "$stage/components.plist"
/usr/libexec/PlistBuddy -c 'Set :0:BundleIsRelocatable false' "$stage/components.plist"
pkgbuild --root "$root" --component-plist "$stage/components.plist" --identifier dev.shadrous.macpack.installer --version 0.1.0 --ownership recommended dist/MacPack.pkg
