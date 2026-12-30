pub mod wire;
use anyhow::{Result, bail, ensure};
use std::{
    cmp::Ordering,
    fmt,
    io::{BufRead, Read},
};

pub const MAX_TRANSFER: usize = 64 * 1024 * 1024;
pub const LIMIT: i32 = 4096;
pub const SHIFT: i32 = 1;
pub const CONTROL: i32 = 2;
pub const OPTION: i32 = 4;
pub const COMMAND: i32 = 8;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size(pub i32, pub i32);
impl Size {
    pub fn valid(self) -> bool {
        let Self(w, h) = self;
        (640..=LIMIT).contains(&w) && (400..=LIMIT).contains(&h) && (w | h) & 1 == 0
    }
    pub fn fit(self) -> Option<Self> {
        let Self(w, h) = self;
        if w <= 0 || h <= 0 {
            return None;
        }
        let scale = 1f64
            .max(640. / w as f64)
            .max(400. / h as f64)
            .min(LIMIT as f64 / w.max(h) as f64);
        let even = |x: i32| (x as f64 * scale).round() as i32 & !1;
        let size = Self(even(w), even(h));
        size.valid().then_some(size)
    }
}

/// How many pixels make a point, in parts of 120. That is how Wayland counts, and a Mac
/// has one or two of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scale(pub i32);
impl Scale {
    const ONE: f64 = 120.;
    /// Until the viewer says something else.
    pub const TWO: Self = Self(240);
    pub fn new(pixels: f64) -> Self {
        Self((pixels * Self::ONE).round() as i32)
    }
    pub fn valid(self) -> bool {
        (30..=1200).contains(&self.0)
    }
    pub fn pixels(self) -> f64 {
        f64::from(self.0) / Self::ONE
    }
    /// The same points in a picture of another size.
    pub fn resized(self, from: i32, to: i32) -> Self {
        Self::new(self.pixels() * f64::from(to) / f64::from(from))
    }
}

// What Command::Offer says is on the Linux clipboard.
pub const TEXT: i32 = 1;
pub const IMAGE: i32 = 2;
/// A password. Clipboard managers must not record it.
pub const CONCEALED: i32 = 4;
/// Only for a host that says it takes them.
pub const FILES: i32 = 8;

// What Command::Picture asks for. The host falls back to a lower one if it has
// to, so the viewer goes by what arrives.
pub const H264: i32 = 0;
pub const HEVC: i32 = 1;
/// Colors in full resolution, like on the Mac itself.
pub const HEVC_444: i32 = 2;

pub const LONGEST_LINK: usize = 8000;
/// Other addresses would start programs here.
pub fn web_link(link: &str) -> bool {
    let scheme = link.split_once("://").map(|(scheme, _)| scheme);
    link.len() <= LONGEST_LINK
        && link.bytes().all(|b| b.is_ascii_graphic())
        && scheme.is_some_and(|s| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"))
}

/// What a Mac can do beyond PORTAL2 itself. Older hosts don't say.
pub const MAC: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " offer text hevc menu links drags notifications phases quit"
);
/// The same for a computer that runs Linux.
pub const LINUX: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " offer files text phases linux quit"
);
/// The same for one with Windows. Its shortcuts are those of Linux.
pub const WINDOWS: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " offer files text phases linux windows quit"
);
/// The same for an iPhone, which takes the shortcuts of a Mac.
pub const IPHONE: &str = concat!(env!("CARGO_PKG_VERSION"), " text hevc phases iphone");
/// What iOS calls its home screen. It stands for the whole phone, whatever that shows.
pub const WHOLE_PHONE: &str = "com.apple.springboard";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Abilities {
    pub version: String,
    words: Vec<String>,
}
impl Abilities {
    /// Command::Offer and concealed text.
    pub const OFFER: &str = "offer";
    /// Files in Command::Offer.
    pub const FILES: &str = "files";
    /// Command::Text and Command::Caret.
    pub const TEXT: &str = "text";
    /// Command::Picture.
    pub const HEVC: &str = "hevc";
    /// Command::Menu.
    pub const MENU: &str = "menu";
    /// Command::Link.
    pub const LINKS: &str = "links";
    /// Says when files are dragged, and why Command::DragOut brings none.
    pub const DRAGS: &str = "drags";
    /// A Phase in Command::Wheel. Older hosts take every number for points.
    pub const PHASES: &str = "phases";
    /// The query that asks an app to quit.
    pub const QUIT: &str = "quit";
    /// The host isn't a Mac but runs Linux, so shortcuts are on Ctrl there.
    pub const LINUX: &str = "linux";
    pub const WINDOWS: &str = "windows";
    /// The host isn't a computer at all.
    pub const IPHONE: &str = "iphone";

    pub fn parse(text: &str) -> Self {
        let mut words = text.split_ascii_whitespace().map(str::to_owned);
        Self {
            version: words.next().unwrap_or_default(),
            words: words.collect(),
        }
    }
    pub fn has(&self, word: &str) -> bool {
        self.words.iter().any(|w| w == word)
    }
    /// What such a computer can do with this version.
    pub fn current(&self) -> &'static str {
        match () {
            () if self.has(Self::WINDOWS) => WINDOWS,
            () if self.has(Self::LINUX) => LINUX,
            () if self.has(Self::IPHONE) => IPHONE,
            () => MAC,
        }
    }
    /// Less means that the host is older than this program.
    pub fn compared(&self) -> Ordering {
        let this = Self::parse(self.current());
        let number = |v: &str| -> Vec<u32> {
            v.split('.').map(|n| n.parse().unwrap_or(0)).collect()
        };
        let lacks = |a: &Self, b: &Self| b.words.iter().any(|word| !a.has(word));
        number(&self.version)
            .cmp(&number(&this.version))
            .then_with(|| match (lacks(self, &this), lacks(&this, self)) {
                (true, _) => Ordering::Less,
                (false, more) => more.cmp(&false),
            })
    }
}

/// What a scroll is part of, in macOS's numbers. A wheel only has steps. Fingers
/// on a touchpad begin, move and leave, and macOS's apps bounce and coast by that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Phase {
    Wheel = 0,
    Began = 1,
    Moved = 2,
    /// The fingers left at this speed, in points per second instead of points.
    Ended = 4,
    /// They rest on the touchpad, which stops what still coasts.
    Rests = 128,
}
impl TryFrom<i32> for Phase {
    type Error = anyhow::Error;
    fn try_from(number: i32) -> Result<Self> {
        [
            Self::Wheel,
            Self::Began,
            Self::Moved,
            Self::Ended,
            Self::Rests,
        ]
        .into_iter()
        .find(|phase| *phase as i32 == number)
        .ok_or_else(|| anyhow::anyhow!("invalid phase"))
    }
}

/// Text for one key event on the Mac, which carries up to 20 UTF-16 units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Typed {
    bytes: [u8; 3 * Self::UNITS],
    len: usize,
}
impl Typed {
    const UNITS: usize = 20;
    fn new(text: &str) -> Result<Self> {
        ensure!(
            (1..=Self::UNITS).contains(&text.encode_utf16().count())
                && !text.contains(char::is_control),
            "invalid text"
        );
        let mut bytes = [0; 3 * Self::UNITS];
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        Ok(Self {
            bytes,
            len: text.len(),
        })
    }
    /// Leaves out control characters, which would press keys.
    pub fn split(text: &str) -> Vec<Self> {
        let mut parts = vec![String::new()];
        for c in text.chars().filter(|c| !c.is_control()) {
            let part = parts.last_mut().unwrap();
            if part.encode_utf16().count() + c.len_utf16() > Self::UNITS {
                parts.push(c.into());
            } else {
                part.push(c);
            }
        }
        parts.iter().filter_map(|part| Self::new(part).ok()).collect()
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Clipboard,
    /// The kind of what was copied on Linux, the number of that change, and the
    /// last change on the Mac this side has heard of. Only for a host with that
    /// ability. Others end the session.
    Offer(i32, u32, u32),
    /// Asks for the files of the drag that has left the window, which ends on
    /// the Mac.
    DragOut,
    Focus,
    Group,
    Close,
    Mute(bool),
    /// How large the picture should be, and how large a point is in it.
    Resize(Size, Scale),
    Reset,
    Key(i32, bool, bool, i32),
    /// What an input method on Linux composed. Only for a host with that
    /// ability, like Caret.
    Text(Typed),
    /// Ask where the Mac will type next.
    Caret,
    /// How to compress the picture. Only for a host with that ability. Without
    /// it, H.264 stops at 9.4 megapixels.
    Picture(i32),
    /// Ask for the app's menus, or choose the row with this number. Only for a
    /// host with that ability.
    Menu(i32),
    /// This side opens links (1), or the last one belongs on the Mac after
    /// all (2). Only for a host with that ability.
    Link(i32),
    Move(i32, i32, i32),
    Button(i32, bool, i32, i32),
    /// Points up and to the left.
    Wheel(i32, i32, Phase, i32),
}
use Command::*;
impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Clipboard => write!(f, "C"),
            Offer(kinds, change, heard) => write!(f, "O {kinds} {change} {heard}"),
            DragOut => write!(f, "D"),
            Focus => write!(f, "F"),
            Group => write!(f, "G"),
            Close => write!(f, "Q"),
            Mute(b) => write!(f, "U {}", b as u8),
            Resize(Size(w, h), Scale(scale)) => write!(f, "S {w} {h} {scale}"),
            Reset => write!(f, "R 0 0 0 0"),
            Key(k, d, r, m) => write!(f, "K {k} {} {} {m}", d as u8, r as u8),
            Text(text) => {
                write!(f, "T ")?;
                text.bytes().iter().try_for_each(|b| write!(f, "{b:02x}"))
            }
            Caret => write!(f, "L"),
            Picture(codec) => write!(f, "E {codec}"),
            Menu(row) => write!(f, "N {row}"),
            Link(what) => write!(f, "H {what}"),
            Move(x, y, m) => write!(f, "M {x} {y} 0 {m}"),
            Button(b, d, n, m) => write!(f, "B {b} {} {n} {m}", d as u8),
            Wheel(y, x, phase, m) => write!(f, "W {y} {x} {} {m}", phase as i32),
        }
    }
}
impl std::str::FromStr for Command {
    type Err = anyhow::Error;
    fn from_str(line: &str) -> Result<Self> {
        fn next<T: std::str::FromStr>(fields: &mut std::str::SplitAsciiWhitespace) -> Result<T>
        where
            T::Err: std::error::Error + Send + Sync + 'static,
        {
            let field = fields.next();
            Ok(field
                .ok_or_else(|| anyhow::anyhow!("missing field"))?
                .parse()?)
        }
        let mut fields = line.split_ascii_whitespace();
        let kind = fields.next();
        let mut number = || next::<i32>(&mut fields);
        let cmd = match kind {
            Some("C") => Clipboard,
            Some("O") => {
                let kinds = number()?;
                let content = TEXT | IMAGE | FILES;
                ensure!(kinds & content != 0 && kinds & !(content | CONCEALED) == 0);
                Offer(kinds, next(&mut fields)?, next(&mut fields)?)
            }
            Some("T") => {
                let hex = fields.next().unwrap_or_default().as_bytes();
                let digit = |b: &u8| (*b as char).to_digit(16);
                let byte = |pair: &[u8]| Some((digit(&pair[0])? << 4 | digit(pair.get(1)?)?) as u8);
                let bytes: Option<Vec<_>> = hex.chunks(2).map(byte).collect();
                Text(Typed::new(std::str::from_utf8(
                    &bytes.unwrap_or_default(),
                )?)?)
            }
            Some("L") => Caret,
            Some("E") => {
                let codec = number()?;
                ensure!((H264..=HEVC_444).contains(&codec));
                Picture(codec)
            }
            Some("N") => {
                let row = number()?;
                ensure!(row >= 0);
                Menu(row)
            }
            Some("H") => {
                let what = number()?;
                ensure!(matches!(what, 1 | 2));
                Link(what)
            }
            Some("D") => DragOut,
            Some("F") => Focus,
            Some("G") => Group,
            Some("Q") => Close,
            Some("U") => {
                let v = number()?;
                ensure!(matches!(v, 0 | 1));
                Mute(v == 1)
            }
            Some("S") => {
                let size = Size(number()?, number()?);
                let scale = Scale(number()?);
                ensure!(size.valid() && scale.valid());
                Resize(size, scale)
            }
            _ => {
                let (a, b, c, m) = (number()?, number()?, number()?, number()?);
                ensure!(m & !(SHIFT | CONTROL | OPTION | COMMAND) == 0);
                match kind {
                    Some("R") => Reset,
                    Some("K")
                        if (0..128).contains(&a) && matches!(b, 0 | 1) && matches!(c, 0 | 1) =>
                    {
                        Key(a, b == 1, c == 1, m)
                    }
                    Some("M") if u16::try_from(a).is_ok() && u16::try_from(b).is_ok() => {
                        Move(a, b, m)
                    }
                    Some("B")
                        if (0..3).contains(&a) && matches!(b, 0 | 1) && (0..256).contains(&c) =>
                    {
                        Button(a, b == 1, c, m)
                    }
                    Some("W") => Wheel(a, b, c.try_into()?, m),
                    _ => bail!("invalid command"),
                }
            }
        };
        ensure!(fields.next().is_none());
        Ok(cmd)
    }
}
pub fn line(r: &mut impl BufRead, buf: &mut String) -> Result<()> {
    buf.clear();
    if r.take(512).read_line(buf)? == 0 {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    ensure!(
        buf.ends_with('\n'),
        "missing or truncated omaportal message"
    );
    buf.pop();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes() {
        assert_eq!(Size(1411, 1779).fit(), Some(Size(1410, 1778)));
        assert_eq!(Size(5120, 3200).fit(), Some(Size(4096, 2560)));
        assert_eq!(Size(480, 320).fit(), Some(Size(640, 426)));
        assert_eq!(Size(10, 4096).fit(), None);
    }
    #[test]
    fn abilities() {
        let able = Abilities::parse(MAC);
        for word in [
            Abilities::OFFER,
            Abilities::TEXT,
            Abilities::HEVC,
            Abilities::MENU,
        ] {
            assert!(able.has(word));
        }
        assert_eq!(able.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(able.compared(), Ordering::Equal);
        assert_eq!(Abilities::parse(""), Abilities::default());
        let other = Abilities::parse("99.10.0 something-new text");
        assert!(!other.has(Abilities::OFFER) && other.has(Abilities::TEXT));
        assert_eq!(other.compared(), Ordering::Greater);
        for (words, expected) in [
            ("", Ordering::Less),
            ("0.1.99 something-new", Ordering::Less),
            (env!("CARGO_PKG_VERSION"), Ordering::Less),
            (&format!("{MAC} something-new"), Ordering::Greater),
            // Other systems can do other things, and that is no matter of age.
            (LINUX, Ordering::Equal),
            (IPHONE, Ordering::Equal),
            (&format!("{LINUX} something-new"), Ordering::Greater),
            ("0.3.0 linux", Ordering::Less),
        ] {
            assert_eq!(Abilities::parse(words).compared(), expected, "{words}");
        }
    }
    #[test]
    fn text_fits_key_events() {
        let split = |text| -> Vec<String> {
            Typed::split(text)
                .iter()
                .map(|t| String::from_utf8(t.bytes().to_vec()).unwrap())
                .collect()
        };
        assert_eq!(split("嘸蝦米"), ["嘸蝦米"]);
        assert_eq!(split("a\u{7}\nb\t"), ["ab"]);
        assert!(split("\n").is_empty() && split("").is_empty());
        let long = "字".repeat(19) + "👩‍💻" + "字";
        assert_eq!(split(&long), ["字".repeat(19), "👩‍💻字".to_owned()]);
        assert_eq!(split(&long).concat(), long);
        for text in Typed::split(&"字".repeat(41)) {
            let line = format!("I {} {}\n", u64::MAX, Text(text));
            assert!(line.len() < 512 && line.ends_with("e5ad97\n"));
        }
    }
    #[test]
    fn web_links() {
        for link in ["https://a.example/?b=%20#c", "HTTP://[::1]:8080/"] {
            assert!(web_link(link), "{link}");
        }
        let long = format!("https://a.example/{}", "b".repeat(LONGEST_LINK));
        for link in [
            "",
            "https:",
            "//a.example",
            "file:///etc/passwd",
            "javascript://a.example/%0aalert(1)",
            "xhttps://a.example/",
            "-https://a.example/",
            "https://a.example/ b",
            "https://a.example/\n",
            "https://例.example/",
            &long,
        ] {
            assert!(!web_link(link), "{link}");
        }
    }
    #[test]
    fn scales() {
        assert_eq!(Scale::new(2.), Scale::TWO);
        assert_eq!(Scale::new(1.3333334), Scale(160));
        assert_eq!(Scale(150).pixels(), 1.25);
        // Half as many pixels for the same points.
        assert_eq!(Scale::TWO.resized(5120, 2560), Scale(120));
        // One that was odd.
        assert_eq!(Scale(150).resized(1253, 1252), Scale(150));
    }
    #[test]
    fn commands() {
        for cmd in [
            Clipboard,
            Offer(TEXT | CONCEALED, u32::MAX, 0),
            DragOut,
            Focus,
            Group,
            Close,
            Mute(true),
            Resize(Size(640, 400), Scale(150)),
            Reset,
            Key(8, true, false, COMMAND),
            Text(Typed::new("中 文").unwrap()),
            Caret,
            Picture(HEVC_444),
            Menu(0),
            Menu(2999),
            Link(2),
            Move(0, 65535, SHIFT),
            Button(2, false, 1, CONTROL),
            Wheel(-2, 5, Phase::Wheel, OPTION),
            Wheel(-2400, 0, Phase::Ended, 0),
        ] {
            assert_eq!(cmd.to_string().parse::<Command>().unwrap(), cmd);
        }
        for invalid in [
            "K 128 1 0 0",
            "B -1 0 0 0",
            "M 65536 0 0 0",
            "W 1 1 3 0",
            "O 0",
            "O 4",
            "O 9",
            "P -1",
            "P 0",
            "P 67108865",
            "P 3 extra",
            "U 2",
            "E",
            "E 3",
            "E -1",
            "E 1 1",
            "N",
            "N -1",
            "N 1 1",
            "H",
            "H 0",
            "H 3",
            "T",
            "T e",
            "T e4b8",
            "T +1",
            "T 0a",
            "T 61 61",
            "A A",
            "S 641 400 240",
            "S 640 400",
            "S 640 400 0",
        ] {
            assert!(invalid.parse::<Command>().is_err());
        }
    }
}
