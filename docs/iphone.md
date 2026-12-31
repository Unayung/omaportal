# Control an iPhone from Linux

Omaportal can show an iPhone in a window on Omarchy or another Linux desktop, and takes
your pointer and keyboard there. The phone hangs on a cable of that computer the first
time, and later the same network is enough. Nothing gets installed on the phone.

**It is an experiment.** It uses what Xcode uses since iOS 27 to show a phone. Apple
doesn't document that, so an update of iOS can break it. It ran with one iPhone 16 and
iOS 27.2.1.

## What it takes

1. An iPhone with iOS 27 or newer, with **Settings → Privacy & Security → Developer Mode**
   turned on. The switch appears once the phone was connected to a Mac with Xcode. The
   phone warns you that this makes it less secure, so turn it off when you are done with
   this.
2. A Mac with Xcode, which puts Apple's tools for developers on the phone when you connect
   it there. The phone forgets them each time it restarts.
3. `usbmuxd` on the computer with Linux. On Omarchy, run `omarchy pkg add usbmuxd`.

Connect the phone, unlock it and tap **Trust**. Then open the launcher and choose
**Computers → Add a computer or an iPhone → iPhone**.

**Screen** shows the phone as it is, and **Apps** has what is on its home screen. They all
open in the same window, because the phone has only one screen.

## Without the cable

Open the window of the phone while it is on the cable, and unlock the phone. Then the two
make keys for each other. From now on you can take the cable off, and the picture comes
back over the network.

- Both have to be in the same network. Those for guests often keep devices apart.
- Wake the phone if it can't be found.
- Each computer needs the cable once, for keys of its own.
- What goes over the network is encrypted, and nothing but the phone from the cable gets
  what you type.
- `omaportal machines` says "Cable, Wi-Fi" when it is ready. Remove the phone in the
  launcher, and its keys are gone from this computer.

## Fingers and keys

| Do this | and there it is |
| --- | --- |
| Click | A tap |
| Click with the right button | A long press |
| Click with the middle button, or Ctrl+Super+H | Back to the home screen |
| Drag up from the bar at the bottom | Back to the home screen, or all open apps if you wait before you let go |
| Drag | A swipe |
| Scroll | A swipe that starts where the pointer is |
| Super and a letter | ⌘ and that letter, such as ⌘A |

Type with your own input method, or switch between those of the phone with Ctrl+Space. The
phone hides its own keyboard while the window is open. One from another app can still come up,
even for a menu.

**The phone has to be unlocked**, and only you can do that, at the phone. Until then your
keys stay here. The phone would take them for its passcode.

## Copy and paste

Whatever you copy on the phone while its window is open can be pasted here: text, links and
pictures. In Photos, that is **Share → Copy Photo**, for several of them as well. Pictures
arrive as files, as a JPEG if the phone has one, so they go into folders, chats and windows of
other computers. All that you copy at once may have up to 64 MiB. Secrets stay on the phone, if
the app marks them as such.

A Mac with the same Apple Account hears about each copy, too, as long as **Handoff** is on.
If an app there keeps a history of the clipboard, macOS fetches the whole picture from the
phone for it. Nothing can be pasted on that Mac until it is there, which can take half a
minute. Turn off **Handoff** on the Mac if that gets in your way.

Super+V pastes what you copied here, which can be text, a picture or files with pictures. It
stays on the clipboard of the phone. **Paste** in a menu of the phone only knows that one.

## Not tried yet

These are built in, but nobody has tried them with a phone so far:

- Dragging, also from the bar at the bottom.
- Copying text and links on the phone, or several pictures at once.
- Pasting a picture into the phone.
- Typing with an input method of your computer.

If one of them fails, [tell us](https://github.com/Unayung/omaportal/issues).

## What doesn't work

- Sound.
- Apps in landscape. The picture stays upright, and they lie on their side.
- Copying videos, or files that aren't pictures.
- Notifications.
- A phone on the cable of another computer.
- The camera and the microphone of the computer in apps of the phone.

iPhone, Mac, macOS and Xcode are trademarks of Apple Inc., registered in the U.S. and other
countries and regions.
