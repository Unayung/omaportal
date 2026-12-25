#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
tests/check-bridge
export OPUS_PREFIX="${OPUS_PREFIX:-$(brew --prefix opus)}"
if [[ ! -f "$OPUS_PREFIX/lib/libopus.a" ]]; then
    echo "Install Opus with brew install opus or set OPUS_PREFIX to its installation directory." >&2
    exit 1
fi
# For the viewer, whose Opus would otherwise come from its own source.
export OPUS_LIB_DIR="$OPUS_PREFIX/lib" OPUS_LIB_STATIC=true
# The oldest system that it runs on is the one here, unless somebody builds it for others.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-$(sw_vers -productVersion | cut -d. -f1,2)}"
apps="${OMAPORTAL_APP_DIR:-$HOME/Applications}"
mkdir -p "$apps"
stage=$(mktemp -d "$apps/.omaportal.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/Omaportal.app"
mkdir -p "$app/Contents/MacOS"
cp crates/omaportal-host/mac/Info.plist "$app/Contents/"
version=$(sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Expected a numeric release version" >&2; exit 1; }
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
mkdir -p "$app/Contents/Resources"
cp crates/omaportal-host/mac/Omaportal.icns LICENSE THIRD_PARTY_NOTICES.md ${OMAPORTAL_LICENSES:+"$OMAPORTAL_LICENSES"} "$app/Contents/Resources/"
# Links need an app of their own, so that a running session isn't asked to open them.
links="$app/Contents/Helpers/Omaportal Links.app"
mkdir -p "$links/Contents/MacOS"
cp crates/omaportal-host/mac/Links.plist "$links/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$links/Contents/Info.plist"
for plist in "$app/Contents/Info.plist" "$links/Contents/Info.plist"; do
    plutil -replace LSMinimumSystemVersion -string "$MACOSX_DEPLOYMENT_TARGET" "$plist"
done
# Tells the computers that connect whether this app belongs to their version. The
# source comes along, for those that have to build it for another processor.
identity=$(scripts/alpha-source identify)
plutil -insert OmaportalSource -string "${identity#* }" "$app/Contents/Info.plist"
echo "$identity" > "$app/Contents/Resources/version"
scripts/alpha-source archive "$app/Contents/Resources/source.tar.gz"
# Where omaportal update finds newer ones.
if [[ -n ${OMAPORTAL_RELEASES:-} ]]; then echo "$OMAPORTAL_RELEASES" > "$app/Contents/Resources/releases"; fi
parts=(-p omaportal-host -p omaportal-client -p omaportal-launcher -p omaportal-unlock)
if [[ ${OMAPORTAL_TESTS:-1} == 1 ]]; then
    tests/run-mac
    # Nothing of it shows up on this Mac, and nothing asks whoever uses it.
    OMAPORTAL_QUIET=1 SDL_VIDEO_DRIVER=dummy SDL_AUDIO_DRIVER=dummy \
        cargo test --locked -p omaportal-proto -p omaportal-session "${parts[@]}"
fi
cargo build --locked --release "${parts[@]}"
if [[ ${OMAPORTAL_TESTS:-1} == 1 ]]; then python3 -B tests/manager.py; fi
built="${CARGO_TARGET_DIR:-target}/release"
# The app itself is what others connect to. It starts the rest.
cp "$built/omaportal-host" "$app/Contents/MacOS/omaportal"
cp "$built/omaportal" "$app/Contents/MacOS/omaportal-viewer"
cp "$built/omaportal-launcher" "$built/omaportal-unlock" "$app/Contents/MacOS/"
clang -fobjc-arc -O2 -Wall -Wextra -Werror crates/omaportal-host/mac/Links.m -framework AppKit \
    -o "$links/Contents/MacOS/Omaportal Links"
# Keep a stable signature, so that macOS keeps the permissions. Without a
# developer account, this Mac gets a signing key of its own.
packaging/mac-setup sign "$app"
packaging/mac-setup install "$app"
echo "Installed $apps/Omaportal.app. Open it to use your other computers from here, or to share this Mac."
