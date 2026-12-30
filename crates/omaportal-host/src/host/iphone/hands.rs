//! A finger on the phone's screen, and a keyboard at it. They do what the pointer, the
//! wheel and the keyboard do at the viewer.
use super::{
    board::{self, Board, Thing},
    keys::Keyboard,
    phone::{Lock, Phone},
};
use crate::protocol::{COMMAND, Phase, Size};
use anyhow::{Result, anyhow};
use idevice::{
    ReadWrite,
    core_device::{
        ButtonState, DigitizerEdge, DigitizerEventType, DigitizerTarget, GENERAL_PASTEBOARD,
        IndigoHidClient, KeyboardUsage, MainKeyboardService, PasteboardServiceClient,
        TOUCHSCREEN_STATE_CONTACT, TOUCHSCREEN_STATE_RELEASE, UniversalHidServiceClient,
    },
};
use std::{future::pending, mem, slice, sync::mpsc::Sender, time::Duration};
use tokio::{
    sync::mpsc::UnboundedReceiver,
    time::{Instant, sleep, sleep_until},
};

/// What somebody does at the viewer.
pub enum Deed {
    /// Across the picture, which goes to 65535 both ways.
    Move(i32, i32),
    Button(i32, bool),
    Wheel(i32, i32, Phase),
    Key(i32, bool, i32),
    /// Composed over there, so that no keys of the phone make it.
    Text(String),
    /// Something to paste, and who waits until it can be.
    Take(Thing, Sender<()>),
    /// Nothing more comes, and the process ends with this code.
    End(i32),
}

impl Deed {
    /// Whether the next one is no more than a part of this. Only the last place of a pointer
    /// matters, and a longer text comes in pieces.
    fn takes(&self, next: &Self) -> bool {
        matches!(
            (self, next),
            (Self::Move(..), Self::Move(..)) | (Self::Text(_), Self::Text(_))
        )
    }
    fn add(&mut self, next: Self) {
        match (&mut *self, next) {
            (Self::Text(text), Self::Text(more)) => text.push_str(&more),
            (_, next) => *self = next,
        }
    }
}

/// The key that pastes, and what is held with it.
pub const PASTE: (i32, i32) = (9, COMMAND);

/// A shorter touch may be none, and a longer one asks what else there is.
const TAP: Duration = Duration::from_millis(40);
const LONG: Duration = Duration::from_millis(650);
/// Between two keys that only mean something together.
const APART: Duration = Duration::from_millis(5);
/// How long an app may take to fetch what it pastes.
const FETCH: Duration = Duration::from_millis(80);
/// When typing is over, and the phone gets back what was copied there.
const BACK: Duration = Duration::from_millis(1500);
/// How often a finger that swipes moves, as a real screen would tell.
const SLICE: Duration = Duration::from_millis(8);
/// How often to look whether somebody has locked the phone.
const LOOK: Duration = Duration::from_secs(1);

pub struct Hands {
    touch: UniversalHidServiceClient<Box<dyn ReadWrite>>,
    buttons: IndigoHidClient<Box<dyn ReadWrite>>,
    board: Board,
    reader: PasteboardServiceClient<Box<dyn ReadWrite>>,
    /// It counts as a real one, so the phone puts its own away. There is none while the
    /// phone is locked: it would take whatever somebody types here for a passcode.
    keyboard: Option<MainKeyboardService>,
    keys: Keyboard,
    lock: Lock,
    look: Instant,
    screen: Point,
    pointer: Point,
    /// Where the finger is, if it is on the screen.
    finger: Option<Point>,
    /// A button holds it there, at least until then.
    held: Option<Instant>,
    /// The button went down here, on the bar at the bottom. So far this may be a tap.
    bar: Option<Point>,
    /// It pulls that bar.
    pulls: bool,
    swipe: Option<Swipe>,
    /// The next step of a finger that goes on by itself.
    next: Option<Instant>,
    /// What was typed through the clipboard, and what was there before.
    typed: Option<(Thing, Option<Vec<Thing>>)>,
    back: Option<Instant>,
}
impl Hands {
    /// The phone only takes them while somebody looks at its screen.
    pub async fn new(phone: &mut Phone, (Size(w, h), scale): (Size, i32)) -> Result<Self> {
        let screen = Point(
            f64::from(w) / f64::from(scale),
            f64::from(h) / f64::from(scale),
        );
        let mut hands = Self {
            touch: phone.service().await?,
            buttons: phone.service().await?,
            board: phone.service().await?,
            reader: phone.service().await?,
            keyboard: None,
            keys: Keyboard::default(),
            lock: phone.lock().await?,
            look: Instant::now(),
            screen,
            pointer: Point(screen.0 / 2., screen.1 / 2.),
            finger: None,
            held: None,
            bar: None,
            pulls: false,
            swipe: None,
            next: None,
            typed: None,
            back: None,
        };
        // It takes the phone a moment until it hears a keyboard.
        hands.look().await?;
        Ok(hands)
    }

    /// Does what comes until the end.
    pub async fn work(&mut self, deeds: &mut UnboundedReceiver<Deed>) -> Result<i32> {
        let mut some = vec![];
        loop {
            tokio::select! {
                _ = deeds.recv_many(&mut some, 64) => {
                    let mut some = some.drain(..).peekable();
                    while let Some(mut deed) = some.next() {
                        while let Some(next) = some.next_if(|next| deed.takes(next)) {
                            deed.add(next);
                        }
                        match deed {
                            Deed::End(code) => return Ok(code),
                            deed => self.act(deed).await?,
                        }
                    }
                }
                () = at(self.next) => self.go_on().await?,
                () = at(self.back) => self.give_back().await?,
                () = sleep_until(self.look) => self.look().await?,
            }
        }
    }

    /// Lets go of everything, and takes nothing along.
    pub async fn leave(&mut self) -> Result<()> {
        self.lift().await?;
        self.unplug().await?;
        self.give_back().await
    }

    async fn look(&mut self) -> Result<()> {
        if self.lock.closed().await? {
            self.unplug().await?;
        } else if self.keyboard.is_none() {
            self.keyboard = Some(self.touch.create_main_keyboard().await.map_err(unusable)?);
        }
        self.look = Instant::now() + LOOK;
        Ok(())
    }
    async fn unplug(&mut self) -> Result<()> {
        if let Some(mut keyboard) = self.keyboard.take() {
            self.keys = Keyboard::default();
            let done = self.touch.remove_main_keyboard(&mut keyboard).await;
            done.map_err(unusable)?;
        }
        Ok(())
    }

    async fn act(&mut self, deed: Deed) -> Result<()> {
        match deed {
            Deed::Move(x, y) => {
                let part = |along: i32, whole: f64| f64::from(along) / 65535. * whole;
                self.pointer = Point(part(x, self.screen.0), part(y, self.screen.1));
                if let Some(from) = self.bar {
                    if self.pointer.is_near(from) {
                        return Ok(());
                    }
                    (self.bar, self.pulls) = (None, true);
                    self.put(Point(from.0, self.screen.1)).await?;
                    self.next = Some(Instant::now() + SLICE);
                }
                match self.held {
                    Some(_) => self.put(self.pointer).await,
                    None => Ok(()),
                }
            }
            // As good as the button that phones once had.
            Deed::Button(2, true) => self.home().await,
            Deed::Button(2, false) => Ok(()),
            Deed::Button(button, true) => {
                self.end_swipe().await?;
                let least = if button == 0 { TAP } else { LONG };
                let pulls =
                    self.held.is_none() && button == 0 && self.pointer.is_on_bar(self.screen);
                self.held.get_or_insert(Instant::now() + least);
                self.bar = pulls.then_some(self.pointer);
                match self.bar {
                    Some(_) => Ok(()),
                    None => self.put(self.pointer).await,
                }
            }
            Deed::Button(_, false) => match self.held.take() {
                Some(mut until) => {
                    if self.bar.take().is_some() {
                        self.put(self.pointer).await?;
                        until = Instant::now() + TAP;
                    }
                    self.next = None;
                    sleep_until(until).await;
                    self.lift().await
                }
                None => Ok(()),
            },
            Deed::Wheel(up, left, phase) if self.held.is_none() => {
                self.wheel(Point(left.into(), up.into()), phase).await
            }
            Deed::Wheel(..) => Ok(()),
            Deed::Key(key, down, modifiers) => self.key(key, down, modifiers).await,
            Deed::Text(text) => self.text(&text).await,
            Deed::Take(thing, told) => {
                // It stays there, as after copying something at the phone.
                (self.typed, self.back) = (None, None);
                self.board.write(&[thing]).await?;
                let _ = told.send(());
                Ok(())
            }
            Deed::End(_) => Ok(()),
        }
    }

    async fn put(&mut self, at: Point) -> Result<()> {
        let before = self.finger.replace(at);
        if self.pulls {
            let step = match before {
                Some(_) => DigitizerEventType::Position,
                None => DigitizerEventType::Start,
            };
            return self.pull(at, step).await;
        }
        let (x, y) = at.across(self.screen);
        Ok(self
            .touch
            .send_touchscreen(TOUCHSCREEN_STATE_CONTACT, x, y, None)
            .await?)
    }
    async fn lift(&mut self) -> Result<()> {
        if let Some(at) = self.finger.take() {
            if mem::take(&mut self.pulls) {
                return self.pull(at, DigitizerEventType::End).await;
            }
            let (x, y) = at.across(self.screen);
            self.touch
                .send_touchscreen(TOUCHSCREEN_STATE_RELEASE, x, y, None)
                .await?;
        }
        Ok(())
    }

    /// The phone only goes home for a finger that says which edge it came over, from the very
    /// edge on. What it touches otherwise belongs to the app.
    async fn pull(&mut self, Point(x, y): Point, step: DigitizerEventType) -> Result<()> {
        let at = (x / self.screen.0, y / self.screen.1);
        let (edge, screen) = (DigitizerEdge::Bottom, DigitizerTarget::MainScreen);
        let done = self.buttons.send_digitizer(at, None, step, edge, screen);
        Ok(done.await?)
    }

    async fn home(&mut self) -> Result<()> {
        self.buttons
            .send_button(0x0c, 0x40, ButtonState::Down)
            .await?;
        sleep(Duration::from_millis(60)).await;
        Ok(self
            .buttons
            .send_button(0x0c, 0x40, ButtonState::Up)
            .await?)
    }

    async fn wheel(&mut self, by: Point, phase: Phase) -> Result<()> {
        match phase {
            Phase::Wheel => {
                let swipe = match &mut self.swipe {
                    Some(swipe) => swipe,
                    None => {
                        let swipe = Swipe::new(self.pointer, self.screen);
                        self.put(swipe.at).await?;
                        self.swipe.insert(swipe).push(by.slack())
                    }
                };
                swipe.push(by);
                self.next.get_or_insert(Instant::now() + SLICE);
                Ok(())
            }
            Phase::Began | Phase::Moved => {
                if self.next.is_some() || self.swipe.is_none() {
                    self.end_swipe().await?;
                    let swipe = Swipe::new(self.pointer, self.screen);
                    self.put(swipe.at).await?;
                    self.swipe = Some(swipe);
                }
                self.swipe.as_mut().unwrap().push(by);
                self.step(true).await.map(drop)
            }
            // The phone itself lets things coast.
            Phase::Ended => self.end_swipe().await,
            Phase::Rests => Ok(()),
        }
    }

    async fn go_on(&mut self) -> Result<()> {
        let goes_on = match self.finger {
            // A real one that rests says so all the time, and then all the open apps show up.
            Some(at) if self.pulls => self.put(at).await.map(|()| true),
            _ => self.step(false).await,
        };
        if goes_on? {
            self.next = Some(Instant::now() + SLICE);
            return Ok(());
        }
        self.end_swipe().await
    }

    /// Moves the finger of a swipe. False if it has rested long enough for nothing to
    /// coast on.
    async fn step(&mut self, all: bool) -> Result<bool> {
        let Some(swipe) = &mut self.swipe else {
            return Ok(false);
        };
        if swipe.turns_back(all) {
            // There was no more room, so it starts over on the other side.
            let at = swipe.at;
            self.lift().await?;
            self.put(at).await?;
            return Ok(true);
        }
        let (at, still) = (swipe.at, swipe.still);
        self.put(at).await?;
        Ok(still < Swipe::REST)
    }

    async fn end_swipe(&mut self) -> Result<()> {
        self.next = None;
        match self.swipe.take() {
            Some(_) => self.lift().await,
            None => Ok(()),
        }
    }

    async fn key(&mut self, key: i32, down: bool, modifiers: i32) -> Result<()> {
        let Some(keyboard) = &mut self.keyboard else {
            return Ok(());
        };
        for (i, step) in self
            .keys
            .press(key, down, modifiers)
            .into_iter()
            .enumerate()
        {
            if i > 0 {
                sleep(APART).await;
            }
            let keys = step
                .into_iter()
                .filter_map(|key| KeyboardUsage::new(key.into()).ok());
            let done = self.touch.set_main_keyboard_usages(keyboard, keys).await;
            done.map_err(unusable)?;
        }
        Ok(())
    }

    /// The phone has no other way for text that nobody can type there.
    async fn text(&mut self, text: &str) -> Result<()> {
        if self.keyboard.is_none() {
            return Ok(());
        }
        let thing = board::text(text);
        let before = match self.typed.take() {
            Some((_, before)) => before,
            None => self.copied().await?,
        };
        self.board.write(slice::from_ref(&thing)).await?;
        self.typed = Some((thing, before));
        for down in [true, false] {
            self.key(PASTE.0, down, PASTE.1).await?;
            sleep(FETCH / 2).await;
        }
        self.back = Some(Instant::now() + BACK);
        Ok(())
    }

    /// Whatever somebody copied in the meantime stays.
    async fn give_back(&mut self) -> Result<()> {
        self.back = None;
        let Some((typed, Some(before))) = self.typed.take() else {
            return Ok(());
        };
        if self.copied().await?.is_some_and(|now| now == [typed]) {
            self.board.write(&before).await?;
        }
        Ok(())
    }
    /// What the phone's clipboard has. None if something doesn't come along.
    async fn copied(&mut self) -> Result<Option<Vec<Thing>>> {
        let there = self.reader.get(GENERAL_PASTEBOARD).await?;
        Ok(board::things(&there.items))
    }
}

fn unusable(e: impl std::fmt::Debug) -> anyhow::Error {
    anyhow!("The iPhone takes no keyboard: {e:?}")
}

async fn at(time: Option<Instant>) {
    match time {
        Some(time) => sleep_until(time).await,
        None => pending().await,
    }
}

/// In points of the phone, right and down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Point(f64, f64);
impl Point {
    /// As the phone counts, whatever the size of its screen.
    fn across(self, screen: Self) -> (u16, u16) {
        let part = |along: f64, whole: f64| (along / whole * 65535.).round() as u16;
        (part(self.0, screen.0), part(self.1, screen.1))
    }
    /// The bar itself is thin, and close to the edge.
    fn is_on_bar(self, screen: Self) -> bool {
        self.1 > screen.1 - 25.
    }
    /// A button that goes down seldom stays exactly where it is.
    fn is_near(self, other: Self) -> bool {
        (self.0 - other.0).abs().max((self.1 - other.1).abs()) < 4.
    }
    /// So far, a finger may still be about to tap.
    fn slack(self) -> Self {
        let way = |by: f64| if by == 0. { 0. } else { 10_f64.copysign(by) };
        Self(way(self.0), way(self.1))
    }
}

/// A finger that takes along what is under it, as a wheel does at a computer.
struct Swipe {
    screen: Point,
    at: Point,
    /// How far it still has to go.
    rest: Point,
    /// For how many steps it was there already.
    still: u32,
}
impl Swipe {
    /// This many, and the phone knows that the finger doesn't throw anything.
    const REST: u32 = 8;
    /// Swipes that begin or end at an edge mean something else.
    const BEGIN: f64 = 0.12;
    const END: f64 = 0.04;

    fn new(pointer: Point, screen: Point) -> Self {
        let inside =
            |at: f64, whole: f64| at.clamp(Self::BEGIN * whole, (1. - Self::BEGIN) * whole);
        let at = Point(inside(pointer.0, screen.0), inside(pointer.1, screen.1));
        Self {
            screen,
            at,
            rest: Point::default(),
            still: 0,
        }
    }

    fn push(&mut self, by: Point) -> &mut Self {
        self.rest = Point(self.rest.0 + by.0, self.rest.1 + by.1);
        self
    }

    /// Goes on, all the way or as a finger would that slows down. True if it had to start
    /// over instead, because it was at an edge.
    fn turns_back(&mut self, all: bool) -> bool {
        let moved = [
            Self::go(&mut self.at.0, &mut self.rest.0, self.screen.0, all),
            Self::go(&mut self.at.1, &mut self.rest.1, self.screen.1, all),
        ];
        self.still = if moved == [Some(0.); 2] {
            self.still + 1
        } else {
            0
        };
        moved.contains(&None)
    }
    /// How far it went one way. None if there is no more room, and then it is on the other
    /// side.
    fn go(at: &mut f64, rest: &mut f64, whole: f64, all: bool) -> Option<f64> {
        let by = match *rest {
            rest if all || rest.abs() < 4. => rest,
            rest => (rest / 2.).clamp(-whole / 8., whole / 8.),
        };
        let to = (*at + by).clamp(Self::END * whole, (1. - Self::END) * whole);
        let moved = to - *at;
        if moved == 0. && by != 0. {
            *at = if by > 0. {
                Self::BEGIN
            } else {
                1. - Self::BEGIN
            } * whole;
            return None;
        }
        (*at, *rest) = (to, *rest - moved);
        Some(moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Point = Point(393., 852.);

    #[test]
    fn a_wheel_moves_a_finger_that_comes_to_rest() {
        let mut swipe = Swipe::new(Point(200., 400.), SCREEN);
        swipe.push(Point(0., 36.));
        let mut places = vec![];
        while swipe.still < Swipe::REST {
            assert!(!swipe.turns_back(false));
            places.push(swipe.at.1);
        }
        assert_eq!(places.last(), Some(&436.));
        assert!(places.is_sorted() && places[0] > 400.);
        // Fingers on a touchpad say themselves how far to go.
        swipe.push(Point(-3., -36.));
        assert!(!swipe.turns_back(true));
        assert_eq!((swipe.at, swipe.still), (Point(197., 400.), 0));
    }

    #[test]
    fn swipes_stay_away_from_the_edges() {
        for corner in [Point(0., 0.), Point(393., 852.), Point(0., 852.)] {
            let Point(x, y) = Swipe::new(corner, SCREEN).at;
            assert!((40. ..=353.).contains(&x) && (100. ..=752.).contains(&y));
        }
        // A long way takes several fingers, one after the other.
        for all in [true, false] {
            let mut swipe = Swipe::new(Point(200., 700.), SCREEN);
            let (mut from, mut way, mut fingers) = (swipe.at.1, 0., 1);
            swipe.push(Point(0., -2000.));
            for _ in 0..100 {
                let back = swipe.turns_back(all);
                assert!((30. ..=820.).contains(&swipe.at.1));
                if back {
                    fingers += 1;
                } else {
                    way += from - swipe.at.1;
                }
                from = swipe.at.1;
            }
            assert_eq!((way.round(), fingers), (2000., 3));
            assert!(swipe.still >= Swipe::REST);
        }
    }

    #[test]
    fn a_click_on_the_bar_does_not_pull_it() {
        // It is about ten points above the edge.
        let bar = Point(196., 841.);
        for (y, on) in [
            (852., true),
            (841., true),
            (828., true),
            (818., false),
            (3., false),
        ] {
            assert_eq!(Point(196., y).is_on_bar(SCREEN), on, "{y}");
        }
        for (to, near) in [
            (Point(198., 839.), true),
            (Point(196., 836.), false),
            (Point(190., 841.), false),
        ] {
            assert_eq!(to.is_near(bar), near, "{to:?}");
        }
    }

    #[test]
    fn places_go_to_the_very_edge() {
        assert_eq!(Point(0., 0.).across(SCREEN), (0, 0));
        assert_eq!(SCREEN.across(SCREEN), (65535, 65535));
        assert_eq!(Point(196.5, 426.).across(SCREEN), (32768, 32768));
        assert_eq!(Point(0., -36.).slack(), Point(0., -10.));
    }
}
