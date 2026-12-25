# Omaportal

The primary task is opening an app that runs on another computer. A saved
shortcut should get the user back to the right computer and app without another
search. If several windows match, let the user choose. Desktop streaming covers
the menu bar, system dialogs and workflows that cross app boundaries.

macOS, Omarchy and Windows are meant to be equals: each of them can open the
windows of the others, and can let the others open its own. The two halves
don't know what system is on the other side. They only know what it offers.
[The README](README.md) says which halves exist.

Both ends share one login of the computer that runs the app. Keep the
destination, connection state and control permissions visible. Window previews
stay in memory. Closing the launcher must leave independent viewers running.

See the [first app walkthrough](README.md) and [interface design](DESIGN.md).
