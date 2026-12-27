# Linux compatibility

This page is about Linux. [Windows](windows.md#tested-so-far) has one of its own.

Omaportal targets native Wayland. A working setup needs [another
computer](install.md#connect-another-computer) with the same version, a
trusted SSH destination, glibc 2.39 or newer and SDL 3.2 or newer with Wayland
support. [Packages](install.md#on-linux) bring the rest, and [builds from
source](install.md#from-source) need FFmpeg’s native `h264` decoder. Its `hevc`
decoder makes mirrors [smoother](decoder.md#which-format-a-mirror-uses). The
launcher uses Vulkan or, without it, OpenGL ES 3. The SDL picker can select an
open window with less.

**Fedora 44.** The package works as it is. For a build from source, the stock
`libavcodec-free` with OpenH264 alone failed Omaportal’s `--test`. It buffered
the first frame and lost BT.709 metadata. With `libavcodec-freeworld` [from RPM
Fusion](install.md#from-source), it passed. So did the [private FFmpeg
build](decoder.md#private-software-decoder-for-a-local-source-install),
without replacing system libraries.

**Headless rendering.** Keep Mesa’s software drivers installed even when
using Pixman. Removing Mesa DRI and LLVM broke rendering in the Debian
guest. Use `libgl1-mesa-dri` on Debian and Ubuntu or `mesa-dri-drivers` on
Fedora.

## Tested configurations

The ARM64 package was installed with the one-line installer in plain containers
of Debian 13, Ubuntu 26.04.1 and Fedora 44, and as an Arch package in a sandbox
on Omarchy. It passed `--test` in all of them. The x86-64 package comes from the same script
and runs on a PC with Omarchy.

In each rootless ARM64 container below the core release passed `--test`,
the Rust tests and synthetic manager checks. These covered missing services
and reconnecting under both headless compositors with fake SSH.

| ARM64 container | SDL | FFmpeg | Weston | Sway |
| --- | --- | --- | --- | --- |
| Debian 13 | 3.2.10 | 7.1.6 | 14 | 1.10.1 |
| Ubuntu 26.04.1 | 3.4.2 | 8.0.1 | 14 | 1.11 |
| Fedora 44 | 3.4.20 | 7.1.6, private build | 15 | 1.11 |

On **Omarchy ARM64**, private Sway and Hyprland sessions exercised GPUI with and
without Vulkan, SDL fallback, strict GPUI failure and the default `wayland-0` socket.
Viewer checks also covered Weston with Xwayland available.

On **Debian 13 x86-64 under full QEMU TCG emulation**, a cross-built core
viewer ran as an unprivileged user without systemd. It passed `--test`,
first presentation and reconnect under Weston/Pixman, and two checks for
absent services. The guest kernel was `6.12.122+deb13-cloud-amd64`.

[CI](../.github/workflows/ci.yml) targets x86-64 Debian and Ubuntu with Weston.
Ubuntu also runs Sway, mixed Wayland/Xwayland, launcher and installer checks.
Hosted CI, physical x86 hardware, GPU drivers, sleep and live Mac sessions
remain unverified in this pass. Musl distributions such as Alpine are
untested. X11-only desktops are outside the Wayland target.
See [how to reproduce the checks](../CONTRIBUTING.md#linux).

## What can vary

- **Launcher.** The default `auto` mode can fall back to SDL. Set
  `OMAPORTAL_LAUNCHER=sdl` for the window picker or `gpui` to do without
  a fallback. See [launcher controls](../crates/omaportal-launcher/LINUX.md).
- **Media.** Missing audio leaves video usable. Force software rendering with
  `SDL_RENDER_DRIVER=software` and [software decoding](decoder.md) with
  `OMAPORTAL_DECODER=software` to isolate driver issues.
- **Services.** Ordinary streams can use direct SSH without a systemd user
  manager. The [tray](tray.md) needs a session bus and compatible panel.
  Clipboard and file integrations require [additional tools](install.md).
- **Clipboard.** Pasting into a Mac app keeps the formatting of something
  copied on that Mac, and the Mac's right-click menu can paste from Linux, if
  the compositor has the `wlr-data-control` protocol. Hyprland, Sway and
  Plasma do. On GNOME use **Super+V** or **Ctrl+V**. Files always need the
  shortcut. When a mirror opens, what Linux has counts as the last copy, even if
  the Mac's is more recent. What the Mac had comes back once the mirror closes,
  unless an app has taken the offer from Linux. Copying from a Mac's menu needs
  a host with the `offer` ability.
- **Typing.** Input methods and layouts [depend on the compositor and the
  host](typing.md#limits).
- **Login.** Unlock the Mac locally or opt in to remote unlock via
  `omaportal unlock` (clean-room Apple Screen Sharing over SSH).

## Checks that need a real desktop

Use a supervised test Mac and disposable documents. Record the distribution,
architecture, compositor, GPU, driver, scale, SDL and FFmpeg versions.
Exclude credentials, titles, hosts and clipboard contents from reports.

1. Test GNOME, Plasma and a tiling compositor separately. Open an app and a
   desktop. Check focus, physical Ctrl versus Super, [shared](shortcuts.md)
   and captured shortcuts, key release on focus changes and both disconnect
   shortcuts.
2. Move between fractional and integer scales. Check pointer alignment at
   the edges, tiling, fullscreen, remote resize and view-only behavior.
3. Compare software and default rendering. Check audio, mute, clipboard
   permissions and file handoff. Repeat without optional services.
4. Suspend, switch networks and lock the Mac in separate trials. Check
   stale input, fresh frames and reconnection to the same window. Closing
   that window must prevent a replacement receiving input.
