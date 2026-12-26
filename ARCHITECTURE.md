# How Omaportal opens a Mac window

A pinned shortcut identifies the Mac and app. The signed host resolves the
target. If several windows match, the user chooses one. A mirror reconnects
by window ID and owner process. Reopening an app may require a new selection.

```text
Linux / Wayland                       macOS login session
launcher ── SSH queries ───────────► bridge ──► signed query host
pin or launcher ──► SDL viewer ◄──── SSH ─────► signed stream worker
```

## Launch and discovery

The [launcher](crates/omaportal-launcher/src/main.rs) can start the GPUI palette or hand
selection to the [SDL window picker](crates/omaportal-client/src/viewer/picker.rs). The palette
can exit while the viewer runs. [LaunchIntent](crates/omaportal-session/src/connection.rs) carries
machine choices through handoffs. See [Linux integration](crates/omaportal-launcher/LINUX.md).

The [Linux manager](docs/manager.md) can reuse verified SSH connections
and briefly cache catalogs. It also runs the helper for
[Mac notifications](docs/install.md#mac-notifications-on-linux). Direct SSH also works. The other computer's [bridge](crates/omaportal-host/src/host.rs)
routes repeated [resident requests](docs/resident-host.md) to a
[query service](crates/omaportal-host/src/host/service.rs) over a same-user socket. A lost reply
must never trigger another app launch.

## Streaming and control

Each mirror has a worker, encoder and input state. They share the Mac login,
pointer, focus and clipboard. [PORTAL2](docs/transport.md) carries media and
[paced transfers](docs/pacing.md) over QUIC or OpenSSH. The host blocks input
and resizing on view-only streams. See [Sessions, displays, and remote unlock](docs/sessions.md)
for how `Omaportal Stage` and the optional Apple Screen Sharing control
channel work.

[ScreenCaptureKit and VideoToolbox](crates/omaportal-host/mac/Video.m) produce
HEVC video, or H.264 for viewers that don't ask for it.
[Rate control](docs/adaptive.md) uses frame size, queueing and decode
acknowledgements. On Linux, the [FFmpeg decoder](docs/decoder.md) preserves reference
order, and [OpenGL](crates/omaportal-client/native/linux/gpu.c) converts pictures where the
decoder left them. On macOS, [VideoToolbox](crates/omaportal-client/native/mac/codec.m) does
both. On Windows, [Media Foundation](crates/omaportal-client/src/viewer/windows/codec.rs)
decodes H.264 and SDL converts it with Direct3D. [SDL](crates/omaportal-client/src/viewer/display.rs) presents the newest. The viewer
maps input to the presented geometry and the host rejects stale presses.
Opus carries 48 kHz stereo audio.

[Bridge.h](crates/omaportal-host/mac/Bridge.h) defines Rust and Objective-C ownership for the
host, and [Viewer.h](crates/omaportal-client/native/mac/Viewer.h) for the viewer. On Linux,
[native/linux/codec.c](crates/omaportal-client/native/linux/codec.c) isolates FFmpeg layout details.
