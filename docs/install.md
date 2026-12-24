# Install Frostlight

You need the source on Linux only. From there, `frostlight setup` connects a
Mac and installs the matching app on it. This is a source alpha. The local
packages below are for testing. Binary redistribution and the dependency
license review are pending. A checksum detects corruption only when compared
with a value you trust independently.

## Linux Wayland

Use a Wayland desktop, Bash on PATH, Python 3.9+, OpenSSH and Rust with
Cargo 1.99 or newer. Check `rustc --version` and `cargo --version` first.
Use [rustup](https://rustup.rs/) if the distribution compiler is older.
A C/C++ toolchain, CMake, pkg-config and desktop-file-utils are needed to
build and test. The package lists below are starting points for a normal
desktop install. They don't establish support for every device or compositor.
The Wayland launcher links both xkbcommon and xkbcommon-x11 through GPUI.

**Debian 13 and Ubuntu 26.04**

```sh
sudo apt install build-essential cmake pkg-config python3 openssh-client \
    desktop-file-utils libsdl3-dev libcairo2-dev libavcodec-dev libavutil-dev \
    libopus-dev libssl-dev libwayland-dev libfontconfig-dev libxkbcommon-dev \
    libxkbcommon-x11-dev libvulkan-dev
```

**Fedora 44**

```sh
sudo dnf install gcc gcc-c++ make cmake pkgconf-pkg-config python3 openssh-clients \
    desktop-file-utils SDL3-devel cairo-devel libavcodec-free-devel libavutil-free-devel \
    opus-devel openssl-devel wayland-devel fontconfig-devel libxkbcommon-devel \
    libxkbcommon-x11-devel vulkan-devel
```

Check the [decoder requirements](decoder.md) before building on Fedora.
A successful FFmpeg command with OpenH264 does not guarantee immediate frames
and correct colors in Frostlight. Follow the native H.264 instructions there.

**Arch Linux**

```sh
sudo pacman -S --needed base-devel cmake python openssh openssl desktop-file-utils \
    sdl3 cairo ffmpeg opus wayland fontconfig libxkbcommon libxkbcommon-x11 vulkan-icd-loader
```

The app palette needs working Vulkan drivers. The SDL window picker can run
without Vulkan. Both ship together. For software rendering, install Mesa's
DRI drivers with their dependencies (`libgl1-mesa-dri` on Debian and Ubuntu,
`mesa-dri-drivers` on Fedora). Hyprland, systemd, D-Bus and a tray are
optional. For clipboard support install wl-clipboard and coreutils. For
notifications add notify-send.

### Check native dependencies

```sh
pkg-config --atleast-version=3.2.0 sdl3
pkg-config --modversion sdl3 libavcodec libavutil
```

Frostlight needs SDL **3.2.0 or newer** with Wayland support. If your
distribution lacks suitable headers or libraries, use a trusted SDL3 release
and install its [Linux dependencies](https://wiki.libsdl.org/SDL3/README-linux),
including Wayland, wayland-protocols and libxkbcommon development files.
From that release's source directory, use [SDL's CMake build](https://wiki.libsdl.org/SDL3/README-cmake)
with a private prefix. Confirm the configure summary shows Wayland enabled.

```sh
prefix="$HOME/.local/opt/sdl3"
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" \
    -DCMAKE_INSTALL_LIBDIR=lib -DSDL_WAYLAND=ON -DSDL_SHARED=ON
cmake --build build --parallel 2
cmake --install build
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LD_LIBRARY_PATH="$prefix/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
pkg-config --atleast-version=3.2.0 sdl3
pkg-config --cflags --libs sdl3
test -r "$prefix/include/SDL3/SDL.h"
```

Check that the printed include and library paths point to this prefix. Keep
these variables set for the install. The graphical launcher and user manager
may not inherit a terminal's `LD_LIBRARY_PATH`. For a machine-local source
install, you can embed the runtime path before building instead. Use a
prefix without spaces, colons or commas that only you can write.

```sh
unset CARGO_ENCODED_RUSTFLAGS
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C link-arg=-Wl,-rpath,$prefix/lib"
```

### Install as your own user

From the Frostlight source root, run

```sh
./install-linux
export PATH="$HOME/.local/bin:$PATH"
ldd "$HOME/.local/lib/frostlight/frostlight" | grep -E 'SDL3|avcodec|avutil'
```

Check that the viewer loads the intended libraries. Keep the bin directory
on PATH in new terminals. The installer runs locked release builds and
tests. Commands go in `~/.local/bin` and helpers in `~/.local/lib/frostlight`.
Menu entries and the systemd user unit go under `$XDG_DATA_HOME/applications`
and `$XDG_DATA_HOME/systemd/user`. Empty or relative XDG data and config
paths fall back to `~/.local/share` and `~/.config`.

Installation never starts or enables services. Without systemd, ordinary
connections use direct SSH. For connection reuse, `frostlight manager serve`
runs in the foreground with a private `XDG_RUNTIME_DIR`. The optional tray
needs PyGObject, Gio, a session bus and a compatible panel.

## Connect a Mac

Use macOS 15 or newer with a signed-in desktop. In **System Settings →
General → Sharing**, enable **Remote Login** for the signed-in account only.
This grants shell access to that account. Use a trusted LAN or private VPN.
Keep SSH off the public internet. Then run on Linux

```sh
frostlight setup sam@studio.local
```

Use the account and name of your Mac, or an SSH alias. A custom port or key
belongs in `~/.ssh/config`. The command goes step by step and skips what is
done already, so you can stop it at any time and run it again.

1. It waits until the Mac answers and says what is in the way.
2. At the first connection it has you compare the Mac's fingerprint. Stop on a
   mismatch. It never accepts a changed key.
3. If the Mac doesn't know this computer yet, it uses your SSH key or creates
   one, and hands the public half to the Mac with `ssh-copy-id`.
4. It sends the source of the installed version to the Mac and builds the app
   there, in `~/Library/Caches/frostlight`. This needs Xcode Command Line Tools
   (`xcode-select --install`), Rust and Opus. If the last two are missing, it
   offers to install them with Homebrew. If one of your other Macs with the
   same processor has everything, that one builds the app.
5. It replaces `~/Applications/frostlight.app`, or leaves the old one untouched
   if the new one doesn't work.
6. It opens setup on the Mac and waits until you have allowed **Screen & System
   Audio Recording** and **Accessibility** there. Leave out the second one if
   you only want to watch, and stop the command with Ctrl+C.
7. It saves the Mac for the launcher.

A log is in `~/.cache/frostlight/setup.log`. Both computers share the Mac's
screen, input focus and clipboard. For first use, take a test document without
sensitive content and leave the Mac unlocked.

### Update

```sh
frostlight update
```

This gets the newest source if `install-linux` ran in a Git checkout with an
upstream branch and without changes of your own that are in the way. It installs
it on this computer, then on every saved Mac. `frostlight update --machine
studio` takes only that Mac along. Open mirrors reconnect by themselves.

A mirror notifies you when the Mac's version is older or newer, once per
version. The launcher shows **Update…** until both match. Until then,
Frostlight uses what both versions know.

### Who signs the app

macOS ties permissions to the app's signature. An installed app keeps its
signer: your Apple Development identity if it had one, else a key made for this
purpose on the Mac. It is in `~/Library/Application Support/Frostlight`, can
sign code only, and no other Mac trusts it. With either one, permissions
survive updates. The first update of an app that was signed ad hoc has to ask
for them once more. If an identity needs the login keychain, macOS refuses to
use it over SSH while that keychain is locked. Then run `./build.sh` on the Mac.

## When a Mac can't be reached

A mirror opens its window after half a second even if the Mac hasn't
answered yet. If something is wrong, the window names it. The launcher and
the tray use the same words.

| It says | What helps |
| --- | --- |
| This computer is offline | A network connection |
| Can’t find studio | Check the name. A `.local` name needs multicast DNS and the same network |
| studio doesn’t answer | Wake the Mac, check the network or VPN |
| studio refuses connections | Turn on **Remote Login** on the Mac |
| studio doesn’t accept this computer’s key | **Set up…** runs `frostlight setup studio` |
| studio hasn’t been confirmed yet | **Set up…** has you compare the fingerprint |
| studio has a different key than before | Expected after reinstalling macOS. Verify the new fingerprint on the Mac first |
| Frostlight isn’t installed on studio | **Install…** does that |
| Frostlight on studio doesn’t match this version | **Update…** runs `frostlight update` |
| Frostlight can’t see the screen of studio | Allow **Screen & System Audio Recording** on the Mac. **Set up…** opens the right window there |
| studio is locked | Unlock it there, or [from here](#remote-unlock-optional) |
| The display of studio is asleep | Wake the Mac |
| This window is gone | **Open again** opens the app's window anew |

A lost connection only freezes the picture for the first moments. After that,
the last picture stays, dimmed, until the Mac is back. No click or key reaches
the Mac while a message is up. The buttons open a terminal with
`xdg-terminal-exec`. Without it, the message shows the command.

## Remote unlock (optional)

Frostlight includes a clean-room remote unlock helper (`frostlight unlock`)
that authenticates to macOS's built-in **Screen Sharing** service over an SSH
tunnel (`-W 127.0.0.1:5900`), creates a HiDPI virtual display sized to your
Linux monitor, unlocks your Mac login session, and keeps the encrypted Screen
Sharing control channel open while unlocked.

Because macOS accepts pointer events from Apple Screen Sharing on system
security prompts, Desktop mode automatically forwards clicks and drags through
that channel (`$XDG_RUNTIME_DIR/frostlight/unlock-<machine-id>.sock`) whenever
`frostlight unlock` is running—allowing you to approve or dismiss macOS TCC and
Gatekeeper dialogs remotely.

All it takes is **Screen Sharing** on the Mac. `frostlight setup` asks about it
at the end and opens the right settings there. To do it later, run `frostlight
setup` again or open **System Settings → General → Sharing**. Allow it for your
account only.

After that, opening an app or the desktop of a locked Mac asks for your
password there and continues once it is unlocked. If the Mac locks while a
mirror is open, its message has an **Unlock** button. While Screen Sharing is
off, the message says so, and nothing asks for a password.

The prompt needs `systemd --user` and GTK 3 for Python: `python3-gi` and
`gir1.2-gtk-3.0` on Debian and Ubuntu, `python3-gobject` and `gtk3` on Fedora,
`python-gobject` and `gtk3` on Arch.

- `frostlight unlock status` tells whether the Mac is locked.
- `frostlight unlock stop` locks it and removes the virtual display.
- `FROSTLIGHT_UNLOCK_SIZE=WxH` overrides the size of that display, and
  `FROSTLIGHT_UNLOCK_INPUT=0` stops clicks from going through Screen Sharing.
- `unlock_command` in the machine's `settings` in
  `~/.config/frostlight/machines.json` replaces the prompt with a command of
  your own, such as `["unlock-studio", "--wait"]`. Frostlight connects again
  when it ends with success. An empty list, `[]`, turns unlocking off.

## Links in your Linux browser (optional)

A link that you click in a mirrored app would open in a browser on the Mac, out
of sight. `frostlight setup` asks whether to open it in the browser of this
computer instead.

For that, **Frostlight Links**, a small app inside frostlight.app, becomes the
Mac's default browser. macOS asks about that on its own screen, once. A link
comes to Linux if the app it was opened in is mirrored and you just used it
from there. All others go on to the browser that was the default before, such
as links that you click at the Mac or in desktop mode.

Pages of the Mac itself (`localhost`) stay there. So do sign-ins that return to
an app on the Mac, if their address says so. For any other page that needs the
Mac, choose **Open on the Mac instead** at the top of the mirror.

To undo this, choose another default browser on the Mac under **System Settings
→ Desktop & Dock**.

## Mac notifications on Linux

While this computer is connected to a Mac, what pops up there pops up here, too:
a new mail, a message, a finished download. A click opens the app here, or
brings its window to the front. If the Mac still shows the notification, that
very message opens in it. macOS hides most of them after a few seconds.

Only apps that you opened or pinned here count. **Settings → Mac notifications**
in the launcher changes that to all apps, or turns them off for this Mac.

Frostlight connects to a Mac when you first use it. For notifications from the
start, choose **Start at login** in the [tray](tray.md) or run `frostlight
manager autostart on`. That connects your default Mac whenever you log in.

macOS has no official way to read notifications. Frostlight gets them off the
screen with its Accessibility permission, so an update of macOS can break this.
Also, what the Mac doesn't show can't come here:

- Its display must be awake and unlocked.
- **Do Not Disturb** and every other Focus hold notifications back.
- macOS may hold them back while its screen is shared, and a mirror can count
  as that. To get them anyway, turn on **System Settings → Notifications → Allow
  notifications when mirroring or sharing the display** on the Mac.
- The app needs a style other than **None** in the same place.

On Linux, they need the same Python packages as the [tray](tray.md) and a
desktop that shows notifications.

## Upgrade, roll back or uninstall

`frostlight update` upgrades [both ends](#update). To roll back, check out the
previous source and run `./install-linux`, then `frostlight update --macs`.
Settings stay as they are. Back up the Frostlight config and data directories
first if they matter to you. By hand, use the same install commands as for the
first time, and `frostlight manager stop` after streams have ended.

- On Linux run `./install-linux --uninstall` from source or the extracted
  package with the same HOME and XDG paths. The installer checks its
  `~/.local/lib/frostlight/.install.json` receipt. It skips changed files,
  leaves settings, icons, pins, SSH keys and aliases in SSH config intact,
  and never recursively removes user directories. Unpin apps before removal
  if desired. If an upgrade reports a collision, inspect and move your edited
  file to a safe backup, then retry.
- On the Mac close setup, disconnect clients and let any idle host exit.
  Move only the installed `~/Applications/frostlight.app` to Trash. Review
  privacy grants and Remote Login manually. Keep any access still needed for
  other work.

## Do it by hand

Everything `frostlight setup` does also works step by step. Use matching,
trusted source on both computers.

### Build the Mac app

Use macOS 15 or newer with a signed-in desktop, Xcode Command Line Tools,
Rust and Cargo 1.99+, Python 3 and Opus. From the source root on the Mac, run

```sh
brew install opus
./build.sh
open -n "$HOME/Applications/frostlight.app"
```

For a custom static Opus build, set `OPUS_PREFIX` to its prefix containing
`include/opus` and `lib/libopus.a`. The script tests and verifies the bundle,
[signs it](#who-signs-the-app) and replaces the installed app. Set
`FROSTLIGHT_SIGN` to a signing identity to use that one, or to `-` for ad hoc
signing, which loses the permissions at every upgrade.

1. Allow **Screen & System Audio Recording** for Frostlight. For keyboard
   and pointer control also allow **Accessibility**. Reopen the app after
   changing permissions.
2. In **System Settings → General → Sharing**, enable **Remote Login**
   for the signed-in account only. This grants shell access to that account.
   Use a trusted LAN or private VPN. Keep SSH off the public internet.
3. Note the displayed account and hostname. In Terminal on the Mac, run
   `./scripts/dev/connect fingerprint` from the source root, or
   `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub`. Save the displayed
   ED25519 fingerprint for the first SSH connection.
4. Close setup and keep the Mac awake and signed in. For first use, leave it
   unlocked. Both computers share the Mac's screen, input focus and clipboard.
   Use a test document without sensitive content.

### Verify SSH and open an app

With a working, verified SSH alias, skip key creation and use that alias
in place of `studio`. Otherwise, create a dedicated key on Linux only if the
file names are free. Choose a passphrase and keep the private key on Linux.

```sh
mkdir -p -m 700 ~/.ssh
ssh-keygen -t ed25519 -f ~/.ssh/frostlight_ed25519
```

Add a new alias in `~/.ssh/config`. Replace the example host and account
with the Mac's values. A `.local` name needs multicast DNS. Use a reachable
LAN or VPN address if needed. A custom `Port` belongs in this block too.

```sshconfig
Host studio
    HostName studio.local
    User sam
    IdentityFile ~/.ssh/frostlight_ed25519
    IdentitiesOnly yes
```

Install only the public key. At the first SSH prompt, compare the **entire**
ED25519 fingerprint with the one displayed locally on the Mac. Stop on a
mismatch, a changed key, or a different key type. Check the address and the
Mac before proceeding. Never turn off verification.

```sh
ssh-copy-id -o HostKeyAlgorithms=ssh-ed25519 -i ~/.ssh/frostlight_ed25519.pub studio
ssh-add ~/.ssh/frostlight_ed25519
```

Load the key in the agent available to your graphical session. Now run

```sh
frostlight doctor studio
```

The diagnostic accepts an SSH alias, hostname or `user@host`. First it runs
the local viewer's [H.264 self-test](decoder.md). If that succeeds it opens
a fresh, strict, noninteractive SSH connection and requests only host status.
This can start the Mac's background query host. It saves no machine, issues
no input and changes no keys. Exit 0 means capture is permitted, including
view-only access. Exit 1 means a local, connection or capture check failed. Exit 2
means invalid arguments. A successful check doesn't test streaming or Vulkan.

- For a name or network failure, check the VPN, address, Remote Login and
  whether the Mac is awake. For authentication errors, check the user, key
  and `ssh-add -l` in the desktop session.
- For a missing host, install the Mac app in the SSH account's
  `~/Applications`. For permission errors, reopen setup on the Mac.
- To isolate an SSH issue, run
  `ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes studio true`.

Run `frostlight launcher` and enter the same destination. In **Apps**, select
**TextEdit** and press Enter. **Ctrl+P** pins or unpins an app in the Linux
app menu.

The default `FROSTLIGHT_LAUNCHER=auto` can fall back to the SDL picker if
the palette fails at startup. Use `gpui` to require the palette. To use SDL
directly, open TextEdit on the Mac first, then save the destination once
if necessary and choose the window.

```sh
frostlight launcher --add-machine studio
FROSTLIGHT_LAUNCHER=sdl frostlight --machine studio launcher
```

**Ctrl+Shift+Esc** disconnects and leaves the Mac app open.

## Build and check local packages

Run from a reviewed source export. From a development checkout,
`scripts/alpha-source export NEW_DIRECTORY` creates a new directory outside
the checkout. Transfer it privately to the build machines. Check version
and lockfiles before building. Keep each release in a fresh output directory.

### Linux

```sh
tests/doctor
tests/install-linux
./install-linux --package "$PWD/dist"
cd dist
sha256sum -c ./*.tar.gz.sha256
tar -xzf ./*.tar.gz
cd frostlight-*-linux-*/
./install-linux
```

The package command builds and tests the release without installing
it. It produces `frostlight-VERSION-linux-ARCH.tar.gz` and a SHA-256 sidecar.
The archive uses fixed metadata and an explicit file list. It contains the
installer, viewer, launcher, scripts, desktop and service templates, this
guide, the decoder guide, license, notices and internal checksums. It excludes
credentials and machine settings.

To reuse a trusted local build, copy the archive and checksum to an empty
directory, check against the original build machine and follow the commands
from `sha256sum` onward. Use the same architecture and compatible distribution
and shared libraries. The installed commands need Bash, Python, coreutils,
OpenSSH and runtime libraries. The installer checks hashes, architecture,
the launcher binary and the viewer self-test before copying files.
It also validates desktop entries when desktop-file-utils is available.
A local package uses the target machine's libraries. It doesn't bundle SDL
or FFmpeg. Build from source when the runtime libraries differ. Remove
private runtime paths from build flags before packaging. The builder
rejects embedded paths to your home, source tree or Cargo registry.

For developers, `./scripts/dev/deploy SSH_DESTINATION` stages the reviewed
source export on a trusted Linux machine and installs there, caching builds
under `$XDG_CACHE_HOME/frostlight/deploy` (default `~/.cache/frostlight/deploy`).

### macOS

```sh
./packaging/macos "$PWD/dist"
cd dist
shasum -a 256 -c ./*.zip.sha256
ditto -x -k ./*.zip check
codesign --verify --deep --strict check/frostlight.app
plutil -p check/frostlight.app/Contents/Info.plist
```

This creates `frostlight-VERSION-macos-ARCH-adhoc.zip` and its checksum.
The builder uses a temporary target and app directory, signs ad hoc, checks
for non-system dynamic dependencies and verifies the extracted bundle. It
never installs to Applications, starts the host, selects a personal signing
identity or submits anything. The default minimum OS matches the builder's
major and minor version. For an older deployment target, build all native
dependencies including static Opus for that target, set
`MACOSX_DEPLOYMENT_TARGET` and test on that OS. Do not distribute the ad hoc
ZIP or bypass Gatekeeper. For normal use build from source on the target Mac.

### Developer ID release checklist

Only an authorized maintainer should proceed after reviewing redistribution
rights, notices, matching source availability, supported OS versions and
clean-machine tests. Bump the release version and Mac bundle build number.
Use a **Developer ID Application** identity from
`security find-identity -v -p codesigning` and a separately provisioned
`notarytool` Keychain profile. Set `DEVELOPER_ID` to the selected certificate
hash and `NOTARY_PROFILE` to that profile's name. Keep credentials out of the
repository and shell history. From the verified extraction above, run

```sh
app=check/frostlight.app
codesign --force --sign "${DEVELOPER_ID:?}" --options runtime --timestamp "$app"
codesign --verify --deep --strict --verbose=2 "$app"
codesign -dv --verbose=4 "$app"
ditto -c -k --keepParent "$app" submission.zip
xcrun notarytool submit submission.zip --keychain-profile "${NOTARY_PROFILE:?}" --wait
```

Check the authority, team, timestamp and runtime flag before submission.
The last command uploads to Apple. Require **Accepted**. Otherwise inspect
`xcrun notarytool log "$SUBMISSION_ID" --keychain-profile "$NOTARY_PROFILE"`
with the returned ID and resolve the findings. Staple the accepted app,
then recreate the ZIP and checksums because stapling changes the bundle.

```sh
xcrun stapler staple "$app"
xcrun stapler validate "$app"
codesign --verify --deep --strict "$app"
spctl --assess --type execute --verbose=4 "$app"
release=${app##*/}
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
arch=$(lipo -archs "$app/Contents/MacOS/frostlight")
zip="frostlight-$version-macos-$arch.zip"
ditto -c -k --keepParent "$app" "$zip"
shasum -a 256 "$zip" > "$zip.sha256"
shasum -a 256 -c "$zip.sha256"
ditto -x -k "$zip" final
xcrun stapler validate "final/$release"
spctl --assess --type execute --verbose=4 "final/$release"
```

Test a quarantined copy on a clean Mac of each supported version. Check the
expected signing team independently and verify first launch, permissions,
SSH and an actual stream. Keep the exact reviewed source with the artifacts.
See Apple's [notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)
and [signing requirements](https://developer.apple.com/documentation/security/resolving-common-notarization-issues).
