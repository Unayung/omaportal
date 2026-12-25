# Opening windows of a Linux computer

The other computer doesn't have to be a Mac. Omaportal also opens the apps and the
desktop of a computer that runs Hyprland, such as one with Omarchy. This page says
what happens over there. Everything that isn't mentioned works as it does with a
Mac.

## What you get

| What you open | What the other computer does |
| --- | --- |
| An app or a window | The window moves to a hidden screen that is as large as your window here, and fills it. |
| `omaportal desktop` | You see the screen that is in front, as it is. |
| `omaportal desktop --virtual` | There is one more screen in the size of your window. |

Hidden screens are real ones for Hyprland, only without a display. Each mirror has
its own. Dialogs of the app come along, and other windows that it opens get a mirror
of their own. In the end, or when the connection breaks, the window goes back to its
workspace, its size and its place, even if Omaportal was killed.

## The whole desktop

You see the screen with the focus. When you go to another one with a shortcut of
that computer, such as Ctrl+Alt+Tab on Omarchy, the picture goes along. Someone who
sits there can go wherever they want without taking you with them. If a display is
unplugged, you go on with the next one, and without any display you get a screen of
your own.

In fullscreen, all shortcuts are for the other computer. Otherwise, those with
Super stay here.

`--virtual` adds a screen to the right of all others. It always has the same name,
so Omarchy gives it the same workspaces every time, with the windows that you left
there. Meanwhile, they are with the other screens.

The screen of the other computer comes on when you open its desktop. After that, it
goes dark and locks itself as if you were sitting there.

## A locked computer, or one without a desktop

You see the lock screen in the mirror, and can type your password there. That also
unlocks the computer for whoever is in front of it. Nothing else is needed for it,
unlike [with a Mac](sessions.md#the-apple-screen-sharing-control-channel).

After a restart, there is no desktop until someone logs in over there. The mirror
says so and begins as soon as that has happened.

## Things to know

- Some windows don't show up in pictures of the screen, such as those of password
  managers. You do see them in a mirror. They stay hidden from everything else, and
  from a mirror with `--view-only`.
- Hyprland has one keyboard focus and one pointer for everyone. If someone uses the
  other computer while you type in a mirror, you get in each other's way.
- An app only plays its sound here if the mirror shows that app. The whole desktop
  brings the sound of everything along. It also keeps playing over there.
- Omarchy takes a hidden screen for an external display. With the lid closed, the
  built-in display goes off as it does at a desk.
- Screens with `misc:screencopy_force_8b = false` and ten bits for each color can't
  be shown.
