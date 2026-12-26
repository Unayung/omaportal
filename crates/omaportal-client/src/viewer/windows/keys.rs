//! What the keys of a PC are for apps of a Mac.
use crate::{
    protocol::{COMMAND, CONTROL, OPTION, SHIFT},
    viewer::shortcuts::modifier,
};
use sdl3_sys::everything::*;

/// What people call the keys of ⌃, ⌥, ⇧ and ⌘ here.
pub const NAMES: [&str; 4] = ["Control+", "Alt+", "Shift+", "Ctrl+"];

/// These need Control itself. What a Mac does with Command is on Ctrl+Shift for them, as in
/// terminals of Windows.
const TERMINALS: [&str; 7] = [
    "com.apple.Terminal",
    "com.github.wez.wezterm",
    "com.googlecode.iterm2",
    "com.mitchellh.ghostty",
    "dev.warp.Warp-Stable",
    "net.kovidgoyal.kitty",
    "org.alacritty",
];

/// Apps of a Mac do with Command what others do with Ctrl. The key with the sign of Windows
/// is for Windows itself.
pub fn for_a_mac(bundle: &str, key: SDL_Keycode, held: i32) -> (SDL_Keycode, i32) {
    const BOTH: i32 = CONTROL | SHIFT;
    if TERMINALS.contains(&bundle) {
        let copies = held & BOTH == BOTH && modifier(key).is_none();
        return (key, if copies { held & !BOTH | COMMAND } else { held });
    }
    let instead = match key {
        // Both go through tabs with Control.
        SDLK_TAB | SDLK_SPACE => CONTROL,
        // A word, where Command would mean the whole line.
        SDLK_LEFT | SDLK_RIGHT | SDLK_BACKSPACE | SDLK_DELETE => OPTION,
        _ => COMMAND,
    };
    let key = match key {
        SDLK_LCTRL => SDLK_LGUI,
        SDLK_RCTRL => SDLK_RGUI,
        key => key,
    };
    let held = if held & CONTROL == 0 {
        held
    } else {
        held & !CONTROL | instead
    };
    (key, held)
}

#[test]
fn ctrl_does_what_people_know() {
    let same = |bundle, (key, held), (theirs, meant): (SDL_Keycode, i32)| {
        let (got, flags) = for_a_mac(bundle, key, held);
        assert_eq!((got.0, flags), (theirs.0, meant));
    };
    let app = |pressed, meant| same("com.apple.Safari", pressed, meant);
    app((SDLK_C, CONTROL), (SDLK_C, COMMAND));
    app((SDLK_T, CONTROL | SHIFT), (SDLK_T, COMMAND | SHIFT));
    app((SDLK_LCTRL, CONTROL), (SDLK_LGUI, COMMAND));
    app((SDLK_LCTRL, 0), (SDLK_LGUI, 0));
    app((SDLK_TAB, CONTROL | SHIFT), (SDLK_TAB, CONTROL | SHIFT));
    app((SDLK_BACKSPACE, CONTROL), (SDLK_BACKSPACE, OPTION));
    app((SDLK_LEFT, SHIFT), (SDLK_LEFT, SHIFT));
    let terminal = |pressed, meant| same("com.apple.Terminal", pressed, meant);
    terminal((SDLK_C, CONTROL), (SDLK_C, CONTROL));
    terminal((SDLK_C, CONTROL | SHIFT), (SDLK_C, COMMAND));
    terminal(
        (SDLK_LSHIFT, CONTROL | SHIFT),
        (SDLK_LSHIFT, CONTROL | SHIFT),
    );
}
