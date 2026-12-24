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
cp LICENSE THIRD_PARTY_NOTICES.md "$app/Contents/Resources/"
if [[ -n ${MACOSX_DEPLOYMENT_TARGET:-} ]]; then
    plutil -replace LSMinimumSystemVersion -string "$MACOSX_DEPLOYMENT_TARGET" "$app/Contents/Info.plist"
fi
if [[ -n ${FROSTLIGHT_SOURCE:-} ]]; then
    plutil -insert FrostlightSource -string "$FROSTLIGHT_SOURCE" "$app/Contents/Info.plist"
fi
if [[ ${FROSTLIGHT_TESTS:-1} == 1 ]]; then
    tests/run-mac
    cargo test --locked -p frostlight-proto -p frostlight-mac
fi
cargo build --locked --release -p frostlight-mac
cp "${CARGO_TARGET_DIR:-target}/release/frostlight" "$app/Contents/MacOS/frostlight"
# Keep a stable signature, so that macOS keeps the permissions. Without a
# developer account, this Mac gets a signing key of its own.
signer=$(packaging/mac-setup signer)
read -r identity keychain <<<"$signer"
codesign --force --sign "$identity" ${keychain:+--keychain "$keychain"} "$app"
packaging/mac-setup install "$app"
echo "Installed $apps/frostlight.app. Open frostlight.app to set up this Mac."
