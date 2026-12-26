# Omaportal on Windows

Windows 11 opens the apps and the desktops of your other computers, each app in a window
of its own. It can't [show its own windows elsewhere](#what-isnt-there-yet) yet.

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

- Other computers can't open the windows of this one.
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
there. Your settings and SSH keys stay.

## Tested so far

Installing, connecting, apps, the whole desktop, typing Chinese, copy and paste, files,
updates and removing it were tried on Windows 11 Pro for ARM (build 26300), in a virtual
machine without a graphics card and with Omarchy on the other side. The programs for
x86-64 ran there as well, because Windows on ARM can run them.

Nobody has tried an actual PC, its graphics driver or its sound yet, nor the apps of a
Mac.

## Build it yourself

Both packages come from Linux. This takes the programs of
[llvm-mingw](https://github.com/mstorsjo/llvm-mingw) on your PATH and Rust for both
processors:

```sh
rustup target add x86_64-pc-windows-gnullvm aarch64-pc-windows-gnullvm
./packaging/windows "$PWD/dist"
```

[`scripts/dev/windows`](../scripts/dev/windows) runs Cargo for one of them, also for
tests, which you then start on Windows. Only Windows can compile the shaders of the
launcher, so the folder `windows/shaders` has them ready.
[`compile.ps1`](../windows/shaders/compile.ps1) makes them again when GPUI changes.
