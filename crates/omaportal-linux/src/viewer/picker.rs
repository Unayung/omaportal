use super::{
    apps::Window,
    keys::Rect,
    overlay::{self, LIST_W, List, Row, list_height},
    panel::{self, Contents},
    typing::{Draft, string},
};
use anyhow::Result;
use cairo::ImageSurface;
use omaportal_session::trouble;
use sdl3_sys::everything::*;
use std::ops::ControlFlow::{self, Break, Continue};

const VISIBLE: usize = 9;

fn matches(windows: &[Window], query: &str) -> Vec<usize> {
    let q = query.to_lowercase();
    windows
        .iter()
        .enumerate()
        .filter(|(_, w)| {
            let text = w.label().to_lowercase();
            q.split_whitespace().all(|word| text.contains(word))
        })
        .map(|(i, _)| i)
        .collect()
}

struct Search<'a> {
    host: &'a str,
    windows: &'a [Window],
    query: String,
    draft: Draft,
    results: Vec<usize>,
    selected: usize,
    offset: usize,
}
impl<'a> Search<'a> {
    fn new(host: &'a str, windows: &'a [Window]) -> Self {
        Self {
            host,
            windows,
            query: String::new(),
            draft: Draft::default(),
            results: matches(windows, ""),
            selected: 0,
            offset: 0,
        }
    }
    fn select(&mut self, index: usize) {
        self.selected = index.min(self.results.len().saturating_sub(1));
        self.offset = self
            .offset
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(VISIBLE));
    }
    fn typed(&mut self) -> bool {
        self.draft = Draft::default();
        self.results = matches(self.windows, &self.query);
        self.select(0);
        true
    }
    fn view(&self) -> List {
        let row = |&index: &usize| {
            let Window { title, app, .. } = &self.windows[index];
            Row {
                title: title.clone(),
                path: app.clone(),
                enabled: true,
                ..Row::default()
            }
        };
        let shown = self.results.iter().skip(self.offset).take(VISIBLE);
        List {
            placeholder: "Windows…",
            query: self.query.clone(),
            draft: self.draft.clone(),
            rows: shown.map(row).collect(),
            chosen: self.selected - self.offset,
            above: self.offset > 0,
            below: self.results.len() > self.offset + VISIBLE,
            note: if self.results.is_empty() {
                "Nothing found"
            } else {
                ""
            },
            place: self.host.to_owned(),
        }
    }
}
impl Contents for Search<'_> {
    type Answer = usize;

    fn size(&self) -> (f64, f64) {
        (LIST_W, list_height(self.windows.len().min(VISIBLE)))
    }
    fn paint(&self) -> Result<ImageSurface> {
        overlay::full_list(&self.view(), self.size().1)
    }
    fn caret(&self) -> Rect {
        let (w, h) = self.size();
        self.view().caret(Rect(0., 0., w, h))
    }
    fn react(&mut self, e: &SDL_Event, (x, y): (f64, f64)) -> ControlFlow<Option<usize>, bool> {
        let old = self.selected;
        // SAFETY: The type says which part of the event there is.
        unsafe {
            match SDL_EventType(e.r#type) {
                SDL_EVENT_TEXT_INPUT => {
                    self.query.push_str(&string(e.text.text));
                    return Continue(self.typed());
                }
                SDL_EVENT_TEXT_EDITING => {
                    let text = string(e.edit.text);
                    self.draft = Draft::new(text, e.edit.start, e.edit.length);
                    return Continue(true);
                }
                SDL_EVENT_KEY_DOWN => match e.key.key {
                    SDLK_ESCAPE if self.query.is_empty() => return Break(None),
                    SDLK_ESCAPE => {
                        self.query.clear();
                        return Continue(self.typed());
                    }
                    SDLK_RETURN | SDLK_KP_ENTER if !self.results.is_empty() => {
                        return Break(Some(self.results[self.selected]));
                    }
                    SDLK_BACKSPACE => {
                        self.query.pop();
                        return Continue(self.typed());
                    }
                    SDLK_DOWN | SDLK_TAB => self.select(old + 1),
                    SDLK_UP => self.select(old.saturating_sub(1)),
                    SDLK_PAGEDOWN => self.select(old + VISIBLE - 1),
                    SDLK_PAGEUP => self.select(old.saturating_sub(VISIBLE - 1)),
                    SDLK_HOME => self.select(0),
                    SDLK_END => self.select(usize::MAX),
                    _ => {}
                },
                SDL_EVENT_MOUSE_WHEEL if e.wheel.y < 0. => self.select(old + 1),
                SDL_EVENT_MOUSE_WHEEL => self.select(old.saturating_sub(1)),
                SDL_EVENT_MOUSE_MOTION | SDL_EVENT_MOUSE_BUTTON_DOWN => {
                    if let Some(row) = self.view().row_at(x, y) {
                        self.select(self.offset + row);
                        if e.r#type == SDL_EVENT_MOUSE_BUTTON_DOWN.0 && e.button.button == 1 {
                            return Break(Some(self.results[self.selected]));
                        }
                    }
                }
                _ => {}
            }
        }
        Continue(self.selected != old)
    }
}

pub(super) fn choose(host: &str, windows: &[Window]) -> Result<Option<usize>> {
    let title = format!("Omaportal · {}", trouble::name(host));
    let names = (c"omaportal-picker", title.as_str());
    panel::ask(names, false, Search::new(host, windows))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search() {
        let window = |title: &str| Window {
            bundle: String::new(),
            icon: Vec::new(),
            id: 1,
            pid: 2,
            app: "Finder".into(),
            title: title.into(),
        };
        let windows = [window("Downloads")];
        assert_eq!(matches(&windows, "down FIND"), [0]);
        assert!(matches(&windows, "safari").is_empty());
        let mut few = Search::new("studio", &windows);
        let view = few.view();
        assert_eq!((view.rows.len(), view.chosen), (1, 0));
        assert_eq!(view.rows[0].path, "Finder");
        assert!(view.note.is_empty() && !view.below);
        few.query = "safari".into();
        assert!(few.typed() && !few.view().note.is_empty());

        let windows: Vec<_> = (0..14).map(|i| window(&format!("No. {i}"))).collect();
        let mut many = Search::new("studio", &windows);
        many.select(10);
        assert_eq!(many.offset, 2);
        let view = many.view();
        assert_eq!((view.rows.len(), view.chosen), (VISIBLE, 8));
        assert!(view.above && view.below);
        many.select(1);
        assert_eq!((many.selected, many.offset), (1, 1));
        let mut key = |key| {
            let mut e = SDL_Event::default();
            e.key.r#type = SDL_EVENT_KEY_DOWN;
            e.key.key = key;
            many.react(&e, (-1., -1.))
        };
        assert_eq!(key(SDLK_END), Continue(true));
        assert_eq!(key(SDLK_DOWN), Continue(false));
        assert_eq!(key(SDLK_RETURN), Break(Some(13)));
        assert_eq!(key(SDLK_ESCAPE), Break(None));
    }
}
