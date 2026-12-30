# omaportal on Linux

## Starting on Wayland

After configuring SSH and checking the Mac with `omaportal doctor HOST`,
save its trusted SSH destination in the launcher or from a terminal.

```sh
omaportal launcher --add-machine HOST
omaportal --machine HOST launcher
```

Replace `HOST` with an SSH alias, hostname or `user@host`. Adding a Mac
saves local settings only. It does not contact the host or change SSH trust.
The first Mac becomes the default. Use `--machine HOST` to select another.

`omaportal launcher` and plain `omaportal pick` use
`OMAPORTAL_LAUNCHER=auto` by default. GPUI needs working Wayland and Vulkan or
OpenGL ES 3. If GPUI fails during initialization or the first draw, Omaportal
tries the SDL viewer on the selected or default Mac. Wayland sessions with
`XDG_SESSION_TYPE=wayland` and no `WAYLAND_DISPLAY` use SDL directly on the
default socket. In a terminal, it prints why GPUI failed. Once the launcher
is open, a failure never triggers a second launch. A driver crash or hang may prevent
automatic fallback. Choose the backend explicitly in that case.

```sh
OMAPORTAL_LAUNCHER=sdl omaportal launcher
OMAPORTAL_LAUNCHER=gpui omaportal launcher --windows
```

In [Try Omarchy](https://github.com/omacom/try-omarchy), GPUI starts but draws
nothing with the OpenGL of the virtual machine. The launcher therefore sets
`LIBGL_ALWAYS_SOFTWARE=1` for itself there, and Mesa draws it on the processor.
Mirrors that it opens keep the graphics chip. `LIBGL_ALWAYS_SOFTWARE=0 omaportal launcher`
tries that for the launcher, too. Esc closes it if nothing shows up.

The SDL picker searches existing windows on one Mac, also with an input method.
Choose with a click or Enter, or cancel with Esc. Use `omaportal desktop` for a
desktop session. Apps, previews, settings and changes to the saved computers
require GPUI. An explicit `launcher BUNDLE` request in SDL mode uses `remote
BUNDLE` and may open the app on the Mac. The optional Hyprland floating rule is
skipped in explicit SDL mode. Other compositors need no control utility.

## Using the launcher

The list starts with the windows that are open on each computer, the three apps
that you opened last, your favorites and the desktop. **Apps** shows everything
that is installed there. Typing searches all windows, apps, computers and
settings. The text field takes Linux input methods. A search starts once a word
is finished.

Among the apps, **Tab** leaves out what came with the system over there: with
macOS, Omarchy or Windows. Other Linux systems don't say what that is. Which
apps you opened last stays on this computer, in
`~/.local/share/omaportal/recent.json`.

| Key | What it does |
| --- | --- |
| **Enter** | Opens what is selected, or changes a setting |
| **Shift+Enter** | Opens a desktop on a virtual display |
| **Up**, **Down**, **Page Up**, **Page Down**, **Home**, **End** | Select another row |
| **Tab**, **Shift+Tab** | Next or previous computer or group. Among apps, all or only those that were added |
| **Left**, **Right** | Change a value, go in or back, or move in the text. Among apps, the next or previous one |
| **Esc** | Clears the text, then goes back, then closes |
| **Ctrl+P**, **Ctrl+D** | Pin an app to your app menu, keep it as a favorite |
| **Ctrl+K** twice | Ask the app to quit. It may ask about unsaved work first |
| **Ctrl+R** | Ask all computers again |
| **Ctrl+,**, **Ctrl+I** | Settings of the selected computer, all computers |
| **Ctrl+U**, **Ctrl+W** | Clear the text, or its last word |
| **F1** | Shows the keys |

On Omarchy, launcher and mirrors follow the theme, the monospace font, the text
size and Hyprland's corners, also while they are open.

The launcher covers the screen and has the keyboard until it closes. A click
beside its panel closes it, and so does starting `omaportal launcher` again,
for example with the same shortcut. Until then, other windows can't be used,
such as one that asks for the passphrase of an SSH key. This takes
`zwlr_layer_shell_v1`, which Hyprland, sway and KDE have. Elsewhere, such as in
GNOME, the launcher is an ordinary window. On Hyprland, that one would float in
the middle, for this session only.

## Launch handoffs

The GPUI launcher and SDL viewer share `LaunchIntent` in
`crates/omaportal-session/src/connection.rs`. Machine-specific launches use a stable `id:` selector.
Pinned apps retain their desktop filenames, icons and Wayland IDs.

| Available windows | GPUI action for an app |
| --- | --- |
| None | Start the viewer with `remote BUNDLE`. Only the host mirror resolver may open the app. |
| One | Connect by window ID and owner PID. |
| Several | List the windows of this app on this computer and wait for a selection. |

The viewer hands a host `CHOOSE` response to `launcher --choose BUNDLE`.
Both backends filter by Mac and bundle and require a selection even when
only one window remains. If all matches disappear, the launcher says so. Ctrl+R
asks again. SDL reports that the windows closed and exits.
Neither backend reopens the app on a `CHOOSE` request.

A click on a [Mac notification](../../docs/install.md#mac-notifications-on-linux)
runs `omaportal remote BUNDLE --raise`. That brings the newest viewer of the
app to the front, or else that of the Mac's desktop. Viewers listen for it on
`$XDG_RUNTIME_DIR/omaportal/w<pid>`. If there is none, the app opens with the
window that is in front on the Mac. The click's activation token goes along, but
your desktop decides whether a window may take the focus. Hyprland needs
`misc:focus_on_activate` for that, which Omarchy sets, and sway
`focus_on_window_activation focus`. Otherwise they mark the window as urgent.

## Controls and desktop integration

- **Smooth scrolling** accumulates fractional wheel motion on each axis so
  slow touchpad gestures can scroll or zoom in the mirrored app. Scrolling
  with different modifiers or leaving the window clears pending fractions.
- **Touchpads** scroll like on a Mac. Pages bounce at their end, and coast
  after a flick until your fingers are back on the touchpad or you press
  something. This takes Wayland and a Mac with the same Omaportal. Where the
  desktop has no `zwp_pointer_gestures_v1` version 3, resting fingers don't
  stop a page, but scrolling does. Swiping sideways scrolls, but doesn't go
  back to the last page.
- **App shortcuts** starts on **Standard**, forwarding SDL modifiers. When
  adding a new Mac on Hyprland with `/usr/share/omarchy/version` present, the
  launcher selects **Omarchy** to restore Command for compositor-remapped
  Super+A/C/X/V in mirrors. Physical Ctrl+C remains Control. The launcher
  saves this choice per Mac. Existing and imported settings keep explicit
  values, with Standard for a missing field. Choose Omarchy manually on
  older installations that use these remaps.
- **Capture app shortcuts** asks SDL to capture shortcuts in windowed, interactive
  mirrors. It starts off. Fullscreen keeps its existing capture request.
  Ctrl+Shift+Esc or Ctrl+Shift+F12 disconnects. A rejected request shows a
  five-second notice. Compositors can reserve individual shortcuts after success.
- The installer writes a hidden `omaportal-launcher.desktop` for the launcher's
  Wayland app ID. Only `omaportal.desktop` appears in menus. Launching a viewer
  from the launcher clears inherited activation tokens. GPUI 0.3.0 manages tokens
  for its own windows, URI and path actions. There is no fresh token handoff
  for a spawned viewer. Focus remains compositor-controlled.
- Concurrent launchers lock a sibling of `machines.json` before reloading
  settings. Independent preferences and favorites merge. Conflicting values
  or a stale list of computers require reopening the launcher.

## Files and audio

Files can be dragged out of a mirrored app, including ones that the app only
writes when they are dropped, like attachments. Once the pointer is clearly
outside the window, the drag goes on as one of this desktop with the file's
name next to the pointer. The name is pale until the files have arrived. Drop
them on another app, or anywhere else. They are saved to the Downloads folder
either way, never replacing what is there, and a notification opens them or
their folder. Bring them back to the window to change your mind.

Some apps, such as Chromium 159, only take files that have arrived when they
are dropped. Folders and more than 64 MB at once don't work yet. Under X11
and with a Mac that runs an older Omaportal, files are saved without being
dropped on anything.

File copies and drags use `text/uri-list`. Sandboxed receivers that require
the FileTransfer portal may be unable to read those paths. Copied files are
staged in `$XDG_RUNTIME_DIR/omaportal-transfers`. Publication failure
discards the staged files. The next incoming copy of files reclaims owned
batches at least an hour old. Without another one, files may remain until
runtime-directory cleanup. The shared staging budget is 256 MiB with a minimum
charge of 4 KiB per file. Paste copied files promptly if they need to last.

`Audio::metrics()` reports cumulative missing and trimmed stereo frames for
one playback stream. Divide by 48 for milliseconds. Missing frames exclude
startup before the first packet and intentional mute. Trims count frames
removed by burst recovery, or because nothing needed them. No audio content is
recorded.

After a gap in the network, up to 0.2 s of sound waits for the next one. A Mac
on Wi-Fi can be away for 0.1 s twice a second while it looks for AirDrop. If
nothing needs that much for four seconds, the sound is on time again.

## Regression checks

Use an isolated HOME and XDG directories, offscreen SDL and dummy audio.
Run both locked Cargo test suites and `tests/install-linux`. Use a private
Wayland compositor for the ID and refused-grab checks. A compatible
host returning `CHOOSE` should see one mirror request and no automatic retry.
In the isolated compositor, set `VK_DRIVER_FILES` to a nonexistent file,
`MESA_GL_VERSION_OVERRIDE` to 2.1 and `MESA_GLES_VERSION_OVERRIDE` to 2.0.
Check that automatic mode opens `omaportal-picker`, explicit GPUI fails
without an SSH request, and closing the picker starts no stream.
