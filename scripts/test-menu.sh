#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app="$stage/MenuSmoke.app"
ditto dist/MacPack.app "$app"
clang -fobjc-arc -Os tests/MenuSmoke.m -framework AppKit -o "$app/Contents/MacOS/MacPack"
codesign --force --sign - "$app"
"$app/Contents/MacOS/MacPack" "$@"
