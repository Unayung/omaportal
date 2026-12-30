# Omaportal on an iPad or iPhone

The app opens windows and whole desktops of a Mac, a computer with Omarchy or one with
Windows 11. It isn't in the App Store, so you build it with Xcode and put it on your own
device. It takes iOS or iPadOS 18 or newer.

## Build it

You need a Mac with Apple silicon, [Xcode](https://apps.apple.com/app/xcode/id497799835),
[Rust](https://rustup.rs) 1.100 or newer, and XcodeGen, which `brew install xcodegen` gets.
On that Mac, run

```sh
git clone https://github.com/Unayung/omaportal
cd omaportal
rustup target add aarch64-apple-ios
IPHONEOS_DEPLOYMENT_TARGET=18.0 cargo build --release --locked -p omaportal-ipad --lib --target aarch64-apple-ios
```

Apple gives every app a name of its own. Replace `io.github.unayung` in `ipad/project.yml`
with one that nobody else has, such as `com.example.sam`, and make the project:

```sh
cd ipad
xcodegen
open Omaportal.xcodeproj
```

In Xcode,

1. choose the project in the sidebar, then **OmaportalPad** and **Signing & Capabilities**,
   and pick your team. An Apple Account without a paid membership will do.
2. connect the iPad or iPhone with a cable, and choose it at the top of the window.
3. press **⌘R**.

The device asks you to turn on
[Developer Mode](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device)
the first time, and to trust you in **Settings → General → VPN & Device Management**.
Without a paid membership, Apple lets the app run for
[seven days](https://developer.apple.com/support/compare-memberships/). Press ⌘R again
after that.

To look at it without a device, build for `aarch64-apple-ios-sim` in both places and
choose a simulator.

## Connect a computer

[Install Omaportal](install.md) on that computer and run `omaportal share` there. It turns
on what is still off, such as SSH, and shows the fingerprint that you compare later.

1. Tap **+** in the app, and enter a name, the address and your user name there. For
   Windows, turn on **It runs Windows**.
2. The app shows a key of its own. Copy or share it, and let it in on the computer:

   | There | Do this |
   | --- | --- |
   | A Mac | Add it as a line to `~/.ssh/authorized_keys` |
   | Omarchy | Press Super+Space, choose **Setup → Security → SSHD** and paste it |
   | Windows | Run `omaportal share` again, with the key behind it |

3. Compare the fingerprint that the app shows with the one of the computer, and tap
   **Connect to it**.

Tap a window, an app or a desktop to open it. **×** next to an app quits it.

## Fingers and keys

| Do this | and there it is |
| --- | --- |
| Tap | A click |
| Tap with two fingers | A click with the right button |
| Hold, then move | Dragging |
| Move | Scrolling |

A mouse, a trackpad and a keyboard work as on the computer. For the keyboard on the
screen, the bar has ⌃, ⌥ and ⌘ for a Mac, Ctrl, Alt and Super for Omarchy, and Ctrl, Alt
and Win for Windows. They stay down for the next key.

The two buttons next to them close the window and quit the app, with the keys of that
system: ⌘W and ⌘Q for a Mac, Super+W and Super+Q for Omarchy, Ctrl+W and Alt+F4 for
Windows.

The arrows at the end of the bar give the picture the whole screen. A small handle at the
top brings the bar back for a moment.

## Play with a controller

Pair the controller in the settings of the iPad or iPhone, open the game or the desktop it
runs on, and tap the controller in the bar. Its buttons arrive as keys, so tell the game
which ones to listen to:

| Controller | Key |
| --- | --- |
| Left stick | W, A, S, D |
| D-pad | Arrow keys |
| Right, bottom, top and left button | J, K, U and I |
| Shoulders and triggers | Q, E and Z, C |
| Pressing the sticks | F and G |
| Menu and Options | Return and Tab |

The right stick doesn't move anything there, and nothing rumbles.

## What it doesn't do

- Files don't go over the clipboard, only text and pictures.
- Windows sends no sound.
- It has no notifications of the other computer.
