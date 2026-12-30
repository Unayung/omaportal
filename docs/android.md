# Omaportal on Android

The app opens windows and whole desktops of a Mac, a computer with Omarchy or one with
Windows 11 on your phone or tablet. It takes the 64-bit Android 10 or newer. It isn't in
the Play Store, so you build it and put it on your own device.

**It is new.** So far it only ran in Google's emulator, with Android 10 and 17, and on no
real device.

## Build it

You need a PC with Linux. A Mac should do as well, but nobody has tried that. Google's
tools don't run on Linux with ARM. Get

- a JDK, 17 or newer,
- [Gradle](https://gradle.org/releases/) 9.6 or newer,
- [Rust](https://rustup.rs) 1.100 or newer, and
- Google's [command-line tools](https://developer.android.com/studio#command-line-tools-only),
  unpacked so that there is a `~/Android/Sdk/cmdline-tools/latest/bin`.

The last one gets the rest, about 3 GB:

```sh
export ANDROID_HOME=~/Android/Sdk
$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager platform-tools "platforms;android-37.2" "build-tools;37.0.0" "ndk;30.0.16248370"
rustup target add aarch64-linux-android x86_64-linux-android
```

Turn on [USB debugging](https://developer.android.com/studio/debug/dev-options#Enable-debugging)
on the phone or tablet, connect it with a cable, and run

```sh
git clone https://github.com/Unayung/omaportal
cd omaportal/android
gradle installDebug
```

## Connect a computer

[Install Omaportal](install.md) on that computer and run `omaportal share` there. It turns
on what is still off, such as SSH, and shows the fingerprint that you compare later.

1. Tap **+** in the app, and enter a name, the address and your user name there. For
   Windows, turn on **It runs Windows**.
2. Android 17 asks whether the app may connect to devices nearby. It can't reach your
   computer without that.
3. The app shows a key of its own. Copy or share it, and let it in on the computer:

   | There | Do this |
   | --- | --- |
   | A Mac | Add it as a line to `~/.ssh/authorized_keys` |
   | Omarchy | Press Super+Space, choose **Setup → Security → SSHD** and paste it |
   | Windows | Run `omaportal share` again, with the key behind it |

4. Compare the fingerprint that the app shows with the one of the computer, and tap
   **Connect to it**.

Tap a window, an app or a desktop to open it. **×** next to an app quits it.

## Fingers and keys

| Do this | and there it is |
| --- | --- |
| Tap | A click |
| Tap with two fingers | A click with the right button |
| Hold, then move | Dragging |
| Move | Scrolling |

A mouse, a touchpad and a keyboard work as on the computer. For the keyboard on the
screen, the bar has ⌃, ⌥ and ⌘ for a Mac, Ctrl, Alt and Super for Omarchy, and Ctrl, Alt
and Win for Windows. They stay down for the next key.

The two buttons next to them close the window and quit the app, with the keys of that
system: ⌘W and ⌘Q for a Mac, Super+W and Super+Q for Omarchy, Ctrl+W and Alt+F4 for
Windows.

The arrows at the end of the bar give the picture the whole screen. A small handle at the
top brings the bar back for a moment.

From Android 16.1 on, a keyboard's shortcuts go to the other computer even if Android has
a use for them, such as Alt+Tab. It keeps two: Super+Enter goes to the home screen, and
Ctrl+Space switches the language. Tap Super (⌘, Win) or Ctrl (⌃) in the bar for those, and
press the other key after it.

## Play with a controller

Pair the controller in Android's settings, open the game or the desktop it runs on, and
tap the controller in the bar. Its buttons arrive as keys,
[the same ones as on an iPad](ipad.md#play-with-a-controller). The right stick doesn't
move anything there, and nothing rumbles.

## What it doesn't do

- Files don't go over the clipboard, only text and pictures.
- Windows sends no sound.
- It has no notifications of the other computer.
- Picture and sound stop while another app is in front.
