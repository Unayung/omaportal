# Shortcuts in app mirrors

Super is your desktop's modifier and also the Mac's Command key. In an app
mirror, Frostlight shares it, in a window or fullscreen. **Settings → Share
Super with Mac apps** turns this off.

| You press | Who gets it |
| --- | --- |
| Super + a letter, symbol, Backspace or Delete | The Mac app |
| Super + a number, arrow, Return, Escape or function key | Linux if your desktop uses it, otherwise the Mac app |
| Super + Tab, Space, `` ` ``, H or M | Linux. On the Mac they would switch away from the app, hide it or minimize it |
| Super with Shift, Ctrl or Alt as well | Linux if your desktop uses it, otherwise the Mac app |
| The shortcut that switches your input method | Linux |
| Super + click | The Mac app |
| Super + drag, Super + scroll | Linux if your desktop uses it, otherwise the Mac app |
| Media keys, hold-to-talk and everything without Super | As in any other window |

**Super+Q** disconnects and leaves the app open. **Shift+Insert** pastes and
**Ctrl+Insert** copies.

## Give a shortcut to the other side

Add `shortcut_owners` to a Mac's `settings` in
`~/.config/frostlight/machines.json`. This keeps Super+J and Super+K on Linux
and sends Super+Return to the Mac:

```json
"shortcut_owners": {
  "super+j": "linux",
  "super+k": "linux",
  "super+return": "mac"
}
```

Close the launcher first and open the mirror again afterwards.

## What your desktop has to support

Sharing needs the `keyboard-shortcuts-inhibit` and `virtual-keyboard` Wayland
protocols. Hyprland, Sway and similar compositors have both. Hyprland also
lists its shortcuts, so Frostlight knows which ones are free. Other desktops
are asked by pressing the key for them and seeing whether it comes back.

GNOME and Plasma don't let an app hand a shortcut back. There, Linux keeps
every shortcut it uses. **Settings → Capture app shortcuts** sends all of them
to the Mac instead, and turns sharing off on any desktop.

Frostlight holds back your desktop's shortcuts only while Super alone is down,
and needs a moment to do so. A letter typed within a few milliseconds of Super
can still reach Linux.
