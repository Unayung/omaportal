# Omaportal on Windows

Windows 11 opens the apps and the desktops of your other computers, each app in a window
of its own. It also works the other way around: a Mac or a Linux desktop [opens the
windows of a computer with Windows](#open-its-windows-elsewhere).

## Install

This takes Windows 11 on an x86-64 or ARM processor. In PowerShell, as yourself and not
as an administrator, run

```powershell
irm https://github.com/Unayung/omaportal/releases/latest/download/install.ps1 | iex
```

This downloads the latest release for your processor, compares its checksum and puts it
into `%LOCALAPPDATA%\Programs\Omaportal`, for you only. After that, **Omaportal** is in
the Start menu, and terminals know the command `omaportal`.

- It needs the **OpenSSH Client**, which Windows 11 usually has. If yours doesn't, the
  installer says so. Add it under **Settings → System → Optional features**.
- Editions with an N in their name come without video. They need the **Media Feature
  Pack** from the same place.
- Nobody has signed the programs, so Windows may warn about them. Smart App Control can
  block them if it is on.

Without the script, download `omaportal-VERSION-windows-x86_64.tar.gz` from the same
place, or the one with `aarch64` for ARM, and compare it with `SHA256SUMS` there. Then
run this next to it:

```powershell
tar -xf omaportal-VERSION-windows-x86_64.tar.gz
powershell -ExecutionPolicy Bypass -File omaportal-VERSION-windows-x86_64\install.ps1
```

## Connect another computer

It goes like [everywhere else](install.md#connect-another-computer):

```powershell
omaportal setup sam@studio.local
```

If you have no SSH key, it creates one. The other computer gets the same version of
Omaportal. Then open **Omaportal** in the Start menu, type the name of an app and press
Enter.

- **Ctrl+P** puts the selected app into the Start menu, and takes it out again. From
  there, you can pin it to the taskbar.
- Copy and paste work both ways with text, pictures and files. Files that you drag onto a
  window arrive there, too.
- Everything follows the light or dark mode of Windows and its accent color.

Settings are in `%APPDATA%\omaportal\machines.json`, and setup has a log in
`%LOCALAPPDATA%\omaportal\setup.log`.

## Open its windows elsewhere

File Explorer next to your Linux windows takes two commands. On the computer with
Windows, run

```powershell
omaportal share
```

It turns on the SSH server that comes with Windows, for which it asks you and then
Windows asks for an administrator. After that, it shows what to type on the other
computer, such as

```sh
omaportal setup sam@pc.local
```

along with the fingerprint that you compare there. Setup asks for the password of your
account on Windows once. Nobody can sign in over SSH with a PIN or a passkey. If your
account has no other password, setup shows a line that begins with `omaportal share`.
Run that on Windows instead, and it accepts the key of the other computer.

The server isn't only for your account. Whoever knows the password of another one on that
computer can sign in there, too, so all of them need a good one. A key that one
administrator accepts lets its owner in as each of them.

Windows lets nobody in on a network that it takes for a public one, unless somebody has
changed that rule in its firewall. `omaportal share` tells you if yours is one. If it is
your own, choose **Private network** in its properties under **Settings → Network &
internet**.

### What you get

| What you open | What Windows does |
| --- | --- |
| An app or a window | The window goes to the lower right corner of the screen and keeps the size of your window |
| `omaportal desktop` | You see the main screen, as it is |

- Menus and dialogs come along, also where they are larger than the window. Other
  windows that the app opens get a mirror of their own.
- All keys go there as you press them, and your own input method works. Copy and paste
  work both ways with text, pictures and files.
- In the end, or when the connection breaks, the window goes back to its place and its
  size.
- Somebody has to be signed in to Windows, and the screen can't be locked. A mirror waits
  for that and then begins by itself. The screen stays on for as long as a mirror is open.

### What Windows doesn't allow

A program that runs as an administrator takes no input from others, and so do the
questions of Windows whether something may change the computer. Both need somebody who
sits there. A mirror says so when one of them is in the way. The launcher can't quit such
a program, either.

## Keys

The Windows key belongs to Windows. Only a [whole
desktop](linux-computers.md#the-whole-desktop) in fullscreen gets it.

Apps of Linux get all other keys as you press them. For apps of a Mac, **Ctrl** does what
⌘ does there:

| You press | The Mac app gets |
| --- | --- |
| Ctrl + a letter, number or symbol | ⌘ with it. Ctrl+C copies, Ctrl+W closes a tab |
| Ctrl + ←, →, Backspace or Delete | ⌥ with it, which goes on by a word or deletes one |
| Ctrl + Tab or Space | ⌃ with it |
| Alt + any key | ⌥ with it |
| Ctrl + any key, in a terminal | ⌃ with it. Ctrl+C stops a program |
| Ctrl + Shift + any key, in a terminal | ⌘ with it. Ctrl+Shift+C copies |

The [shortcuts of the window itself](shortcuts.md#the-toolbar) are the same as on Linux,
except for one. Ctrl+Shift+Esc opens the Task Manager, so **Ctrl+Shift+F12** disconnects.
Alt+F4 closes the window here and leaves the app open there.

## What isn't there yet

- The apps of Windows make no sound on your other computers. Their notifications and the
  commands of their menus don't show up there, and files can't be dragged out of them.
- Nothing on Windows tells you that a window is open elsewhere, other than its place in
  the corner.
- `--virtual` for a screen of your own.
- A locked Mac can't be [unlocked from here](install.md#remote-unlock-optional).
- The [tray](tray.md), [notifications of a Mac](install.md#mac-notifications-on-linux) and
  the connection that waits in the background are missing. Each window signs in by
  itself, so it takes a moment longer to open.
- The processor decodes the video, always as H.264. Your graphics card only shows it.
- Two fingers on a touchpad scroll like a mouse wheel.

## Update or remove it

```powershell
omaportal update
```

brings this computer and the others to the latest release. Windows that are open go on
with the version that they have.

To remove it, close its windows and choose **Uninstall** under **Settings → Apps →
Installed apps → Omaportal**. That takes the apps out of the Start menu that you put
there. Your settings and SSH keys stay, and so does the SSH server. To turn that one off,
run this as an administrator:

```powershell
Stop-Service sshd
Set-Service sshd -StartupType Disabled
```

## Tested so far

Everything here was tried on Windows 11 Pro for ARM (build 26300), in a virtual machine
without a graphics card.

- **Omarchy's windows on Windows:** installing, connecting, apps, the whole desktop,
  typing Chinese, copy and paste, files, updates and removing it. The programs for x86-64
  ran there as well, because Windows on ARM can run them.
- **Windows' windows on Omarchy:** File Explorer, Notepad, Paint, Calculator, Settings and
  Edge with their menus and dialogs, the whole desktop, typing Chinese, copy and paste,
  files, and connecting again after a break.
- **A Mac's windows on Windows:** installing Omaportal on a Mac that already knew the key
  of this Windows, the launcher, Calculator and Dictionary with keyboard and mouse, and
  Chinese text. Nobody has given a Mac's password or its permissions from there yet.
- **Windows' windows on a Mac:** connecting, the picture of Notepad and of the whole
  desktop, and Paint: opening it from the launcher, drawing, menus, shortcuts, typing
  English, saving, and changing the size of its window. Nobody has used another app or
  typed Chinese from there yet.

Between a Mac and Windows, copy and paste, files and UDP are still untested. Nobody has
tried an actual PC, its graphics driver or its sound yet.

## Build it yourself

Both packages come from Linux. This takes the programs of
[llvm-mingw](https://github.com/mstorsjo/llvm-mingw) and `nasm` on your PATH, and Rust
for both processors:

```sh
rustup target add x86_64-pc-windows-gnullvm aarch64-pc-windows-gnullvm
./packaging/windows "$PWD/dist"
```

[`scripts/dev/windows`](../scripts/dev/windows) runs Cargo for one of them, also for
tests, which you then start on Windows. Only Windows can compile the shaders of the
launcher, so the folder `windows/shaders` has them ready.
[`compile.ps1`](../windows/shaders/compile.ps1) makes them again when GPUI changes.
