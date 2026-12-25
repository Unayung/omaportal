#!/bin/sh
# Get the latest Omaportal for this computer and install it for this account.
# It runs on Linux and on macOS, and needs neither root nor a compiler:
#
#   curl -fsSL @RELEASES@/latest/download/install.sh | sh
#
# "omaportal update" does the same later, for your other computers as well.
set -eu
releases=${OMAPORTAL_RELEASES:-@RELEASES@}

fail() {
    echo "$1" >&2
    exit 1
}

get() {
    if command -v curl >/dev/null; then curl -fsSL "$1"; else wget -qO- "$1"; fi
}

# As a function, so that nothing starts before all of it has arrived.
main() {
    case $(uname -s) in
        Linux) system=linux ;;
        Darwin) system=macos ;;
        *) fail "Omaportal runs on Linux and on macOS." ;;
    esac
    [ "$(id -u)" != 0 ] || fail "Run this without sudo, as the user who will use Omaportal."
    if [ $system = linux ]; then
        [ ! -e /usr/lib/omaportal ] || fail "Your package manager has installed Omaportal here. Use that one, or remove it first."
        python3 -c 'import sys; sys.exit(sys.version_info < (3, 9))' 2>/dev/null || fail "Install Python 3.9 or newer first."
    fi
    machine=$(uname -m)
    folder=$(mktemp -d)
    trap 'rm -rf "$folder"' EXIT
    cd "$folder"
    get "$releases/latest/download/SHA256SUMS" > sums || fail "Cannot get $releases/latest/download/SHA256SUMS"
    grep "  omaportal-[0-9.]*-$system-$machine\.tar\.gz\$" sums > sum ||
        fail "There is no package for $machine. Build Omaportal from its source instead."
    read -r _ name < sum
    echo "Getting $name"
    get "$releases/latest/download/$name" > "$name" || fail "Cannot get $releases/latest/download/$name"
    # Each system has one of these.
    if command -v sha256sum >/dev/null; then sha256sum -c sum; else shasum -a 256 -c sum; fi >/dev/null ||
        fail "The download is damaged. Try again."
    if [ $system = linux ]; then
        tar -xzf "$name"
        "./${name%.tar.gz}/install-linux"
        return
    fi
    # The Mac signs the app with a key of its own, as it does for "omaportal setup".
    source=Omaportal.app/Contents/Resources/source.tar.gz
    tar -xzOf "$name" $source | tar -xzf - packaging/mac-setup
    packaging/mac-setup adopt "" < "$name" >/dev/null
    echo "Installed Omaportal in the Applications folder of your home. Open it to use your other computers from here."
}

main
