// Asks for the password of a locked Mac. It goes to omaportal-unlock through
// the socket that is the standard input here, and nowhere else.
use super::{
    keys::Rect,
    panel::{self, Contents},
    style::Pen,
    typing::string,
};
use anyhow::{Context, Result};
use cairo::ImageSurface;
use omaportal_session::{look::Color, trouble};
use sdl3_sys::everything::*;
use std::{
    ffi::{CStr, OsString},
    fs::File,
    io::Write,
    ops::ControlFlow::{self, Break, Continue},
    os::fd::AsFd,
    process::exit,
};
use zeroize::Zeroizing;

pub const PROMPT: &str = "--ask-password";
/// The exit code if there is no window to ask in.
const NO_WINDOW: i32 = 3;
const MOST: usize = 256;

struct Prompt {
    title: String,
    hint: String,
    typed: Zeroizing<String>,
    capitals: bool,
}
const WIDTH: f64 = 380.;
const HEIGHT: f64 = 96.;
const EDGE: f64 = 20.;
const FIELD: f64 = EDGE + 30.;
const MIDDLE: f64 = 66.;
const STEP: f64 = 13.;

impl Prompt {
    fn new(user: &str, host: &str) -> Self {
        Self {
            title: format!("Unlock {}", trouble::name(host)),
            hint: format!("Password for {user}"),
            // Never moves, which would leave a part of it behind.
            typed: Zeroizing::new(String::with_capacity(MOST)),
            capitals: false,
        }
    }
    fn add(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            if self.typed.len() + c.len_utf8() <= MOST {
                self.typed.push(c);
            }
        }
    }
    fn paste(&mut self) {
        unsafe {
            let text = SDL_GetClipboardText();
            if !text.is_null() {
                if let Ok(text) = CStr::from_ptr(text).to_str() {
                    self.add(text);
                }
                SDL_free(text.cast());
            }
        }
    }
    /// Where the dots start. The last ones can always be seen.
    fn left(&self) -> f64 {
        let dots = self.typed.chars().count() as f64 * STEP;
        FIELD + (WIDTH - EDGE - FIELD - dots - 4.).min(0.)
    }
}
impl Contents for Prompt {
    type Answer = Zeroizing<String>;

    fn size(&self) -> (f64, f64) {
        (WIDTH, HEIGHT)
    }
    fn paint(&self) -> Result<ImageSurface> {
        let (surface, pen) = Pen::new(WIDTH, HEIGHT)?;
        let (c, look) = (&pen.c, pen.look());
        let text = look.popup.text;
        pen.ink(Color {
            alpha: 1.,
            ..look.popup.background
        });
        c.paint()?;
        let mut right = WIDTH - EDGE;
        if self.capitals {
            let note = "Caps Lock is on";
            pen.font(11., false);
            pen.ink(look.alarm());
            right -= pen.width(note)?;
            pen.write(note, right, 28.)?;
            right -= 16.;
        }
        pen.font(14., true);
        pen.ink(text);
        pen.write(&pen.fitted(&self.title, right - EDGE)?, EDGE, 28.)?;

        // A lock.
        pen.ink(look.strong());
        c.set_line_width(1.6);
        pen.outline(
            Rect(EDGE + 1., MIDDLE - 1.5, 15., 10.5),
            look.corner(2.5).into(),
        );
        c.stroke()?;
        c.new_path();
        c.move_to(EDGE + 4.5, MIDDLE - 1.5);
        c.line_to(EDGE + 4.5, MIDDLE - 5.);
        c.arc(EDGE + 8.5, MIDDLE - 5., 4., std::f64::consts::PI, 0.);
        c.line_to(EDGE + 12.5, MIDDLE - 1.5);
        c.stroke()?;

        let Rect(x, y, w, h) = self.caret();
        pen.outline(Rect(FIELD - 2., 0., WIDTH - EDGE - FIELD + 4., HEIGHT), 0.);
        c.clip();
        if self.typed.is_empty() {
            pen.font(15., false);
            pen.ink(text.fade(0.5));
            let hint = pen.fitted(&self.hint, WIDTH - EDGE - FIELD - 5.)?;
            pen.write(&hint, FIELD + 5., MIDDLE)?;
        }
        pen.ink(text);
        c.new_path();
        for dot in 0..self.typed.chars().count() {
            c.new_sub_path();
            let x = self.left() + STEP * (dot as f64 + 0.5);
            c.arc(x, MIDDLE, 3.2, 0., 2. * std::f64::consts::PI);
        }
        c.fill()?;
        pen.fill(Rect(x, y, w, h), 0., look.accent)?;
        Ok(surface)
    }
    fn caret(&self) -> Rect {
        let dots = self.typed.chars().count() as f64 * STEP;
        Rect(self.left() + dots + 1., MIDDLE - 10., 2., 20.)
    }
    fn react(&mut self, e: &SDL_Event, _: (f64, f64)) -> ControlFlow<Option<Self::Answer>, bool> {
        let before = self.typed.len();
        // SAFETY: The type says which part of the event there is.
        unsafe {
            match SDL_EventType(e.r#type) {
                SDL_EVENT_TEXT_INPUT => self.add(&Zeroizing::new(string(e.text.text))),
                SDL_EVENT_KEY_DOWN => {
                    let held = |keys| e.key.r#mod & keys != SDL_KMOD_NONE;
                    match e.key.key {
                        SDLK_ESCAPE => return Break(None),
                        SDLK_RETURN | SDLK_KP_ENTER if !self.typed.is_empty() => {
                            return Break(Some(std::mem::take(&mut self.typed)));
                        }
                        SDLK_BACKSPACE if held(SDL_KMOD_CTRL) => self.typed.clear(),
                        SDLK_U if held(SDL_KMOD_CTRL) => self.typed.clear(),
                        SDLK_BACKSPACE => drop(self.typed.pop()),
                        SDLK_V if held(SDL_KMOD_CTRL) => self.paste(),
                        SDLK_INSERT if held(SDL_KMOD_SHIFT) => self.paste(),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        Continue(self.recheck() || self.typed.len() != before)
    }
    fn recheck(&mut self) -> bool {
        let capitals = unsafe { SDL_GetModState() } & SDL_KMOD_CAPS != SDL_KMOD_NONE;
        std::mem::replace(&mut self.capitals, capitals) != capitals
    }
}

/// `--ask-password USER HOST`. The answer is two bytes with its length and then
/// the password. Never returns.
pub fn ask(args: &[OsString]) -> ! {
    // SAFETY: Only affects who may look into this process, which is nobody.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) };
    let args: Vec<_> = args.iter().filter_map(|arg| arg.to_str()).collect();
    let [user, host] = args[..] else {
        eprintln!("usage: omaportal {PROMPT} USER HOST");
        exit(2);
    };
    let prompt = Prompt::new(user, host);
    let title = prompt.title.clone();
    match panel::ask((c"omaportal-password", &title), true, prompt) {
        Ok(Some(typed)) => match answer(&typed) {
            Ok(()) => {
                drop(typed);
                exit(0)
            }
            Err(e) => {
                eprintln!("Error: {e:#}");
                drop(typed);
                exit(1)
            }
        },
        Ok(None) => exit(1),
        Err(e) => {
            eprintln!("Error: {e:#}");
            exit(NO_WINDOW)
        }
    }
}
fn answer(typed: &str) -> Result<()> {
    let mut frame = Zeroizing::new(Vec::with_capacity(2 + MOST));
    frame.extend((typed.len() as u16).to_be_bytes());
    frame.extend(typed.as_bytes());
    let socket = std::io::stdin().as_fd().try_clone_to_owned();
    let sent = socket.and_then(|socket| File::from(socket).write_all(&frame));
    sent.context("Could not pass the password on")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(
        prompt: &mut Prompt,
        key: SDL_Keycode,
        held: SDL_Keymod,
    ) -> ControlFlow<Option<String>, bool> {
        let mut e = SDL_Event::default();
        e.key.r#type = SDL_EVENT_KEY_DOWN;
        e.key.key = key;
        e.key.r#mod = held;
        prompt
            .react(&e, (-1., -1.))
            .map_break(|typed| typed.map(|typed| typed.to_string()))
    }
    fn types(prompt: &mut Prompt, text: &CStr) {
        let mut e = SDL_Event::default();
        e.text.r#type = SDL_EVENT_TEXT_INPUT;
        e.text.text = text.as_ptr();
        assert!(prompt.react(&e, (-1., -1.)).is_continue());
    }

    #[test]
    fn takes_a_password() -> Result<()> {
        let mut prompt = Prompt::new("sam", "sam@studio.local");
        assert_eq!(prompt.title, "Unlock studio.local");
        // Enter doesn't send nothing.
        assert_eq!(
            key(&mut prompt, SDLK_RETURN, SDL_KMOD_NONE),
            Continue(false)
        );
        let place = prompt.typed.as_ptr();
        types(&mut prompt, c"a B\n");
        types(&mut prompt, c"\xc3\xa9!");
        assert_eq!(*prompt.typed, "a Bé!");
        for _ in 0..2 {
            assert_eq!(
                key(&mut prompt, SDLK_BACKSPACE, SDL_KMOD_NONE),
                Continue(true)
            );
        }
        assert_eq!(*prompt.typed, "a B");
        assert_eq!(key(&mut prompt, SDLK_U, SDL_KMOD_LCTRL), Continue(true));
        assert!(prompt.typed.is_empty());
        for _ in 0..300 {
            types(&mut prompt, c"x");
        }
        assert_eq!(prompt.typed.len(), MOST);
        assert_eq!(prompt.typed.as_ptr(), place);
        // The caret stays in the window.
        let Rect(x, _, w, _) = prompt.caret();
        assert!(x + w <= WIDTH - EDGE);
        assert_eq!(prompt.paint()?.width(), (2. * WIDTH) as i32);
        assert_eq!(
            key(&mut prompt, SDLK_RETURN, SDL_KMOD_NONE),
            Break(Some("x".repeat(MOST)))
        );
        assert_eq!(key(&mut prompt, SDLK_ESCAPE, SDL_KMOD_NONE), Break(None));
        Ok(())
    }
}
