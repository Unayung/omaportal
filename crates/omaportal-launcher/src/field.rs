//! The line at the top that everything is typed into.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// How far a key moves or erases, forward or back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Letter,
    Word,
    All,
}

const LONGEST: usize = 320;

#[derive(Default)]
pub struct Field {
    text: String,
    /// The next letter goes to the head. In between and the anchor, text is selected.
    head: usize,
    anchor: usize,
    /// What an input method is still composing.
    composing: Option<Range<usize>>,
}

impl Field {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The text without what is still composed.
    pub fn settled(&self) -> String {
        let mut text = self.text.clone();
        if let Some(range) = &self.composing {
            text.replace_range(range.clone(), "");
        }
        text
    }

    pub fn head(&self) -> usize {
        self.head
    }

    pub fn selection(&self) -> Range<usize> {
        self.head.min(self.anchor)..self.head.max(self.anchor)
    }

    pub fn composing(&self) -> Option<Range<usize>> {
        self.composing.clone()
    }

    pub fn set(&mut self, text: &str) {
        *self = Self::default();
        self.insert(None, text);
    }

    /// Input methods count in UTF-16.
    pub fn inside(&self, wide: &Range<usize>) -> Range<usize> {
        let at = |wide: usize| {
            let mut passed = 0;
            let next = self.text.char_indices().find(|(_, c)| {
                let here = passed >= wide;
                passed += c.len_utf16();
                here
            });
            next.map_or(self.text.len(), |(i, _)| i)
        };
        let start = at(wide.start);
        start..at(wide.end).max(start)
    }

    pub fn outside(&self, range: &Range<usize>) -> Range<usize> {
        let at = |i: usize| self.text[..i].encode_utf16().count();
        at(range.start)..at(range.end)
    }

    fn replace(&mut self, wide: Option<Range<usize>>, text: &str) -> Range<usize> {
        let range = match (wide, &self.composing) {
            (Some(wide), _) => self.inside(&wide),
            (None, Some(composing)) => composing.clone(),
            (None, None) => self.selection(),
        };
        let mut text: String = text.chars().filter(|c| !c.is_control()).collect();
        let room = LONGEST.saturating_sub(self.text.len() - range.len());
        while text.len() > room {
            text.pop();
        }
        self.text.replace_range(range.clone(), &text);
        range.start..range.start + text.len()
    }

    /// Without a range, it replaces what is being composed or selected.
    pub fn insert(&mut self, wide: Option<Range<usize>>, text: &str) {
        let new = self.replace(wide, text);
        self.composing = None;
        (self.head, self.anchor) = (new.end, new.end);
    }

    pub fn compose(
        &mut self,
        wide: Option<Range<usize>>,
        text: &str,
        cursor: Option<Range<usize>>,
    ) {
        let new = self.replace(wide, text);
        self.composing = Some(new.clone()).filter(|new| !new.is_empty());
        let cursor = cursor.map_or(new.end, |cursor| {
            let before = self.outside(&(0..new.start)).end;
            self.inside(&(before..before + cursor.end)).end.min(new.end)
        });
        (self.head, self.anchor) = (cursor, cursor);
    }

    pub fn commit(&mut self) {
        self.composing = None;
    }

    fn target(&self, step: Step, back: bool) -> usize {
        let (before, after) = self.text.split_at(self.head);
        match (step, back) {
            (Step::All, true) => 0,
            (Step::All, false) => self.text.len(),
            (Step::Letter, true) => before
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i),
            (Step::Letter, false) => self.head + after.graphemes(true).next().map_or(0, str::len),
            (Step::Word, true) => before
                .unicode_word_indices()
                .next_back()
                .map_or(0, |(i, _)| i),
            (Step::Word, false) => {
                let word = after.unicode_word_indices().next();
                word.map_or(self.text.len(), |(i, word)| self.head + i + word.len())
            }
        }
    }

    pub fn go(&mut self, step: Step, back: bool, select: bool) {
        let selection = self.selection();
        self.head = match step {
            // Leaves a selection at the end that the arrow points to.
            Step::Letter if !select && !selection.is_empty() => {
                if back {
                    selection.start
                } else {
                    selection.end
                }
            }
            _ => self.target(step, back),
        };
        if !select {
            self.anchor = self.head;
        }
    }

    pub fn put(&mut self, at: usize, select: bool) {
        self.head = self.text.floor_char_boundary(at);
        if !select {
            self.anchor = self.head;
        }
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.head) = (0, self.text.len());
    }

    pub fn erase(&mut self, step: Step, back: bool) {
        if self.selection().is_empty() {
            self.anchor = self.target(step, back);
        }
        self.insert(None, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str) -> Field {
        let mut field = Field::default();
        field.set(text);
        field
    }

    #[test]
    fn typing_moving_and_erasing() {
        let mut f = field("open e\u{301}te\u{301} now");
        f.erase(Step::Word, true);
        assert_eq!(f.text(), "open e\u{301}te\u{301} ");
        f.go(Step::Letter, true, false);
        f.erase(Step::Letter, true);
        assert_eq!(f.text(), "open e\u{301}t ");
        f.go(Step::Word, true, true);
        assert_eq!(&f.text()[f.selection()], "e\u{301}t");
        f.go(Step::Letter, false, false);
        assert_eq!(f.head(), 9);
        f.go(Step::All, true, false);
        f.erase(Step::Letter, true);
        f.erase(Step::Word, false);
        f.erase(Step::Letter, false);
        assert_eq!(f.text(), "e\u{301}t ");
        f.select_all();
        f.insert(None, "x\ny\tz");
        assert_eq!((f.text(), f.head()), ("xyz", 3));
        f.put(1, false);
        f.insert(None, "👩‍💻");
        f.erase(Step::Letter, true);
        assert_eq!((f.text(), f.head()), ("xyz", 1));
        f.erase(Step::All, true);
        assert_eq!(f.text(), "yz");
        f.erase(Step::All, false);
        assert!(f.is_empty());
    }

    #[test]
    fn composing_in_the_middle() {
        let mut f = field("a😀b");
        f.go(Step::Letter, true, false);
        for text in ["ㄒ", "ㄒㄧ", "信"] {
            f.compose(None, text, None);
            assert_eq!(f.text(), format!("a😀{text}b"));
            assert_eq!(f.settled(), "a😀b");
        }
        assert_eq!(f.outside(&f.composing().unwrap()), 3..4);
        f.insert(None, "信箱");
        assert_eq!((f.text(), f.composing()), ("a😀信箱b", None));
        assert_eq!(f.settled(), "a😀信箱b");
        assert_eq!(f.outside(&f.selection()), 5..5);
        // Giving up leaves nothing behind.
        f.compose(None, "ㄅ", Some(1..1));
        f.compose(None, "", None);
        assert_eq!((f.text(), f.composing()), ("a😀信箱b", None));
        // Some input methods replace what is already there.
        f.insert(Some(3..5), "mail");
        assert_eq!(f.text(), "a😀mailb");
        f.insert(Some(90..99), "!");
        assert_eq!(f.text(), "a😀mailb!");
    }

    #[test]
    fn has_an_end() {
        let mut f = field(&"字".repeat(200));
        assert_eq!(f.text().len(), 318);
        f.insert(None, "ab字");
        assert_eq!(f.text().len(), 320);
        f.compose(None, "ㄅ", None);
        assert_eq!(f.composing(), None);
        assert_eq!(f.text().len(), 320);
    }
}
