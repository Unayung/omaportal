# Install Omaportal

Begin with the computer that you sit at. From there, `omaportal setup` connects the
others and installs the same version on them. Nothing has to be compiled for that.

## This computer

```sh
curl -fsSL https://github.com/Unayung/omaportal/releases/latest/download/install.sh | sh
```

This downloads the latest release for your system, compares its checksum and installs
it for you only, without root. If libraries are missing, it names the command that gets
them, and does nothing else. [Windows](windows.md#install) has one of its own.

### On Linux

Use a Wayland desktop on an x86-64 or ARM computer with Debian 13, Ubuntu 26.04,
Fedora 44, Arch Linux or something newer. To
[share its windows](linux-computers.md), it has to run Hyprland, as Omarchy does.

Commands go in `~/.local/bin` and everything they need in
`~/.local/lib/omaportal`. Keep the first one on your PATH. Menu entries and the
systemd user unit go under `$XDG_DATA_HOME/applications` and
`$XDG_DATA_HOME/systemd/user`. Empty or relative XDG data and config paths fall
back to `~/.local/share` and `~/.config`. Installing never starts or enables a
service.

Without the script, download the `omaportal-VERSION-linux-ARCH.tar.gz` for your
computer from the same place and compare it with `SHA256SUMS` there. Then extract it
and run `./install-linux` in it.

### On a Mac

Use macOS 15 or newer and Apple silicon. For a Mac with an Intel processor, [build the
app](#build-the-mac-app). It goes to `~/Applications`. Apple has
[checked it](#who-signs-the-app), so it opens without a warning.

Without the script, download `omaportal-VERSION-macos-arm64.tar.gz` from the same place,
open it and move **Omaportal** into the Applications folder of your home. Other computers
don't find it anywhere else. macOS asks once whether to open something from the internet.

The app is also the command. Where this guide says `omaportal`, use
`~/Applications/Omaportal.app/Contents/MacOS/omaportal`, or make a short name for it:

```sh
echo 'alias omaportal=~/Applications/Omaportal.app/Contents/MacOS/omaportal' >> ~/.zshrc
```

### As a package of Arch Linux

Each release has a recipe for the same files under `/usr`:

```sh
mkdir omaportal-bin && cd omaportal-bin
curl -fsSLO https://github.com/Unayung/omaportal/releases/latest/download/PKGBUILD
makepkg --syncdeps --install
```

[Uninstall](#upgrade-roll-back-or-uninstall) the one in your home first if you
had it. Your settings, computers and pinned apps stay.

### What else is useful

| For | Debian and Ubuntu | Fedora | Arch Linux |
| --- | --- | --- | --- |
| Copy and paste | `wl-clipboard` | `wl-clipboard` | `wl-clipboard` |
| [Tray](tray.md) and [Mac notifications](#mac-notifications-on-linux) | `python3-gi` | `python3-gobject` | `python-gobject` |
| A word when files have arrived | `libnotify-bin` | `libnotify` | `libnotify` |
| The launcher | `mesa-vulkan-drivers` | `mesa-vulkan-drivers` | `vulkan-driver` |
| Sound of what this computer [shares](linux-computers.md) | `pulseaudio-utils` | `pulseaudio-utils` | `libpulse` |

Omarchy has all of that already. Without Vulkan, the launcher uses OpenGL. If
that is too old, a simpler window picker takes its place. Video decoding uses
your graphics chip if its VAAPI driver is there, else your
[processor](decoder.md).

### From source

Everything can be built on the computer that uses it, for example to change it.
This takes Rust with Cargo 1.100 or newer ([rustup](https://rustup.rs/) if the
distribution has an older one), a C and C++ compiler and the libraries’ headers.

**Debian 13 and Ubuntu 26.04**

```sh
sudo apt install build-essential cmake nasm pkg-config python3 openssh-client \
    desktop-file-utils libsdl3-dev libcairo2-dev libavcodec-dev libavutil-dev \
    libfontconfig-dev libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev
```

**Fedora 44**

```sh
sudo dnf install gcc gcc-c++ make cmake nasm pkgconf-pkg-config python3 openssh-clients \
    desktop-file-utils SDL3-devel cairo-devel libavcodec-free-devel libavutil-free-devel \
    fontconfig-devel freetype-devel libxkbcommon-devel libxkbcommon-x11-devel
```

Fedora's FFmpeg lacks a [decoder](decoder.md) that Omaportal needs. [RPM
Fusion](https://rpmfusion.org) has it:

```sh
sudo dnf install \
    https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-$(rpm -E %fedora).noarch.rpm
sudo dnf install libavcodec-freeworld
```

**Arch Linux**

```sh
sudo pacman -S --needed base-devel cmake nasm python openssh desktop-file-utils \
    sdl3 cairo ffmpeg fontconfig freetype2 libxkbcommon libxkbcommon-x11
```

Then

```sh
git clone --single-branch https://github.com/Unayung/omaportal && cd omaportal
./install-linux
```

This builds and tests the release and installs it like a package. On a Mac, that is
[`./build.sh`](#build-the-mac-app). Other computers with the same system and processor
get what you have built. The rest get the source and [build it
themselves](#what-the-other-one-gets).

## Connect another computer

The other one has to let you in with SSH. That gives you a shell there, so use a trusted
network or a private VPN, and keep SSH off the public internet.

- **On a Mac**, open **System Settings → General → Sharing** and turn on **Remote
  Login**, for your account only. It takes macOS 15 or newer.
- **On Omarchy**, press Super+Space and choose **Setup → Security → SSHD**. It asks for
  the key of this computer, which step 3 below shows you.
- **On another Linux**, turn on its SSH server, for example with `sudo systemctl enable
  --now sshd`. On Debian and Ubuntu, that is `ssh` and comes with `openssh-server`.
- **On Windows 11**, install Omaportal there first and [let it do
  that](windows.md#open-its-windows-elsewhere).

If Omaportal is on the other one already, [it can do that
itself](#share-this-computer). Then run here

```sh
omaportal setup sam@studio.local
```

Use the account and name of the other computer, or an SSH alias. A custom port or key
belongs in `~/.ssh/config`. The command goes step by step and skips what is done
already, so you can stop it at any time and run it again.

1. It waits until the other computer answers and says what is in the way.
2. At the first connection it has you compare its fingerprint. Stop on a mismatch. It
   never accepts a changed key.
3. If the other computer doesn't know this one yet, it uses your SSH key or creates
   one, and hands the public half over after you typed your password for that computer.
   If it takes no passwords, as with Omarchy, it shows the key for you to add there. A
   key with a passphrase needs an SSH agent that keeps it unlocked.
4. It [installs the same version](#what-the-other-one-gets) there. If the new one
   doesn't work, the old one stays untouched.
5. On a Mac, it opens a window and waits until you have allowed **Screen & System Audio
   Recording** and **Accessibility** there. Leave out the second one if you only want to
   watch, and stop the command with Ctrl+C.
6. It saves the computer for the launcher.

If a Mac's firewall is on, macOS asks whether omaportal may accept incoming
connections as soon as a mirror opens. Allow that. Mirrors use SSH alone where
UDP doesn't get through, which works but is less smooth. After two attempts in
a row, Omaportal tries UDP once an hour at most. `omaportal doctor studio`
tells you if it gave up, and has it try again at once. A computer with Linux or Windows
needs no opening in its firewall except for SSH.

A log is in `~/.cache/omaportal/setup.log`, or in `~/Library/Caches/omaportal` on a Mac.
Both computers share the screen, input focus and clipboard of the other one. For first
use, take a test document without sensitive content and leave it unlocked.

### The computers that are saved

**Computers** in the launcher shows them. In a terminal:

```sh
omaportal machines
omaportal machines default studio
omaportal machines remove studio
```

The first one lists them and says which are connected, without connecting to any. The
default is the one that a command uses if you name none. Removing one forgets its
settings and pinned apps here and changes nothing over there. `omaportal --version`
says which version this computer has.

### What the other one gets

| From | To a Mac | To a computer with Linux | To one with Windows |
| --- | --- | --- | --- |
| A release for Linux | The app in it, for Apple silicon | The same programs if it has the same processor, else those of the same release | The programs of the same release |
| A release for the Mac | The same app | The programs of the same release | The programs of the same release |
| A release for Windows | The app of the same release, for Apple silicon | The programs of the same release | The programs of the same release |
| What you built yourself | The same app from a Mac with the same processor, else it builds the app | The same programs from a computer with the same processor, else it builds them | Nothing. [Install it there](windows.md#build-it-yourself) by hand |

A Mac installs an app that is ready, and [signs it](#who-signs-the-app) if nobody has. To
build one, it gets the source in `~/Library/Caches/omaportal`. That takes Xcode Command
Line Tools (`xcode-select --install`), Rust and Opus. If the last two are missing, it
offers to install them with Homebrew. If one of your other Macs with the same processor
has everything, that one builds the app.

A computer with Linux gets everything in `~/.local/lib/omaportal`, as if you had
installed it there. If its system is too old for the programs, or has another processor
and there is no release for it, it builds them in `~/.cache/omaportal`, which takes some
minutes the first time. If it lacks something, `omaportal setup` shows the command
that gets it and offers to run it there. Rust has to be recent enough, for example
with [rustup](https://rustup.rs/).

### Share this computer

If Omaportal is already installed on the computer that you want to use from elsewhere,
start there. **Share this computer** in its launcher, or

```sh
omaportal share
```

gets it ready. On a Mac, that opens the window with the permissions. On Omarchy and on
[Windows](windows.md#open-its-windows-elsewhere), it turns on SSH if that is still off, and
then says what to type on the other computers, along with the fingerprint that they ask
about.

## Use other computers from a Mac

Open **Omaportal** in `~/Applications`. It asks for a computer that this Mac can reach
with SSH and then shows its apps and windows, just like [on
Linux](../crates/omaportal-launcher/LINUX.md). If something is missing there, **Set
up…** runs `omaportal setup` in Terminal.

- Each window belongs to a small app with the name and icon of the original. So
  it is in the Dock and in Cmd+Tab under its own name. **Cmd+P** in the launcher
  puts it into `~/Applications`, where Spotlight finds it, and **Cmd+P** again
  removes it.
- All shortcuts go to the other computer while its window is in front, except
  for the few that macOS keeps to itself, such as **Cmd+Tab**.
- The icon in the menu bar shows which computers are connected. **Start at
  Login** in its menu connects the default one as soon as you log in.
- macOS asks once whether Omaportal may find devices on your local network. It
  can't reach computers there without that.

## Update

```sh
omaportal update
```

This gets the latest release and installs it on this computer, then on all others that
you have saved. `omaportal update --machine studio` takes only that one along. A
computer with a newer version keeps it. Open mirrors reconnect by themselves. If a
package manager installed Omaportal on a computer, it stays in charge there.

On a Mac, 0.4.0 and 0.4.1 say that they were built locally and don't find newer
versions. Run the line that installs Omaportal once more there.

If you built it in a Git checkout on Linux, the newest source comes from there instead.
That needs an upstream branch, and no changes of your own that are in the way. On a Mac,
run `./build.sh` in the checkout again.

A mirror notifies you when the version of the other computer is older or newer, once per
version. The launcher shows **Update…** until both match. Until then,
Omaportal uses what both versions know.

### Who signs the app

macOS ties permissions to the app's signature. A release has the signature of its
developer, and Apple has checked it. This signature is the same on every Mac, so
permissions survive updates.

An app that you build gets its signature on your Mac, from your Apple Development
identity if you have one, else from a key made for this purpose. It is in
`~/Library/Application Support/Omaportal`, can sign code only, and no other Mac
trusts it. With either one, permissions survive updates, too. The first update of
an app that was signed ad hoc has to ask for them once more. If an identity needs
the login keychain, macOS refuses to use it over SSH while that keychain is
locked. Then choose between the Mac’s own key and running `./build.sh` on the Mac.

An installed app keeps its signer, even if a release replaces what you built. With
`OMAPORTAL_NEW_SIGNER=1` in front of the last `sh` of the installer, it gets the
signature of the release. macOS then asks for the permissions again.

## When a computer can't be reached

A mirror opens its window after half a second even if the other computer hasn't
answered yet. If something is wrong, the window names it. The launcher and
the tray use the same words.

| It says | What helps |
| --- | --- |
| This computer has no SSH client | Install `openssh-client` on Debian and Ubuntu, `openssh-clients` on Fedora or `openssh` on Arch Linux. On Windows, add the **OpenSSH Client** under Optional features |
| This computer’s SSH settings don’t work | The message names the file and line, mostly of `~/.ssh/config` |
| This computer is offline | A network connection |
| Can’t find studio | Check the name. A `.local` name needs multicast DNS and the same network |
| studio doesn’t answer | Wake it, check the network or VPN. A firewall that lets nobody in looks the same |
| No picture from studio | It answers, but its system has shown nothing for twelve seconds. Wake its screen. The mirror keeps trying |
| studio refuses connections | [Turn on SSH](#connect-another-computer) there |
| studio doesn’t accept this computer’s key | **Set up…** runs `omaportal setup studio` |
| studio hasn’t been confirmed yet | **Set up…** has you compare the fingerprint |
| studio has a different key than before | Expected after its system was installed again. Verify the new fingerprint there first |
| Omaportal isn’t installed on studio | **Install…** does that |
| Omaportal on studio doesn’t match this version | **Update…** runs `omaportal update` |
| Omaportal can’t see the screen of studio | Allow **Screen & System Audio Recording** on the Mac. **Set up…** opens the right window there |
| studio is locked | Unlock it there, or [from here](#remote-unlock-optional) |
| The display of studio is asleep | Wake the Mac |
| Nobody is logged in to studio | Log in there. Linux and Windows have no desktop to show before that |
| This window is gone | **Open again** opens the app's window anew |

A lost connection only freezes the picture for the first moments. After that,
the last picture stays, dimmed, until the other computer is back. No click or key
reaches it while a message is up. The buttons open a terminal, on Linux with
`xdg-terminal-exec`. Without it, the message shows the command.

## Remote unlock (optional)

Omaportal includes a clean-room remote unlock helper (`omaportal unlock`)
that authenticates to macOS's built-in **Screen Sharing** service over an SSH
tunnel (`-W 127.0.0.1:5900`), creates a HiDPI virtual display sized to your
Linux monitor, unlocks your Mac login session, and keeps the encrypted Screen
Sharing control channel open while unlocked.

Because macOS accepts pointer events from Apple Screen Sharing on system
security prompts, Desktop mode automatically forwards clicks and drags through
that channel (`$XDG_RUNTIME_DIR/omaportal/unlock-<machine-id>.sock`) whenever
`omaportal unlock` is running—allowing you to approve or dismiss macOS TCC and
Gatekeeper dialogs remotely.

All it takes is **Screen Sharing** on the Mac. `omaportal setup` asks about it
at the end and opens the right settings there. To do it later, run `omaportal
setup` again or open **System Settings → General → Sharing**. Allow it for your
account only.

After that, opening an app or the desktop of a locked Mac asks for your
password there and continues once it is unlocked. If the Mac locks while a
mirror is open, its message has an **Unlock** button. While Screen Sharing is
off, the message says so, and nothing asks for a password.

Unlocking needs `systemd --user`.

- `omaportal unlock status` tells whether the Mac is locked.
- `omaportal unlock stop` locks it and removes the virtual display.
- `OMAPORTAL_UNLOCK_SIZE=WxH` overrides the size of that display, and
  `OMAPORTAL_UNLOCK_INPUT=0` stops clicks from going through Screen Sharing.
- `unlock_command` in the machine's `settings` in
  `~/.config/omaportal/machines.json` replaces the prompt with a command of
  your own, such as `["unlock-studio", "--wait"]`. Omaportal connects again
  when it ends with success. An empty list, `[]`, turns unlocking off.

## Links in your Linux browser (optional)

A link that you click in a mirrored app would open in a browser on the Mac, out
of sight. `omaportal setup` asks whether to open it in the browser of this
computer instead.

For that, **Omaportal Links**, a small app inside Omaportal.app, becomes the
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

Only apps that you opened or pinned here count. **Settings → Notifications**
in the launcher changes that to all apps, or turns them off for this Mac.

Omaportal connects to a Mac when you first use it. For notifications from the
start, choose **Start at login** in the [tray](tray.md) or run `omaportal
manager autostart on`. That connects your default Mac whenever you log in.

macOS has no official way to read notifications. Omaportal gets them off the
screen with its Accessibility permission, so an update of macOS can break this.
Also, what the Mac doesn't show can't come here:

- Its display must be awake and unlocked.
- **Do Not Disturb** and every other Focus hold notifications back.
- macOS may hold them back while its screen is shared, and a mirror can count
  as that. To get them anyway, turn on **System Settings → Notifications → Allow
  notifications when mirroring or sharing the display** on the Mac.
- The app needs a style other than **None** in the same place.

After you allowed Accessibility on the Mac, it can take half a minute until the
first one arrives. On Linux, they need the same Python packages as the
[tray](tray.md) and a desktop that shows notifications.

## Upgrade, roll back or uninstall

`omaportal update` upgrades [both ends](#update). To roll back, install an
older package or source the same way as the first time. `omaportal update
--others` then takes the others back, too. Settings stay as they are. Back up the
Omaportal config and data directories first if they matter to you. Versions before 0.5
can't read a list of computers with [an iPhone](iphone.md) in it, so remove the phone
first.

Version 0.2 knows neither that command nor all files of a newer version. To go
back to it, uninstall the newer one, install 0.2 and [build its
app](#build-the-mac-app) on the Mac.

- On Linux run `~/.local/lib/omaportal/install-linux --uninstall` with the
  same HOME and XDG paths, or `sudo pacman -R omaportal-bin` for the Arch
  package. For version 0.2, run `./install-linux --uninstall` from its source or
  from a newer package. The installer checks its
  `~/.local/lib/omaportal/.install.json` receipt. It skips changed files,
  leaves settings, icons, pins, SSH keys and aliases in SSH config intact, and
  never recursively removes user directories. Unpin apps before removal if
  desired. If an upgrade names files that it won't replace, inspect them and
  move them to a safe place, then retry.
- On the Mac close setup, disconnect clients and let any idle host exit.
  Move only the installed `~/Applications/Omaportal.app` to Trash. Review
  privacy grants and Remote Login manually. Keep any access still needed for
  other work.
- On Windows, [its settings do that](windows.md#update-or-remove-it).

## Coming from Frostlight

Omaportal began as [Frostlight](https://github.com/bgub/frostlight) and has
other names for everything, so both can be there at the same time. At its first
start, it takes over the Macs that Frostlight has saved, with their settings.

Install Omaportal and run `omaportal setup` for each of them. macOS asks for the
permissions once more, because to it, this is another app. Then remove
Frostlight:

- On Linux, run `~/.local/lib/frostlight/install-linux --uninstall`, or
  `sudo pacman -R frostlight-bin` for the Arch package. Apps that you pinned
  with it need a new pin. The old ones are in `~/.local/share/applications` and
  begin with `beam-mac-` and `frostlight-`.
- If **Frostlight Links** is the Mac's default browser, choose another one in
  **System Settings → Desktop & Dock** first. Then move
  `~/Applications/frostlight.app` to the Trash and run
  `tccutil reset All com.bgub.beam` in Terminal, which removes it from the
  privacy settings.

## Do it by hand

Everything `omaportal setup` does for a Mac also works step by step. Use matching,
trusted source on both computers.

### Build the Mac app

Use macOS 15 or newer with a signed-in desktop, Xcode Command Line Tools,
Rust and Cargo 1.100+, Python 3 and Opus. From the source root on the Mac, run

```sh
brew install opus
./build.sh
open -n "$HOME/Applications/Omaportal.app" --args --share
```

For a custom static Opus build, set `OPUS_PREFIX` to its prefix containing
`include/opus` and `lib/libopus.a`. The script tests and verifies the bundle,
[signs it](#who-signs-the-app) and replaces the installed app. Set
`OMAPORTAL_SIGN` to a signing identity to use that one, or to `-` for ad hoc
signing, which loses the permissions at every upgrade.

1. Allow **Screen & System Audio Recording** for Omaportal. For keyboard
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
ssh-keygen -t ed25519 -f ~/.ssh/omaportal_ed25519
```

Add a new alias in `~/.ssh/config`. Replace the example host and account
with the Mac's values. A `.local` name needs multicast DNS. Use a reachable
LAN or VPN address if needed. A custom `Port` belongs in this block too.

```sshconfig
Host studio
    HostName studio.local
    User sam
    IdentityFile ~/.ssh/omaportal_ed25519
    IdentitiesOnly yes
```

Install only the public key. At the first SSH prompt, compare the **entire**
ED25519 fingerprint with the one displayed locally on the Mac. Stop on a
mismatch, a changed key, or a different key type. Check the address and the
Mac before proceeding. Never turn off verification.

```sh
ssh-copy-id -o HostKeyAlgorithms=ssh-ed25519 -i ~/.ssh/omaportal_ed25519.pub studio
ssh-add ~/.ssh/omaportal_ed25519
```

Load the key in the agent available to your graphical session. Now run

```sh
omaportal doctor studio
```

The diagnostic accepts an SSH alias, hostname or `user@host`, and also runs on
a Mac. First it runs the local viewer's [H.264 self-test](decoder.md). If that
succeeds it opens a fresh, strict, noninteractive SSH connection and requests
only host status. This can start the background query host over there. It saves
no machine, issues no input and changes no keys. Exit 0 means capture is
permitted, including view-only access. Exit 1 means a local, connection or
capture check failed. Exit 2 means invalid arguments. A successful check
doesn't test streaming or Vulkan.

- For a name or network failure, check the VPN, address, Remote Login and
  whether the Mac is awake. For authentication errors, check the user, key
  and `ssh-add -l` in the desktop session.
- For a missing host, install the Mac app in the SSH account's
  `~/Applications`. For permission errors, reopen setup on the Mac.
- To isolate an SSH issue, run
  `ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes studio true`.

Run `omaportal launcher` and enter the same destination. Then type
**TextEdit** and press Enter. **Ctrl+P** adds an app to your app menu or
removes it.

The default `OMAPORTAL_LAUNCHER=auto` can fall back to the SDL picker if
the launcher's own window can't start. In a terminal, it prints the reason.
Use `gpui` to do without the fallback. To use SDL directly, open TextEdit on the Mac first, then save the destination once
if necessary and choose the window.

```sh
omaportal launcher --add-machine studio
OMAPORTAL_LAUNCHER=sdl omaportal --machine studio launcher
```

**Ctrl+Shift+Esc** disconnects and leaves the Mac app open.

## Build packages

Run these from a reviewed source export. From a development checkout,
`scripts/alpha-source export NEW_DIRECTORY` creates a new directory outside the
checkout. Transfer it privately to the build machines. Check version and
lockfiles before building. Keep each release in a fresh output directory. The
Mac app comes first, because the Linux package takes it along.

### The Mac app

```sh
export MACOSX_DEPLOYMENT_TARGET=15.0
./packaging/macos "$PWD/dist"
```

This creates `omaportal-VERSION-macos-ARCH.tar.gz` for the Linux package and for Macs
that install or update it from a release, and the same app as `omaportal-VERSION-macos-ARCH-adhoc.zip` with a checksum. The
builder uses a temporary target and app directory, signs ad hoc, checks for
non-system dynamic dependencies and verifies the extracted bundle. It never
installs to Applications, starts the host, selects a personal signing identity
or submits anything. Without a deployment target, the minimum OS is the
builder's. For an older one, build all native dependencies including static Opus
for that target and test on that OS. A Mac that gets the app from `omaportal
setup` [signs it itself](#who-signs-the-app). Don't pass the ad hoc ZIP on or
bypass Gatekeeper. For others, [sign it as its developer](#developer-id-release-checklist)
before you go on with the Linux package.

### The Linux package

Copy the Mac's `.tar.gz` into the output directory, then

```sh
podman run --rm -v "$PWD:/src:ro" -v "$PWD/dist:/dist" \
    docker.io/library/rust:1.100.1-trixie /src/packaging/linux /dist
```

This builds and tests the release in a container with Debian 13, for the
processor of this computer. `omaportal-VERSION-linux-ARCH.tar.gz` then runs on
that system and newer ones. It has the installer, the programs, their scripts
and templates, this guide and the decoder guide, the apps for Macs that were in
the output directory if they were built from the same source, and

- its own [FFmpeg](decoder.md), only with the two decoders and under the LGPL,
  because distributions have different versions. Its source ends up in the
  output directory and belongs next to the package.
- the complete source of Omaportal, for Macs that build the app themselves and
  for everybody who asks for it.
- the licenses of everything in it.

SDL and the other libraries come from the distribution. The archive uses fixed
metadata and an explicit file list. It excludes credentials and machine
settings. The builder rejects embedded paths to your home, source tree or Cargo
registry. The installer checks hashes, architecture and libraries and runs the
viewer's self-test before it copies files. It also validates desktop entries
when desktop-file-utils is available.

`./install-linux --package OUTPUT_DIRECTORY` makes a smaller package without a
container. It uses the FFmpeg of the distribution that it was built on, and only
runs there. `tests/install-linux` checks the installer.

For developers, `./scripts/dev/deploy SSH_DESTINATION` stages the reviewed
source export on a trusted Linux machine and installs there, caching builds
under `$XDG_CACHE_HOME/omaportal/deploy` (default `~/.cache/omaportal/deploy`).

### The Windows packages

`packaging/windows OUTPUT_DIRECTORY` makes both [on Linux](windows.md#build-it-yourself).
Each has the programs, their installer, the licenses and the source. The programs use
nothing but what every Windows has.

### A release

`packaging/finish OUTPUT_DIRECTORY https://github.com/OWNER/omaportal/releases`
adds the checksums, the one-line installers and the recipe for Arch Linux. They
get packages from the address given there, and so does `omaportal update`. For that,
`OMAPORTAL_RELEASES` needs the same address while `packaging/macos`, `packaging/linux`
and `packaging/windows` run. A package without it is refused.

[A workflow](../.github/workflows/release.yml) does all of this but the packages for
Windows when a tag such as `v0.3.0` gets pushed, for x86-64 and ARM. It takes the address of its own
repository, so a fork only updates from itself. The result is a draft that
nobody else sees. Read [the licensing notes](licensing.md), try the draft out
and publish it by hand.

### Developer ID release checklist

Only an authorized maintainer should proceed after reviewing redistribution
rights, notices, matching source availability, supported OS versions and
clean-machine tests. It takes a **Developer ID Application** certificate and a login
for Apple's notary service in the keychain of the Mac. The second of these commands
asks for the login and saves it as NAME:

```sh
security find-identity -v -p codesigning
xcrun notarytool store-credentials NAME
```

Keep credentials out of the repository and shell history. Everybody who gets the app
can read the name on the certificate. After `packaging/macos` and before
`packaging/linux`, run this in Terminal on the Mac. Over SSH, macOS keeps the login
keychain locked.

```sh
NOTARY_PROFILE=NAME ./packaging/notarize "$PWD/dist"
```

It signs the app in the `.tar.gz` with the hardened runtime and a timestamp, uploads
it to Apple, waits for the answer and staples that to the app. Then it asks Gatekeeper
and puts the app back into the `.tar.gz`. If Apple refuses, it shows the findings.

Test a quarantined copy on a clean Mac of each supported version. Check the
expected signing team independently and verify first launch, permissions,
SSH and an actual stream. Keep the exact reviewed source with the artifacts.
See Apple's [notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)
and [signing requirements](https://developer.apple.com/documentation/security/resolving-common-notarization-issues).
