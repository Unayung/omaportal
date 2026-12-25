# Interface design

Omaportal should look and work like a part of the desktop. On Omarchy, that
means its theme, font, text size and corners.
[`look.rs`](crates/omaportal-session/src/look.rs) reads them in one place and
says when they change. Everywhere else, Omaportal is dark.

- Take every color, size and corner from there. Look at each change in a light
  theme, with square corners and with larger text, too.
- React to events. Only pictures of windows are asked for again and again, and
  only while the launcher has the focus.
- Never change the configuration of Omarchy or Hyprland.
- Everything works from the keyboard. Next to an action, show its key.
- Say what is wrong, and offer what helps, where people look for the thing
  that is missing.

## Launcher

There is one list and one field. No tabs, no title.

- The list starts with what is open on every computer. Favorites, the desktop
  and the way to everything else follow. What can't be used now comes last.
- A search goes through windows, apps, computers and settings at once. It
  waits until an input method has finished a word.
- Enter opens the selected row. Escape clears the text, then goes back, then
  closes.
- The selection stays on the same thing when the list changes around it.
  Nobody should open what just took its place. Before anyone selected
  something, it is the first row that opens a window.
- The pane on the right shows the selected window live, says where it is and
  has the actions. For everything else, it explains in a sentence.
- Name the computer whenever there is more than one.

See [Linux integration](crates/omaportal-launcher/LINUX.md) for how the
launcher and viewers work together.
