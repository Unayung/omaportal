# Sessions, displays, and remote unlock

Omaportal streams windows or the full desktop from a real macOS login session
to Linux/Wayland. Understanding how macOS sessions, virtual displays, and
Omaportal's optional Apple Screen Sharing control channel fit together explains
both what Omaportal can do and where macOS draws hard security boundaries.

## Shared login session model

Unlike multi-user RDP or a separate headless X11 session, Omaportal attaches
directly to your Mac's active graphical login session:

- **ScreenCaptureKit** captures either the main display, an on-demand virtual
  display, or an individual application window (plus its owned popups and
  menus).
- **Accessibility and `CGEventPost`** deliver pointer movement, clicks, scroll
  events, and keyboard input into the active Mac session.
- **CoreAudio and Opus** stream either system audio (desktop mode) or
  process-scoped audio (single-window mirrors) at 48 kHz stereo.
- **Clipboard and file drops** sync between both machines unless disabled with
  `--no-clipboard` or **Settings → Clipboard and files**.

Because both computers share one macOS login, closing a Linux viewer disconnects
the stream without logging out or locking the Mac.

This page is about Macs. Computers with [Linux](linux-computers.md) and
[Windows](windows.md#open-its-windows-elsewhere) show their windows in other ways.

A mirror doesn't keep your Linux computer from locking or sleeping, unless the
Mac app plays a video or is in a call. The app has to keep the Mac's own
display on for that, as most do.

## Displays and window staging

Omaportal uses three display layouts depending on what you open:

| Mode | Command | Display used on Mac | Best for |
| --- | --- | --- | --- |
| Main desktop | `omaportal desktop` | Primary display (`--main`) | Full desktop, menu bar, system dialogs |
| Virtual desktop | `omaportal desktop --virtual` | On-demand `CGVirtualDisplay` | Matching a Linux window's aspect ratio |
| App / window mirror | `omaportal app NAME` or launcher | Secondary `Omaportal Stage` (`4096×3072`, 2× HiDPI) | Seamless Wayland-tiled Mac apps |

### Why app mirrors use `Omaportal Stage`

When a Mac has a small physical monitor attached (for example a `1920×1080`
display) or no monitor at all, macOS clamps window resize requests to the
display containing that window. If your Linux laptop has a higher-resolution
Retina screen, an app mirrored from a `1080p` Mac display could never grow to
fill your Wayland tile.

To solve this, individual app and window mirrors attach a secondary,
non-primary `4096×3072` (`2048×1536` logical at 2×) `CGVirtualDisplay` named
**Omaportal Stage** and move the mirrored window onto it. The window can then
resize freely to match your Linux tile while your primary display stays
untouched.

When the mirror ends, however it does, the window returns to the place and size
it had before. If its display is gone by then, it comes to the primary one. A
window that someone has moved on the Mac in the meantime stays where it is. If
the app hangs at that moment, the next mirror of the window puts it back. A
window that opened during the mirror has no place to go back to, so it keeps the
size it has.

Opening an app brings it to the front of the Mac, and so does a click or a paste in
its mirror, or a click on one of its notifications. When the last mirror of the app
ends, the one from before is in front again, unless someone has used the Mac itself in
the meantime.

### How large everything is

A mirror is as large as the window that it is in, counted in points and not in
pixels. So the text of an app from the other computer is as large as that of the
apps around it, on a laptop's display as well as on an external one with another
scale. It adapts when you move the mirror from one to the other.

Only the window here decides on the size, whatever the other computer runs. Dragging the
edges of the app inside of the mirror does nothing, and one that got another size, such as
from a double click on its title, goes back to that of the mirror. An app that insists on
its own size can have it. With `--no-resize`, all of them keep theirs.

A Mac draws everything with two pixels for each point and sends only as many as
your screen has. A computer with Hyprland gives its hidden screen the same scale
as yours, which keeps the text sharp with any of them. If a window is too large
for the stage, such as one that fills an ultrawide display, everything in it is a
bit larger and less sharp.

### Companion windows and blocked input

Some Mac apps open detached secondary windows (for example, Quick Look
attachment previews in Messages or floating picture-in-picture windows).
Omaportal tracks newly opened windows from the same process:

- Detached floating or preview windows can automatically spawn a companion
  mirror on Linux so they don't disappear behind the main window.
- If another Mac window steals keyboard or pointer focus from an isolated
  window mirror, the viewer displays a local recovery banner (**Bring
  forward**, **Show window**, or **Dismiss**) instead of silently dropping
  input.

## The Apple Screen Sharing control channel

When a Mac is locked at the login screen, macOS blocks third-party
ScreenCaptureKit capture and rejects `CGEventPost` input. Omaportal's optional
`omaportal unlock` helper (`crates/omaportal-unlock`, clean-room MPL-2.0)
solves this by opening an encrypted control channel to macOS's built-in
**Screen Sharing** daemon (`screensharingd`) over SSH.

```text
Linux (omaportal-unlock)                        macOS (screensharingd)
  ├─ Password prompt (framed socket)
  ├─ Independent SSH tunnel (-W 127.0.0.1:5900) ──► RFB 3.889 + Apple SRP-6a
  ├─ Virtual display request (0x1d, 2× HiDPI)  ──► Primary display sized to Linux
  ├─ Shift input probe + one-shot password     ──► Unlocks Mac login session
  └─ Peer-checked Unix socket (unlock-<id>.sock)
       ▲
       │ Desktop mode clicks & drags (RFB PointerEvent)
  Linux viewer (omaportal desktop)
```

### Step-by-step unlock flow

1. **Preflight over SSH:** `omaportal unlock ensure` queries the Mac's console
   state (`omaportal --bridge unlock-console`) over the multiplexed SSH master
   if available. If the Mac is already unlocked, or its Screen Sharing is off, it
   returns immediately without prompting.
2. **Password prompt & parallel tunnel warmup:** When locked, `systemd-run
   --user` starts a transient `omaportal-unlock-<machine-id>.service` unit.
   While a small window (`omaportal --ask-password`) asks for your Mac login
   password, a background thread opens an independent `-S none` SSH tunnel
   (`-W 127.0.0.1:5900`) and completes the RFB `3.889` greeting so the channel
   is warm the moment you hit Enter. Your password is never written to disk and
   is zeroized right after delivery.
3. **Apple SRP-6a authentication:** `omaportal-unlock` authenticates to
   `screensharingd` using Apple's RFB security type `30` (RSA-wrapped username
   + RFC 3526 Group 16 4096-bit SRP-6a with PBKDF2-HMAC-SHA512) and unwraps the
   session's AES-128-CBC + chained SHA-1 MAC control channel keys.
4. **Dynamic HiDPI virtual display:** Immediately after auth, it sends an Apple
   virtual display descriptor (`0x1d`) matched to your Linux monitor's native
   pixel size (detected via `hyprctl monitors -j` or overridden with
   `OMAPORTAL_UNLOCK_SIZE=WxH`, clamped and aligned for 2× HiDPI).
5. **Input readiness verification:** `screensharingd` ignores key events for
   ~1.5–3 seconds while bringing up the virtual display. `omaportal-unlock`
   waits for the first encrypted server record (`server_ready`), then sends
   Shift pulses and verifies live `CGEventSourceFlagsState` edges on the Mac
   via `unlock-probe` before transmitting the encrypted password burst **once**
   (never replayed).
6. **Steady-state monitoring:** Once unlocked, `systemd` receives `READY=1` and
   Omaportal connects normally. A low-overhead 5-second monitor keeps the
   Screen Sharing control channel alive until the Mac locks, the console
   session changes, or you run `omaportal unlock stop`. Secondary displays
   (such as `Omaportal Stage` for app mirrors) are allowed alongside the
   unlock virtual display.
7. **Hanging up in time:** While the unlock virtual display exists, macOS puts
   off removing any other. If the screens slept before the channel closes, all
   of them would be left for the next time the screens wake. That takes macOS
   longer than the two seconds it waits, and then no window sends a picture. So
   the Mac counts as locked as soon as its screens dim, ten seconds before they
   go off. The monitor closes the channel in that time, and Screen Sharing locks
   the Mac. If its display never sleeps, it stays unlocked.

## Clicking macOS TCC and Gatekeeper dialogs

macOS WindowServer intentionally ignores third-party synthetic `CGEventPost`
clicks on sensitive system prompts—including TCC privacy consent sheets
(*"would like to access files in your Documents folder"*), Gatekeeper alerts,
and `SecurityAgent` dialogs. That is a core macOS security boundary.

Because Apple's own `screensharingd` delivers pointer events through macOS's
trusted Screen Sharing input path, WindowServer **does** accept clicks sent over
the Screen Sharing control channel:

- While `omaportal-unlock` is running, it binds a private, same-user Unix
  socket (`0600`, `SO_PEERCRED` verified) at
  `$XDG_RUNTIME_DIR/omaportal/unlock-<machine-id>.sock`.
- In main-display Desktop mode (`omaportal desktop`), the Linux viewer lazily
  connects to that socket and routes **mouse clicks and active drags** through
  the encrypted Screen Sharing channel as RFB `PointerEvent` (type `5`)
  messages.
- **Hover cursor movement, cursor shapes, and scrolling** stay on Omaportal's
  low-latency QUIC channel so everyday motion stays smooth and responsive.
- Holding a mouse button across focus loss automatically sends a release event
  so buttons never get stuck, and disconnecting or stopping `omaportal-unlock`
  falls back seamlessly to normal `CGEventPost` input.

### Controls and debugging

- **Disable Screen Sharing click routing:** Run the viewer with
  `OMAPORTAL_UNLOCK_INPUT=0` to keep all desktop clicks on `CGEventPost`.
- **Manual test click:** Run
  `omaportal unlock --machine <alias> click X Y [left|right|middle]` while
  unlocked to send a single click directly through the Screen Sharing channel.
- **Coordinate scaling override:** Set `OMAPORTAL_UNLOCK_POINTER_SCALE=2`
  before unlocking if a macOS version expects logical points instead of backing
  pixels on HiDPI displays.

See the [Install guide](install.md#remote-unlock-optional) to turn on Screen
Sharing, and [Security](../SECURITY.md) for the full trust model.
