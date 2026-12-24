#!/bin/sh
# Get the latest Frostlight for this computer and install it for this account.
# It needs neither root nor a compiler:
#
#   curl -fsSL @RELEASES@/latest/download/install.sh | sh
#
# "frostlight update" does the same later, for the Macs as well.
set -eu
releases=${FROSTLIGHT_RELEASES:-@RELEASES@}

fail() {
    echo "$1" >&2
    exit 1
}

get() {
    if command -v curl >/dev/null; then curl -fsSL "$1"; else wget -qO- "$1"; fi
}

# As a function, so that nothing starts before all of it has arrived.
main() {
    [ "$(uname -s)" = Linux ] || fail "Run this on Linux. From there, frostlight setup installs the Mac's half."
    [ "$(id -u)" != 0 ] || fail "Run this without sudo, as the user who will use Frostlight."
    [ ! -e /usr/lib/frostlight ] || fail "Your package manager has installed Frostlight here. Use that one, or remove it first."
    python3 -c 'import sys; sys.exit(sys.version_info < (3, 9))' 2>/dev/null || fail "Install Python 3.9 or newer first."
    machine=$(uname -m)
    folder=$(mktemp -d)
    trap 'rm -rf "$folder"' EXIT
    cd "$folder"
    get "$releases/latest/download/SHA256SUMS" > sums || fail "Cannot get $releases/latest/download/SHA256SUMS"
    grep "  frostlight-[0-9.]*-linux-$machine\.tar\.gz\$" sums > sum ||
        fail "There is no package for $machine. Build Frostlight from its source instead."
    read -r _ name < sum
    echo "Getting $name"
    get "$releases/latest/download/$name" > "$name" || fail "Cannot get $releases/latest/download/$name"
    sha256sum -c --quiet sum || fail "The download is damaged. Try again."
    tar -xzf "$name"
    "./${name%.tar.gz}/install-linux"
}

main
