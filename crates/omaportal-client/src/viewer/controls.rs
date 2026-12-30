use super::{
    Options,
    display::{Display, Overlays},
    keys::{Keyboard, keypad, mac_key, mods, pc_key},
    links,
    menu::{self, Outcome},
    overlay::{Action, Action::*, Banner, BannerAction, BannerKind, Bar, List},
    scroll::Scroll,
    shortcuts::{Shortcuts, Trigger, Verdict, modifier},
    stream::Sender,
    system,
    typing::{Caret, Draft, Stroke, Typing, string, stroke, types},
};
use crate::local;
use crate::protocol::{COMMAND, CONTROL, Command, Phase, SHIFT};
use anyhow::Result;
use sdl3_sys::everything::*;
use std::{
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

// Pointer travel that turns a Super+click into the desktop's window drag.
const WINDOW_DRAG: f32 = 6.;
// How far a drag may leave the window and still belong to the Mac app.
const OVERSHOOT: f64 = 16.;
// The menu bar's share of a Mac screen, in pointer units. A little generous.
const MENU_BAR: i32 = 65_535 / 25;
const UNLOCK_POINTER_RETRY: Duration = Duration::from_secs(1);
const UNLOCK_POINTER_WRITE_TIMEOUT: Duration = Duration::from_millis(50);

fn rfb_button_bit(button: u8) -> u8 {
    match button {
        1 => 1,
        2 => 2,
        3 => 4,
        _ => 0,
    }
}

struct UnlockPointer {
    path: PathBuf,
    stream: Option<local::Stream>,
    retry_after: Option<Instant>,
    mask: u8,
    last: (u16, u16),
}

impl UnlockPointer {
    fn new(options: &Options, allowed: bool) -> Option<Self> {
        if !allowed
            || !options.uses_main_display()
            || options.machine.id.is_empty()
            || std::env::var("OMAPORTAL_UNLOCK_INPUT").as_deref() == Ok("0")
        {
            return None;
        }
        let path = crate::connection::client::directory()
            .ok()?
            .join(format!("unlock-{}.sock", options.machine.id));
        Some(Self::with_path(path))
    }

    fn with_path(path: PathBuf) -> Self {
        Self {
            path,
            stream: None,
            retry_after: None,
            mask: 0,
            last: (0, 0),
        }
    }

    fn connect(&mut self) -> Option<&mut local::Stream> {
        if self.stream.is_some() {
            return self.stream.as_mut();
        }
        if self
            .retry_after
            .is_some_and(|until| Instant::now() < until)
        {
            return None;
        }
        let connected = crate::connection::client::socket_file(&self.path)
            .ok()
            .and_then(|_| local::connect(&self.path).ok())
            .and_then(|stream| {
                crate::connection::client::check_peer(&stream).ok()?;
                stream
                    .set_write_timeout(Some(UNLOCK_POINTER_WRITE_TIMEOUT))
                    .ok()?;
                Some(stream)
            });
        if let Some(stream) = connected {
            self.retry_after = None;
            self.stream = Some(stream);
            self.stream.as_mut()
        } else {
            self.retry_after = Some(Instant::now() + UNLOCK_POINTER_RETRY);
            None
        }
    }

    fn send(&mut self, mask: u8, x: u16, y: u16) -> bool {
        let had_stream = self.stream.is_some();
        let line = format!("P {mask} {x} {y}\n");
        for attempt in 0..2 {
            let Some(stream) = self.connect() else {
                return false;
            };
            if stream.write_all(line.as_bytes()).is_ok() {
                return true;
            }
            self.stream = None;
            if attempt == 0 && had_stream && self.mask == 0 {
                // Retry once in case the unlock service restarted its socket.
                self.retry_after = None;
                continue;
            }
            self.mask = 0;
            self.retry_after = Some(Instant::now() + UNLOCK_POINTER_RETRY);
            return false;
        }
        false
    }

    fn button(&mut self, button: u8, down: bool, nx: i32, ny: i32) -> bool {
        let bit = rfb_button_bit(button);
        if bit == 0 {
            return false;
        }
        let (x, y) = (nx.clamp(0, 65_535) as u16, ny.clamp(0, 65_535) as u16);
        if down {
            if self.mask == 0 && !self.send(0, x, y) {
                return false;
            }
            let next = self.mask | bit;
            if self.send(next, x, y) {
                self.mask = next;
                self.last = (x, y);
                true
            } else {
                false
            }
        } else {
            if self.mask & bit == 0 {
                return false;
            }
            let next = self.mask & !bit;
            self.mask = next;
            self.last = (x, y);
            let _ = self.send(next, x, y);
            true
        }
    }

    fn drag(&mut self, nx: i32, ny: i32) -> bool {
        if self.mask == 0 {
            return false;
        }
        let (x, y) = (nx.clamp(0, 65_535) as u16, ny.clamp(0, 65_535) as u16);
        self.last = (x, y);
        self.send(self.mask, x, y)
    }

    fn release_all(&mut self) {
        if self.mask != 0 {
            let (x, y) = self.last;
            self.mask = 0;
            let _ = self.send(0, x, y);
        }
    }
}

impl Drop for UnlockPointer {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// Points on the Mac for a step of the wheel.
const STEP: f64 = 36.;
/// The longest that an app coasts after a flick.
const COASTS: Duration = Duration::from_secs(2);

// The Mac accepts whole points, but a high-resolution wheel or touchpad can
// send a long sequence of events smaller than one point each.
#[derive(Default)]
struct WheelMotion {
    vertical: f64,
    horizontal: f64,
    modifiers: i32,
}

impl WheelMotion {
    fn points(&mut self, y: f64, x: f64, modifiers: i32) -> (i32, i32) {
        fn axis(remainder: &mut f64, delta: f64) -> i32 {
            let points = delta * STEP + *remainder;
            let whole = points.round_ties_even();
            *remainder = points - whole;
            whole as i32
        }
        if modifiers != self.modifiers {
            *self = Self::default();
            self.modifiers = modifiers;
        }
        (axis(&mut self.vertical, y), axis(&mut self.horizontal, x))
    }
}

/// How long an app may take to open a link after a click.
const LINK_WAIT: Duration = Duration::from_secs(25);
/// How long a new mirror shows where its toolbar is.
const GREETING: Duration = Duration::from_secs(4);

pub struct Controls {
    pub bar: Bar,
    pub keyboard: Keyboard,
    pub banner: Option<Banner>,
    acted: Option<Instant>,
    pub menu: menu::Menu,
    pub local_cursor: bool,
    pub allowed: bool,
    bench: bool,
    began: Option<Instant>,
    // The pointer is close to the toolbar.
    close: bool,
    local_buttons: u32,
    drops: Vec<std::path::PathBuf>,
    dragging: bool,
    // What the Mac app drags, and whether that has left the window.
    files: Option<String>,
    outside: bool,
    wheel: WheelMotion,
    // Fingers are scrolling something on the Mac.
    rolling: bool,
    // It goes on without them since then.
    coasting: Option<Instant>,
    shortcut: Option<SDL_Keycode>,
    held_modifiers: SDL_Keymod,
    omarchy: bool,
    capture: bool,
    // Shares Super with the desktop. None if every key we see is the Mac's.
    shortcuts: Option<Shortcuts>,
    // The desktop has Super until it is released.
    yielded: bool,
    // When the desktop got a button or a turn of the wheel.
    lent_button: Option<Instant>,
    lent_wheel: Option<Instant>,
    // A turn of the wheel the desktop will want once it listens again.
    desktop_scroll: Option<(Instant, i32)>,
    // A Super+click for the Mac, or the start of the desktop's window drag.
    super_press: Option<SDL_MouseButtonEvent>,
    grab: Option<bool>,
    unlock_pointer: Option<UnlockPointer>,
    // None if the desktop's input method stays out of it.
    typing: Option<Typing>,
    // The only app that is shown. None for a whole desktop.
    bundle: Option<String>,
}
#[derive(Default)]
pub struct Change {
    pub action: Option<Action>,
    pub repaint: bool,
    pub resized: bool,
}
// Whatever the desktop makes of a button or scroll that it got comes back at once.
fn returned(lent: Option<Instant>) -> bool {
    lent.is_some_and(|at| at.elapsed() < Duration::from_millis(100))
}
fn shortcut(k: SDL_Keycode, held: i32) -> Option<Action> {
    if held & CONTROL == 0 || held & SHIFT == 0 {
        return None;
    }
    match k {
        SDLK_P => Some(Menu),
        SDLK_M => Some(Mute),
        SDLK_RETURN => Some(Fullscreen),
        SDLK_ESCAPE | SDLK_F12 => Some(Disconnect),
        _ => None,
    }
}
pub(super) fn wait_event(timeout: i32) -> Option<SDL_Event> {
    unsafe {
        let mut e = std::mem::zeroed();
        SDL_WaitEventTimeout(&mut e, timeout).then_some(e)
    }
}
pub(super) fn closes(e: SDL_Event) -> bool {
    unsafe {
        match SDL_EventType(e.r#type) {
            SDL_EVENT_QUIT | SDL_EVENT_WINDOW_CLOSE_REQUESTED => true,
            SDL_EVENT_KEY_DOWN => {
                matches!(shortcut(e.key.key, mods(e.key.r#mod)), Some(Disconnect))
            }
            _ => false,
        }
    }
}
// Discard offline input. Never replay clicks or keystrokes after reconnect.
pub(super) fn discard_pending() -> bool {
    // wait_event(0) stops at any SDL_EVENT_POLL_SENTINEL left behind by a prior
    // wait_event(timeout > 0), leaving events queued after the sentinel undrained.
    unsafe {
        SDL_PumpEvents();
        let mut e = std::mem::zeroed();
        let mut closed = false;
        while SDL_PeepEvents(&mut e, 1, SDL_GETEVENT, SDL_EVENT_FIRST.0, SDL_EVENT_LAST.0) > 0 {
            closed |= closes(e);
        }
        closed
    }
}
impl Controls {
    pub fn new(allowed: bool, options: &Options, muted: bool) -> Self {
        let settings = &options.machine.settings;
        let app = options.target.window().is_some();
        let share = app && allowed && !options.bench && settings.smart_shortcuts;
        Self {
            bar: Bar {
                app,
                phone: options.machine.is_phone(),
                menu: false,
                expanded: !options.bench && !app,
                near: false,
                muted,
                keyboard: settings.keyboard,
                full: false,
                hover: None,
            },
            keyboard: Keyboard {
                open: settings.keyboard,
                ..Default::default()
            },
            banner: None,
            acted: None,
            menu: menu::Menu::new(options.used.clone()),
            local_cursor: false,
            allowed,
            bench: options.bench,
            began: None,
            close: false,
            local_buttons: 0,
            drops: vec![],
            dragging: false,
            files: None,
            outside: false,
            wheel: WheelMotion::default(),
            rolling: false,
            coasting: None,
            shortcut: None,
            held_modifiers: SDL_KMOD_NONE,
            omarchy: settings.omarchy_shortcuts,
            capture: app && settings.capture_shortcuts,
            shortcuts: (share && !settings.capture_shortcuts)
                .then(|| Shortcuts::new(&options.machine)),
            yielded: false,
            lent_button: None,
            lent_wheel: None,
            desktop_scroll: None,
            super_press: None,
            grab: None,
            unlock_pointer: UnlockPointer::new(options, allowed),
            typing: (allowed && !options.bench && settings.input_method).then(Typing::default),
            bundle: app.then(|| options.target.bundle().unwrap_or_default().into()),
        }
    }
    pub fn set_caret(&mut self, d: &Display, caret: Caret) -> bool {
        if let Some(t) = &mut self.typing {
            t.found(caret);
        }
        self.show_draft(d);
        self.typing
            .as_ref()
            .is_some_and(|t| !t.draft.text.is_empty())
    }
    // Whoever gets the text says where the input method puts its candidates.
    fn show_draft(&self, d: &Display) {
        if let Some(list) = self.menu.view() {
            let caret = list.caret(List::bounds(d.window_size()));
            d.compose(&Draft::default(), caret);
        } else if let Some(t) = &self.typing {
            d.compose(&t.draft, t.place(d));
        }
    }
    pub fn overlays(&self) -> Overlays {
        Overlays {
            bar: self.bar,
            keyboard: self.keyboard,
            banner: self.banner,
            commands: self.menu.view(),
        }
    }
    pub fn set_blocked(&mut self, kind: Option<BannerKind>) -> bool {
        let next = kind.map(|kind| Banner {
            kind,
            hover: self.banner.filter(|b| b.kind == kind).and_then(|b| b.hover),
        });
        if self.banner == next || kind.is_none() && self.about_link() {
            return false;
        }
        self.banner = next;
        true
    }
    fn about_link(&self) -> bool {
        self.banner.is_some_and(|b| b.kind == BannerKind::Link)
    }
    // Something was done with the app. It may open a link now, and the last
    // one was fine here.
    fn act(&mut self) {
        self.acted = Some(Instant::now());
        if self.about_link() {
            self.banner = None;
        }
    }
    /// The app opened a link. One page for each thing done here, so that the
    /// Mac can't open any by itself.
    pub fn open_link(&mut self, tx: &Sender, link: &str) -> Result<bool> {
        let asked = self.acted.take().is_some_and(|at| at.elapsed() < LINK_WAIT);
        if !asked || !links::open(link) {
            tx.send(Command::Link(2))?;
            return Ok(false);
        }
        let hover = None;
        self.banner.get_or_insert(Banner {
            kind: BannerKind::Link,
            hover,
        });
        Ok(true)
    }
    fn key_modifiers(&mut self, k: &SDL_KeyboardEvent) -> i32 {
        let key = modifier(k.key).unwrap_or(SDL_KMOD_NONE);
        if k.down {
            self.held_modifiers.0 |= key.0;
        } else {
            // Focus can arrive with Super held and not say which one.
            for pair in [SDL_KMOD_SHIFT, SDL_KMOD_CTRL, SDL_KMOD_ALT, SDL_KMOD_GUI] {
                if key.0 & pair.0 != 0 {
                    self.held_modifiers.0 &= !pair.0;
                }
            }
        }
        self.yielded &= self.held_modifiers.0 & SDL_KMOD_GUI.0 != 0;
        let mut flags = mods(k.r#mod);
        let super_held = self.held_modifiers.0 & SDL_KMOD_GUI.0 != 0;
        // Omarchy sends Super+A/C/X/V as a Ctrl modifier mask without a
        // Ctrl press. SDL Wayland sets both Ctrl bits for a mask-only Ctrl.
        // Keep physical Ctrl+C (interrupt) and modified chords intact.
        // Dictation and clipboard tools paste the same way.
        if (self.omarchy || self.shortcuts.is_some())
            && self.bar.app
            && matches!(k.key, SDLK_A | SDLK_C | SDLK_X | SDLK_V)
            && self.held_modifiers.0 & SDL_KMOD_CTRL.0 == 0
            && (super_held || k.r#mod.0 & SDL_KMOD_CTRL.0 == SDL_KMOD_CTRL.0)
            && flags & !COMMAND == CONTROL
        {
            flags = COMMAND;
        }
        // Restoring the compositor mask can leave the opposite GUI bit set
        // on the final Super release even though neither key is down.
        if (self.omarchy || self.shortcuts.is_some())
            && self.bar.app
            && !k.down
            && key.0 & SDL_KMOD_GUI.0 != 0
            && !super_held
        {
            flags &= !COMMAND;
        }
        flags | self.shared_modifiers()
    }
    // Lending the desktop a key leaves SDL with that keyboard's modifiers.
    fn shared_modifiers(&self) -> i32 {
        if self.shortcuts.is_some() {
            mods(self.held_modifiers)
        } else {
            0
        }
    }
    fn modifiers(&self, tx: &Sender) -> i32 {
        let held = mods(unsafe { SDL_GetModState() }) | self.shared_modifiers();
        self.meant(tx, SDLK_UNKNOWN, held).1
    }
    /// What was pressed, as the app over there knows it.
    fn meant(&self, tx: &Sender, key: SDL_Keycode, held: i32) -> (SDL_Keycode, i32) {
        match &self.bundle {
            Some(bundle) if !tx.linux() => system::for_a_mac(bundle, key, held),
            _ => (key, held),
        }
    }
    // Super belongs to us until another modifier joins it or the desktop
    // starts moving windows with it.
    fn holds_super(&self) -> bool {
        !self.yielded && self.shared_modifiers() == COMMAND
    }
    // Whether the desktop has the shortcuts back, except for some of the Mac's.
    fn holds_shortcut(&self, s: &Shortcuts) -> bool {
        self.holds_super() || !self.yielded && s.claims(self.shared_modifiers())
    }
    pub fn dispatch(
        &mut self,
        d: &Display,
        tx: &Sender,
        event: Option<SDL_Event>,
    ) -> Result<Change> {
        if self.shortcuts.is_some() && !d.shares_shortcuts() {
            self.shortcuts = None;
        }
        self.keyboard.pc = tx.linux() && !cfg!(target_os = "macos");
        if let Some(s) = &mut self.shortcuts {
            s.linux = tx.linux() && system::KEEPS_SHORTCUTS;
        }
        if self.allowed && !self.bench && self.bar.app {
            tx.ask_for_links()?;
        }
        let menu = self.allowed && !self.bench && tx.has_menus();
        let told = std::mem::replace(&mut self.bar.menu, menu) != menu;
        // An older host has no use for text, so keep the keys coming.
        let listen = self.menu.is_open() || self.typing.is_some() && tx.takes_text();
        if d.listening() != listen {
            d.listen(listen);
            if listen && !self.menu.is_open() {
                self.send(tx, Command::Caret)?;
            }
        }
        let scrolls = d.scrolls();
        // SDL says the same about these, only less.
        let event = event.filter(|e| {
            scrolls.is_none() || SDL_EventType(unsafe { e.r#type }) != SDL_EVENT_MOUSE_WHEEL
        });
        for scroll in scrolls.unwrap_or_default() {
            let (mut x, mut y) = (0., 0.);
            unsafe { SDL_GetMouseState(&mut x, &mut y) };
            self.on_scroll(d, tx, scroll, (x, y))?;
        }
        let mut change = if let Some(event) = event {
            self.handle(d, tx, event)?
        } else {
            Change::default()
        };
        change.repaint |= told;
        let began = *self.began.get_or_insert_with(Instant::now);
        let near = self.close || began.elapsed() < GREETING;
        change.repaint |= std::mem::replace(&mut self.bar.near, near) != near;
        if let Some(s) = &self.shortcuts
            && let Some((_, steps)) = self
                .desktop_scroll
                .take_if(|(at, _)| at.elapsed() > s.scroll_delay())
        {
            d.lend_wheel(steps);
            self.lent_wheel = Some(Instant::now());
        }
        // Wayland confirms fullscreen asynchronously. Compositor shortcuts
        // can also change it independently of our fullscreen button.
        let full = d.full();
        let wanted = match &self.shortcuts {
            Some(s) => system::KEEPS_SHORTCUTS && self.holds_shortcut(s),
            None => self.capture || full,
        };
        let grab = self.allowed && !self.bench && wanted;
        if self.grab != Some(grab) {
            change.repaint |= d.keyboard_grab(grab);
            self.grab = Some(grab);
        }
        change.repaint |= self.bar.full != full || d.expire_grab_notice();
        self.bar.full = full;
        Ok(change)
    }
    fn pointer(&self, d: &Display, tx: &Sender, x: f32, y: f32, drag: bool) -> Result<bool> {
        let Some((x, y)) = d.pointer(x, y, drag) else {
            return Ok(false);
        };
        if self.allowed {
            tx.send(Command::Move(x, y, self.modifiers(tx)))?;
        }
        Ok(true)
    }
    fn send(&self, tx: &Sender, cmd: Command) -> Result<()> {
        if self.allowed {
            tx.send(cmd)
        } else {
            Ok(())
        }
    }
    fn let_go(&self, tx: &Sender) -> Result<()> {
        if self.allowed { tx.let_go() } else { Ok(()) }
    }
    fn clear_hover(&mut self) {
        self.close = false;
        self.bar.hover = None;
        if let Some(banner) = &mut self.banner {
            banner.hover = None;
        }
        self.keyboard.hover = None;
    }
    /// The Mac app began to drag files.
    pub fn drag_files(&mut self, d: &Display, tx: &Sender, label: String) -> Result<()> {
        if self.dragging {
            self.files = Some(label);
            // A quick hand is out of the window before the Mac notices.
            if self.outside {
                self.maybe_drag_out(d, tx)?;
            }
        }
        Ok(())
    }
    fn maybe_drag_out(&mut self, d: &Display, tx: &Sender) -> Result<()> {
        // Older Macs find out by themselves, and send nothing if it is text.
        let told = tx.tells_drags();
        if !self.dragging || !self.allowed || !tx.transfers() || told && self.files.is_none() {
            return Ok(());
        }
        self.dragging = false;
        let delivery = tx.drag_out()?;
        let label = self.files.take();
        if !label.is_some_and(|label| d.drag_out(&label, &delivery)) {
            delivery.over(true);
        }
        Ok(())
    }
    fn on_key(
        &mut self,
        d: &Display,
        tx: &Sender,
        mut k: SDL_KeyboardEvent,
        change: &mut Change,
    ) -> Result<()> {
        k.key = keypad(k.key, k.r#mod);
        let held = self.key_modifiers(&k);
        let shared = self.shortcuts.as_ref().filter(|_| !self.yielded);
        let passed = shared.and_then(|s| s.passed(&k, held));
        let ours = shortcut(k.key, held).filter(|a| *a != Menu || self.bar.menu);
        let ours = ours.filter(|_| passed.is_none());
        let flags;
        (k.key, flags) = match passed {
            Some(flags) => (k.key, flags),
            None => self.meant(tx, k.key, held),
        };
        if passed.is_some() && k.down && !k.repeat {
            self.let_ctrl_go(tx, flags)?;
        }
        let listening = k.down && d.listening();
        let typed = (listening && types(k.key)).then(|| d.typed()).flatten();
        let composing = system::sees_used_keys() && self.composing();
        let stroke = if listening {
            stroke(k.key, flags, typed.clone(), composing)
        } else {
            Stroke::Key
        };
        // Super+Q closes the window over there if that computer runs Linux.
        let taken = self.allowed && tx.linux() && flags == COMMAND
            || passed.is_some()
            || self.shortcuts.as_ref().is_some_and(|s| s.taken(&k, flags));
        let key = k.key;
        if self.bar.app && k.down && k.key == SDLK_Q && flags & COMMAND != 0 && !taken {
            change.action = Some(Disconnect);
        } else if self.shortcut == Some(k.key) {
            if !k.down {
                self.shortcut = None
            }
        } else if k.down
            && !k.repeat
            && let Some(a) = ours
        {
            change.action = Some(a);
            self.shortcut = Some(k.key);
        } else if let Some(s) = &mut self.shortcuts
            && !self.yielded
            && passed.is_none()
            && s.route(&mut k, flags, Instant::now(), |raw, held| {
                d.lend_key(key, raw, held)
            }) == Verdict::Consumed
        {
            // The desktop's, unless it hands the key back.
        } else if self.menu.is_open() {
            if k.down && stroke != Stroke::Taken {
                let outcome = match typed {
                    Some(text) if flags & !SHIFT == 0 => {
                        self.menu.insert(&text);
                        Outcome::Changed
                    }
                    _ => self.menu.press(k.key, flags),
                };
                self.shortcut = (!self.menu.is_open()).then_some(k.key);
                self.follow(tx, outcome)?;
            }
        } else if k.key == SDLK_SLASH
            && k.down
            && flags == COMMAND | SHIFT
            && self.bar.app
            && self.bar.menu
        {
            // Where a Mac searches its menus, too.
            change.action = Some(Menu);
            self.shortcut = Some(k.key);
        } else if k.key == SDLK_INSERT && k.down && matches!(flags, SHIFT | CONTROL) {
            // A Mac has no Insert key. Dictation and clipboard tools use it to
            // paste.
            self.shortcut = Some(k.key);
            if flags == SHIFT && tx.transfers() {
                tx.paste(None)?;
            } else {
                let code = if flags == SHIFT { 9 } else { 8 };
                for down in [true, false] {
                    self.send(tx, Command::Key(code, down, false, COMMAND))?;
                }
            }
        } else if k.key == SDLK_V
            && k.down
            && flags == COMMAND
            && tx.transfers()
            && (self.bar.app || !tx.linux())
        {
            // The whole desktop of a Linux computer has its own idea of Super+V.
            self.shortcut = Some(k.key);
            if !k.repeat {
                tx.paste(None)?;
            }
        } else if let Stroke::Text(text) = stroke {
            self.act();
            tx.text(&text)?;
        } else if stroke == Stroke::Taken {
            // It comes back as text, if at all.
        } else if let Some(code) = if tx.linux() {
            pc_key(k.key)
        } else {
            mac_key(k.key)
        } {
            let pastes = COMMAND | if tx.linux() { CONTROL } else { 0 };
            if k.down && k.key == SDLK_V && flags & pastes != 0 {
                // Paste and match style, among others.
                tx.offer()?;
            }
            if k.down && modifier(k.key).is_none() {
                self.act();
            }
            self.send(tx, Command::Key(code, k.down, k.repeat, flags))?;
        }
        Ok(())
    }
    // The next key is for the app without it. With it, Cmd+Q would lock the Mac.
    fn let_ctrl_go(&self, tx: &Sender, flags: i32) -> Result<()> {
        for (side, key) in [(SDL_KMOD_LCTRL, SDLK_LCTRL), (SDL_KMOD_RCTRL, SDLK_RCTRL)] {
            if self.held_modifiers.0 & side.0 != 0
                && let Some(code) = mac_key(key)
            {
                self.send(tx, Command::Key(code, false, false, flags))?;
            }
        }
        Ok(())
    }
    fn composing(&self) -> bool {
        let list = self.menu.view();
        let draft = match &list {
            Some(list) => Some(&list.draft),
            None => self.typing.as_ref().map(|t| &t.draft),
        };
        draft.is_some_and(|draft| !draft.text.is_empty())
    }
    fn compose(&mut self, d: &Display, tx: &Sender, draft: Draft) -> Result<()> {
        if self.menu.is_open() {
            self.menu.compose(draft);
        } else if let Some(t) = &mut self.typing
            && t.compose(draft)
        {
            tx.send(Command::Caret)?;
        }
        self.show_draft(d);
        Ok(())
    }
    fn open_menu(&mut self, d: &Display, tx: &Sender) -> Result<()> {
        self.compose(d, tx, Draft::default())?;
        // Whatever is held down now is let go of here.
        self.let_go(tx)?;
        self.dragging = false;
        self.rolling = false;
        self.send(tx, Command::Menu(0))?;
        self.menu.open();
        Ok(())
    }
    fn follow(&mut self, tx: &Sender, outcome: Outcome) -> Result<()> {
        if let Outcome::Chosen(row) = outcome {
            self.act();
            // It may be the one that pastes.
            tx.offer()?;
            self.send(tx, Command::Menu(row))?;
        }
        Ok(())
    }
    fn unlock_button(&mut self, button: u8, down: bool, nx: i32, ny: i32) -> bool {
        if !self.allowed {
            return false;
        }
        self.unlock_pointer
            .as_mut()
            .is_some_and(|p| p.button(button, down, nx, ny))
    }
    fn unlock_drag(&mut self, nx: i32, ny: i32) -> bool {
        if !self.allowed {
            return false;
        }
        self.unlock_pointer
            .as_mut()
            .is_some_and(|p| p.drag(nx, ny))
    }
    fn on_motion(&mut self, d: &Display, tx: &Sender, m: SDL_MouseMotionEvent) -> Result<()> {
        let size = d.window_size();
        let (x, y) = (m.x as f64, m.y as f64);
        self.keyboard.hover = self.keyboard.hit(size, x, y);
        if let Some(b) = self.super_press
            && (m.x - b.x).hypot(m.y - b.y) >= WINDOW_DRAG
        {
            self.super_press = None;
            self.yielded = d.lend_button(b.button);
            self.lent_button = Some(Instant::now());
        }
        self.close = m.state.0 == 0 && Bar::reached(size, x, y);
        if self.local_buttons != 0 {
            return Ok(());
        }
        if let Some(list) = self.menu.view() {
            self.local_cursor = true;
            let over = list.contains(size, x, y);
            self.bar.hover = (!over).then(|| self.bar.hit(size, x, y)).flatten();
            if let Some(row) = list.hit(size, x, y) {
                self.menu.point(row);
            }
            return Ok(());
        }
        let drag = m.state.0 != 0;
        let off = |at: f64, size: i32| at < -OVERSHOOT || at >= f64::from(size) + OVERSHOOT;
        self.outside = off(x, size.0) || off(y, size.1);
        if drag && self.outside {
            self.maybe_drag_out(d, tx)?;
        }
        self.bar.hover = (!drag).then(|| self.bar.hit(size, x, y)).flatten();
        let over_banner = if let Some(banner) = &mut self.banner {
            banner.hover = (!drag).then(|| banner.hit(size, x, y)).flatten();
            !drag && banner.contains(size, x, y)
        } else {
            false
        };
        let mapped = d.pointer(m.x, m.y, drag);
        if let Some((nx, ny)) = mapped {
            let sent_unlock = drag && self.unlock_drag(nx, ny);
            if !sent_unlock && self.allowed {
                tx.send(Command::Move(nx, ny, self.modifiers(tx)))?;
            }
        }
        self.local_cursor = self.bar.hover.is_some()
            || over_banner
            || (!drag && self.keyboard.hover.is_some())
            || mapped.is_none();
        Ok(())
    }
    fn on_button(
        &mut self,
        d: &Display,
        tx: &Sender,
        b: SDL_MouseButtonEvent,
        change: &mut Change,
    ) -> Result<()> {
        let size = d.window_size();
        let (x, y) = (b.x as f64, b.y as f64);
        let cap = self.keyboard.hit(size, x, y);
        let action = self.bar.hit(size, x, y);
        let over_banner = self.banner.is_some_and(|banner| banner.contains(size, x, y));
        let mask = 1u32.checked_shl(b.button as u32).unwrap_or(0);
        if returned(self.lent_button) {
            self.local_buttons &= !mask;
            return Ok(());
        }
        if !b.down && self.local_buttons & mask != 0 {
            self.local_buttons &= !mask;
            if let Some(press) = self.super_press.take_if(|p| p.button == b.button)
                && let Some((nx, ny)) = d.pointer(press.x, press.y, true)
            {
                let button = [0, 0, 2, 1][b.button as usize];
                tx.send(Command::Move(nx, ny, COMMAND))?;
                for down in [true, false] {
                    let clicks = press.clicks as i32;
                    tx.send(Command::Button(button, down, clicks, COMMAND))?;
                }
                return Ok(());
            }
            if b.button == 1
                && let Some(pressed) = self.keyboard.pressed.take()
                && cap == Some(pressed)
                && let Some(pair) = self.keyboard.click(pressed)
            {
                if tx.transfers()
                    && matches!(pair[0], Command::Key(9, true, _, crate::protocol::COMMAND))
                {
                    tx.paste(None)?;
                } else {
                    for cmd in pair {
                        self.send(tx, cmd)?;
                    }
                }
            }
        } else if b.down
            && let Some(list) = self.menu.view()
        {
            self.local_buttons |= mask;
            if list.contains(size, x, y) {
                if b.button == 1
                    && let Some(row) = list.hit(size, x, y)
                {
                    let outcome = self.menu.click(row);
                    self.follow(tx, outcome)?;
                }
            } else {
                self.menu.close();
                change.action = action.filter(|a| b.button == 1 && *a != Menu);
            }
        } else if b.down && (cap.is_some() || action.is_some() || over_banner) {
            self.local_buttons |= mask;
            self.local_cursor = true;
            if b.button == 1 {
                if over_banner {
                    match self.banner.and_then(|banner| banner.hit(size, x, y)) {
                        Some(BannerAction::Focus) => self.send(tx, Command::Focus)?,
                        Some(BannerAction::Admit) => self.send(tx, Command::Group)?,
                        Some(BannerAction::OnMac) => {
                            self.banner = None;
                            tx.send(Command::Link(2))?;
                        }
                        Some(BannerAction::Dismiss) => self.banner = None,
                        None => {}
                    }
                } else {
                    self.keyboard.hover = cap;
                    self.keyboard.pressed = cap;
                    change.action = action;
                }
            }
        } else if b.down
            && self.holds_super()
            && let Some(s) = &self.shortcuts
            && s.uses(Trigger::Button(b.button), COMMAND)
        {
            // Super+click is the app's. Super+drag moves the window.
            self.local_buttons |= mask;
            self.super_press = Some(b);
        } else if let Some((nx, ny)) = d.pointer(b.x, b.y, !b.down)
            && (1..=3).contains(&b.button)
        {
            if b.button == 1 {
                (self.dragging, self.outside, self.files) = (b.down, false, None);
                if let Some(t) = &mut self.typing {
                    t.clicked(b.x, b.y);
                    d.compose(&t.draft, t.place(d));
                }
            }
            if !self.unlock_button(b.button, b.down, nx, ny) && self.allowed {
                self.act();
                let m = self.modifiers(tx);
                let menu = b.button != 1 || m & CONTROL != 0 || tx.linux();
                if b.down && (menu || !self.bar.app && ny < MENU_BAR) {
                    tx.offer()?;
                }
                tx.send(Command::Move(nx, ny, m))?;
                tx.send(Command::Button(
                    [0, 0, 2, 1][b.button as usize],
                    b.down,
                    b.clicks as i32,
                    m,
                ))?;
            }
        }
        Ok(())
    }
    /// Whether to look often for what the fingers do next.
    pub fn scrolling(&self) -> bool {
        self.rolling || self.coasting.is_some_and(|since| since.elapsed() < COASTS)
    }
    fn on_scroll(
        &mut self,
        d: &Display,
        tx: &Sender,
        scroll: Scroll,
        (x, y): (f32, f32),
    ) -> Result<()> {
        let (fingers, up, right) = match scroll {
            Scroll::Wheel { y, x } => (false, y, x),
            Scroll::Fingers { y, x } => (true, y, x),
            Scroll::Lifted { y, x } => return self.lift(tx, y, x),
            Scroll::Rest => {
                if self.coasting.take().is_some() {
                    self.send(tx, Command::Wheel(0, 0, Phase::Rests, 0))?;
                }
                return Ok(());
            }
        };
        let phase = match (fingers && tx.takes_phases(), self.rolling) {
            (false, _) => Phase::Wheel,
            (true, false) => Phase::Began,
            // It stays where it began.
            (true, true) => return self.roll(tx, up, right, Phase::Moved),
        };
        if returned(self.lent_wheel) {
            return Ok(());
        }
        let size = d.window_size();
        let (px, py) = (x.into(), y.into());
        let over_ui = self.bar.hit(size, px, py).is_some()
            || self
                .banner
                .is_some_and(|banner| banner.contains(size, px, py))
            || self.keyboard.hit(size, px, py).is_some();
        if self.menu.is_open() {
            self.menu.scroll(-up as f32);
        } else if self.holds_super()
            && let Some(s) = &self.shortcuts
            && s.uses(Trigger::Wheel, COMMAND)
        {
            if up != 0. {
                self.desktop_scroll = Some((Instant::now(), up.signum() as i32));
            }
        } else if !over_ui && self.pointer(d, tx, x, y, false)? {
            self.roll(tx, up, right, phase)?;
        }
        Ok(())
    }
    fn roll(&mut self, tx: &Sender, up: f64, right: f64, phase: Phase) -> Result<()> {
        let modifiers = self.modifiers(tx);
        let (up, left) = self.wheel.points(up, -right, modifiers);
        if (up, left) != (0, 0) {
            self.rolling |= phase == Phase::Began;
            self.coasting = None;
            self.send(tx, Command::Wheel(up, left, phase, modifiers))?;
        }
        Ok(())
    }
    /// The Mac goes on from here, or stops if the fingers rested.
    fn lift(&mut self, tx: &Sender, up: f64, right: f64) -> Result<()> {
        self.wheel = WheelMotion::default();
        if std::mem::take(&mut self.rolling) {
            let speed = |steps: f64| (steps * STEP).round() as i32;
            let (up, left) = (speed(up), speed(-right));
            self.coasting = ((up, left) != (0, 0)).then(Instant::now);
            self.send(
                tx,
                Command::Wheel(up, left, Phase::Ended, self.modifiers(tx)),
            )?;
        }
        Ok(())
    }
    fn handle(&mut self, d: &Display, tx: &Sender, e: SDL_Event) -> Result<Change> {
        let before = (self.bar, self.keyboard, self.banner, self.menu.view());
        let mut change = Change::default();
        // Only read the union member selected by SDL's event tag.
        match SDL_EventType(unsafe { e.r#type }) {
            SDL_EVENT_QUIT | SDL_EVENT_WINDOW_CLOSE_REQUESTED => change.action = Some(Disconnect),
            SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED
            | SDL_EVENT_WINDOW_RESIZED
            | SDL_EVENT_WINDOW_RESTORED
            | SDL_EVENT_WINDOW_DISPLAY_CHANGED
            | SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED => {
                change.resized = true;
                change.repaint = true;
            }
            SDL_EVENT_WINDOW_EXPOSED => change.repaint = true,
            SDL_EVENT_WINDOW_FOCUS_GAINED => {
                if let Some(s) = &mut self.shortcuts {
                    s.refresh();
                    // Switching workspaces back and forth keeps Super down.
                    self.held_modifiers = unsafe { SDL_GetModState() };
                }
                if d.listening() {
                    self.send(tx, Command::Caret)?;
                }
                change.repaint = true;
            }
            SDL_EVENT_WINDOW_MOUSE_LEAVE => {
                self.wheel = WheelMotion::default();
                self.outside = true;
                self.maybe_drag_out(d, tx)?;
                self.local_cursor = true;
                self.clear_hover();
                self.keyboard.pressed = None;
            }
            SDL_EVENT_WINDOW_FOCUS_LOST => {
                self.wheel = WheelMotion::default();
                self.rolling = false;
                self.drops.clear();
                self.shortcut = None;
                self.held_modifiers = SDL_KMOD_NONE;
                self.yielded = false;
                self.super_press = None;
                self.desktop_scroll = None;
                if let Some(s) = &mut self.shortcuts {
                    s.reset();
                }
                self.dragging = false;
                self.compose(d, tx, Draft::default())?;
                self.menu.close();
                self.local_buttons = 0;
                if let Some(p) = &mut self.unlock_pointer {
                    p.release_all();
                }
                self.keyboard.reset();
                self.clear_hover();
                change.repaint = true;
                if self.allowed {
                    // Wayland can deliver a leave/enter pair after completing a
                    // drop. Check the current owner, not just the queued leave.
                    let restored = unsafe {
                        let focus = SDL_GetKeyboardFocus();
                        !focus.is_null() && SDL_GetWindowID(focus) == e.window.windowID
                    };
                    tx.focus_lost(restored)?;
                }
            }
            SDL_EVENT_DROP_BEGIN => self.drops.clear(),
            SDL_EVENT_DROP_FILE if tx.transfers() => {
                let file = unsafe { e.drop.data };
                if !file.is_null()
                    && self.drops.len() <= 64
                    && let Ok(path) = unsafe { std::ffi::CStr::from_ptr(file) }.to_str()
                {
                    self.drops.push(path.into());
                }
            }
            SDL_EVENT_DROP_COMPLETE if tx.transfers() && !self.drops.is_empty() => {
                if self.bar.app {
                    self.send(tx, Command::Focus)?;
                }
                tx.paste(Some(std::mem::take(&mut self.drops)))?;
            }
            SDL_EVENT_KEY_DOWN | SDL_EVENT_KEY_UP => {
                let mut k = unsafe { e.key };
                let counts = match &mut self.typing {
                    Some(t) if d.listening() => t.repeats(&mut k, d.next_press()),
                    _ => true,
                };
                if counts {
                    self.on_key(d, tx, k, &mut change)?;
                } else if k.down && types(k.key) {
                    d.typed();
                }
            }
            SDL_EVENT_TEXT_INPUT => {
                let text = unsafe { string(e.text.text) };
                if self.menu.is_open() {
                    self.menu.insert(&text);
                } else if self.typing.is_some() {
                    tx.text(&text)?;
                }
            }
            SDL_EVENT_TEXT_EDITING => {
                let (text, start, length) =
                    unsafe { (string(e.edit.text), e.edit.start, e.edit.length) };
                self.compose(d, tx, Draft::new(text, start, length))?;
                change.repaint = true;
            }
            SDL_EVENT_MOUSE_MOTION if !self.bench => {
                self.on_motion(d, tx, unsafe { e.motion })?;
            }
            SDL_EVENT_MOUSE_BUTTON_DOWN | SDL_EVENT_MOUSE_BUTTON_UP if !self.bench => {
                self.on_button(d, tx, unsafe { e.button }, &mut change)?;
            }
            SDL_EVENT_MOUSE_WHEEL if !self.bench => {
                let w = unsafe { e.wheel };
                let (y, x) = (w.y.into(), w.x.into());
                self.on_scroll(d, tx, Scroll::Wheel { y, x }, (w.mouse_x, w.mouse_y))?;
            }
            _ => {}
        }
        match change.action {
            Some(Fold) => {
                self.bar.expanded = !self.bar.expanded;
                self.bar.hover = None;
            }
            Some(KeyboardToggle) => {
                self.keyboard.open = !self.keyboard.open;
                self.keyboard.reset();
            }
            Some(Fullscreen) => {
                self.let_go(tx)?;
                d.toggle()?;
                self.bar.hover = None;
                change.repaint = true;
            }
            Some(Menu) if self.menu.is_open() => self.menu.close(),
            Some(Menu) => self.open_menu(d, tx)?,
            Some(Refocus) => self.send(tx, Command::Focus)?,
            Some(Mute) => change.repaint = true,
            _ => {}
        }
        self.bar.keyboard = self.keyboard.open;
        let list = self.menu.view();
        if list.is_some() != before.3.is_some() {
            // What was begun in one place must not go on in the other.
            d.listen_anew();
        }
        if list != before.3 {
            self.show_draft(d);
            self.local_cursor |= list.is_some();
        }
        change.repaint |= before != (self.bar, self.keyboard, self.banner, list);
        Ok(change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Size;
    use crate::viewer::{audio::Audio, display::Sdl, stream::Stream};
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::Shutdown,
        thread,
    };

    fn click(c: &mut Controls, d: &Display, tx: &Sender, x: f32, y: f32, release: f32) {
        for (down, x) in [(true, x), (false, release)] {
            let e = SDL_Event {
                button: SDL_MouseButtonEvent {
                    r#type: if down {
                        SDL_EVENT_MOUSE_BUTTON_DOWN
                    } else {
                        SDL_EVENT_MOUSE_BUTTON_UP
                    },
                    button: 1,
                    down,
                    x,
                    y,
                    ..Default::default()
                },
            };
            c.handle(d, tx, e).unwrap();
        }
    }

    #[test]
    fn fractional_wheel_motion_matches_whole_steps() {
        let mut wheel = WheelMotion::default();
        let mut total = (0, 0);
        for _ in 0..64 {
            let (dy, dx) = wheel.points(1.0 / 64.0, -1.0 / 128.0, 0);
            total.0 += dy;
            total.1 += dx;
        }
        assert_eq!(total, (36, -18));
        assert_eq!(wheel.points(-1.0, 1.0, 0), (-36, 36));
    }

    #[test]
    fn wayland_value120_steps_preserve_motion_and_idle_axis() {
        let mut wheel = WheelMotion::default();
        let mut total = 0;
        for _ in 0..120 {
            let (dy, dx) = wheel.points(1.0 / 120.0, 0.0, 0);
            assert_eq!(dx, 0);
            total += dy;
        }
        assert_eq!(total, 36);
        assert_eq!(wheel.points(0.0, 1.0 / 8.0, 0), (0, 4));
        assert_eq!(wheel.points(-1.0, 0.0, 0), (-36, 0));
        assert_eq!(wheel.points(0.0, -1.0 / 8.0, 0), (0, -4));
    }

    #[test]
    fn wheel_remainders_do_not_cross_modifiers() {
        let mut wheel = WheelMotion::default();
        let fine = 1.0 / 128.0;
        assert_eq!(wheel.points(fine, 0.0, 0), (0, 0));
        assert_eq!(wheel.points(fine, 0.0, 1), (0, 0));
        assert_eq!(wheel.points(fine, 0.0, 1), (1, 0));
    }

    #[test]
    fn compositor_edit_shortcuts_preserve_physical_control() {
        let mut c = Controls::new(true, &Options::default(), false);
        let event = |key, down, mods| SDL_KeyboardEvent {
            key,
            down,
            r#mod: mods,
            ..Default::default()
        };
        assert_eq!(
            c.key_modifiers(&event(SDLK_C, true, SDL_KMOD_CTRL)),
            CONTROL
        );
        c.bar.app = true;
        assert!(!c.omarchy);
        assert_eq!(
            c.key_modifiers(&event(SDLK_C, true, SDL_KMOD_CTRL)),
            CONTROL
        );
        c.omarchy = true;
        for key in [SDLK_A, SDLK_C, SDLK_X, SDLK_V] {
            for down in [true, false] {
                assert_eq!(c.key_modifiers(&event(key, down, SDL_KMOD_CTRL)), COMMAND);
            }
        }
        assert_eq!(
            c.key_modifiers(&event(SDLK_LGUI, true, SDL_KMOD_LGUI)),
            COMMAND
        );
        assert_eq!(
            c.key_modifiers(&event(SDLK_C, true, SDL_KMOD_LCTRL)),
            COMMAND
        );
        assert_eq!(c.key_modifiers(&event(SDLK_LGUI, false, SDL_KMOD_RGUI)), 0);
        assert_eq!(
            c.key_modifiers(&event(SDLK_C, true, SDL_KMOD_LCTRL)),
            CONTROL
        );
        assert_eq!(
            c.key_modifiers(&event(SDLK_T, true, SDL_KMOD_CTRL)),
            CONTROL
        );
        assert_eq!(
            c.key_modifiers(&event(SDLK_C, true, SDL_KMOD_CTRL | SDL_KMOD_SHIFT)),
            CONTROL | crate::protocol::SHIFT
        );
        c.key_modifiers(&event(SDLK_LCTRL, true, SDL_KMOD_LCTRL));
        assert_eq!(
            c.key_modifiers(&event(SDLK_C, true, SDL_KMOD_CTRL)),
            CONTROL
        );
        assert_eq!(
            c.key_modifiers(&event(SDLK_C, true, SDL_KMOD_LCTRL | SDL_KMOD_LGUI)),
            CONTROL | COMMAND
        );
    }

    // Nothing here can lend a key, so a shortcut left to Linux just vanishes.
    fn super_is_shared(
        d: &Display,
        tx: &Sender,
        expect: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut c = Controls::new(true, &Options::default(), false);
        c.bar.app = true;
        c.bar.expanded = false;
        c.shortcuts = Some(Shortcuts::listed(json!([
            {"modmask": 64, "key": "RIGHT"},
            {"modmask": 64, "key": "T"},
            {"modmask": 64, "key": "mouse:272", "mouse": true},
            {"modmask": 64, "key": "mouse_up"},
        ])));
        let key = |c: &mut Controls, key, down, held| {
            let event = SDL_KeyboardEvent {
                r#type: if down {
                    SDL_EVENT_KEY_DOWN
                } else {
                    SDL_EVENT_KEY_UP
                },
                key,
                down,
                r#mod: held,
                ..Default::default()
            };
            c.handle(d, tx, SDL_Event { key: event })
        };
        let button = |c: &mut Controls, down| {
            let event = SDL_MouseButtonEvent {
                r#type: if down {
                    SDL_EVENT_MOUSE_BUTTON_DOWN
                } else {
                    SDL_EVENT_MOUSE_BUTTON_UP
                },
                button: 1,
                clicks: 1,
                down,
                x: 600.,
                y: 400.,
                ..Default::default()
            };
            c.handle(d, tx, SDL_Event { button: event })
        };
        let motion = |c: &mut Controls, x| {
            let event = SDL_MouseMotionEvent {
                r#type: SDL_EVENT_MOUSE_MOTION,
                state: SDL_BUTTON_LMASK,
                x,
                y: 400.,
                ..Default::default()
            };
            c.handle(d, tx, SDL_Event { motion: event })
        };
        assert!(!c.holds_super());
        key(&mut c, SDLK_LGUI, true, SDL_KMOD_LGUI)?;
        assert!(c.holds_super());
        // SDL can lose Super after another keyboard has spoken.
        for (k, held) in [
            (SDLK_T, SDL_KMOD_LGUI),
            (SDLK_RIGHT, SDL_KMOD_LGUI),
            (SDLK_T, SDL_KMOD_NONE),
        ] {
            key(&mut c, k, true, held)?;
            key(&mut c, k, false, held)?;
        }
        expect("I 1 K 55 1 0 8\nI 1 K 17 1 0 8\nI 1 K 17 0 0 8\nI 1 K 17 1 0 8\nI 1 K 17 0 0 8")?;
        // Super+click selects in the app, even with an unsteady hand.
        button(&mut c, true)?;
        motion(&mut c, 603.)?;
        expect("")?;
        button(&mut c, false)?;
        let (x, y) = d.pointer(600., 400., true).unwrap();
        expect(&format!("I 1 M {x} {y} 0 8\nI 1 B 0 1 1 8\nI 1 B 0 0 1 8"))?;
        // Super+drag is the desktop's from start to finish.
        button(&mut c, true)?;
        motion(&mut c, 620.)?;
        assert!(c.super_press.is_none() && returned(c.lent_button));
        button(&mut c, false)?;
        assert_eq!(c.local_buttons, 0);
        let wheel = SDL_MouseWheelEvent {
            r#type: SDL_EVENT_MOUSE_WHEEL,
            y: 1.,
            mouse_x: 600.,
            mouse_y: 400.,
            ..Default::default()
        };
        c.handle(d, tx, SDL_Event { wheel })?;
        assert_eq!(c.desktop_scroll.take().map(|(_, steps)| steps), Some(1));
        expect("")?;
        // Only the same comes back from the desktop. A click means the app.
        c.lent_button = None;
        c.lent_wheel = Some(Instant::now());
        c.handle(d, tx, SDL_Event { wheel })?;
        assert!(c.desktop_scroll.is_none());
        button(&mut c, true)?;
        button(&mut c, false)?;
        expect(&format!("I 1 M {x} {y} 0 8\nI 1 B 0 1 1 8\nI 1 B 0 0 1 8"))?;
        // With Ctrl, the Mac gets what is the desktop's without it. It never sees
        // both, which would lock it with Q.
        let both = SDL_KMOD_LGUI | SDL_KMOD_LCTRL;
        key(&mut c, SDLK_LCTRL, true, both)?;
        assert!(!c.holds_super() && c.holds_shortcut(c.shortcuts.as_ref().unwrap()));
        key(&mut c, SDLK_RIGHT, true, both)?;
        key(&mut c, SDLK_RIGHT, false, both)?;
        expect("I 1 K 59 1 0 10\nI 1 K 59 0 0 8\nI 1 K 124 1 0 8\nI 1 K 124 0 0 8")?;
        assert!(key(&mut c, SDLK_Q, true, both)?.action.is_none());
        key(&mut c, SDLK_LCTRL, false, SDL_KMOD_LGUI)?;
        key(&mut c, SDLK_Q, false, SDL_KMOD_LGUI)?;
        expect("I 1 K 59 0 0 8\nI 1 K 12 1 0 8\nI 1 K 59 0 0 8\nI 1 K 12 0 0 8")?;
        // A longer shortcut is the desktop's to refuse, unless it was given to
        // the Mac.
        let both = SDL_KMOD_LGUI | SDL_KMOD_LSHIFT;
        let holds = |c: &Controls| c.holds_shortcut(c.shortcuts.as_ref().unwrap());
        assert!(holds(&c));
        key(&mut c, SDLK_LSHIFT, true, both)?;
        assert!(!c.holds_super() && !holds(&c));
        c.shortcuts.as_mut().unwrap().give("super+shift+y");
        assert!(!c.holds_super() && holds(&c));
        // The desktop's own one with Q doesn't close the mirror, unless it lets
        // the key through. The Mac would log out.
        for (bind, closes) in [
            (json!({"modmask": 65, "key": "Q"}), false),
            (json!({"modmask": 65, "keycode": 8}), false),
            (
                json!({"modmask": 65, "key": "Q", "non_consuming": true}),
                true,
            ),
        ] {
            c.shortcuts = Some(Shortcuts::listed(json!([bind])));
            assert_eq!(
                key(&mut c, SDLK_Q, true, both)?.action.is_some(),
                closes,
                "{bind}"
            );
            if !closes {
                key(&mut c, SDLK_Q, false, both)?;
            }
        }
        key(&mut c, SDLK_LSHIFT, false, SDL_KMOD_LGUI)?;
        assert!(key(&mut c, SDLK_Q, true, SDL_KMOD_LGUI)?.action.is_some());
        expect("I 1 K 56 1 0 9\nI 1 K 56 0 0 8")?;
        // Whoever wants to can quit the app.
        c.shortcuts.as_mut().unwrap().give("super+q");
        assert!(key(&mut c, SDLK_Q, true, SDL_KMOD_LGUI)?.action.is_none());
        key(&mut c, SDLK_Q, false, SDL_KMOD_LGUI)?;
        key(&mut c, SDLK_LGUI, false, SDL_KMOD_RGUI)?;
        expect("I 1 K 12 1 0 8\nI 1 K 12 0 0 8\nI 1 K 55 0 0 0")?;
        // Tools paste into any window with Shift+Insert or a bare Ctrl+V.
        assert!(!tx.transfers());
        key(&mut c, SDLK_INSERT, true, SDL_KMOD_LSHIFT)?;
        key(&mut c, SDLK_INSERT, false, SDL_KMOD_NONE)?;
        key(&mut c, SDLK_V, true, SDL_KMOD_CTRL)?;
        expect("I 1 K 9 1 0 8\nI 1 K 9 0 0 8\nI 1 K 9 1 0 8")
    }

    // SDL queues these the way it does with fcitx5 and with other layouts.
    fn typing_becomes_keys_or_text(
        d: &Display,
        tx: &Sender,
        expect: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut c = Controls::new(true, &Options::default(), false);
        let key = |key, down| SDL_Event {
            key: SDL_KeyboardEvent {
                r#type: if down {
                    SDL_EVENT_KEY_DOWN
                } else {
                    SDL_EVENT_KEY_UP
                },
                key,
                down,
                ..Default::default()
            },
        };
        let text = |text: &'static std::ffi::CStr| SDL_Event {
            text: SDL_TextInputEvent {
                r#type: SDL_EVENT_TEXT_INPUT,
                text: text.as_ptr(),
                ..Default::default()
            },
        };
        let editing = |text: &'static std::ffi::CStr, start| SDL_Event {
            edit: SDL_TextEditingEvent {
                r#type: SDL_EVENT_TEXT_EDITING,
                text: text.as_ptr(),
                start,
                ..Default::default()
            },
        };
        let queue = |mut e: SDL_Event| assert!(unsafe { SDL_PushEvent(&mut e) });
        // An older host only knows keys.
        c.dispatch(d, tx, None)?;
        assert!(!d.listening());
        tx.able(&crate::protocol::Abilities::parse("9.0.0 text"));
        c.dispatch(d, tx, None)?;
        assert!(d.listening());
        expect("I 1 L")?;
        for (pressed, typed) in [(SDLK_A, c"a"), (SDL_Keycode(0xfc), c"ü"), (SDLK_E, c"é")] {
            queue(text(typed));
            c.dispatch(d, tx, Some(key(pressed, true)))?;
        }
        expect("I 1 K 0 1 0 0\nI 1 T c3bc\nI 1 T c3a9")?;
        // Shift ends a composition, so the text behind it isn't a key's.
        queue(text(c"對"));
        c.dispatch(d, tx, Some(key(SDLK_LSHIFT, true)))?;
        while let Some(event) = wait_event(0) {
            c.dispatch(d, tx, Some(event))?;
        }
        c.dispatch(d, tx, Some(key(SDLK_LSHIFT, false)))?;
        expect("I 1 K 56 1 0 0\nI 1 T e5b08d\nI 1 K 56 0 0 0")?;
        // The first half of a compose sequence, then something composed.
        c.dispatch(d, tx, Some(key(SDLK_APOSTROPHE, true)))?;
        assert!(c.dispatch(d, tx, Some(editing(c"ab", 2)))?.repaint);
        c.dispatch(d, tx, Some(editing(c"abc", 0)))?;
        assert!(d.composing());
        expect("I 1 L")?;
        c.dispatch(d, tx, Some(text(c"對")))?;
        c.dispatch(d, tx, Some(editing(c"", 0)))?;
        assert!(!d.composing());
        expect("I 1 T e5b08d")?;
        // Leaving the window drops the rest.
        c.dispatch(d, tx, Some(editing(c"ab", 2)))?;
        c.handle(
            d,
            tx,
            SDL_Event {
                r#type: SDL_EVENT_WINDOW_FOCUS_LOST.0,
            },
        )?;
        assert!(!d.composing());
        expect("I 1 L\nI 1 R 0 0 0 0")?;
        tx.able(&crate::protocol::Abilities::default());
        c.dispatch(d, tx, None)?;
        assert!(!d.listening());
        Ok(())
    }

    fn keys_that_macs_lack(
        d: &Display,
        tx: &Sender,
        expect: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut c = Controls::new(true, &Options::default(), false);
        let mut press = |key, held: SDL_Keymod| {
            let event = SDL_KeyboardEvent {
                r#type: SDL_EVENT_KEY_DOWN,
                key,
                r#mod: held,
                down: true,
                ..Default::default()
            };
            c.on_key(d, tx, event, &mut Change::default())
        };
        let none = SDL_KMOD_NONE;
        press(SDLK_INSERT, none)?;
        press(SDLK_KP_ENTER, none)?;
        expect("I 1 K 76 1 0 0")?;
        #[cfg(not(target_os = "macos"))]
        {
            press(SDLK_KP_4, none)?;
            expect("I 1 K 123 1 0 0")?;
        }
        press(SDLK_KP_4, SDL_KMOD_NUM)?;
        expect("I 1 K 86 1 0 0")?;
        tx.able(&crate::protocol::Abilities::parse("9.0.0 linux"));
        press(SDLK_INSERT, none)?;
        press(SDLK_PRINTSCREEN, none)?;
        expect("I 1 K 114 1 0 0\nI 1 K 105 1 0 0")?;
        tx.able(&crate::protocol::Abilities::default());
        Ok(())
    }

    // Super is only for this desktop if that is one that uses it.
    fn linux_computers_get_super(
        d: &Display,
        tx: &Sender,
        expect: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        tx.able(&crate::protocol::Abilities::parse("9.0.0 linux"));
        let mut c = Controls::new(true, &Options::default(), false);
        c.bar.app = true;
        // This desktop can't share. A Mac always does.
        c.shortcuts = Some(Shortcuts::default());
        let press = |c: &mut Controls, key, held| {
            let key = SDL_KeyboardEvent {
                r#type: SDL_EVENT_KEY_DOWN,
                key,
                r#mod: held,
                down: true,
                ..Default::default()
            };
            Ok::<_, anyhow::Error>(c.dispatch(d, tx, Some(SDL_Event { key }))?.action)
        };
        let command = SDL_KMOD_LGUI;
        for (key, code) in [(SDLK_C, 8), (SDLK_S, 1), (SDLK_W, 13), (SDLK_LEFT, 123)] {
            assert!(press(&mut c, key, command)?.is_none());
            expect(&format!("I 1 K {code} 1 0 8"))?;
        }
        // It closes the window over there. With Option it only closes this one.
        assert!(press(&mut c, SDLK_Q, command)?.is_none());
        expect("I 1 K 12 1 0 8")?;
        let keeps = SDL_KMOD_LGUI | SDL_KMOD_LALT;
        assert_eq!(press(&mut c, SDLK_Q, keeps)?, Some(Disconnect));
        // Someone who can only watch can't close anything else.
        c.allowed = false;
        assert_eq!(press(&mut c, SDLK_Q, command)?, Some(Disconnect));
        expect("")?;
        tx.able(&crate::protocol::Abilities::default());
        Ok(())
    }

    fn links_open_here(
        d: &mut Display,
        tx: &Sender,
        expect: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut c = Controls::new(true, &Options::default(), false);
        let link = "https://a.example/";
        tx.able(&crate::protocol::Abilities::parse("9.0.0 links"));
        // On a desktop, the browser is on the screen.
        c.dispatch(d, tx, None)?;
        expect("")?;
        c.bar.app = true;
        c.dispatch(d, tx, None)?;
        c.dispatch(d, tx, None)?;
        expect("I 1 H 1")?;
        // Not without a reason, nor anything but a page.
        assert!(!c.open_link(tx, link)?);
        c.act();
        assert!(!c.open_link(tx, "https://a.example:x/")?);
        expect("I 1 H 2\nI 1 H 2")?;
        assert!(c.banner.is_none());

        let kind = BannerKind::Link;
        c.banner = Some(Banner { kind, hover: None });
        d.present(Some(c.overlays()))?;
        // The Mac saying that nothing is in the way isn't about this.
        assert!(!c.set_blocked(None) && c.about_link());
        let size = d.window_size();
        let (x, y) = c.banner.unwrap().center(size, BannerAction::OnMac);
        click(&mut c, d, tx, x as f32, y as f32, x as f32);
        assert!(c.banner.is_none());
        expect("I 1 H 2")?;
        // Going on with the app means that it was fine.
        for down in [true, false] {
            c.banner = Some(Banner { kind, hover: None });
            let event = SDL_Event {
                key: SDL_KeyboardEvent {
                    r#type: SDL_EVENT_KEY_DOWN,
                    key: if down { SDLK_A } else { SDLK_LSHIFT },
                    down: true,
                    ..Default::default()
                },
            };
            c.handle(d, tx, event)?;
            assert_eq!(c.about_link(), !down);
        }
        expect("I 1 K 0 1 0 0\nI 1 K 56 1 0 0")?;
        tx.able(&crate::protocol::Abilities::default());
        Ok(())
    }

    fn fingers_scroll_the_mac(
        d: &Display,
        tx: &Sender,
        expect: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut c = Controls::new(true, &Options::default(), false);
        let at = (300., 200.);
        let (x, y) = d.pointer(at.0, at.1, false).unwrap();
        let there = format!("I 1 M {x} {y} 0 0");
        let fingers = |y, x| Scroll::Fingers { y, x };
        let lifted = |y, x| Scroll::Lifted { y, x };
        // An older Mac sees a wheel.
        for scroll in [fingers(1., 0.5), lifted(100., 0.), Scroll::Rest] {
            c.on_scroll(d, tx, scroll, at)?;
        }
        expect(&format!("{there}\nI 1 W 36 -18 0 0"))?;
        assert!(!c.scrolling());
        tx.able(&crate::protocol::Abilities::parse("9.0.0 phases"));
        // Nothing moved by a whole point yet.
        c.on_scroll(d, tx, fingers(0.01, 0.), at)?;
        expect(&there)?;
        assert!(!c.scrolling());
        c.on_scroll(d, tx, fingers(1., 0.5), at)?;
        expect(&format!("{there}\nI 1 W 36 -18 1 0"))?;
        // It goes on wherever the pointer is.
        c.on_scroll(d, tx, fingers(-2., 0.), (-9., -9.))?;
        assert!(c.scrolling());
        c.on_scroll(d, tx, lifted(-100., 50.), at)?;
        expect("I 1 W -72 0 2 0\nI 1 W -3600 -1800 4 0")?;
        assert!(c.scrolling());
        // Fingers that come back stop it, once.
        for scroll in [Scroll::Rest, Scroll::Rest, lifted(9., 9.)] {
            c.on_scroll(d, tx, scroll, at)?;
        }
        expect("I 1 W 0 0 128 0")?;
        assert!(!c.scrolling());
        // Nothing coasts after fingers that rested, or once it goes on.
        for speed in [0., 1.] {
            c.on_scroll(d, tx, fingers(1., 0.), at)?;
            c.on_scroll(d, tx, lifted(speed, 0.), at)?;
            c.on_scroll(d, tx, Scroll::Wheel { y: 1., x: 0. }, at)?;
            c.on_scroll(d, tx, Scroll::Rest, at)?;
            expect(&format!(
                "{there}\nI 1 W 36 0 1 0\nI 1 W {} 0 4 0\n{there}\nI 1 W 36 0 0 0",
                speed * 36.
            ))?;
        }
        // The bar has nothing to scroll.
        let Size(w, h) = d.window_size();
        c.bar.app = true;
        c.on_scroll(d, tx, fingers(1., 0.), (w as f32 - 36., h as f32 / 2.))?;
        expect("")?;
        // What the Mac let go of begins again.
        c.on_scroll(d, tx, fingers(1., 0.), at)?;
        expect(&format!("{there}\nI 1 W 36 0 1 0"))?;
        let window = SDL_WindowEvent {
            r#type: SDL_EVENT_WINDOW_FOCUS_LOST,
            ..Default::default()
        };
        c.handle(d, tx, SDL_Event { window })?;
        assert!(!c.scrolling());
        c.on_scroll(d, tx, lifted(9., 0.), at)?;
        tx.able(&crate::protocol::Abilities::default());
        expect("I 1 R 0 0 0 0")
    }

    fn menus_are_searched_here(
        d: &mut Display,
        tx: &Sender,
        expect: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut c = Controls::new(true, &Options::default(), false);
        c.bar.app = true;
        let key = |key, down, held| SDL_Event {
            key: SDL_KeyboardEvent {
                r#type: if down {
                    SDL_EVENT_KEY_DOWN
                } else {
                    SDL_EVENT_KEY_UP
                },
                key,
                down,
                r#mod: held,
                ..Default::default()
            },
        };
        let typed = |text: &'static std::ffi::CStr| {
            let mut e = SDL_Event {
                text: SDL_TextInputEvent {
                    r#type: SDL_EVENT_TEXT_INPUT,
                    text: text.as_ptr(),
                    ..Default::default()
                },
            };
            assert!(unsafe { SDL_PushEvent(&mut e) });
        };
        let search = key(SDLK_P, true, SDL_KMOD_LCTRL | SDL_KMOD_LSHIFT);
        // Without menus, this is a key like any other.
        tx.able(&crate::protocol::Abilities::default());
        c.dispatch(d, tx, Some(search))?;
        expect("I 1 K 35 1 0 3")?;
        tx.able(&crate::protocol::Abilities::parse("9.0.0 text menu"));
        assert!(c.dispatch(d, tx, None)?.repaint && c.bar.menu);
        expect("I 1 L")?;
        c.typing = None;
        c.dispatch(d, tx, None)?;
        assert!(!d.listening());
        c.dispatch(d, tx, Some(search))?;
        assert!(c.menu.is_open());
        expect("I 1 R 0 0 0 0\nI 1 N 0")?;
        d.present(Some(c.overlays()))?;
        let menus = b"\x030\t3\t0\t\tFile\n1\t1\t8\tN\tNew\n1\t1\t8\tS\tSave\n";
        assert!(c.menu.add(menu::Part::parse(menus)?));
        // Letting go of the shortcut, and typing, doesn't reach the Mac.
        c.dispatch(d, tx, Some(key(SDLK_P, false, SDL_KMOD_LCTRL)))?;
        c.dispatch(d, tx, Some(key(SDLK_LCTRL, false, SDL_KMOD_NONE)))?;
        assert!(d.listening());
        typed(c"s");
        assert!(
            c.dispatch(d, tx, Some(key(SDLK_S, true, SDL_KMOD_NONE)))?
                .repaint
        );
        c.dispatch(d, tx, Some(key(SDLK_S, false, SDL_KMOD_NONE)))?;
        d.present(Some(c.overlays()))?;
        let list = c.menu.view().unwrap();
        assert_eq!((list.query.as_str(), list.rows.len()), ("s", 1));
        expect("")?;
        c.dispatch(d, tx, Some(key(SDLK_RETURN, true, SDL_KMOD_NONE)))?;
        assert!(!c.menu.is_open());
        c.dispatch(d, tx, Some(key(SDLK_RETURN, false, SDL_KMOD_NONE)))?;
        expect("I 1 N 3")?;
        // The Mac's own shortcut for it, and the mouse.
        c.dispatch(
            d,
            tx,
            Some(key(SDLK_SLASH, true, SDL_KMOD_LGUI | SDL_KMOD_LSHIFT)),
        )?;
        expect("I 1 R 0 0 0 0\nI 1 N 0")?;
        c.menu.add(menu::Part::parse(menus)?);
        let size = d.window_size();
        let at = List::bounds(size);
        let x = (at.0 + at.2 / 2.) as f32;
        let motion = SDL_Event {
            motion: SDL_MouseMotionEvent {
                r#type: SDL_EVENT_MOUSE_MOTION,
                x,
                y: at.1 as f32 + 110.,
                ..Default::default()
            },
        };
        assert!(c.handle(d, tx, motion)?.repaint && c.local_cursor);
        assert_eq!(c.menu.view().unwrap().chosen, 1);
        // The wheel is for the list, too.
        let wheel = SDL_Event {
            wheel: SDL_MouseWheelEvent {
                r#type: SDL_EVENT_MOUSE_WHEEL,
                y: -3.,
                mouse_x: x,
                mouse_y: at.1 as f32 + 110.,
                ..Default::default()
            },
        };
        c.handle(d, tx, wheel)?;
        expect("")?;
        // What was used last is the first one there.
        click(&mut c, d, tx, x, at.1 as f32 + 75., x);
        expect("I 1 N 3")?;
        c.dispatch(d, tx, Some(search))?;
        click(&mut c, d, tx, 20., 20., 20.);
        assert!(!c.menu.is_open());
        expect("I 1 R 0 0 0 0\nI 1 N 0")?;
        // Now the pointer is the Mac's again.
        c.handle(d, tx, motion)?;
        let (mx, my) = d.pointer(x, at.1 as f32 + 110., false).unwrap();
        expect(&format!("I 1 M {mx} {my} 0 0"))?;
        tx.able(&crate::protocol::Abilities::default());
        c.dispatch(d, tx, None)?;
        assert!(!c.bar.menu && !d.listening());
        Ok(())
    }

    fn the_toolbar_stays_out_of_the_way(d: &Display, tx: &Sender, c: &mut Controls) -> Result<()> {
        let mid = d.window_size().1 as f32 / 2.;
        let to = |c: &mut Controls, x, y, held| {
            let motion = SDL_Event {
                motion: SDL_MouseMotionEvent {
                    r#type: SDL_EVENT_MOUSE_MOTION,
                    state: SDL_MouseButtonFlags(held),
                    x,
                    y,
                    ..Default::default()
                },
            };
            // Nothing of this is for the Mac.
            let allowed = std::mem::replace(&mut c.allowed, false);
            let change = c.dispatch(d, tx, Some(motion));
            c.allowed = allowed;
            (change.unwrap().repaint, c.bar.visible())
        };
        // At first, it shows where it is.
        c.began = None;
        to(c, 600., mid, 0);
        assert!(c.bar.visible());
        c.began = Instant::now().checked_sub(GREETING);
        assert_eq!(to(c, 601., mid, 0), (true, false));
        assert_eq!(to(c, 602., mid, 0), (false, false));
        assert_eq!(to(c, 1150., mid, 0), (true, true));
        assert_eq!(to(c, 1150., mid + 200., 0), (true, false));
        // Selecting text up to the edge isn't about the toolbar.
        assert_eq!(to(c, 1150., mid, 1), (false, false));
        assert_eq!(to(c, 1150., mid, 0), (true, true));
        c.clear_hover();
        assert!(c.dispatch(d, tx, None)?.repaint && !c.bar.visible());
        Ok(())
    }

    fn files_are_dragged_out(d: &Display) -> Result<()> {
        let (socket, peer) = local::pair()?;
        peer.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
        let tx = Sender::start(&socket, true, None)?;
        tx.presented(1);
        let mut lines = BufReader::new(&peer)
            .lines()
            .map(|line| line.expect("writer stopped"))
            .filter(|line| !line.starts_with("PING "));
        let mut expect = |commands: &str| -> Result<()> {
            tx.send(Command::Mute(false))?;
            let mut said: Vec<_> = lines
                .by_ref()
                .take_while(|line| line != "I 1 U 0")
                .collect();
            // Only what is still in the queue is merged.
            said.dedup();
            assert_eq!(said.join("\n"), commands);
            Ok(())
        };
        expect("I 0 C")?;
        let mut c = Controls::new(true, &Options::default(), false);
        let button = |c: &mut Controls, down| {
            let button = SDL_MouseButtonEvent {
                r#type: if down {
                    SDL_EVENT_MOUSE_BUTTON_DOWN
                } else {
                    SDL_EVENT_MOUSE_BUTTON_UP
                },
                button: 1,
                down,
                clicks: 1,
                x: 20.,
                y: 20.,
                ..Default::default()
            };
            c.handle(d, &tx, SDL_Event { button }).map(drop)
        };
        let leave = |c: &mut Controls, held: bool| {
            for x in [-20., -90.] {
                let motion = SDL_MouseMotionEvent {
                    r#type: SDL_EVENT_MOUSE_MOTION,
                    state: SDL_MouseButtonFlags(held.into()),
                    x,
                    y: 20.,
                    ..Default::default()
                };
                c.on_motion(d, &tx, motion)?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let (mx, my) = d.pointer(20., 20., false).unwrap();
        let press = |down| format!("I 1 M {mx} {my} 0 0\nI 1 B 0 {down} 1 0");
        // With a button held, the Mac's pointer stays at the edge.
        let edge = format!("I 1 M 0 {my} 0 0");
        // An older Mac has to be asked every time.
        for (able, files, asked) in [
            ("", false, true),
            ("drags", false, false),
            ("drags", true, true),
        ] {
            tx.able(&crate::protocol::Abilities::parse(&format!("9.0.0 {able}")));
            button(&mut c, true)?;
            expect(&press(1))?;
            if files {
                c.drag_files(d, &tx, "a.pdf".into())?;
                expect("")?;
            }
            let motion = SDL_MouseMotionEvent {
                r#type: SDL_EVENT_MOUSE_MOTION,
                state: SDL_MouseButtonFlags(1),
                x: -9.,
                y: 20.,
                ..Default::default()
            };
            // Something at the edge is easy to miss by a little.
            c.on_motion(d, &tx, motion)?;
            expect(&edge)?;
            leave(&mut c, true)?;
            expect(&format!("{}{edge}", if asked { "I 1 D\n" } else { "" }))?;
            button(&mut c, false)?;
            expect(&press(0))?;
            leave(&mut c, false)?;
            // Too late, or about a drag that has ended.
            c.drag_files(d, &tx, "a.pdf".into())?;
            expect("")?;
        }
        // The Mac may notice after the pointer has left.
        button(&mut c, true)?;
        leave(&mut c, true)?;
        expect(&format!("{}\n{edge}", press(1)))?;
        c.drag_files(d, &tx, "a.pdf".into())?;
        expect("I 1 D")
    }

    #[test]
    fn offscreen_session() -> Result<()> {
        // Never open a visible window or connect to a real user session in tests.
        // SDL before 3.4 only takes these two when nothing else is asked for. The one that
        // we build ourselves has no other.
        let screen = if cfg!(target_os = "linux") {
            c"offscreen"
        } else {
            c"dummy"
        };
        unsafe {
            SDL_SetHintWithPriority(SDL_HINT_VIDEO_DRIVER, screen.as_ptr(), SDL_HINT_OVERRIDE);
            SDL_SetHintWithPriority(SDL_HINT_AUDIO_DRIVER, c"dummy".as_ptr(), SDL_HINT_OVERRIDE);
        }
        let _sdl = Sdl::init(false)?;
        crate::viewer::display::colors_are_true()?;
        crate::viewer::display::follows_the_size()?;
        let mut d = Display::new(Size(2880, 1864), true, true, false, false, None)?;
        let mut c = Controls::new(true, &Options::default(), false);
        let (socket, mut peer) = local::pair()?;
        peer.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
        let tx = Sender::start(&socket, false, None)?;
        tx.presented(1);
        let mut lines = BufReader::new(&peer).lines();
        assert_eq!(lines.next().unwrap()?, "PING 1");
        tx.pong(1);
        let mut ping = 1;
        // A heartbeat can land between any two commands on a slow builder.
        // A known FIFO marker proves silence without guessing a timeout.
        let mut expect = |commands: &str| -> Result<()> {
            tx.send(Command::Mute(false))?;
            for expected in commands.lines().chain(["I 1 U 0"]) {
                loop {
                    let line = lines.next().expect("writer stopped")?;
                    if line.starts_with("PING ") {
                        ping += 1;
                        assert_eq!(line, format!("PING {ping}"));
                        tx.pong(ping);
                    } else {
                        assert_eq!(line, expected);
                        break;
                    }
                }
            }
            Ok(())
        };
        crate::viewer::offline::tests::offers_help(&mut d)?;
        // Leave an SDL poll sentinel ahead of the next click, as a real wait_event loop does.
        let stray_click = || unsafe {
            let mut e: SDL_Event = std::mem::zeroed();
            e.r#type = SDL_EVENT_MOUSE_BUTTON_DOWN.0;
            e.button.button = 1;
            assert!(SDL_PushEvent(&mut e));
        };
        stray_click();
        assert!(wait_event(20).is_some());
        stray_click();
        assert!(!discard_pending());
        // Another test in this program can still wake this one up.
        while let Some(e) = wait_event(20) {
            assert_eq!(unsafe { e.r#type }, SDL_EVENT_USER.0);
        }
        let Size(w, h) = d.window_size();
        assert_eq!(w, 1200);
        let mid = h as f32 / 2.;
        c.bar.app = true;
        assert_eq!(c.bar.hit(Size(w, h), 1164., mid as f64 - 19.), Some(Mute));
        assert_eq!(
            c.bar.hit(Size(w, h), 1164., mid as f64 - 95.),
            Some(Refocus)
        );
        d.present(Some(c.overlays()))?;
        c.handle(
            &d,
            &tx,
            SDL_Event {
                r#type: SDL_EVENT_WINDOW_FOCUS_GAINED.0,
            },
        )?;
        // Focus changes alone must never activate a Mac app.
        expect("")?;
        let quit = SDL_Event {
            key: SDL_KeyboardEvent {
                r#type: SDL_EVENT_KEY_DOWN,
                key: SDLK_Q,
                r#mod: SDL_KMOD_LGUI,
                down: true,
                ..Default::default()
            },
        };
        assert!(matches!(c.handle(&d, &tx, quit)?.action, Some(Disconnect)));
        super_is_shared(&d, &tx, &mut expect)?;
        typing_becomes_keys_or_text(&d, &tx, &mut expect)?;
        menus_are_searched_here(&mut d, &tx, &mut expect)?;
        keys_that_macs_lack(&d, &tx, &mut expect)?;
        linux_computers_get_super(&d, &tx, &mut expect)?;
        links_open_here(&mut d, &tx, &mut expect)?;
        files_are_dragged_out(&d)?;
        fingers_scroll_the_mac(&d, &tx, &mut expect)?;
        // Exercise the whole SDL-to-wire path with compositor-only Ctrl.
        // Transfers are disabled here so V is a key, never a clipboard read.
        assert!(!tx.transfers());
        c.omarchy = true;
        for (key, code) in [(SDLK_A, 0), (SDLK_C, 8), (SDLK_X, 7), (SDLK_V, 9)] {
            for down in [true, false] {
                let event = SDL_Event {
                    key: SDL_KeyboardEvent {
                        r#type: if down {
                            SDL_EVENT_KEY_DOWN
                        } else {
                            SDL_EVENT_KEY_UP
                        },
                        key,
                        down,
                        r#mod: SDL_KMOD_CTRL,
                        ..Default::default()
                    },
                };
                c.handle(&d, &tx, event)?;
                let expected = format!("I 1 K {code} {} 0 8\n", u8::from(down));
                expect(&expected)?;
            }
        }
        c.bar.app = false;
        let e = SDL_Event {
            key: SDL_KeyboardEvent {
                r#type: SDL_EVENT_KEY_DOWN,
                key: SDLK_C,
                r#mod: SDL_KMOD_LGUI,
                down: true,
                ..Default::default()
            },
        };
        c.handle(&d, &tx, e)?;
        expect("I 1 K 8 1 0 8")?;
        // Check the actual wire events for both logical and on-screen T/Y.
        for key in [SDLK_T, SDLK_Y] {
            for down in [true, false] {
                let e = SDL_Event {
                    key: SDL_KeyboardEvent {
                        r#type: if down {
                            SDL_EVENT_KEY_DOWN
                        } else {
                            SDL_EVENT_KEY_UP
                        },
                        key,
                        down,
                        ..Default::default()
                    },
                };
                c.handle(&d, &tx, e)?;
            }
        }
        let ty = "I 1 K 17 1 0 0\nI 1 K 17 0 0 0\nI 1 K 16 1 0 0\nI 1 K 16 0 0 0\n";
        expect(ty)?;
        assert!(!c.keyboard.open);
        click(&mut c, &d, &tx, 1164., mid, 1164.);
        assert!(c.keyboard.open);
        click(&mut c, &d, &tx, 525., 172., 525.);
        click(&mut c, &d, &tx, 575., 172., 575.);
        expect(ty)?;
        d.present(Some(c.overlays()))?;
        click(&mut c, &d, &tx, 910., 222., 750.);
        click(&mut c, &d, &tx, 500., 75., 500.);
        click(&mut c, &d, &tx, 260., 272., 260.);
        click(&mut c, &d, &tx, 340., 222., 340.);
        click(&mut c, &d, &tx, 340., 222., 340.);
        let expected = "I 1 K 0 1 0 1\nI 1 K 0 0 0 1\nI 1 K 0 1 0 0\nI 1 K 0 0 0 0\n";
        expect(expected)?;
        click(&mut c, &d, &tx, 850., 77., 850.);
        assert!(c.keyboard.bottom);
        click(&mut c, &d, &tx, 955., h as f32 - 305., 955.);
        assert!(!c.keyboard.open);
        click(&mut c, &d, &tx, 1164., mid + 38., 1164.);
        assert!(!c.bar.expanded);
        d.present(Some(c.overlays()))?;
        the_toolbar_stays_out_of_the_way(&d, &tx, &mut c)?;
        click(&mut c, &d, &tx, 1190., mid, 1190.);
        assert!(c.bar.expanded);
        for action in [Mute, Fullscreen, Disconnect, KeyboardToggle] {
            c.bar.hover = Some(action);
            d.present(Some(c.overlays()))?;
        }
        expect("")?;
        assert!(c.set_blocked(Some(BannerKind::SameApp)));
        d.present(Some(c.overlays()))?;
        for (action, wire) in [
            (BannerAction::Focus, "I 1 F"),
            (BannerAction::Admit, "I 1 G"),
            (BannerAction::Dismiss, ""),
        ] {
            let (x, y) = c.banner.unwrap().center(Size(w, h), action);
            click(&mut c, &d, &tx, x as f32, y as f32, x as f32);
            expect(wire)?;
        }
        assert!(c.banner.is_none());
        assert!(d.pointer(600., mid, false).is_some());
        c.capture = false;
        d.toggle()?;
        c.dispatch(&d, &tx, None)?;
        assert!(c.bar.full && c.grab == Some(true));
        c.allowed = false;
        c.dispatch(&d, &tx, None)?;
        assert_eq!(c.grab, Some(false));
        d.toggle()?;
        let restored = SDL_Event {
            r#type: SDL_EVENT_WINDOW_RESTORED.0,
        };
        assert!(c.dispatch(&d, &tx, Some(restored))?.resized);
        assert!(!c.bar.full);
        let mut audio = Audio::open("test", false, None)?;
        assert_eq!(audio.metrics(), (0, 0));
        audio.play(&[0xf8, 0xff, 0xfe]);
        assert!(audio.toggle());
        assert!(!audio.toggle());
        let stream = Stream::new(0);
        stream.play(Some(audio));
        assert_eq!(stream.toggle_audio(), Some(true));
        use crate::protocol::wire::{END, Header};
        stream.run(
            &Header {
                kind: END,
                ..Default::default()
            }
            .bytes()[..],
            &tx,
        );
        assert!(stream.take().closed);
        peer.write_all(b"\x00\x00\x08\x00abc")?;
        thread::scope(|scope| {
            let worker = scope.spawn(|| stream.run(BufReader::new(&socket), &tx));
            socket.shutdown(Shutdown::Both).unwrap();
            assert_eq!(worker.join().unwrap().decoded, 0);
        });
        assert!(stream.take().error.is_some());
        drop(stream);
        assert_eq!(unsafe { SDL_WasInit(SDL_INIT_AUDIO) }.0, 0);
        Ok(())
    }

    #[test]
    fn unlock_pointer_forwards_clicks_drags_and_releases_on_focus_loss() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "omaportal-unlock-ptr-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let sock = dir.join("unlock.sock");
        let listener = local::Listener::bind(&sock)?;

        let mut ptr = UnlockPointer::with_path(sock.clone());
        // Hover (no button held) does not use the unlock channel.
        assert!(!ptr.drag(100, 200));
        // Releasing an unpressed button falls back to QUIC.
        assert!(!ptr.button(1, false, 100, 200));

        assert!(ptr.button(1, true, 1000, 2000));
        let (peer, _) = listener.accept()?;
        peer.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut lines = BufReader::new(peer).lines();
        assert_eq!(lines.next().unwrap()?, "P 0 1000 2000");
        assert_eq!(lines.next().unwrap()?, "P 1 1000 2000");

        assert!(ptr.drag(1500, 2500));
        assert_eq!(lines.next().unwrap()?, "P 1 1500 2500");

        assert!(ptr.button(1, false, 1500, 2500));
        assert_eq!(lines.next().unwrap()?, "P 0 1500 2500");

        // Right-click uses RFB button mask 4; release_all clears held buttons.
        assert!(ptr.button(3, true, 3000, 4000));
        assert_eq!(lines.next().unwrap()?, "P 0 3000 4000");
        assert_eq!(lines.next().unwrap()?, "P 4 3000 4000");
        ptr.release_all();
        assert_eq!(lines.next().unwrap()?, "P 0 3000 4000");

        drop(ptr);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
