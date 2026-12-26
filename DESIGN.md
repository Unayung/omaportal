# Interface design

Omaportal should look and work like a part of the desktop. On Omarchy, that
means its theme, font, text size and corners.
[`look.rs`](crates/omaportal-session/src/look.rs) reads them in one place and
says when they change. Everywhere else, Omaportal is dark.

- Take every color, size and corner from there. Look at each change in a light
  theme, with square corners and with larger text, too.
- Some themes have a gray accent. Use it for lines and areas, and `strong()` for
  words and symbols that should stand out.
- React to events. Only pictures of windows are asked for again and again, and
  only while the launcher has the focus.
- Never change the configuration of Omarchy or Hyprland.
- Everything works from the keyboard. Next to an action, show its key.
- Say what is wrong, and offer what helps, where people look for the thing
  that is missing.

## Launcher

There is one list and one field. No tabs, no title.

- The list starts with what is open on every computer. The apps that were
  opened last, favorites, the desktop and the way to all apps follow. What
  can't be used now comes last.
- A search goes through windows, apps, computers and settings at once. It
  waits until an input method has finished a word.
- Enter opens the selected row. Escape clears the text, then goes back, then
  closes.
- The selection stays on the same thing when the list changes around it.
  Nobody should open what just took its place. Before anyone selected
  something, it is the first row that opens a window.
- The pane on the right shows the selected window live, says where it is and
  has the actions. For everything else, it explains in a sentence.
- All apps of a computer are tiles, because there are a hundred of them. What
  the pane would say is in a line below. Everything is there at first, and one
  key leaves out what came with the system.
- Name the computer whenever there is more than one.

## Mirrors

A mirror shows the app of the other computer, and nothing else that isn't
needed right now.

- The toolbar waits outside. Its handle appears when the pointer comes close,
  and for a moment in a new mirror, so that everyone knows where it is.
- What Omaportal draws in a mirror looks like the popups of the desktop. It
  covers what is below completely, because that has other colors.
- Draw in the pixels of the display, not in those of the picture. Everything
  grows with the text of the desktop and shrinks in a small window.
- Around a picture of another shape is the color of the theme. It is black in
  fullscreen.
- When the picture stops, the last one stays, dimmed. A card says what is wrong
  in one sentence. Its first button helps.
- Text that an input method composes appears where the app would write it.

## Questions

What has to be asked, such as the password of a locked computer, comes in a
small window in the middle, like the questions of the system itself.

- It has one line to type in and no buttons. Enter goes on, Escape closes it.
- It says what for, and by whose name. Around it the desktop is dimmed.
- A password never leaves the program that asks, other than through the socket
  that it was given. Caps Lock gets a warning. Input methods stay out.

## Tray

The icon has one color, which the panel chooses. Its shape tells the state.

See [Linux integration](crates/omaportal-launcher/LINUX.md) for how the
launcher and viewers work together.
