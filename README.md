# Omaportal

Open the apps of your other computers on this one. Each window runs over there
and appears alongside your own, with its icon, audio and input. You can also
pick a specific window or stream the whole desktop.

<a href="https://raw.githubusercontent.com/Unayung/omaportal/media/mac-and-windows-on-omarchy.avif"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/mac-and-windows-on-omarchy.avif" width="100%" alt="LINE flies from a Mac through a ring of sparks and lands among the windows of an Omarchy desktop. File Explorer comes from Windows 11 through a second ring. A painting is copied in it and pasted into Omarchy's own file manager."></a>

One Omarchy desktop, three systems. LINE has no Linux app, so it runs on a Mac. File
Explorer runs on Windows 11. A painting that is copied there gets pasted into the file
manager of Omarchy.

The portals, the sparks, the flying pictures, the moves of the camera and the labels are
effects. What happens inside the windows was recorded for real, first LINE and then File
Explorer, with the waiting cut out. Windows ran in a virtual machine. [Download the film
with its sound](https://github.com/Unayung/omaportal/raw/media/mac-and-windows-on-omarchy.mp4).

> **Thank you, [Frostlight](https://github.com/bgub/frostlight)!** Omaportal is a
> fork of it. [@bgub](https://github.com/bgub) built the first version of all this:
> a single Mac window that runs over there and sits among your Linux windows as if
> it belonged. More than a quarter of the code here is still from Frostlight, and
> its history is where this repository starts. If you like Omaportal, go and give
> Frostlight a star.

| | Opens windows of others | Lets others open its windows |
| --- | --- | --- |
| Omarchy | Yes | [Yes](docs/linux-computers.md) |
| Other Linux desktops with Wayland | Yes | With Hyprland |
| macOS | [Yes](docs/install.md#use-other-computers-from-a-mac) | Yes |
| Windows 11 | [Yes, new](docs/windows.md) | [Yes, new](docs/windows.md#open-its-windows-elsewhere), without sound |
| iPad and iPhone | [Yes, new](docs/ipad.md) | [An iPhone, as an experiment](docs/iphone.md), on Linux |
| Android | [Yes, new](docs/android.md), only tried in an emulator | No |

On Linux, Omaportal wears the theme of [Omarchy](https://omarchy.org), and works on other
Wayland desktops, too. It isn't an official part of Omarchy.

**Alpha.** Start with a computer you control, awake and signed in, and
another one that can reach it over SSH. Both share its real session. Someone who
sits there can see your work, change focus or move the pointer. Copy and paste can
replace either clipboard.

[Install and uninstall](docs/install.md) · [Shortcuts](docs/shortcuts.md) ·
[Compatibility](docs/compatibility.md) · [Security](SECURITY.md) ·
[Coming from Frostlight?](docs/install.md#coming-from-frostlight)

## See it work

Click a picture for its full size. All of them are real screens.

<table>
  <tr>
    <td width="50%"><a href="https://raw.githubusercontent.com/Unayung/omaportal/media/omarchy-with-mac-app.png"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/omarchy-with-mac-app.png" alt="An Omarchy desktop with Neovim, a terminal and the iOS Simulator of a Mac, side by side"></a><br><b>Omarchy</b> with the iOS Simulator of a Mac</td>
    <td width="50%"><a href="https://raw.githubusercontent.com/Unayung/omaportal/media/omarchy-with-windows-app.jpg"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/omarchy-with-windows-app.jpg" alt="An Omarchy desktop with File Explorer of Windows 11 next to the file manager of Omarchy. Both show the same painting."></a><br><b>Omarchy</b> with File Explorer of Windows 11</td>
  </tr>
  <tr>
    <td width="50%"><a href="https://raw.githubusercontent.com/Unayung/omaportal/media/mac-with-omarchy.jpg"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/mac-with-omarchy.jpg" alt="Two windows of a Mac: one shows a whole Omarchy desktop, the other one only its music player"></a><br><b>A Mac</b> with an Omarchy desktop and its music player</td>
    <td width="50%"><a href="https://raw.githubusercontent.com/Unayung/omaportal/media/windows-with-omarchy-apps.jpg"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/windows-with-omarchy-apps.jpg" alt="The Windows 11 desktop with the file manager and the writing app of Omarchy in a window each"></a><br><b>Windows 11</b> with two apps of Omarchy</td>
  </tr>
</table>

**Edit on Omarchy, run on a Mac.** The iOS Simulator is the only window here that comes
from the Mac. A small script, which isn't part of Omaportal, sends each saved file there
and builds the app.

<a href="https://raw.githubusercontent.com/Unayung/omaportal/media/edit-on-omarchy-run-on-mac.avif"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/edit-on-omarchy-run-on-mac.avif" width="100%" alt="A text is changed in Neovim on Omarchy. After saving, the iPhone in the window next to it shows the new text."></a>

**Omarchy apps on a Mac.** The editor and the music player get a Mac window each. Close
them, and they are back on Omarchy. The whole desktop opens in a window, too, and ⌘ is
Super there.

<a href="https://raw.githubusercontent.com/Unayung/omaportal/media/omarchy-apps-on-a-mac.avif"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/omarchy-apps-on-a-mac.avif" width="100%" alt="Omawrite and cliamp in two windows of a Mac, then the whole Omarchy desktop in one window, where a terminal opens."></a>

**Fix what only an iPhone gets wrong.** Safari in the simulator hides the button of this
page, and Chromium on Omarchy doesn't. One letter in Neovim fixes it.

<a href="https://raw.githubusercontent.com/Unayung/omaportal/media/fix-iphone-safari-from-omarchy.avif"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/fix-iphone-safari-from-omarchy.avif" width="100%" alt="A page in Chromium and in Safari on an iPhone. Safari covers its button until 100vh becomes 100dvh in Neovim."></a>

## On an iPad or iPhone

<a href="https://raw.githubusercontent.com/Unayung/omaportal/media/omaportal-on-ipad.avif"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/omaportal-on-ipad.avif" width="100%" alt="A ring of sparks pulls Xcode out of a Mac's desktop and throws it onto an iPad, where a finger scrolls the code and builds the app. A finger draws a ring in Paint of Windows 11. The ring becomes a portal to an Omarchy desktop with a racing game, which goes on on an iPhone."></a>

Windows and whole desktops of your computers, under your fingers. Tap, scroll and draw,
or use a keyboard and a mouse. Sound comes along, except from Windows, and text and
pictures go both ways over the clipboard.

**Games, too.** Pair a controller, open the game or the desktop it runs on, and tap the
controller in the bar. Its buttons [arrive as keys](docs/ipad.md#play-with-a-controller),
so tell the game which ones to listen to.

The app isn't in the App Store. You [build it with Xcode](docs/ipad.md) and put it on your
own device.

In the film, the portals, the sparks, the flying windows, the two devices, the controller,
the marks of the fingers and the moves of the camera are effects. What is on the screens
was recorded for real with the app in Apple's simulator. The waiting is cut out, and the
drawing in Paint plays twice as fast. Windows ran in a virtual machine, and the game is
[SuperTuxKart](https://github.com/supertuxkart/stk-code). [Download the film with its
sound](https://github.com/Unayung/omaportal/raw/media/omaportal-on-ipad.mp4).

## On an Android phone or tablet

<a href="https://raw.githubusercontent.com/Unayung/omaportal/media/omaportal-on-android.avif"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/omaportal-on-android.avif" width="100%" alt="A window with paintings is torn off an Omarchy desktop and flies onto a folded phone. The phone opens, and the window takes the new shape. A ring of sparks brings the whole desktop, then a racing game with a controller, which goes on when the phone closes. A finger types into Notepad of a Windows PC."></a>

The same for Android™: windows and whole desktops, touch, keyboards, sound and the
clipboard, and [a controller](docs/android.md#play-with-a-controller) for games. When a
foldable phone opens, the window takes the shape of the larger screen.

**It is new.** So far it only ran in Google's emulator, on no real device, and with Omarchy
and Windows 11, but not yet with a real Mac. The app isn't in the Play Store. You [build
it](docs/android.md) and put it on your own device.

In the film, the room with its monitors, the phone, the controller, the flying windows, the
sparks, the marks of the fingers and the moves of the camera are effects. What is on the
screens was recorded for real, but several times slower than it plays, because the emulator
is slow. The waiting is cut out, and the race was recorded once for each of the two screens.
Omarchy only slides to the next workspace if you turn that on. Windows ran in a virtual
machine, and the game is [SuperTuxKart](https://github.com/supertuxkart/stk-code).
[Download the film with its
sound](https://github.com/Unayung/omaportal/raw/media/omaportal-on-android.mp4).

Android is a trademark of Google LLC.

## An iPhone on your desktop

<a href="https://raw.githubusercontent.com/Unayung/omaportal/media/make-it-four.avif"><img src="https://raw.githubusercontent.com/Unayung/omaportal/media/make-it-four.avif" width="100%" alt="An Omarchy desktop with LINE from a Mac and File Explorer from Windows 11. An iPhone falls out of a ring of sparks and lands beside them. A painting is copied in its Photos app, flies across the desktop and is pasted into LINE."></a>

Your iPhone in a window of Omarchy or another Linux desktop. Click to tap, scroll, and type
on your own keyboard. Copy a photo on the phone, and paste it here or into the window of
another computer.

**It is an experiment**, so far with a single iPhone 16. The phone needs iOS 27 or newer with
Developer Mode, and a Mac with Xcode has to prepare it. It starts on a cable, and later the
same network is enough. Nothing gets installed on the phone. There is no sound yet, and an
update of iOS can break it. [How to set it up, and what doesn't work](docs/iphone.md).

In the film, the portals, the sparks, the flying painting, the glow, the labels and the moves
of the camera are effects. What happens inside the windows was recorded for real, all of it on
one desktop. The waiting is cut out, some of it plays faster, and small marks at the edges of
the windows and one icon in the bar are painted over. Windows ran in a virtual machine.
[Download the film with its
sound](https://github.com/Unayung/omaportal/raw/media/make-it-four.mp4).

iPhone, Mac, macOS and Xcode are trademarks of Apple Inc., registered in the U.S. and other
countries and regions.

## Install

Two commands on the computer that you sit at do it. The second one also installs
Omaportal on the other one and says what is left for you to do there. Nothing has to be
compiled.

### 1. Install it here

Use a Mac with Apple silicon and macOS 15 or newer, or a Wayland desktop on an x86-64 or
ARM computer with Debian 13, Ubuntu 26.04, Fedora 44, Arch Linux or something newer. As
your own user, without root, run

```sh
curl -fsSL https://github.com/Unayung/omaportal/releases/latest/download/install.sh | sh
```

On [Windows 11](docs/windows.md), run this in PowerShell instead:

```powershell
irm https://github.com/Unayung/omaportal/releases/latest/download/install.ps1 | iex
```

If something is missing, it names the command that gets it. There is also [a
package for Arch Linux](docs/install.md#as-a-package-of-arch-linux) and [a way to build
everything yourself](docs/install.md#from-source), which a Mac with an Intel processor
needs.

### 2. Let it reach the other one

The two talk over SSH, which gives you a shell on the other computer.

- On a Mac, open **System Settings → General → Sharing** and turn on **Remote Login**,
  for your account only.
- On Omarchy, press Super+Space and choose **Setup → Security → SSHD**.
- On Windows, install Omaportal first and run [`omaportal
  share`](docs/windows.md#open-its-windows-elsewhere).

### 3. Connect them

Use your account and the name of the other computer, or an SSH alias that you already
have. On a Mac, [this is how you call it](docs/install.md#on-a-mac).

```sh
omaportal setup sam@studio.local
```

It creates an SSH key if you have none, has you compare the fingerprint of the other
computer and installs Omaportal there. On a Mac, it then opens a window. Allow **Screen
& System Audio Recording** and **Accessibility** in it. No developer account is
required. [What it does in detail](docs/install.md#connect-another-computer).

If Omaportal is useful to you, a star helps other people find it.

### Update or remove it

A mirror says when one of the computers has an older Omaportal. This brings both to the
latest release:

```sh
omaportal update
```

To remove it, run `~/.local/lib/omaportal/install-linux --uninstall` on Linux. On a Mac,
move **Omaportal** from the Applications folder of your home to the Trash. On Windows,
it is under **Settings → Apps → Installed apps**. [What stays
behind](docs/install.md#upgrade-roll-back-or-uninstall).

## Try your first app

For this walkthrough, leave the other computer unlocked with an empty document open.
On a Mac, that can be TextEdit.

**With the launcher**, run `omaportal launcher`, type **TextEdit** and press
**Enter**. If it has several windows, choose one. **Ctrl+P** adds an app to
your app menu or removes it. **F1** shows all keys.

**With the SDL picker**, for graphics that the launcher can't use, select the open
TextEdit window.

```sh
OMAPORTAL_LAUNCHER=sdl omaportal launcher
```

Click inside the mirror to focus TextEdit. With Accessibility granted,
type a few words and watch them appear over there. Resizing the mirror resizes
the actual window. **Ctrl+Shift+Esc** disconnects and leaves the app open.

## Everyday controls

In an app mirror, **Super** is the Mac's Command key: **Super+C**, **Super+T**
or **Super+W** go to the app. Workspaces, launchers and media keys stay with
Linux. With **Ctrl** as well, the app gets what Linux keeps: **Ctrl+Super+1** is ⌘1
there. [Shortcuts](docs/shortcuts.md) explains who gets what, and the launcher
changes it. On Windows, [Ctrl takes that place](docs/windows.md#keys). Your Linux
input method and keyboard layout [work too](docs/typing.md).

| To do this | Use |
| --- | --- |
| Pick an existing window | The launcher lists them first. `omaportal pick` lists nothing else |
| See everything that is installed there | **Apps** in the launcher, below the windows of that computer |
| Open an app without the launcher | `omaportal app mail`, with its name or a part of it. `omaportal apps` lists them |
| Quit an app over there | **Ctrl+K** in the launcher, twice, or `omaportal quit mail` with its whole name |
| See the menu bar, system dialogs or multiple apps | `omaportal desktop` |
| Use a command from the Mac's menu bar | **Ctrl+Shift+P**, then type its name ([more](docs/shortcuts.md#find-a-menu-command)) |
| View without remote input, resize or clipboard | `omaportal desktop --view-only` |
| Show colored text as crisp as on the Mac | **Settings → Sharp colors** or `--sharp` ([more](docs/decoder.md#which-format-a-mirror-uses)) |
| Toggle fullscreen or audio | **Ctrl+Shift+Enter** or **Ctrl+Shift+M** |
| Disconnect if your desktop reserves Escape | **Ctrl+Shift+F12** |
| Add another computer or test its connection | **Computers** in the launcher |
| Let others open the windows of this computer | [`omaportal share`](docs/install.md#share-this-computer) |
| List your computers and which ones are connected | `omaportal machines`, which also [forgets one or changes the default](docs/install.md#the-computers-that-are-saved) |
| Target a saved computer explicitly | `omaportal --machine studio list` |
| See all commands and options | `omaportal --help` |

Copy and paste work both ways, with shortcuts, the right-click menu or an
app's own buttons. Pasting gives whatever you copied last on either computer.

Links in a mirrored app can open [in your Linux
browser](docs/install.md#links-in-your-linux-browser-optional).

Notifications of the Mac apps that you use here [pop up on
Linux](docs/install.md#mac-notifications-on-linux), too. A click opens the app.

Audio can include other windows of the same app, or the whole system in
desktop mode. Use `--mute` to start silently. **Settings → Clipboard and files**
controls transfers. Use `--no-clipboard` for a single session. File drops
paste into the active Mac target. Files dragged out of a Mac app, such as an
email's attachments, go wherever you drop them and stay in your Downloads
folder. Copied files are temporary until you paste them. See [Linux controls and file handling](crates/omaportal-launcher/LINUX.md).

Mirrors stream over SSH-bootstrapped QUIC by default (falling back to SSH if
UDP is blocked, or force SSH with `OMAPORTAL_TRANSPORT=ssh`) and reconnect
after network interruptions. Closing the viewer doesn't lock the Mac.

### Remote unlock (optional)

With **Screen Sharing** turned on, opening an app of a locked Mac asks for your
password there and unlocks it. That also makes the clicks on macOS's own
permission dialogs work in desktop mode. `omaportal setup` offers to turn it
on. [More about it](docs/install.md#remote-unlock-optional). `omaportal unlock
stop` locks the Mac again.

## If something goes wrong

The mirror's window, the launcher and the tray say what is wrong and, if
there is something you can do about it, offer that. A mirror continues by
itself once the other computer is back. `omaportal doctor studio` checks everything
from a terminal.

- **SSH fails.** Check the hostname, the account and your SSH agent. Verify a changed
  host key directly on the other computer before trusting it.
- **Connected but no video or input.** Unlock the Mac. Reopen the host setup,
  recheck permissions and close setup. A rebuild with an ad hoc signature
  can require granting access again. Rerun `omaportal doctor studio`.
- **Launcher fails.** Run it from a Wayland terminal and try the SDL picker.
  Check [Linux compatibility](docs/compatibility.md) and the
  [connection manager](docs/manager.md) before filing a report.

## Learn more

- [Sessions, virtual displays & remote unlock](docs/sessions.md)
- [Tray](docs/tray.md) and [technical overview](ARCHITECTURE.md)
- [Contributing and tests](CONTRIBUTING.md) and [alpha source export](docs/source.md)

## License

Omaportal's original source is licensed under the
[Mozilla Public License 2.0](LICENSE). Third-party components retain their
own licenses. See the [licensing notes](docs/licensing.md) and
[third-party notices](THIRD_PARTY_NOTICES.md).
