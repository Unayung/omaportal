# Typing with your Linux input method and layout

A mirror takes whatever you can type on Linux.

- **Input methods.** fcitx5 and IBus work as in any other app. What you are
  composing appears where the Mac app types next, with the list of candidates
  next to it. Only the result goes to the Mac.
- **Keyboard layouts.** The Mac app gets the character your key stands for,
  including dead keys, AltGr and Compose. Shortcuts follow the letter on
  the key.
- **Numeric keypad.** With Num Lock on, it types numbers.

Keep the Mac on a plain layout such as ABC while you do this. An input method
on the Mac also sees the keys that yours lets through.

To compose with the Mac's own input method instead, turn off **Settings →
Linux input method**. Then the Mac gets keys only, as if from a US keyboard.

## Limits

- The compositor needs the `text-input-v3` Wayland protocol. Hyprland, Sway,
  GNOME and Plasma have it.
- The Mac needs a host with the `text` ability. An older one gets keys only.
- Some Mac apps don't tell where they type next. The composition then appears
  where you last clicked.
