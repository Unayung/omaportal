// What a mirror shows while there is nothing to mirror: the last picture, what
// is wrong and a button that helps.
use super::{
    controls::{closes, wait_event},
    display::Display,
    keys::mods,
    options::Options,
    overlay::Card,
    style,
};
use crate::clock::Tick;
use crate::protocol::COMMAND;
use crate::trouble::{self, Kind, Trouble};
use anyhow::Result;
use sdl3_sys::everything::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Close,
    Retry,
    Unlock,
    /// Open the app again after its window was closed on the Mac.
    Reopen,
    /// Pick another window.
    Another,
    /// Run what helps in a terminal and keep waiting here.
    Terminal,
}
use Choice::*;

/// A short interruption only freezes the picture.
const QUIET: Duration = Duration::from_millis(700);
/// A click or key meant for the app must not hit a button that just appeared.
const SETTLE: Duration = Duration::from_millis(400);

pub struct Offline {
    card: Card,
    choices: Vec<Choice>,
    command: Vec<String>,
    /// The user has to do something elsewhere first.
    patient: bool,
    /// Nothing changes unless the user wants it.
    settled: bool,
    from: Instant,
    drawn: Option<Card>,
}

impl Offline {
    pub fn new(o: &Options) -> Self {
        let mut offline = Self {
            card: Card::default(),
            choices: vec![],
            command: vec![],
            patient: false,
            settled: false,
            from: Instant::now(),
            drawn: None,
        };
        let mac = trouble::name(&o.machine.host);
        offline.announce(o.label(), format!("Connecting to {mac}…"));
        offline
    }

    fn show(&mut self, title: String, hint: String, buttons: &[(Choice, &'static str)]) {
        self.card = Card {
            title,
            hint,
            buttons: buttons.iter().map(|(_, label)| *label).collect(),
            ..Card::default()
        };
        self.choices = buttons.iter().map(|(choice, _)| *choice).collect();
        self.patient = false;
        self.settled = false;
        self.from = Instant::now();
        // It may say the same as the last one, before the picture was back.
        self.drawn = None;
    }

    /// Something is on its way.
    pub fn announce(&mut self, title: String, hint: String) {
        self.show(title, hint, &[(Close, "Cancel")]);
    }

    pub fn explain(&mut self, trouble: &Trouble, o: &Options) {
        let known = o.target.bundle().is_some();
        let remedy = trouble.remedy();
        let terminal = remedy.clone().filter(|_| trouble::terminal());
        let first = match trouble.kind {
            Kind::Locked | Kind::Unlock if o.unlock_command().is_some() => (Unlock, "Unlock"),
            Kind::Closed if known => (Reopen, "Open again"),
            Kind::Closed => (Another, "Choose a window"),
            Kind::Ended => (Retry, "Connect again"),
            _ => match &terminal {
                Some((label, _)) => (Terminal, *label),
                None => (Retry, "Try again"),
            },
        };
        let buttons = [first, (Close, "Close")];
        let mut hint = trouble.hint();
        if trouble.kind == Kind::Locked && o.sharing_off {
            hint = "Unlock it there. To do that from here, too, turn on its Screen Sharing.".into();
        }
        if let (Some((_, command)), None) = (remedy, &terminal) {
            hint = format!("{hint} Run: {}", command.join(" "));
        }
        self.show(trouble.title(), hint, &buttons);
        self.command = terminal.map(|(_, command)| command).unwrap_or_default();
        self.patient = !matches!(
            trouble.kind,
            Kind::Offline
                | Kind::Unknown
                | Kind::Silent
                | Kind::Refused
                | Kind::Dropped
                | Kind::Blank
        );
        self.settled = trouble.kind == Kind::Ended;
        if trouble.kind == Kind::Dropped {
            self.from += QUIET;
        }
    }

    /// Takes one event at most, and draws what changed.
    pub fn poll(&mut self, d: &mut Display, note: &str) -> Result<Option<Choice>> {
        let event = wait_event(20);
        if event.is_some_and(closes) {
            return Ok(Some(Close));
        }
        if Instant::now() < self.from {
            return Ok(None);
        }
        if let Some(choice) = event.and_then(|e| self.pressed(d, e)) {
            if choice != Terminal {
                return Ok(Some(choice));
            }
            trouble::in_terminal(&self.command);
        }
        if style::changed() {
            self.drawn = None;
        }
        if self.card.note != note {
            self.card.note = note.into();
        }
        if self.drawn.as_ref() != Some(&self.card) {
            d.offline(&self.card)?;
            self.drawn = Some(self.card.clone());
        }
        Ok(None)
    }

    fn pressed(&mut self, d: &Display, e: SDL_Event) -> Option<Choice> {
        let settled = self.from.elapsed() >= SETTLE;
        unsafe {
            match SDL_EventType(e.r#type) {
                SDL_EVENT_WINDOW_EXPOSED
                | SDL_EVENT_WINDOW_RESIZED
                | SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED => self.drawn = None,
                SDL_EVENT_WINDOW_MOUSE_LEAVE => self.card.hover = None,
                SDL_EVENT_MOUSE_MOTION => {
                    let (x, y) = (e.motion.x.into(), e.motion.y.into());
                    self.card.hover = self.card.hit(d.window_size(), x, y);
                }
                SDL_EVENT_MOUSE_BUTTON_DOWN if settled && e.button.button == 1 => {
                    let (x, y) = (e.button.x.into(), e.button.y.into());
                    let button = self.card.hit(d.window_size(), x, y)?;
                    return Some(self.choices[button]);
                }
                SDL_EVENT_KEY_DOWN if settled && !e.key.repeat && e.key.key == SDLK_RETURN => {
                    let first = *self.choices.first()?;
                    return matches!(first, Retry | Unlock | Reopen).then_some(first);
                }
                // There is no app that could take these now.
                SDL_EVENT_KEY_DOWN
                    if settled
                        && matches!(e.key.key, SDLK_Q | SDLK_W)
                        && mods(e.key.r#mod) == COMMAND =>
                {
                    return Some(Close);
                }
                _ => {}
            }
        }
        None
    }

    /// Until the user decides or it is time to look again.
    pub fn wait(&mut self, d: &mut Display, delay: Option<Duration>) -> Result<Choice> {
        let before = Tick::now();
        self.wait_unless(d, delay, || Tick::now().resumed_since(before))
    }

    fn wait_unless(
        &mut self,
        d: &mut Display,
        delay: Option<Duration>,
        resumed: impl Fn() -> bool,
    ) -> Result<Choice> {
        let start = Instant::now();
        loop {
            let left = delay.map(|delay| delay.saturating_sub(start.elapsed()));
            if left == Some(Duration::ZERO) {
                return Ok(Retry);
            }
            let note = self.note(left);
            let choice = self.poll(d, &note)?;
            // A waking click must not approve an offer from before the
            // suspend. Look what is wrong now first.
            if resumed() && choice != Some(Close) && !self.settled {
                return Ok(Retry);
            }
            if let Some(choice) = choice {
                return Ok(choice);
            }
        }
    }

    /// Below the buttons, while this goes on by itself.
    pub fn note(&self, left: Option<Duration>) -> String {
        match left.map(|left| left.as_millis().div_ceil(1000)) {
            _ if self.choices == [Close] => String::new(),
            None => String::new(),
            Some(_) if self.patient => "Continues by itself after that.".into(),
            Some(0 | 1) => "Trying again…".into(),
            Some(seconds) => format!("Trying again in {seconds} s"),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::protocol::Size;

    fn push(kind: SDL_EventType, fill: impl FnOnce(&mut SDL_Event)) {
        unsafe {
            // Nothing else comes first. A busy computer would not get to this one in time.
            SDL_FlushEvents(SDL_EVENT_FIRST.0, SDL_EVENT_LAST.0);
            let mut e: SDL_Event = std::mem::zeroed();
            e.r#type = kind.0;
            fill(&mut e);
            assert!(SDL_PushEvent(&mut e));
        }
    }

    // Called with the display of the one test that may start SDL.
    pub fn offers_help(d: &mut Display) -> Result<()> {
        let mut o = Options::default();
        o.machine.host = "me@m5".into();
        o.machine.settings.unlock_command = Some(vec!["true".into()]);
        let wait = Some(Duration::from_millis(60));
        let mut offline = Offline::new(&o);
        assert_eq!(offline.wait(d, wait)?, Retry);
        assert_eq!(offline.card.hint, "Connecting to m5…");
        let click = |offline: &Offline, size: Size, button: usize| {
            let (x, y) = offline.card.center(size, button);
            push(SDL_EVENT_MOUSE_BUTTON_DOWN, |e| {
                e.button.button = 1;
                e.button.x = x as f32;
                e.button.y = y as f32;
            });
        };
        let size = d.window_size();
        let locked = Trouble::new(Kind::Locked, "me@m5", "");
        offline.explain(&locked, &o);
        // A click that was on its way when the card came up means nothing.
        click(&offline, size, 0);
        assert_eq!(offline.wait(d, wait)?, Retry);
        offline.from -= SETTLE;
        // Nor does one next to the buttons.
        push(SDL_EVENT_MOUSE_BUTTON_DOWN, |e| e.button.button = 1);
        assert_eq!(offline.wait(d, wait)?, Retry);
        click(&offline, size, 0);
        assert_eq!(offline.wait_unless(d, wait, || true)?, Retry);
        click(&offline, size, 0);
        assert_eq!(offline.wait(d, wait)?, Unlock);
        // It is taken here and never reaches the Mac or a second question.
        assert_eq!(offline.wait(d, wait)?, Retry);
        click(&offline, size, 1);
        assert_eq!(offline.wait(d, None)?, Close);
        push(SDL_EVENT_KEY_DOWN, |e| e.key.key = SDLK_RETURN);
        assert_eq!(offline.wait(d, None)?, Unlock);
        push(SDL_EVENT_QUIT, |_| {});
        assert_eq!(offline.wait_unless(d, None, || true)?, Close);
        let press = |key| {
            push(SDL_EVENT_KEY_DOWN, |e| {
                e.key.key = key;
                e.key.r#mod = SDL_KMOD_LGUI;
            })
        };
        for key in [SDLK_W, SDLK_Q] {
            press(key);
            assert_eq!(offline.wait(d, None)?, Close);
        }

        o.sharing_off = true;
        offline.explain(&locked, &o);
        assert_eq!(offline.choices, [Retry, Close]);
        assert!(offline.card.hint.contains("Screen Sharing"));
        assert_eq!(offline.note(wait), "Continues by itself after that.");
        offline.explain(&Trouble::new(Kind::Closed, "m5", ""), &o);
        assert_eq!(offline.choices, [Another, Close]);
        assert_eq!(offline.note(None), "");
        // Someone over there didn't want it. Waking up is no reason to go on.
        offline.explain(&Trouble::told("m5", "ended", "Somebody ended this"), &o);
        assert_eq!(offline.choices, [Retry, Close]);
        offline.from -= SETTLE;
        click(&offline, size, 1);
        assert_eq!(offline.wait_unless(d, None, || true)?, Close);
        offline.explain(&Trouble::new(Kind::Silent, "m5", ""), &o);
        assert_eq!(
            offline.note(Some(Duration::from_millis(3100))),
            "Trying again in 4 s"
        );
        assert_eq!(offline.note(wait), "Trying again…");
        offline.explain(&Trouble::new(Kind::Blank, "m5", ""), &o);
        assert_eq!(offline.note(wait), "Trying again…");

        // A short interruption stays quiet.
        // So does the next one, and then it says the same again.
        for _ in 0..2 {
            offline.explain(&Trouble::new(Kind::Dropped, "m5", ""), &o);
            // This was for the app, which still seems to be there.
            press(SDLK_W);
            assert_eq!(offline.wait(d, wait)?, Retry);
            assert!(offline.drawn.is_none());
            offline.from -= QUIET;
            assert_eq!(offline.wait(d, wait)?, Retry);
            assert!(offline.drawn.is_some());
        }
        Ok(())
    }
}
