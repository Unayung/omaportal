# Omaportal — Agent Guide

Omaportal streams a macOS desktop or individual macOS windows to Linux (Wayland/Hyprland/SDL) over SSH-bootstrapped QUIC (`PORTAL2`) with optional clean-room remote unlock via Apple Screen Sharing.

## Workspace layout

- `crates/omaportal-proto` — Shared `PORTAL2` wire framing, `protocol.h`, and SSH-bootstrapped QUIC transport (`quinn`/`rustls`).
- `crates/omaportal-session` — What the viewer, launcher and manager share: settings (`machines.json`), SSH transport helpers, the look, and the `omaportal-manager` IPC client. `system/` and `look/` have a file for each system.
- `crates/omaportal-host` — macOS host binary & Objective-C bridge (`mac/`): ScreenCaptureKit capture, VideoToolbox HEVC/H.264 encode, CoreAudio/Opus, Accessibility/CGEvent input, query service, and unlock console/probe helpers. `mac/Links.m` is a separate app inside the bundle (`io.github.unayung.omaportal.links`).
- `crates/omaportal-client` — Viewer (SDL), CLI entrypoint (`omaportal`), and persistent SSH connection manager (`omaportal-manager`). What differs between systems is in one folder for each, which `viewer/mod.rs` includes as `system`: `viewer/linux/` has FFmpeg VA-API/software decode, Cairo, and Wayland, and `viewer/mac/` with `native/mac/` has VideoToolbox, Core Graphics/Core Text, and AppKit.
- `crates/omaportal-sdl` — SDL for the viewer on macOS, built from its source without what we don't use. Linux has its own SDL.
- `crates/omaportal-launcher` — GPUI application/window launcher (`omaportal-launcher`).
- `crates/omaportal-unlock` — Clean-room MPL-2.0 remote Mac unlock (`omaportal-unlock`: RFB/SRP-6a + encrypted Screen Sharing control channel + dynamic HiDPI virtual display).
- `linux/` — Installed helper scripts and desktop/systemd files (`omaportal-setup`, `omaportal-tray`, `omaportal-notifications`, `omaportal-saved`, `omaportal-manager.service`, `omaportal.desktop`).

## Build, test, and deploy

- **macOS host:** `./build.sh` (runs bridge check, Objective-C tests, Rust unit tests, builds release `~/Applications/Omaportal.app`, signs it).
  - Verify also: `./tests/check-bridge`, `./tests/run-mac`, `python3 -B tests/manager.py` after a release build, `cargo clippy --locked --all-targets -p omaportal-proto -p omaportal-session -p omaportal-host -p omaportal-client -p omaportal-launcher -p omaportal-unlock -- -D warnings`. Without `OPUS_LIB_DIR` and `OPUS_LIB_STATIC=true`, as in `build.sh`, the viewer needs cmake.
- **Linux client (remote deploy to a Linux box over SSH):** `./scripts/dev/deploy <host>` (rsyncs source, builds release binaries, runs tests, installs into `~/.local/{bin,lib/omaportal}`).
  - Full Linux verification: `cargo test --locked -p omaportal-proto -p omaportal-session -p omaportal-client -p omaportal-launcher -p omaportal-unlock`, `cargo clippy --locked --all-targets -p omaportal-proto -p omaportal-session -p omaportal-client -p omaportal-launcher -p omaportal-unlock -- -D warnings`, `python3 -m unittest discover -s tests`, `./tests/tray`, `./tests/notifications`, `./tests/install-linux`.
- **Release manifest & preflight:** Every tracked file in git must match `scripts/alpha-source.files` (sorted with `LC_ALL=C`). Run `python3 scripts/release-preflight --release` after adding, renaming, or removing any tracked file.

## Hard invariants

- **Frostlight:** Omaportal began as [Frostlight](https://github.com/bgub/frostlight). `scripts/dev/from-frostlight` gives a checkout of it our names, so that its later changes can be merged.
- **macOS TCC identity:** Keep `CFBundleIdentifier = io.github.unayung.omaportal` in `crates/omaportal-host/mac/Info.plist`, `build.sh`, and `crates/omaportal-host/mac/Catalog.m`, and `/tmp/omaportal-{uid}` in `crates/omaportal-host/src/host/service.rs`. Changing the bundle ID invalidates users' Screen Recording / Accessibility grants.
- **Rust ↔ Objective-C bridge:** Every `extern "C"` declaration in `crates/omaportal-host/src/` must match `crates/omaportal-host/mac/Bridge.h`, and those of the viewer `crates/omaportal-client/native/mac/Viewer.h`. Verified by `./tests/check-bridge`.
- **One viewer for all systems:** The code outside of `viewer/linux/` and `viewer/mac/` doesn't ask where it runs. Give the folder of each system a part with the same name and signature instead.
- **Licensing / clean-room:** All public code is MPL-2.0. Never copy third-party or copyleft code into the tree; `scripts/release-preflight` enforces SPDX/manifest hygiene.

## Common pitfalls

### macOS host (`crates/omaportal-host/mac/`)
- **Never call `-[NSWorkspace iconForFile:]` or `-[NSImage initWithContentsOfURL:]` on third-party app bundles.** Both invoke `CFURLCopyResourcePropertyForKey` → `__getattrlist`, which triggers macOS Sandbox `kTCCServiceSystemPolicyAppBundles` approval upcalls. If `UserNotificationCenter` has another prompt open, `__getattrlist` stalls for 10s until the kernel watchdog expires and `omaportal --queries`'s `BUSY` watchdog kills the query host (breaking `catalog`, `targets`, and `omaportal-manager`). Load icons directly from `Info.plist` (`CFBundleIconFile`/`CFBundleIconName`) using POSIX `open`/`fstat`/`read` → `-[NSImage initWithData:]`.
- **Exact `CGSessionCopyCurrentDictionary()` key names:**
  - `kCGSessionLoginDoneKey` has **one** `S` (not `kCGSSessionLoginDoneKey`).
  - Session ID is `kCGSSessionAuditIDKey` / `kSCSecuritySessionID` (not `kCGSSessionIDKey`).
- **TCC dialogs and Spotlight during unlocked sessions:** `NSWorkspace.sharedWorkspace.frontmostApplication` can be a non-regular app (`UserNotificationCenter`, `Spotlight`, etc.) while the desktop is unlocked. Do not require `NSApplicationActivationPolicyRegular` to consider the console foregrounded, and treat `locked == null` (indeterminate, e.g. Secure Input active in a password field or terminal) as transient rather than locking/tearing down the unlock service.
- **macOS TCC & Gatekeeper alerts reject synthetic `CGEventPost` clicks.** WindowServer intentionally ignores third-party synthetic events on TCC consent prompts and Gatekeeper dialogs — that is a macOS security boundary, not an Omaportal bug. When `omaportal-unlock` is active, main-display Desktop mode automatically routes clicks and drags through `unlock-<id>.sock` → `omaportal-unlock`'s encrypted Apple Screen Sharing RFB control channel, which macOS accepts on TCC/Gatekeeper prompts (`OMAPORTAL_UNLOCK_INPUT=0` disables it; `OMAPORTAL_UNLOCK_POINTER_SCALE=2` halves coordinates for debugging).
- **Touchpad scrolling (`Scroll.m`) is made of public event fields.** A gesture that began has to end, or a page stays stuck beyond its edge. `NSScrollView` coasts by itself after `kCGScrollPhaseEnded`, and only `kCGMomentumScrollPhaseEnd` stops it. Web views coast only as far as our momentum events tell them. Test both when you change something.
- **Mac notifications (`Notifications.m`) come from undocumented Accessibility elements** of `com.apple.notificationcenterui`. macOS 27 dropped `AXStackingIdentifier`, so the app is found by its localized name at the start of the label. Keep to subroles and labels, ignore what looks unfamiliar, and never report what was there before the first look. `tests/notifications.m` uses a stand-in, so a real banner needs a look by hand after each macOS release.
- **Persistent virtual display (`io.github.unayung.omaportal.desktop`):** Avoid running a permanent `--desktop` virtual primary display on Macs with a physical monitor attached; it moves all windows and system TCC dialogs onto the invisible virtual primary display. Remote unlock already creates a HiDPI virtual display on demand and removes it on lock.
- **`NSScreen.screens` stays stale before `[NSApp run]`:** `startWindow()` runs before `[NSApp run]` pumps AppKit notifications, so newly created `CGVirtualDisplay`s (like `Omaportal Stage` in `Windows.m`) will not appear in `NSScreen.screens` during startup. Use `CGDisplayIsOnline`/`CGDisplayIsActive`/`CGDisplayBounds` directly instead of spinning on `screenForDisplay()`.

### Remote unlock (`crates/omaportal-unlock` & `viewer/password.rs`)
- **`screensharingd` ignores key events during display-change setup (~1.5s) and cold daemon cooldown (~1.7s):** After `channel::start()`, `screensharingd` blocks on its internal display-change semaphore and logs `ignore key event` until it sends its first encrypted server records (`displayInfo2`, vendor keysyms, keyboard language), and cold daemon starts can ignore key events for another ~1.7s after that. Always wait for the first `rx.receive()` (`server_ready`) before running the Shift input probe, return early from `unlock-probe` at ~220ms when zero Shift edges arrive, and keep retry coverage up to ~3.8s after `server_ready`.
- **Single-display guard during login vs. secondary window stages post-unlock:** Keep the strict sole-display check (`display_ready_for`) only during locked authentication before submitting the password. Once unlocked, individual app mirrors attach a secondary (non-primary) `3840×2560` `Omaportal Stage` `CGVirtualDisplay`, so steady-state monitoring (`unlock_display_active`) and `ensure`/`stop` (`has_active_main_display`) must allow additional non-primary displays.
- **SSH multiplexing vs. RFB tunnel:** Reuse `omaportal_session::connection::client::path(machine, false)` (with fallback to `-S none` on SSH exit `255`) for short-lived `unlock-console` / `unlock-probe` / `unlock-finish` calls to avoid ~265ms per fresh handshake. Keep the long-lived RFB `-W 127.0.0.1:5900` tunnel on its own independent `-S none` SSH process so `omaportal-manager` reconnects never drop the unlock session.
- **Hyprland `hyprbars`:** Floating dialogs on Hyprland setups running `hyprbars` need `r["hyprbars:no_bar"] = true` (guarded on `hl.plugin and hl.plugin.hyprbars`) in their Lua window rule to avoid an extra titlebar.
- **Don't swallow helper stderr:** Never redirect the stderr of `omaportal --ask-password` or `unlock_command` to `/dev/null` — surface the first error line (or `journalctl --user -u <unit>` for systemd-run failures) so crashes and auth errors are visible to the user.

### Linux viewer (`crates/omaportal-client`)
- **Cairo `arc()` inherits the current point:** `c.show_text(...)` leaves Cairo's current point at the end of the rendered string. Always call `c.new_path()` / `c.new_sub_path()` before drawing icons or arcs (e.g. `overlay.rs` `tooltip()` → `icon()`) to avoid stray connecting strokes across the canvas.
- **Single-process `omaportal --queries` serialization:** Any slow Mac-side query stalls `omaportal --bridge resident` and `omaportal-manager`'s per-Mac worker thread, causing `client::path()` to time out (450ms) and drop back to fresh SSH. Keep query handlers strictly bounded and non-blocking.
