#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
tests/check-bridge
export OPUS_PREFIX="${OPUS_PREFIX:-$(brew --prefix opus)}"
if [[ ! -f "$OPUS_PREFIX/lib/libopus.a" ]]; then
    echo "Install Opus with brew install opus or set OPUS_PREFIX to its installation directory." >&2
    exit 1
fi
apps="${FROSTLIGHT_APP_DIR:-$HOME/Applications}"
mkdir -p "$apps"
stage=$(mktemp -d "$apps/.frostlight.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/frostlight.app"
mkdir -p "$app/Contents/MacOS"
cp crates/frostlight-mac/mac/Info.plist "$app/Contents/"
version=$(sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Expected a numeric release version" >&2; exit 1; }
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
mkdir -p "$app/Contents/Resources"
cp LICENSE THIRD_PARTY_NOTICES.md ${FROSTLIGHT_LICENSES:+"$FROSTLIGHT_LICENSES"} "$app/Contents/Resources/"
# Links need an app of their own, so that a running session isn't asked to open them.
links="$app/Contents/Helpers/Frostlight Links.app"
mkdir -p "$links/Contents/MacOS"
cp crates/frostlight-mac/mac/Links.plist "$links/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$links/Contents/Info.plist"
if [[ -n ${MACOSX_DEPLOYMENT_TARGET:-} ]]; then
    for plist in "$app/Contents/Info.plist" "$links/Contents/Info.plist"; do
        plutil -replace LSMinimumSystemVersion -string "$MACOSX_DEPLOYMENT_TARGET" "$plist"
    done
fi
# Tells the computers that connect whether this app belongs to their version.
source=${FROSTLIGHT_SOURCE:-$(linux/frostlight-setup identify || true)}
if [[ -n $source ]]; then
    plutil -insert FrostlightSource -string "$source" "$app/Contents/Info.plist"
fi
if [[ ${FROSTLIGHT_TESTS:-1} == 1 ]]; then
    tests/run-mac
    cargo test --locked -p frostlight-proto -p frostlight-mac
fi
cargo build --locked --release -p frostlight-mac
cp "${CARGO_TARGET_DIR:-target}/release/frostlight" "$app/Contents/MacOS/frostlight"
clang -fobjc-arc -O2 -Wall -Wextra -Werror crates/frostlight-mac/mac/Links.m -framework AppKit \
    -o "$links/Contents/MacOS/Frostlight Links"
# Keep a stable signature, so that macOS keeps the permissions. Without a
# developer account, this Mac gets a signing key of its own.
packaging/mac-setup sign "$app"
packaging/mac-setup install "$app"
echo "Installed $apps/frostlight.app. Open frostlight.app to set up this Mac."
