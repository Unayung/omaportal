# Shortcuts in app mirrors

Super is your desktop's modifier and also the Mac's Command key. In an app
mirror, Omaportal shares it, in a window or fullscreen. **Settings → Share
Super with apps** turns this off.

| You press | Who gets it |
| --- | --- |
| Super + a letter, symbol, Backspace or Delete | The Mac app |
| Super + a number, arrow, Return, Escape or function key | Linux if your desktop uses it, otherwise the Mac app |
| Super + Tab, Space, `` ` ``, H or M | Linux. On the Mac they would switch away from the app, hide it or minimize it |
| Super with Shift, Ctrl or Alt as well | Linux if your desktop uses it, otherwise the Mac app |
| **Ctrl** + Super + a key that Linux keeps | The Mac app, [without Ctrl](#what-linux-keeps): Ctrl+Super+1 arrives as ⌘1 |
| The shortcuts that switch your input method, or put two windows one above the other | Linux |
| Super + click | The Mac app |
| Super + drag, Super + scroll | Linux if your desktop uses it, otherwise the Mac app |
| Media keys, hold-to-talk and everything without Super | As in any other window |

**Super+Q** disconnects and leaves the app open. So does Super+W while the other
computer doesn't answer. **Shift+Insert** pastes and **Ctrl+Insert** copies.

### What Linux keeps

Hold **Ctrl** as well, and the app gets it. On Omarchy, Super+J puts two windows
one above the other and Super+1 goes to the first workspace. Ctrl+Super+J is ⌘J in
the app, Ctrl+Super+1 is ⌘1 and Ctrl+Super+Return is ⌘Return. Ctrl+Super+Q is ⌘Q,
which quits the app instead of only closing the mirror. With Tab, Space, `` ` ``, H
and M, the app never gets ⌘ alone: Omarchy has its own Ctrl+Super+Tab, Space and H,
and Ctrl+Super+M is ⌃⌘M in the app.

On Hyprland, this comes before what your desktop does with Ctrl and Super. In a
mirror, the app gets Omarchy's own Ctrl+Super+1 to 9, ←, →, Return and I. The
launcher [gives them back](#give-a-shortcut-to-the-other-side). There are two
exceptions:

- With Shift or Alt as well, your desktop comes first. Ctrl+Super+Shift+T is ⇧⌘T in
  the app, because nothing else uses it.
- If one of your shortcuts with Ctrl and Super works with the mouse or for as long
  as you hold it, your desktop keeps all that it has with both.

### If the other computer runs Linux

Its apps leave Super to the desktop, as yours do. So does Omaportal, apart from
what every app can do:

| You press | Who gets it |
| --- | --- |
| Super + C, V, X or A | The app. It copies, pastes, cuts or selects everything, in a terminal as well |
| Everything else with Super | Your desktop |
| Everything without Super | The app, unless your desktop uses it |

The shortcuts of the desktop over there do nothing in an app mirror.
Ctrl+Alt+Delete can't close its windows, for example.

If you sit at a Mac, ⌘ takes the place of Super. **⌘W** and **⌘Q** close the
window in front over there, as Super+W does on Omarchy, whether it is a terminal
or any other app. With other letters, ⌘ is Ctrl for the app: ⌘S saves and ⌘F
searches. What moves through text and deletes it works as in your other apps:

| You press | What happens |
| --- | --- |
| ⌘W or ⌘Q | Closes the window or dialog in front. The app can still ask about unsaved work. In a browser, ⌃W closes just the tab |
| ⌥⌘Q | Closes only the mirror, and leaves the app open |
| ⌘H or ⌘M | Hides or minimizes the mirror |
| ⌥ + ←, → or ⌫ | Goes on by a word, or deletes one |
| ⌘ + ← or → | Goes to the start or the end of the line |
| ⌘ + ↑ or ↓ | Goes to the start or the end of the text |
| ⌘ + ⌫ | Deletes everything before it in the line, in most apps |

A [whole desktop](linux-computers.md#the-whole-desktop) gets all keys as they are,
with ⌘ as Super and ⌥ as Alt.

### If you sit at Windows

The Windows key stays there, and Ctrl does what ⌘ does on a Mac. [Omaportal on
Windows](windows.md#keys) has the details.

## The toolbar

Move the pointer to the middle of the right edge. A tab appears there, and a
click on it opens the toolbar. It has fullscreen, sound, a search through the
app's menus and a keyboard to click on. It also brings the app to the front on
the Mac. A new mirror shows the tab for a few seconds.

| You press | What happens |
| --- | --- |
| **Ctrl+Shift+P** | Searches the menus |
| **Ctrl+Shift+Enter** | Fullscreen, or a window again |
| **Ctrl+Shift+M** | Sound on or off |
| **Ctrl+Shift+Esc** or **Ctrl+Shift+F12** | Disconnects |

## Find a menu command

The menu bar stays on the Mac's screen. **Ctrl+Shift+P**, or the magnifying
glass in the [toolbar](#the-toolbar), searches the menus from the mirror. Type a
part of the name and press Return. The mouse and the arrow keys work, too, and
Escape leaves. What you used last is at the top.

Next to a command is its shortcut, written as on the Mac: ⌃ is Ctrl, ⌥ is
Option (Alt), ⇧ is Shift and ⌘ is Command (Super). In app mirrors,
Super+Shift+/ opens the search as well, as it does in many Mac apps. Omarchy opens
your passwords with it, so hold Ctrl as well there.

The search covers the mirrored app, or the one in front in desktop mode. It
needs Accessibility on the Mac and Omaportal 0.3 or newer there. With an older
version, Ctrl+Shift+P goes to the Mac.

## Give a shortcut to the other side

On Hyprland, the launcher lists what your desktop does with Super. Open
**Settings → Shortcuts with Super**, search for a key or for what it does, and press
**Return** to switch between **This desktop** and **The app**. The choice is for the
apps of one Mac, and counts as soon as you are back in its window.

For all other shortcuts, and on other desktops, add `shortcut_owners` to a
computer's `settings` in `~/.config/omaportal/machines.json`. This keeps Super+K for
your desktop and sends Super+Return and Ctrl+Alt+T to the app:

```json
"shortcut_owners": {
  "super+k": "desktop",
  "super+return": "app",
  "ctrl+alt+t": "app"
}
```

Close the launcher first. An open mirror reads the file when you come back to it. A
shortcut for the app needs Super, Ctrl or Alt. With `"super+q": "app"`, Super+Q quits
the app as on a Mac, instead of only closing the mirror. If the other computer runs
Linux, it closes the window there, and so does Super+W with `"super+w": "app"`.

## What your desktop has to support

Sharing needs the `keyboard-shortcuts-inhibit` and `virtual-keyboard` Wayland
protocols. Hyprland, Sway and similar compositors have both. Hyprland also
lists its shortcuts, so Omaportal knows which ones are free. Other desktops
are asked by pressing the key for them and seeing whether it comes back.

GNOME and Plasma don't let an app hand a shortcut back. There, Linux keeps
every shortcut it uses while the mirror is a window, and the Mac gets all of
them while it is fullscreen. **Settings → Capture app shortcuts** always sends
them to the Mac, and turns sharing off on any desktop.

Omaportal holds back your desktop's shortcuts only while Super is down, alone or
with Ctrl, or the other keys of a shortcut that you gave to the Mac. It needs a
moment to do so. A letter typed within a few milliseconds of Super can still
reach Linux.
