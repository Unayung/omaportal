//! Where the launcher is, what is selected in it, and what becomes of that.
use crate::{
    LaunchArgs, Start,
    computers::{self, commit_at},
    connection::{self, LaunchIntent, LaunchTarget, Phone},
    field::{Field, Step},
    preferences,
    remote::{self, Catalog, Status},
    rows::{Action, Place, Row, View},
    settings::{self, Machine, Machines},
    trouble::{self, Trouble},
    ui, versions,
};
use anyhow::Result;
use gpui::*;
use omaportal_session::{
    hyprland,
    look::{self, Look},
    pins::{Changes, MENU, Pins},
    recent::{self, Recent},
    shortcuts,
};
use std::{
    cell::OnceCell,
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

/// What is known about one computer.
#[derive(Default)]
pub struct State {
    pub catalog: Catalog,
    /// None until it has answered.
    pub status: Option<Status>,
    pub trouble: Option<Trouble>,
    /// Which of the two computers has an older version.
    pub older: Option<String>,
    pub loading: bool,
    /// What its mirrors receive at the moment.
    pub streams: String,
    pub preview_busy: bool,
    pub generation: u64,
}

impl State {
    /// What helps when run in a terminal, and how a button calls it.
    pub fn fix(&self, machine: &Machine) -> Option<(&'static str, Vec<String>)> {
        if let Some(trouble) = &self.trouble {
            return trouble.remedy();
        }
        if self.older.is_some() {
            return Some(("Update…", versions::update(machine)));
        }
        let limited = |status: &Status| !status.capture || !status.takes_input();
        self.status.as_ref().is_some_and(limited).then(|| {
            let command = ["omaportal", "setup", &machine.host];
            ("Set up…", command.map(str::to_owned).to_vec())
        })
    }
}

type PreviewKey = (String, u32, i32);

/// Nobody reacts to a list within this time.
const QUICK: Duration = Duration::from_millis(600);

/// How long an app usually takes to quit.
const LEAVING: Duration = Duration::from_millis(800);

#[derive(Default)]
pub struct Message {
    pub text: String,
    pub bad: bool,
    /// What the search finds opens as soon as it is there, while this is shown.
    pub promise: bool,
}

pub struct Palette {
    pub focus: FocusHandle,
    pub field: Field,
    /// What the list is searched for: the text without what an input method
    /// still composes. Its letters would only make the list jump.
    pub query: String,
    /// How the typed text was drawn, and where.
    pub line: Option<(ShapedLine, Point<Pixels>)>,
    pub place: Place,
    /// The places before that, and what was selected there.
    trail: Vec<(Place, usize)>,
    pub selection: usize,
    /// Somebody selected it. Until then, it is the best row.
    chosen: bool,
    /// Since when this list can be seen.
    since: Instant,
    pub list: ScrollHandle,
    pub saved: Machines,
    pub states: HashMap<String, State>,
    recent: Recent,
    scope: Option<String>,
    hosts: Vec<String>,
    /// Those on a cable, or why nobody knows. None if this computer can't show any.
    pub phones: Option<Result<Vec<Phone>, String>>,
    looks_for_phones: bool,
    shortcuts: OnceCell<Option<Rc<shortcuts::List>>>,
    preview: Option<(PreviewKey, Option<Arc<RenderImage>>)>,
    /// An app that opens as soon as its computer answers.
    wanted: Option<(String, String)>,
    /// An app that quits if somebody asks for it once more.
    quitting: Option<Row>,
    /// A computer that is being tested.
    tested: Option<String>,
    active: bool,
    pub look: Look,
    pub has_border: bool,
    /// It covers the screen and draws its own panel. Otherwise, it is a window.
    pub layered: bool,
    pub message: Option<Message>,
    pub help: bool,
    pointer: Option<Point<Pixels>>,
}

impl Palette {
    pub fn new(
        saved: Machines,
        args: LaunchArgs,
        look: Look,
        layered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let LaunchArgs { start, id, scoped } = args;
        let wanted = match &start {
            Start::Open(bundle) => Some((id.clone(), bundle.clone())),
            _ => None,
        };
        let place = match start {
            _ if saved.machines.is_empty() => Place::Address(None),
            Start::Home | Start::Open(_) => Place::Home,
            Start::Windows => Place::Windows {
                machine: None,
                bundle: None,
            },
            Start::Choose(bundle) => Place::Windows {
                machine: Some(id.clone()),
                bundle: Some(bundle),
            },
            Start::Computers => Place::Computers,
        };
        let states = saved
            .machines
            .iter()
            .map(|m| (m.id.clone(), State::default()));
        let mut palette = Self {
            focus: cx.focus_handle(),
            field: Field::default(),
            query: String::new(),
            line: None,
            states: states.collect(),
            recent: recent::load(),
            scope: (scoped && place != Place::Computers).then_some(id),
            place,
            trail: vec![],
            selection: 0,
            chosen: false,
            since: Instant::now(),
            list: ScrollHandle::new(),
            saved,
            hosts: vec![],
            phones: connection::shows_phones().then(|| Ok(vec![])),
            looks_for_phones: false,
            shortcuts: OnceCell::new(),
            preview: None,
            wanted,
            quitting: None,
            tested: None,
            active: true,
            look,
            has_border: layered || ui::has_border(window),
            layered,
            message: None,
            help: false,
            pointer: None,
        };
        palette.arrived();
        palette.look_for_phones(cx);
        palette.keep_up(window, cx);
        cx.observe_window_activation(window, |s, window, cx| {
            s.active = window.is_window_active();
            // It would cover whatever the user turns to. macOS may also want to know
            // whether it can connect.
            if !s.active && ui::KIND == WindowKind::PopUp && !s.waits() {
                cx.quit();
            }
            cx.notify();
        })
        .detach();
        palette
    }

    /// Somebody clicked beside the panel. An address that is half typed stays.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        let typing = matches!(self.place, Place::Address(_)) && !self.field.is_empty();
        if self.tested.is_none() && !typing {
            cx.quit();
        }
    }

    /// Whether it still has to do something, or the user has.
    fn waits(&self) -> bool {
        let asked = self.states.values().any(|state| state.loading);
        asked || self.tested.is_some() || matches!(self.place, Place::Address(_))
    }

    /// Follows the selected window, the open mirrors and the theme.
    fn keep_up(&self, window: &Window, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
                let step = this.update(cx, |s, cx| {
                    if !s.active {
                        return;
                    }
                    s.preview(cx);
                    s.look_for_phones(cx);
                    if matches!(s.place, Place::Computers | Place::Computer(_)) {
                        for (id, state) in &mut s.states {
                            state.streams = remote::streams(id)
                        }
                        cx.notify();
                    }
                });
                if step.is_err() {
                    break;
                }
            }
        })
        .detach();
        let (tell, news) = async_channel::unbounded();
        look::follow(move |look| tell.send_blocking(look).is_ok());
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(look) = news.recv().await {
                if this.update_in(cx, |s, w, cx| s.wear(look, w, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// They come and go with their cable.
    fn look_for_phones(&mut self, cx: &mut Context<Self>) {
        let wanted = self.phones.is_some() && self.place == Place::Address(None);
        if !wanted || std::mem::replace(&mut self.looks_for_phones, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let look = async { connection::phones().map_err(|e| e.to_string()) };
            let found = cx.background_executor().spawn(look).await;
            let _ = this.update(cx, |s, cx| {
                s.looks_for_phones = false;
                if s.phones.as_ref() != Some(&found) {
                    let before = s.selected();
                    s.phones = Some(found);
                    s.settle(before, cx);
                }
            });
        })
        .detach();
    }

    fn wear(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        let size = ui::size(&look, cx);
        if !self.layered && size != ui::size(&self.look, cx) {
            window.resize(size);
            hyprland::resize(ui::CLASS, (size.width.into(), size.height.into()));
        }
        self.look = look;
        cx.notify();
    }

    /// What this desktop uses Super for. None if it doesn't say.
    pub fn shortcuts(&self) -> Option<Rc<shortcuts::List>> {
        let list = || shortcuts::listed().map(Rc::new);
        self.shortcuts.get_or_init(list).clone()
    }

    pub fn rows(&self) -> Vec<Row> {
        // The first rows don't have to wait for this.
        let settings = matches!(self.place, Place::Settings(_) | Place::Shortcuts(_));
        let asked = settings || !self.query.is_empty();
        let shortcuts = asked.then(|| self.shortcuts()).flatten();
        let view = View {
            saved: &self.saved,
            states: &self.states,
            recent: &self.recent,
            scope: self.scope.as_deref(),
            place: &self.place,
            query: &self.query,
            hosts: &self.hosts,
            phones: self.phones.as_ref(),
            shortcuts: shortcuts.as_deref(),
            shares: settings::sharing().is_some(),
        };
        view.rows()
    }

    pub fn selected(&self) -> Option<Row> {
        self.rows().into_iter().nth(self.selection)
    }

    pub fn state(&self, machine: usize) -> &State {
        &self.states[&self.saved.machines[machine].id]
    }

    /// The apps of a computer are tiles, as soon as it has answered.
    pub fn tiled(&self) -> bool {
        let Place::Apps { machine, .. } = &self.place else {
            return false;
        };
        let state = self.states.get(machine);
        state.is_some_and(|state| !state.catalog.apps.is_empty())
    }

    fn columns(&self) -> usize {
        if self.tiled() { ui::COLUMNS } else { 1 }
    }

    /// How many apps this computer has, and how many without those that came with its
    /// system. None if there is nothing to choose.
    pub fn sets(&self) -> Option<(usize, usize)> {
        let Place::Apps { machine, .. } = &self.place else {
            return None;
        };
        let apps = &self.states.get(machine)?.catalog.apps;
        let added = apps.values().filter(|app| !app.system).count();
        let choice = self.query.is_empty() && (1..apps.len()).contains(&added);
        choice.then_some((apps.len(), added))
    }

    /// Shows the other set of apps.
    pub fn swap_sets(&mut self, cx: &mut Context<Self>) {
        let before = self.selected();
        if let Place::Apps { added, .. } = &mut self.place {
            *added = !*added;
        }
        let rows = self.rows();
        let same = before.and_then(|before| rows.iter().position(|row| before.same(row)));
        self.list.set_offset(point(px(0.), px(0.)));
        self.select(same.unwrap_or(0), cx)
    }

    // Places

    pub fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        self.wanted = None;
        // The list of computers has all of them, whichever was asked for.
        if place == Place::Computers && self.scope.take().is_some() {
            self.refresh(cx);
        }
        let place = std::mem::replace(&mut self.place, place);
        self.trail.push((place, self.selection));
        self.selection = 0;
        self.arrived();
        self.look_for_phones(cx);
        self.preview(cx);
        cx.notify();
    }

    pub fn can_go_back(&self) -> bool {
        !self.trail.is_empty()
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        let Some((place, selection)) = self.trail.pop() else {
            return cx.quit();
        };
        self.place = place;
        self.selection = selection;
        self.arrived();
        self.chosen = selection > 0;
        self.reveal(true);
        self.preview(cx);
        cx.notify();
    }

    fn arrived(&mut self) {
        self.field = Field::default();
        self.message = None;
        self.quitting = None;
        self.chosen = false;
        self.since = Instant::now();
        self.list.set_offset(point(px(0.), px(0.)));
        if let Place::Address(id) = &self.place {
            self.hosts = computers::known_hosts();
            let host = self
                .saved
                .machines
                .iter()
                .find(|m| Some(&m.id) == id.as_ref());
            if let Some(host) = host.map(|m| m.host.clone()) {
                self.field.set(&host);
                self.field.select_all();
            }
        }
        self.query = self.field.settled();
        if self.place != Place::Home {
            return;
        }
        // The best of what is there. Everything else may still arrive.
        self.selection = self.best(&self.rows());
    }

    fn best(&self, rows: &[Row]) -> usize {
        if self.place == Place::Home && self.query.is_empty() {
            rows.iter().position(Row::opens).unwrap_or(0)
        } else {
            0
        }
    }

    // What the computers have

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.message = None;
        self.quitting = None;
        for i in 0..self.saved.machines.len() {
            let id = &self.saved.machines[i].id;
            if self.scope.as_ref().is_some_and(|scope| scope != id) {
                continue;
            }
            self.fetch(i, cx)
        }
        cx.notify()
    }

    pub fn fetch(&mut self, index: usize, cx: &mut Context<Self>) {
        let machine = self.saved.machines[index].clone();
        let state = self.states.get_mut(&machine.id).unwrap();
        if state.loading {
            return;
        }
        state.loading = true;
        state.generation += 1;
        let generation = state.generation;
        cx.spawn(async move |this, cx| {
            let id = machine.id.clone();
            let ask = move || {
                let status = remote::status(&machine).map_err(|e| Trouble::of(&e, &machine.host));
                let catalog = match &status {
                    Ok(_) => remote::catalog(&machine).map_err(|e| Trouble::of(&e, &machine.host)),
                    Err(trouble) => Err(trouble.clone()),
                };
                (status.ok(), catalog)
            };
            let (status, catalog) = cx.background_executor().spawn(async move { ask() }).await;
            let _ = this.update(cx, |s, cx| {
                // Others may have been removed in the meantime.
                let Some(i) = s.saved.machines.iter().position(|m| m.id == id) else {
                    return;
                };
                let before = s.selected();
                let state = s.states.get_mut(&id).unwrap();
                if state.generation != generation {
                    return;
                }
                state.loading = false;
                state.status = status;
                (state.trouble, state.older) = (None, None);
                match catalog {
                    Ok(catalog) => {
                        let host = versions::Abilities::parse(&catalog.host);
                        state.older = versions::difference(&s.saved.machines[i], &host);
                        state.catalog = catalog;
                        let works = state.fix(&s.saved.machines[i]).is_none();
                        if s.tested.take_if(|tested| *tested == id).is_some() && works {
                            s.say("Everything works")
                        }
                        if let Some((_, bundle)) = s.wanted.take_if(|(of, _)| *of == id) {
                            s.open_app(i, &bundle, cx)
                        }
                    }
                    Err(trouble) => {
                        state.catalog = Catalog::default();
                        state.trouble = Some(trouble);
                        s.tested.take_if(|tested| *tested == id);
                    }
                }
                s.settle(before, cx);
                s.keep_promise(cx);
            });
        })
        .detach();
    }

    /// Enter came before the answer.
    fn keep_promise(&mut self, cx: &mut Context<Self>) {
        if !self.message.as_ref().is_some_and(|message| message.promise) {
            return;
        }
        match self.selected() {
            Some(row) if row.opens() => self.activate(cx),
            // Another computer may have it.
            Some(row) if row.action == Action::Wait => {}
            _ => self.message = None,
        }
    }

    /// Keeps the selection on the same thing while the list changes around it.
    /// Otherwise, Enter could open what just took its place.
    fn settle(&mut self, before: Option<Row>, cx: &mut Context<Self>) {
        let rows = self.rows();
        let seen = self.since.elapsed() > QUICK;
        let same = before.filter(|row| self.chosen || seen && row.opens());
        let same = same.and_then(|before| rows.iter().position(|row| before.same(row)));
        self.selection = match same {
            Some(same) => same,
            None if self.chosen => self.selection.min(rows.len().saturating_sub(1)),
            None => self.best(&rows),
        };
        if self.chosen || self.selection > 0 {
            self.reveal(true);
        }
        self.preview_row(rows.get(self.selection), cx);
        cx.notify();
    }

    // Pictures of windows

    fn clear_preview(&mut self, cx: &mut Context<Self>) {
        if let Some((_, Some(old))) = self.preview.take() {
            cx.drop_image(old, None)
        }
    }

    fn preview_key(&self, row: &Row) -> Option<PreviewKey> {
        let machine = &self.saved.machines[row.machine?];
        let window = row.window.as_ref()?;
        // There is no room for it beside tiles.
        let wanted = row.opens() && machine.settings.previews && !self.tiled();
        wanted.then(|| (machine.id.clone(), window.id, window.pid))
    }

    /// The last picture of this window. None inside means that there won't be one.
    pub fn picture_of(&self, row: &Row) -> Option<Option<Arc<RenderImage>>> {
        let key = self.preview_key(row)?;
        let (_, image) = self.preview.as_ref().filter(|(shown, _)| *shown == key)?;
        Some(image.clone())
    }

    fn preview(&mut self, cx: &mut Context<Self>) {
        let row = self.selected();
        self.preview_row(row.as_ref(), cx);
    }

    fn preview_row(&mut self, row: Option<&Row>, cx: &mut Context<Self>) {
        let Some((row, key)) = row.and_then(|row| Some((row, self.preview_key(row)?))) else {
            return;
        };
        let (Some(i), Some(window)) = (row.machine, row.window.clone()) else {
            return;
        };
        let machine = self.saved.machines[i].clone();
        let state = self.states.get_mut(&machine.id).unwrap();
        if state.preview_busy {
            return;
        }
        state.preview_busy = true;
        let generation = state.generation;
        cx.spawn(async move |this, cx| {
            let ask = async move { remote::preview(&machine, &window).ok() };
            let data = cx.background_executor().spawn(ask).await;
            let _ = this.update(cx, |s, cx| {
                let Some(state) = s.states.get_mut(&key.0) else {
                    return;
                };
                state.preview_busy = false;
                let current = state.generation == generation;
                let selected = s.selected();
                if selected
                    .as_ref()
                    .and_then(|row| s.preview_key(row))
                    .as_ref()
                    != Some(&key)
                {
                    // Somebody moved on while it was on its way.
                    return s.preview_row(selected.as_ref(), cx);
                }
                if !current {
                    return;
                }
                let image = data.and_then(|bytes| {
                    Image::from_bytes(ImageFormat::Png, bytes)
                        .to_image_data(cx.svg_renderer())
                        .ok()
                });
                s.clear_preview(cx);
                s.preview = Some((key, image));
                cx.notify();
            });
        })
        .detach();
    }

    // Selecting

    pub fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        let rows = self.rows();
        let before = std::mem::replace(&mut self.selection, i.min(rows.len().saturating_sub(1)));
        self.chosen = true;
        self.message = None;
        self.quitting = None;
        self.reveal(self.selection >= before);
        self.preview_row(rows.get(self.selection), cx);
        cx.notify()
    }

    /// Scrolls until the selected row and what comes next can be seen. After
    /// the last one, there is some room.
    fn reveal(&self, down: bool) {
        let row = self.selection / self.columns();
        let next = if down { row + 1 } else { row.saturating_sub(1) };
        self.list.scroll_to_item(next);
    }

    /// Selects what the pointer moves to. A list that moves below a resting
    /// pointer, or appears there, leaves the selection alone.
    pub fn point(&mut self, i: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        let before = self.pointer.replace(position);
        if before.is_some_and(|before| before != position) && self.selection != i {
            self.selection = i;
            self.chosen = true;
            self.message = None;
            self.quitting = None;
            self.preview(cx);
            cx.notify();
        }
    }

    /// Up or down.
    fn move_by(&mut self, rows: isize, cx: &mut Context<Self>) {
        let count = self.rows().len();
        let next = vertically(self.selection, rows, self.columns(), count);
        self.select(next, cx)
    }

    /// To the tile beside this one. From the first one, it goes back to where it came from,
    /// but not by just holding the key.
    fn move_along(&mut self, back: bool, held: bool, cx: &mut Context<Self>) {
        match back {
            false => self.select(self.selection + 1, cx),
            true if self.selection > 0 => self.select(self.selection - 1, cx),
            true if self.field.is_empty() && !held => self.back(cx),
            true => {}
        }
    }

    /// To the next heading, such as the next computer, or the one before.
    fn move_group(&mut self, back: bool, cx: &mut Context<Self>) {
        let rows = self.rows();
        let starts = |i: &usize| *i == 0 || rows[*i].heading.is_some() || rows[*i].line;
        let next = if back {
            (0..self.selection).rev().find(starts)
        } else {
            (self.selection + 1..rows.len()).find(starts)
        };
        let around = if back {
            rows.len().saturating_sub(1)
        } else {
            0
        };
        self.select(next.unwrap_or(around), cx);
    }

    /// How many rows fit, less one to keep the orientation.
    fn page(&self) -> isize {
        let visible = self.list.bottom_item().saturating_sub(self.list.top_item());
        visible.saturating_sub(1).max(1) as isize
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let query = self.field.settled();
        if self.query == query {
            return;
        }
        self.query = query;
        self.wanted = None;
        self.quitting = None;
        self.chosen = false;
        self.message = None;
        self.list.set_offset(point(px(0.), px(0.)));
        self.selection = self.best(&self.rows());
        self.preview(cx);
    }

    // Doing

    pub fn say(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            ..Message::default()
        });
    }

    fn note(&mut self, result: Result<()>) {
        self.message = result.err().map(|e| Message {
            text: e.to_string(),
            bad: true,
            ..Message::default()
        });
    }

    /// Starts the viewer. It finds the app's name and icon here, and with them
    /// the right entry in docks and window switchers, before the host answers.
    fn mirror(&mut self, i: usize, target: LaunchTarget, cx: &mut Context<Self>) {
        let machine = &self.saved.machines[i];
        let bundle = match target {
            LaunchTarget::Mirror(bundle) | LaunchTarget::Window { bundle, .. } => Some(bundle),
            _ => None,
        };
        let apps = &self.states[&machine.id].catalog.apps;
        if let Some((bundle, app)) = bundle.and_then(|b| Some((b, apps.get(b)?)))
            && let Some(icon) = &app.icon
            // Its window belongs to all of them.
            && !machine.is_phone()
        {
            // Without an icon, the window opens all the same.
            let _ = Pins::here().introduce(machine, bundle, &app.name, &icon.bytes);
        }
        match remote::connect(machine, LaunchIntent { target }) {
            Ok(()) => cx.quit(),
            Err(e) => self.note(Err(e)),
        }
    }

    fn open_app(&mut self, i: usize, bundle: &str, cx: &mut Context<Self>) {
        let machine = self.saved.machines[i].clone();
        let windows = match self.states[&machine.id].catalog.apps.get(bundle) {
            Some(app) => app.windows.clone(),
            None => {
                return self.note(Err(anyhow::anyhow!("This app isn’t there anymore.")));
            }
        };
        match windows.as_slice() {
            [] => self.mirror(i, LaunchTarget::Mirror(bundle), cx),
            [only] => self.open_window(i, *only, cx),
            _ => {
                let place = Place::Windows {
                    machine: Some(machine.id),
                    bundle: Some(bundle.into()),
                };
                self.go(place, cx)
            }
        }
    }

    fn open_window(&mut self, i: usize, index: usize, cx: &mut Context<Self>) {
        let catalog = &self.states[&self.saved.machines[i].id].catalog;
        let window = catalog.windows[index].clone();
        let app = catalog.apps[&window.bundle].name.clone();
        let target = LaunchTarget::Window {
            id: window.id,
            pid: window.pid,
            bundle: &window.bundle,
            app: if app.is_empty() { &window.bundle } else { &app },
            title: &window.title,
        };
        self.mirror(i, target, cx)
    }

    pub fn activate(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.selected() else {
            return;
        };
        self.message = None;
        self.quitting = None;
        let i = row.machine.unwrap_or_default();
        match row.action {
            Action::App { .. } => self.open_app(i, &row.bundle, cx),
            Action::Window => {
                let windows = &self.state(i).catalog.windows;
                if let Some(index) = windows.iter().position(|w| Some(w) == row.window.as_ref()) {
                    self.open_window(i, index, cx)
                }
            }
            Action::Desktop { virtual_display } => {
                self.mirror(i, LaunchTarget::Desktop { virtual_display }, cx)
            }
            Action::Go(place) => self.go(place, cx),
            Action::Preference(_) | Action::Shortcut(_) | Action::NextComputer => {
                self.change(false, cx)
            }
            Action::Wait if self.query.trim().is_empty() => {}
            Action::Wait => {
                self.message = Some(Message {
                    text: format!("“{}” opens as soon as it is found.", self.query.trim()),
                    promise: true,
                    ..Message::default()
                })
            }
            Action::Trouble => self.fix(i, cx),
            Action::Test => {
                self.tested = Some(self.saved.machines[i].id.clone());
                self.fetch(i, cx)
            }
            Action::Share => match settings::sharing().map(|mut share| share.spawn()) {
                Some(Err(e)) => self.note(Err(e.into())),
                _ => cx.quit(),
            },
            Action::Save(host) => {
                let saved = self.save_address(host, None, cx);
                self.note(saved)
            }
            Action::SavePhone(id) => {
                let name = computers::phone_name(&self.saved);
                let saved = self.save_address(name, Some(id), cx);
                self.note(saved)
            }
            Action::MakeDefault => {
                let id = self.saved.machines[i].id.clone();
                let saved = self.edit(|next| {
                    next.default = id;
                    Ok(())
                });
                let good = saved.is_ok();
                self.note(saved);
                if good {
                    let name = self.saved.machines[i].name();
                    self.say(format!("{name} is the default now"));
                }
            }
            Action::Forget => {
                let forgotten = self.forget(i, cx);
                self.note(forgotten)
            }
            Action::Back => self.back(cx),
        }
        cx.notify()
    }

    /// Whether a desktop could also open on a virtual display.
    pub fn has_other(&self, row: &Row) -> bool {
        let phone = row
            .machine
            .is_some_and(|i| self.saved.machines[i].is_phone());
        matches!(row.action, Action::Desktop { .. }) && !phone
    }

    /// The other way to open something.
    pub fn activate_other(&mut self, cx: &mut Context<Self>) {
        match self.selected() {
            Some(row) if self.has_other(&row) => {
                let target = LaunchTarget::Desktop {
                    virtual_display: row.action
                        == Action::Desktop {
                            virtual_display: false,
                        },
                };
                self.mirror(row.machine.unwrap_or_default(), target, cx)
            }
            _ => self.activate(cx),
        }
    }

    /// Runs what helps in a terminal, or tries again.
    pub fn fix(&mut self, i: usize, cx: &mut Context<Self>) {
        let machine = &self.saved.machines[i];
        match self.states[&machine.id].fix(machine) {
            None => self.fetch(i, cx),
            Some((_, command)) => {
                if trouble::terminal() && trouble::in_terminal(&command) {
                    cx.quit()
                } else {
                    self.say(format!("Run this in a terminal: {}", command.join(" ")));
                }
            }
        }
        cx.notify()
    }

    /// Changes the selected preference or shortcut, or whose preferences these are.
    pub fn change(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some((row, i)) = self
            .selected()
            .and_then(|row| Some((row.clone(), row.machine?)))
        else {
            return;
        };
        match row.action {
            Action::Preference(index) => {
                let preference = &preferences::ALL[index];
                let saved = self.edit(|next| {
                    (preference.change)(&mut next.machines[i].settings, back);
                    Ok(())
                });
                self.note(saved);
                if !self.saved.machines[i].settings.previews {
                    self.clear_preview(cx)
                }
            }
            Action::Shortcut(index) => {
                let Some(list) = self.shortcuts() else {
                    return;
                };
                let saved = self.edit(|next| {
                    let owners = &mut next.machines[i].settings.shortcut_owners;
                    shortcuts::swap(&list.binds[index], &list, owners);
                    Ok(())
                });
                self.note(saved);
            }
            Action::NextComputer => {
                let count = self.saved.machines.len();
                let next = (i + if back { count - 1 } else { 1 }) % count;
                self.place = Place::Settings(self.saved.machines[next].id.clone());
            }
            _ => return,
        }
        self.chosen = true;
        cx.notify()
    }

    pub fn is_pinned(&self, row: &Row) -> bool {
        row.machine
            .is_some_and(|i| Pins::here().pinned(&self.saved.machines[i], &row.bundle))
    }

    pub fn is_favorite(&self, row: &Row) -> bool {
        row.machine.is_some_and(|i| {
            let favorites = &self.saved.machines[i].settings.favorites;
            !row.bundle.is_empty() && favorites.contains(&row.bundle)
        })
    }

    pub fn pin(&mut self, cx: &mut Context<Self>) {
        let Some((row, i)) = self
            .selected()
            .and_then(|row| Some((row.clone(), row.machine?)))
        else {
            return;
        };
        if !row.can_pin() {
            return;
        }
        let machine = &self.saved.machines[i];
        let app = self.states[&machine.id].catalog.apps.get(&row.bundle);
        let (name, icon) = match app {
            Some(app) => (app.name.as_str(), app.icon.as_ref().map(|i| &i.bytes[..])),
            None if row.bundle.is_empty() => ("", None),
            None => return,
        };
        match Pins::here().toggle(machine, &row.bundle, name, icon.unwrap_or_default()) {
            Ok(true) => self.say(format!("Your {MENU} has it now")),
            Ok(false) => self.say(format!("Your {MENU} doesn’t have it anymore")),
            Err(e) => self.note(Err(e)),
        }
        cx.notify()
    }

    pub fn can_quit(&self, row: &Row) -> bool {
        row.machine
            .is_some_and(|i| row.can_quit(&self.state(i).catalog))
    }

    /// Whether the next time counts.
    pub fn is_quitting(&self, row: &Row) -> bool {
        self.quitting.as_ref().is_some_and(|of| of.same(row))
    }

    /// Asks the selected app to quit, after somebody has asked for it twice. A game
    /// or a terminal may lose something without a question.
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        let Some((row, i)) = self
            .selected()
            .filter(|row| self.can_quit(row))
            .and_then(|row| Some((row.clone(), row.machine?)))
        else {
            return;
        };
        cx.notify();
        let app = self.state(i).catalog.apps.get(&row.bundle);
        let name = app.map_or(row.name.clone(), |app| app.name.clone());
        if !self.is_quitting(&row) {
            // The row may be only one of them.
            match app.map_or(0, |app| app.windows.len()) {
                0 | 1 => self.message = None,
                all => self.say(format!("This closes all {all} windows of {name}.")),
            }
            self.chosen = true;
            self.quitting = Some(row);
            return;
        }
        self.quitting = None;
        let machine = self.saved.machines[i].clone();
        self.say(format!("Asking {name} to quit…"));
        cx.spawn(async move |this, cx| {
            let id = machine.id.clone();
            let ask = async move { remote::quit(&machine, &row.bundle) };
            let asked = cx.background_executor().spawn(ask).await;
            if asked.is_ok() {
                // Most are gone by then.
                cx.background_executor().timer(LEAVING).await;
            }
            let _ = this.update(cx, |s, cx| {
                match asked {
                    Ok(()) => s.message = None,
                    Err(e) => s.note(Err(e)),
                }
                if let Some(i) = s.saved.machines.iter().position(|m| m.id == id) {
                    s.fetch(i, cx)
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub fn favorite(&mut self, cx: &mut Context<Self>) {
        let Some((row, i)) = self
            .selected()
            .and_then(|row| Some((row.clone(), row.machine?)))
        else {
            return;
        };
        if row.bundle.is_empty() {
            return;
        }
        let saved = self.edit(|next| {
            let favorites = &mut next.machines[i].settings.favorites;
            if !favorites.remove(&row.bundle) {
                favorites.insert(row.bundle.clone());
            }
            Ok(())
        });
        self.chosen = true;
        self.settle(Some(row), cx);
        self.note(saved);
    }

    // Saved computers

    fn edit<T>(&mut self, f: impl FnOnce(&mut Machines) -> Result<T>) -> Result<T> {
        let mut next = self.saved.clone();
        let value = f(&mut next)?;
        self.saved = commit_at(&Machines::path(), &self.saved, next)?;
        Ok(value)
    }

    fn save_address(
        &mut self,
        host: String,
        phone: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Place::Address(id) = self.place.clone() else {
            return Ok(());
        };
        let index = |saved: &Machines| {
            let id = id.as_ref()?;
            saved.machines.iter().position(|m| m.id == *id)
        };
        let previous = index(&self.saved).map(|i| self.saved.machines[i].clone());
        let i = self.edit(|next| match index(next) {
            Some(i) => {
                next.machines[i].host = host;
                Ok(i)
            }
            None => match phone {
                Some(id) => computers::add_phone(next, id, host),
                None => computers::add_entry(next, host),
            },
        })?;
        let id = self.saved.machines[i].id.clone();
        let state = self.states.entry(id.clone()).or_default();
        *state = State {
            generation: state.generation,
            preview_busy: state.preview_busy,
            ..State::default()
        };
        self.clear_preview(cx);
        self.fetch(i, cx);
        // The first one is what everything is about.
        self.place = match self.trail.is_empty() {
            true => Place::Home,
            false => Place::Computer(id),
        };
        self.trail.pop_if(|(place, _)| *place == self.place);
        self.selection = 0;
        self.arrived();
        let renamed = previous
            .as_ref()
            .map(|old| (old, self.saved.machines[i].host.as_str()));
        let changes = Changes {
            renamed,
            ..Default::default()
        };
        Pins::here().sync(&self.saved, changes)
    }

    fn forget(&mut self, i: usize, cx: &mut Context<Self>) -> Result<()> {
        let removed = self.edit(|next| Ok(computers::remove_entry(next, i)))?;
        self.states.remove(&removed.id);
        // It never comes back under this ID.
        let _ = recent::forget(&removed);
        self.clear_preview(cx);
        self.scope.take_if(|scope| *scope == removed.id);
        self.trail.retain(|(place, _)| match place {
            Place::Home | Place::Computers => true,
            Place::Apps { machine, .. } => *machine != removed.id,
            Place::Windows { machine, .. } => machine.as_ref() != Some(&removed.id),
            Place::Settings(id)
            | Place::Shortcuts(id)
            | Place::Computer(id)
            | Place::Remove(id) => *id != removed.id,
            Place::Address(id) => id.as_ref() != Some(&removed.id),
        });
        if self.saved.machines.is_empty() {
            self.trail.clear();
            self.place = Place::Address(None);
            self.selection = 0;
            self.arrived();
        } else {
            self.back(cx);
        }
        let changes = Changes {
            removed: Some(&removed),
            ..Default::default()
        };
        Pins::here().sync(&self.saved, changes)
    }

    // Keys

    fn shortcut(&mut self, k: &Keystroke, held: bool, cx: &mut Context<Self>) -> bool {
        match k.key.as_str() {
            "r" => self.refresh(cx),
            "d" => self.favorite(cx),
            "p" => self.pin(cx),
            // A key that stays down repeats, but nobody has asked twice then.
            "k" if held => {}
            "k" => self.quit(cx),
            "," | "i" => {
                let id = self.selected().and_then(|row| row.machine);
                let id = id.map(|i| self.saved.machines[i].id.clone());
                let place = match k.key.as_str() {
                    "i" => Place::Computers,
                    _ => Place::Settings(id.unwrap_or_else(|| self.saved.default.clone())),
                };
                if self.place != place && !self.saved.machines.is_empty() {
                    self.go(place, cx)
                }
            }
            "/" | "?" => self.help = true,
            "q" => cx.quit(),
            "w" if self.field.is_empty() || cfg!(target_os = "macos") => cx.quit(),
            "a" => self.field.select_all(),
            "c" | "insert" | "x" => {
                let selected = self.field.text()[self.field.selection()].to_owned();
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                    if k.key == "x" {
                        self.field.insert(None, "");
                        self.typed(cx);
                    }
                }
            }
            "v" => self.paste(cx),
            "u" => {
                self.field.erase(Step::All, true);
                self.typed(cx);
            }
            "w" => {
                self.field.erase(Step::Word, true);
                self.typed(cx);
            }
            // On a Mac, Option goes by words.
            _ if cfg!(target_os = "macos") => return self.travel(Step::All, k, cx),
            _ => return self.travel(Step::Word, k, cx),
        }
        true
    }

    /// Moves or erases that far.
    fn travel(&mut self, step: Step, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        match k.key.as_str() {
            "left" | "right" => self.field.go(step, k.key == "left", k.modifiers.shift),
            "backspace" | "delete" => {
                self.field.erase(step, k.key == "backspace");
                self.typed(cx);
            }
            _ => return false,
        }
        true
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.field.insert(None, text.trim());
            self.typed(cx);
        }
    }

    pub fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let shift = k.modifiers.shift;
        let empty = self.field.is_empty();
        if self.help {
            self.help = false;
            if matches!(k.key.as_str(), "escape" | "f1" | "enter") || k.modifiers.secondary(cx) {
                cx.stop_propagation();
                return cx.notify();
            }
        }
        let handled = if k.modifiers.secondary(cx) {
            self.shortcut(k, e.is_held, cx)
        } else if k.modifiers.alt && cfg!(target_os = "macos") {
            self.travel(Step::Word, k, cx)
        } else if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
            return;
        } else {
            match k.key.as_str() {
                "escape" if self.quitting.is_some() => {
                    self.quitting = None;
                    self.message = None;
                }
                "escape" if empty || matches!(self.place, Place::Address(_)) => self.back(cx),
                "escape" => {
                    self.field = Field::default();
                    self.typed(cx);
                }
                "f1" => self.help = true,
                "tab" if self.sets().is_some() => self.swap_sets(cx),
                "tab" => self.move_group(shift, cx),
                "up" => self.move_by(-1, cx),
                "down" => self.move_by(1, cx),
                "pageup" => self.move_by(-self.page(), cx),
                "pagedown" => self.move_by(self.page(), cx),
                "home" if empty => self.select(0, cx),
                "end" if empty => self.select(usize::MAX, cx),
                "home" | "end" => self.field.go(Step::All, k.key == "home", shift),
                "enter" if shift => self.activate_other(cx),
                "enter" => self.activate(cx),
                "left" | "right" if self.tiled() && !shift => {
                    self.move_along(k.key == "left", e.is_held, cx)
                }
                "left" | "right" if empty => self.sideways(k.key == "left", cx),
                "backspace" if empty && self.can_go_back() => self.back(cx),
                // As Omarchy's own shortcuts paste and cut.
                "insert" if shift => self.paste(cx),
                _ if !self.travel(Step::Letter, k, cx) => return,
                _ => {}
            }
            true
        };
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Into what is behind a row and out again, or through its values.
    fn sideways(&mut self, back: bool, cx: &mut Context<Self>) {
        let row = self.selected();
        match row.map(|row| row.action) {
            Some(Action::Preference(_) | Action::Shortcut(_) | Action::NextComputer) => {
                self.change(back, cx)
            }
            Some(Action::Go(_) | Action::App { windows: 2.. }) if !back => self.activate(cx),
            _ if back && self.can_go_back() => self.back(cx),
            _ => {}
        }
    }
}

/// Where that many rows up or down lead. The last row may be shorter than the others.
fn vertically(from: usize, rows: isize, columns: usize, count: usize) -> usize {
    let last = count.saturating_sub(1);
    let row = (from / columns).saturating_add_signed(rows);
    (row.min(last / columns) * columns + from % columns).min(last)
}

/// What the keyboard and input methods type.
impl EntityInputHandler for Palette {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let inside = self.field.inside(&range);
        actual.replace(self.field.outside(&inside));
        Some(self.field.text()[inside].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.field.outside(&self.field.selection()),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.field
            .composing()
            .map(|range| self.field.outside(&range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.field.commit();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.insert(range, text);
        self.typed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.compose(range, text, selected);
        self.typed(cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, origin) = self.line.as_ref()?;
        let inside = self.field.inside(&range);
        let x = |i| origin.x + line.x_for_index(i);
        Some(Bounds::from_corners(
            point(x(inside.start), bounds.top()),
            point(x(inside.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, origin) = self.line.as_ref()?;
        let i = line.closest_index_for_x(position.x - origin.x);
        Some(self.field.outside(&(0..i)).end)
    }
}

#[cfg(test)]
mod tests {
    use super::vertically;

    #[test]
    fn up_and_down_stay_in_a_column() {
        // Seven, seven and three.
        let go = |from, rows| vertically(from, rows, 7, 17);
        assert_eq!((go(3, 1), go(10, -1), go(3, -1)), (10, 3, 3));
        assert_eq!((go(8, 1), go(12, 1), go(16, 1)), (15, 16, 16));
        assert_eq!((go(5, 9), go(16, -9)), (16, 2));
        // A list has only one.
        let go = |from, rows| vertically(from, rows, 1, 4);
        assert_eq!((go(0, 1), go(1, 9), go(3, -2)), (1, 3, 1));
        assert_eq!(vertically(0, 1, 1, 0), 0);
    }
}
