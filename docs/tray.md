# Tray and menu bar

On a Mac, the portal is in the menu bar as soon as something is connected, with
the same shapes and entries. Everything else here is about Linux.

With the [connection manager](manager.md) running in a graphical session,
a small portal appears in panels that support StatusNotifierItem. The tray
uses Python 3 with PyGObject and Gio (`python-gobject` on Arch) and your
session D-Bus. On Waybar, the panel needs its tray module.

Click it to open Omaportal. Hover for details or right-click to see each
computer, why it is offline, and reconnect it. The shape tells how things are:

| In the portal | Meaning |
| --- | --- |
| A window | Connected |
| The outline of a window | Not connected, because nothing was opened yet |
| Three dots | Connecting |
| A cross | Offline |

If several computers are saved, one that is offline or connecting takes
priority. The icon has one color, so that panels such as Omarchy's can draw it
in that of the theme.

On a computer whose windows are open elsewhere, another icon shows [who uses
it](linux-computers.md#who-uses-your-computer).

**Start at login** in the menu [connects your default Mac](manager.md#start-at-login)
whenever you log in. It is off until you choose it, and only there on systems
with systemd.

A verified SSH connection can reach a locked Mac. Closing a viewer or stopping
the manager does not lock it.

## If the icon is missing

Run `omaportal manager status --json`. This checks the manager without starting
it. Use the launcher with a saved Mac to start the service. Check that the
user service has a graphical session and that
`python3 -c 'from gi.repository import Gio, GLib'` succeeds. The tray registers
again when the panel restarts. It does not edit panel settings. Without tray
support, use the launcher and manager commands.

The installer places `omaportal-manager.service` in
`$XDG_DATA_HOME/systemd/user` (normally `~/.local/share/systemd/user`).
It reloads available user unit definitions without enabling or restarting the
service. Uninstalling also removes what **Start at login** added. The manager
starts one tray helper, tells it what changes, and ends it with itself. The
helper never asks, so an idle tray costs nothing. To exercise the tray in
isolation, run `./tests/tray` on Linux with `dbus-run-session`, PyGObject and
desktop-file-utils. The test uses a temporary home, a private bus and fake
commands.
