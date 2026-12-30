//! What the list offers in each place, and what a search finds.
use crate::{
    Machines, State,
    connection::Phone,
    preferences::{self, Value},
    remote::{Catalog, RemoteWindow},
    settings::{Machine, System},
};
use omaportal_session::{
    recent::Recent,
    shortcuts::{self, Bind, List},
    versions::Abilities,
};
use std::collections::HashMap;

/// Machines go by their ID here, since others may be removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// What is open on every computer, and what is used often.
    #[default]
    Home,
    /// Everything that is installed on one computer.
    Apps {
        machine: String,
        /// Without what came with its system.
        added: bool,
    },
    /// Of one computer or all of them, and of one app or all of them.
    Windows {
        machine: Option<String>,
        bundle: Option<String>,
    },
    Settings(String),
    /// Who gets what this desktop uses Super for, in apps of this computer.
    Shortcuts(String),
    Computers,
    Computer(String),
    /// Where a computer is. None adds another one.
    Address(Option<String>),
    Remove(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    App {
        windows: usize,
    },
    Window,
    Desktop {
        virtual_display: bool,
    },
    Go(Place),
    Preference(usize),
    /// One of this desktop, by its place in the list.
    Shortcut(usize),
    /// Settings are for one computer at a time.
    NextComputer,
    /// Nothing can be done until it answers.
    Wait,
    /// Does what helps, or tries again.
    Trouble,
    Test,
    /// Lets others open windows of this computer.
    Share,
    Save(String),
    /// An iPhone, by the number that its helper has for it.
    SavePhone(String),
    MakeDefault,
    Forget,
    Back,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub name: String,
    pub note: String,
    pub bad: bool,
}

#[derive(Clone)]
pub struct Row {
    /// The computer that it is about, as an index.
    pub machine: Option<usize>,
    pub action: Action,
    pub name: String,
    /// Less important, right behind the name.
    pub note: String,
    pub bundle: String,
    pub window: Option<RemoteWindow>,
    pub heading: Option<Heading>,
    /// Separated from what is above.
    pub line: bool,
}

impl Row {
    pub fn new(machine: Option<usize>, action: Action, name: &str, note: &str) -> Self {
        Self {
            machine,
            action,
            name: name.into(),
            note: note.into(),
            bundle: String::new(),
            window: None,
            heading: None,
            line: false,
        }
    }

    pub fn can_pin(&self) -> bool {
        matches!(
            self.action,
            Action::App { .. }
                | Action::Window
                | Action::Desktop {
                    virtual_display: false
                }
        )
    }

    /// Something that opens a window here.
    pub fn opens(&self) -> bool {
        matches!(
            self.action,
            Action::App { .. } | Action::Window | Action::Desktop { .. }
        )
    }

    /// Something that is set for one computer.
    fn sets(&self) -> bool {
        matches!(
            self.action,
            Action::Preference(_) | Action::Go(Place::Shortcuts(_))
        )
    }

    /// Whether this app can be asked to quit. A Mac also has those without a window.
    pub fn can_quit(&self, catalog: &Catalog) -> bool {
        let host = Abilities::parse(&catalog.host);
        let open = match self.action {
            Action::Window => true,
            Action::App { windows } => {
                let app = catalog.apps.get(&self.bundle);
                windows > 0 || !host.has(Abilities::LINUX) && app.is_some_and(|app| app.running)
            }
            _ => false,
        };
        // The Finder always stays.
        open && host.has(Abilities::QUIT) && self.bundle != "com.apple.finder"
    }

    /// Whether it is the same thing in an updated list.
    pub fn same(&self, other: &Self) -> bool {
        let id = |row: &Self| row.window.as_ref().map(|w| (w.id, w.pid));
        // An app stays the same when one of its windows opens.
        let app = matches!(self.action, Action::App { .. });
        self.machine == other.machine
            && self.bundle == other.bundle
            && match (&self.action, &other.action) {
                (Action::App { .. }, Action::App { .. }) => app,
                (Action::Window, Action::Window) => id(self) == id(other),
                (a, b) => a == b,
            }
    }
}

/// How long the list of windows of one computer gets before the others follow.
fn limit(computers: usize) -> usize {
    match computers {
        0 | 1 => 8,
        2 => 4,
        _ => 3,
    }
}

/// How many of the apps that were opened last are there, too.
const RECENT: usize = 3;

fn windows(count: usize) -> String {
    match count {
        1 => "1 window".into(),
        n => format!("{n} windows"),
    }
}

/// The part of an app's identifier that people may know, such as "mail" of
/// com.apple.mail, whatever the app is called in their language.
fn known_as(bundle: &str) -> String {
    let words = bundle.split_once('.').map_or(bundle, |(_, rest)| rest);
    words.replace(['.', '-', '_'], " ")
}

/// Lower is better. None doesn't fit at all.
fn rank(query: &str, name: &str, rest: &str) -> Option<u8> {
    let (name, rest) = (name.to_lowercase(), rest.to_lowercase());
    let mut words = query.split_whitespace();
    if !words
        .clone()
        .all(|word| name.contains(word) || rest.contains(word))
    {
        return None;
    }
    let starts = |text: &str, word: &str| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|part| part.starts_with(word))
    };
    Some(if name == query {
        0
    } else if name.starts_with(query) {
        1
    } else if words.clone().all(|word| starts(&name, word)) {
        2
    } else if words.clone().all(|word| name.contains(word)) {
        3
    } else if words.all(|word| starts(&name, word) || starts(&rest, word)) {
        4
    } else {
        5
    })
}

/// Everything that decides what the list shows.
pub struct View<'a> {
    pub saved: &'a Machines,
    pub states: &'a HashMap<String, State>,
    pub recent: &'a Recent,
    /// Only this computer, if one was asked for.
    pub scope: Option<&'a str>,
    pub place: &'a Place,
    pub query: &'a str,
    /// The names in the user's SSH configuration.
    pub hosts: &'a [String],
    /// Those on a cable, or why nobody knows. None if this computer can't show any.
    pub phones: Option<&'a Result<Vec<Phone>, String>>,
    /// None if this desktop doesn't say what it has.
    pub shortcuts: Option<&'a List>,
    /// Whether others can open windows of this computer, too.
    pub shares: bool,
}

impl<'a> View<'a> {
    fn machines(&self) -> impl Iterator<Item = (usize, &'a Machine, &'a State)> + use<'a> {
        let (scope, states) = (self.scope, self.states);
        let all = self.saved.machines.iter().enumerate();
        all.filter(move |(_, m)| scope.is_none_or(|id| id == m.id))
            .map(move |(i, m)| (i, m, &states[&m.id]))
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.saved.machines.iter().position(|m| m.id == id)
    }

    fn several(&self) -> bool {
        self.machines().count() > 1
    }

    pub fn rows(&self) -> Vec<Row> {
        let query = self.query.trim().to_lowercase();
        let rows = match self.place {
            Place::Home if query.is_empty() => return self.home(),
            Place::Home => self.everything(),
            // A search goes through all of them.
            Place::Apps { machine, added } => self.apps(machine, *added && query.is_empty()),
            Place::Windows { machine, bundle } => {
                self.windows(machine.as_deref(), bundle.as_deref())
            }
            Place::Settings(id) => self.settings(id),
            Place::Shortcuts(id) => self.shortcuts(id),
            Place::Computers => self.computers(),
            Place::Computer(id) => self.computer(id),
            // Here, what is typed is the address.
            Place::Address(id) => return self.address(id.as_deref()),
            Place::Remove(id) => return self.remove(id),
        };
        if query.is_empty() {
            return rows;
        }
        let found = self.found(rows, &query);
        if found.is_empty() {
            self.silent()
        } else {
            found
        }
    }

    /// The computers that haven't said what they have. It may be there.
    fn silent(&self) -> Vec<Row> {
        let asked = |id: &str| match self.place {
            Place::Home => true,
            Place::Apps { machine, .. } => machine == id,
            Place::Windows { machine, .. } => machine.as_deref().is_none_or(|only| only == id),
            _ => false,
        };
        let mut machines: Vec<_> = self
            .machines()
            .filter(|(_, m, state)| state.catalog.apps.is_empty() && asked(&m.id))
            .collect();
        machines.sort_by_key(|(_, _, state)| state.trouble.is_some());
        let rows = machines
            .into_iter()
            .map(|(i, m, state)| self.pending(i, m, state));
        rows.collect()
    }

    fn heading(&self, machine: &Machine, state: &State) -> Heading {
        let status = state.status.as_ref();
        let (note, bad) = match (&state.trouble, status) {
            (Some(trouble), _) => (trouble.word().into(), true),
            (None, None) => ("connecting…".into(), false),
            (None, Some(status)) if state.older.is_some() => {
                (format!("update available · {} ms", status.ms), true)
            }
            (None, Some(status)) if !status.capture => ("needs attention".into(), true),
            (None, Some(status)) if !status.takes_input() => {
                (format!("view only · {} ms", status.ms), true)
            }
            (None, Some(status)) => (format!("{} ms", status.ms), false),
        };
        Heading {
            name: machine.name().into(),
            note,
            bad,
        }
    }

    /// Puts the computer's name above its rows, if there is more than one.
    fn group(&self, rows: &mut Vec<Row>, mut group: Vec<Row>, machine: &Machine, state: &State) {
        if let Some(first) = group.first_mut().filter(|_| self.several()) {
            first.heading = Some(self.heading(machine, state));
        }
        rows.append(&mut group);
    }

    /// What stands for a computer that has nothing to show.
    fn pending(&self, i: usize, machine: &Machine, state: &State) -> Row {
        match &state.trouble {
            Some(trouble) => {
                let help = trouble.remedy().map_or("Try again", |(label, _)| label);
                Row::new(Some(i), Action::Trouble, &trouble.title(), help)
            }
            None => {
                let name = format!("Connecting to {}…", machine.name());
                Row::new(Some(i), Action::Wait, &name, "")
            }
        }
    }

    fn window(&self, i: usize, state: &State, index: usize) -> Row {
        let window = &state.catalog.windows[index];
        let app = &state.catalog.apps[&window.bundle].name;
        // Many windows are only called like their app.
        let (name, note) = match window.title.trim() {
            "" => (app.as_str(), ""),
            title if title == app => (title, ""),
            title => (title, app.as_str()),
        };
        let mut row = Row::new(Some(i), Action::Window, name, note);
        row.bundle = window.bundle.clone();
        row.window = Some(window.clone());
        row
    }

    fn app(&self, i: usize, state: &State, bundle: &str) -> Row {
        let app = &state.catalog.apps[bundle];
        let count = app.windows.len();
        let note = match count {
            0 => String::new(),
            count => windows(count),
        };
        let mut row = Row::new(Some(i), Action::App { windows: count }, &app.name, &note);
        row.bundle = bundle.into();
        row.window = app
            .windows
            .first()
            .map(|w| state.catalog.windows[*w].clone());
        row
    }

    fn desktop(&self, i: usize, virtual_display: bool) -> Row {
        let name = if virtual_display {
            "Virtual display"
        } else if self.saved.machines[i].is_phone() {
            "Screen"
        } else {
            "Desktop"
        };
        Row::new(Some(i), Action::Desktop { virtual_display }, name, "")
    }

    fn home(&self) -> Vec<Row> {
        let mut rows = vec![];
        let computers = self.machines().count();
        let mut machines: Vec<_> = self.machines().collect();
        // Those that can't be used now shouldn't be in the way.
        machines.sort_by_key(|(_, _, state)| state.trouble.is_some());
        for (i, m, state) in machines {
            let catalog = &state.catalog;
            let mut group = vec![];
            if catalog.apps.is_empty() {
                group.push(self.pending(i, m, state));
            } else {
                let count = catalog.windows.len();
                // One more fits in place of the row that only says so.
                let most = limit(computers);
                let shown = if count > most + 1 { most } else { count };
                group.extend((0..shown).map(|w| self.window(i, state, w)));
                if count > shown {
                    let place = Place::Windows {
                        machine: Some(m.id.clone()),
                        bundle: None,
                    };
                    let name = format!("{} more windows", count - shown);
                    group.push(Row::new(Some(i), Action::Go(place), &name, ""));
                }
                // What is there already isn't there twice.
                let missing = |bundle: &str| {
                    let app = catalog.apps.get(bundle);
                    app.is_some_and(|app| !app.windows.iter().any(|w| *w < shown))
                };
                let favorites = &m.settings.favorites;
                let recent = self.recent.get(&m.id).into_iter().flatten();
                let recent = recent.filter(|b| missing(b) && !favorites.contains(*b));
                group.extend(recent.take(RECENT).map(|b| self.app(i, state, b)));
                let mut favorites: Vec<_> = favorites.iter().filter(|b| missing(b)).collect();
                favorites.sort_by_key(|b| catalog.apps[*b].name.to_lowercase());
                group.extend(favorites.iter().map(|b| self.app(i, state, b)));
                group.push(self.desktop(i, false));
                group.push(self.installed(i, m, &catalog.apps.len().to_string()));
            }
            self.group(&mut rows, group, m, state);
        }
        rows.extend(self.places());
        rows
    }

    /// The way to all apps of a computer.
    fn installed(&self, i: usize, machine: &Machine, note: &str) -> Row {
        let place = Place::Apps {
            machine: machine.id.clone(),
            added: false,
        };
        Row::new(Some(i), Action::Go(place), "Apps", note)
    }

    fn places(&self) -> Vec<Row> {
        let settings = Place::Settings(self.scope.unwrap_or(&self.saved.default).into());
        let mut rows = vec![
            Row::new(None, Action::Go(settings), "Settings", ""),
            Row::new(None, Action::Go(Place::Computers), "Computers", ""),
        ];
        rows[0].line = true;
        rows
    }

    /// What a search in the first place goes through.
    fn everything(&self) -> Vec<Row> {
        let mut rows = vec![];
        for (i, m, state) in self.machines() {
            let catalog = &state.catalog;
            let mut apps: Vec<_> = catalog.apps.iter().collect();
            apps.sort_by_key(|(_, app)| (!app.running, app.name.to_lowercase()));
            rows.extend(apps.iter().map(|(b, _)| self.app(i, state, b)));
            rows.extend((0..catalog.windows.len()).map(|w| self.window(i, state, w)));
            rows.push(self.desktop(i, false));
            // Windows and phones have no other screen than their own.
            if m.system == System::Unix {
                rows.push(self.desktop(i, true));
            }
            rows.push(self.installed(i, m, m.name()));
        }
        rows.extend(self.places());
        rows.extend(self.machines().map(|(i, m, _)| {
            Row::new(
                Some(i),
                Action::Go(Place::Computer(m.id.clone())),
                m.name(),
                "Computer",
            )
        }));
        let main = self.scope.unwrap_or(&self.saved.default);
        rows.extend(self.settings(main).into_iter().filter(Row::sets));
        rows
    }

    fn found(&self, rows: Vec<Row>, query: &str) -> Vec<Row> {
        const MOST: usize = 80;
        let several = self.several();
        let mut found: Vec<_> = rows
            .into_iter()
            .filter_map(|mut row| {
                (row.heading, row.line) = (None, false);
                let host = row.machine.map_or("", |i| self.saved.machines[i].name());
                let known = known_as(&row.bundle);
                let rest = format!("{} {known} {host}", row.note);
                let rank = rank(query, &row.name, &rest)?;
                let alone = match row.action {
                    Action::Window => {
                        let state = &self.states[&self.saved.machines[row.machine?].id];
                        state.catalog.apps[&row.bundle].windows.len() == 1
                    }
                    _ => false,
                };
                // The app opens its only window already.
                if alone && rank > 3 && *self.place == Place::Home {
                    return None;
                }
                if several && (row.opens() || row.sets()) {
                    let note = [row.note.as_str(), host].join(" · ");
                    row.note = note.trim_start_matches(" · ").into();
                }
                let kind = match row.action {
                    Action::App { .. } => 0,
                    Action::Window => 1,
                    Action::Desktop { .. } => 2,
                    Action::Go(_) => 3,
                    _ => 4,
                };
                Some((rank, kind, row))
            })
            .collect();
        found.sort_by_key(|(rank, kind, _)| (*rank, *kind));
        found
            .into_iter()
            .map(|(_, _, row)| row)
            .take(MOST)
            .collect()
    }

    fn apps(&self, id: &str, added: bool) -> Vec<Row> {
        let Some(i) = self.index(id) else {
            return vec![];
        };
        let state = &self.states[id];
        if state.catalog.apps.is_empty() {
            return vec![self.pending(i, &self.saved.machines[i], state)];
        }
        let apps = state.catalog.apps.iter();
        let mut apps: Vec<_> = apps.filter(|(_, app)| !(added && app.system)).collect();
        apps.sort_by_key(|(bundle, app)| (app.name.to_lowercase(), bundle.as_str()));
        apps.iter().map(|(b, _)| self.app(i, state, b)).collect()
    }

    fn windows(&self, machine: Option<&str>, bundle: Option<&str>) -> Vec<Row> {
        let mut rows = vec![];
        for (i, m, state) in self.machines() {
            if machine.is_some_and(|id| id != m.id) {
                continue;
            }
            let catalog = &state.catalog;
            let wanted = |w: &usize| bundle.is_none_or(|b| catalog.windows[*w].bundle == b);
            let shown = (0..catalog.windows.len()).filter(wanted);
            let mut group: Vec<_> = shown.map(|w| self.window(i, state, w)).collect();
            if catalog.apps.is_empty() {
                group.push(self.pending(i, m, state));
            }
            if bundle.is_some() {
                // They all belong to this app.
                group.iter_mut().for_each(|row| row.note.clear());
            }
            match machine {
                Some(_) => rows.append(&mut group),
                None => self.group(&mut rows, group, m, state),
            }
        }
        rows
    }

    fn settings(&self, id: &str) -> Vec<Row> {
        let Some(i) = self.index(id) else {
            return vec![];
        };
        let machine = &self.saved.machines[i];
        let mut rows = vec![];
        if self.saved.machines.len() > 1 {
            rows.push(Row::new(
                Some(i),
                Action::NextComputer,
                "Computer",
                machine.name(),
            ));
        }
        let mut group = "";
        for (index, preference) in preferences::ALL.iter().enumerate() {
            if !preference.applies(machine) {
                continue;
            }
            let note = match (preference.value)(&machine.settings) {
                Value::Choice(choice) => choice,
                Value::Switch(_) => String::new(),
            };
            let mut row = Row::new(Some(i), Action::Preference(index), preference.name, &note);
            if group != preference.group {
                group = preference.group;
                row.heading = Some(Heading {
                    name: group.into(),
                    note: String::new(),
                    bad: false,
                });
            }
            rows.push(row);
            if preference.name == "Share Super with apps" {
                rows.extend(self.shared(i));
            }
        }
        rows
    }

    /// The way to the shortcuts that both this desktop and a Mac's apps could use.
    fn shared(&self, i: usize) -> Option<Row> {
        let machine = &self.saved.machines[i];
        let settings = &machine.settings;
        // Everywhere else, apps leave Super to the desktop.
        let host = Abilities::parse(&self.states[&machine.id].catalog.host);
        let mac = machine.system != System::Windows && !host.has(Abilities::LINUX);
        let shares = settings.smart_shortcuts && !settings.capture_shortcuts;
        self.shortcuts.filter(|_| mac && shares)?;
        let note = match settings.shortcut_owners.len() {
            0 => String::new(),
            count => format!("{count} changed"),
        };
        let place = Place::Shortcuts(machine.id.clone());
        let action = Action::Go(place);
        Some(Row::new(Some(i), action, "Shortcuts with Super", &note))
    }

    fn shortcuts(&self, id: &str) -> Vec<Row> {
        let (Some(i), Some(list)) = (self.index(id), self.shortcuts) else {
            return vec![];
        };
        let mut held = 0;
        let row = |(index, bind): (usize, &Bind)| {
            let action = Action::Shortcut(index);
            let mut row = Row::new(Some(i), action, &bind.label(), &bind.about);
            if std::mem::replace(&mut held, bind.held) != bind.held {
                row.heading = Some(Heading {
                    name: shortcuts::modifiers(bind.held),
                    note: String::new(),
                    bad: false,
                });
            }
            row
        };
        list.binds.iter().enumerate().map(row).collect()
    }

    fn computers(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = vec![];
        for (i, m) in self.saved.machines.iter().enumerate() {
            let state = &self.states[&m.id];
            let mut note = self.heading(m, state).note;
            if m.id == self.saved.default && self.saved.machines.len() > 1 {
                note.push_str(" · default");
            }
            let place = Place::Computer(m.id.clone());
            rows.push(Row::new(Some(i), Action::Go(place), m.name(), &note));
        }
        let name = match self.phones {
            Some(_) => "Add a computer or an iPhone",
            None => "Add a computer",
        };
        let mut add = Row::new(None, Action::Go(Place::Address(None)), name, "");
        add.line = !rows.is_empty();
        rows.push(add);
        rows.extend(self.share());
        rows
    }

    fn share(&self) -> Option<Row> {
        let row = || Row::new(None, Action::Share, "Share this computer", "");
        self.shares.then(row)
    }

    fn computer(&self, id: &str) -> Vec<Row> {
        let Some(i) = self.index(id) else {
            return vec![];
        };
        let machine = &self.saved.machines[i];
        let state = &self.states[&machine.id];
        let mut rows = vec![];
        let mut add = |action, name: &str, note: &str| {
            rows.push(Row::new(Some(i), action, name, note));
        };
        if let Some((label, command)) = state.fix(machine) {
            add(
                Action::Trouble,
                label,
                &command[..command.len().min(2)].join(" "),
            );
        }
        add(Action::Test, "Test the connection", "");
        add(Action::Go(Place::Settings(id.into())), "Settings", "");
        add(
            Action::Go(Place::Address(Some(id.into()))),
            match machine.is_phone() {
                true => "Change the name",
                false => "Change the address",
            },
            &machine.host,
        );
        if machine.id != self.saved.default {
            add(Action::MakeDefault, "Make it the default", "");
        }
        add(Action::Go(Place::Remove(id.into())), "Remove", "");
        rows
    }

    /// The phones that hang on this computer and aren't saved yet.
    fn phones(&self, query: &str) -> Vec<Row> {
        let Some(Ok(phones)) = self.phones else {
            return vec![];
        };
        let new = phones.iter().filter(|p| self.index(&p.id).is_none());
        let new = new.map(|p| Row::new(None, Action::SavePhone(p.id.clone()), "iPhone", &p.name));
        let meant = |row: &Row| format!("iphone {}", row.note.to_lowercase()).contains(query);
        let mut rows: Vec<_> = new.filter(meant).collect();
        if let Some(first) = rows.first_mut() {
            first.heading = Some(Heading {
                name: "On a cable".into(),
                note: String::new(),
                bad: false,
            });
        }
        rows
    }

    fn address(&self, id: Option<&str>) -> Vec<Row> {
        let typed = self.query.trim();
        let current = id.and_then(|id| self.index(id));
        let phone = current.is_some_and(|i| self.saved.machines[i].is_phone());
        let saved = |host: &str| self.saved.machines.iter().any(|m| m.host == host);
        let mut rows = vec![];
        if !typed.is_empty() && crate::connection::destination(typed) && !saved(typed) {
            let name = match current {
                Some(_) => format!("Change to {typed}"),
                None => format!("Add {typed}"),
            };
            rows.push(Row::new(current, Action::Save(typed.into()), &name, ""));
        }
        // The old address is only there to be changed.
        let same = current.is_some_and(|i| self.saved.machines[i].host == typed);
        let query = if same {
            String::new()
        } else {
            typed.to_lowercase()
        };
        let phones = if id.is_none() {
            self.phones(&query)
        } else {
            vec![]
        };
        let missing = phones.is_empty() && id.is_none() && typed.is_empty();
        rows.extend(phones);
        let hosts = self
            .hosts
            .iter()
            .filter(|h| h.to_lowercase().contains(&query) && h.as_str() != typed && !saved(h))
            // A phone isn't called like a computer.
            .filter(|_| !phone);
        let mut hosts: Vec<_> = hosts
            .map(|host| Row::new(current, Action::Save(host.clone()), host, ""))
            .collect();
        if let Some(first) = hosts.first_mut() {
            first.heading = Some(Heading {
                name: "From your SSH configuration".into(),
                note: String::new(),
                bad: false,
            });
        }
        rows.append(&mut hosts);
        if let Some(phones) = self.phones.filter(|_| missing) {
            let note = match phones {
                Ok(_) => "as soon as it is on a cable",
                Err(_) => "not on this computer yet",
            };
            let line = !rows.is_empty();
            let row = Row::new(None, Action::Wait, "An iPhone", note);
            rows.push(Row { line, ..row });
        }
        // Nothing else leads there yet.
        if self.saved.machines.is_empty() && typed.is_empty() {
            let line = !rows.is_empty();
            rows.extend(self.share().map(|row| Row { line, ..row }));
        }
        rows
    }

    fn remove(&self, id: &str) -> Vec<Row> {
        let Some(i) = self.index(id) else {
            return vec![];
        };
        let name = self.saved.machines[i].name();
        vec![
            Row::new(Some(i), Action::Back, "Keep it", ""),
            Row::new(Some(i), Action::Forget, &format!("Remove {name}"), ""),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        remote::{Status, parse_catalog},
        settings::ShortcutOwner,
        trouble::{Kind, Trouble},
    };

    const FIRST: &str = "0123456789abcdef";
    const SECOND: &str = "fedcba9876543210";

    struct Desk {
        saved: Machines,
        states: HashMap<String, State>,
        recent: Recent,
        shortcuts: Option<List>,
        phones: Option<Result<Vec<Phone>, String>>,
    }
    impl Desk {
        fn new(machines: &[(&str, &str, &str)]) -> Self {
            let mut desk = Self {
                saved: Machines {
                    default: machines.first().map_or("", |m| m.0).into(),
                    machines: vec![],
                },
                states: HashMap::new(),
                recent: Recent::new(),
                shortcuts: None,
                phones: None,
            };
            for (id, host, catalog) in machines {
                desk.saved.machines.push(Machine {
                    id: (*id).into(),
                    host: (*host).into(),
                    ..Default::default()
                });
                let state = State {
                    catalog: parse_catalog(catalog.as_bytes()).unwrap(),
                    status: Some(Status::parse("capture=1 input=1 AX=1", 12).unwrap()),
                    ..State::default()
                };
                desk.states.insert((*id).into(), state);
            }
            desk
        }
        fn rows(&self, place: Place, query: &str) -> Vec<Row> {
            let view = View {
                saved: &self.saved,
                states: &self.states,
                recent: &self.recent,
                scope: None,
                place: &place,
                query,
                hosts: &["desk".into(), "studio".into()],
                phones: self.phones.as_ref(),
                shortcuts: self.shortcuts.as_ref(),
                shares: true,
            };
            view.rows()
        }
        fn names(&self, place: Place, query: &str) -> Vec<String> {
            let rows = self.rows(place, query);
            rows.into_iter().map(|row| row.name).collect()
        }
    }

    fn apps(machine: &str, added: bool) -> Place {
        let machine = machine.into();
        Place::Apps { machine, added }
    }

    fn catalog(windows: usize) -> String {
        let windows: Vec<_> = (1..=windows)
            .map(|i| {
                let bundle = if i % 2 == 0 {
                    "com.apple.mail"
                } else {
                    "com.apple.Notes"
                };
                format!(r#"{{"id":{i},"pid":7,"bundle":"{bundle}","title":"Title {i}"}}"#)
            })
            .collect();
        format!(
            r#"{{"apps":{{"com.apple.mail":{{"name":"信箱","running":true,"icon":""}},
            "com.apple.Notes":{{"name":"Notes","running":true,"icon":"","system":true}},
            "com.apple.Music":{{"name":"Music","running":false,"icon":"","system":1}},
            "us.zoom.xos":{{"name":"zoom.us","running":false,"icon":"","system":0}}}},
            "windows":[{}]}}"#,
            windows.join(",")
        )
    }

    #[test]
    fn only_what_runs_can_quit() {
        let catalog = |host: &str| {
            let list = format!("{{\"host\":\"{host}\",{}", &catalog(1)[1..]);
            crate::remote::parse_catalog(list.as_bytes()).unwrap()
        };
        let quits = |host: &str, bundle: &str, action: Action| {
            let mut row = Row::new(Some(0), action, "", "");
            row.bundle = bundle.into();
            row.can_quit(&catalog(host))
        };
        let app = |windows| Action::App { windows };
        for (host, bundle, action, expected) in [
            ("1.0.0 quit", "com.apple.Notes", Action::Window, true),
            ("1.0.0 quit", "com.apple.Notes", app(1), true),
            // It may have no window on a Mac. Elsewhere, there is nothing to close.
            ("1.0.0 quit", "com.apple.mail", app(0), true),
            ("1.0.0 linux quit", "com.apple.mail", app(0), false),
            ("1.0.0 quit", "com.apple.Music", app(0), false),
            ("1.0.0 quit", "com.apple.finder", Action::Window, false),
            // Older ones don't know how.
            ("0.4.3 text", "com.apple.Notes", Action::Window, false),
            ("1.0.0 quit", "", Action::Back, false),
        ] {
            let name = format!("{host} {bundle} {action:?}");
            assert_eq!(quits(host, bundle, action), expected, "{name}");
        }
    }

    #[test]
    fn home_starts_with_what_is_open() {
        let mut desk = Desk::new(&[(FIRST, "me@studio.local", &catalog(3))]);
        let places = ["Settings", "Computers"];
        let mut expected = vec!["Title 1", "Title 2", "Title 3", "Desktop", "Apps"];
        expected.extend(places);
        let rows = desk.rows(Place::Home, "");
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            expected
        );
        // One computer needs no heading.
        assert!(rows.iter().all(|row| row.heading.is_none()));
        assert_eq!(
            (rows[0].note.as_str(), rows[1].note.as_str()),
            ("Notes", "信箱")
        );
        assert_eq!(rows[4].note, "4");
        assert!(rows[5].line && !rows[6].line);

        // A favorite that is already there isn't there twice.
        let favorites = &mut desk.saved.machines[0].settings.favorites;
        favorites.extend(["com.apple.Notes", "com.apple.Music", "gone.App"].map(String::from));
        let names = desk.names(Place::Home, "");
        assert_eq!(names[3..5], ["Music", "Desktop"]);
    }

    #[test]
    fn what_was_opened_last_is_at_hand() {
        let mut desk = Desk::new(&[
            (FIRST, "studio", &catalog(1)),
            (SECOND, "book", &catalog(0)),
        ]);
        let last = [
            "gone.App",
            "us.zoom.xos",
            "com.apple.Notes",
            "com.apple.mail",
        ];
        let last = last.map(String::from).to_vec();
        desk.recent.insert(FIRST.into(), last.clone());
        // Notes has a window there already.
        let names = desk.names(Place::Home, "");
        assert_eq!(
            names[..5],
            ["Title 1", "zoom.us", "信箱", "Desktop", "Apps"]
        );
        assert_eq!(names[5..7], ["Desktop", "Apps"]);
        // Favorites have their own place.
        let favorites = &mut desk.saved.machines[0].settings.favorites;
        favorites.insert("us.zoom.xos".into());
        let names = desk.names(Place::Home, "");
        assert_eq!(names[1..3], ["信箱", "zoom.us"]);
        // Not more than three.
        let more = [last, vec!["com.apple.Music".into()]].concat();
        desk.recent.insert(SECOND.into(), more);
        let names = desk.names(Place::Home, "");
        assert_eq!(names[5..9], ["zoom.us", "Notes", "信箱", "Desktop"]);
    }

    #[test]
    fn every_computer_has_apps_of_its_own() {
        let desk = Desk::new(&[
            (FIRST, "studio", &catalog(2)),
            (
                SECOND,
                "book",
                r#"{"apps":{"org.Maps":{"name":"Maps","running":false,"icon":""}},"windows":[]}"#,
            ),
        ]);
        let all = ["Music", "Notes", "zoom.us", "信箱"];
        assert_eq!(desk.names(apps(FIRST, false), ""), all);
        assert_eq!(desk.names(apps(FIRST, true), ""), all[2..]);
        // A search goes through all of them, but not through other computers.
        assert_eq!(desk.names(apps(FIRST, true), "not"), ["Notes"]);
        assert!(desk.names(apps(FIRST, false), "maps").is_empty());
        // Older hosts don't say what came with the system.
        assert_eq!(desk.names(apps(SECOND, true), ""), ["Maps"]);
        assert!(desk.names(apps("gone", false), "").is_empty());
        // Both ways lead there.
        let home = desk.rows(Place::Home, "");
        let ways: Vec<_> = home.iter().filter(|row| row.name == "Apps").collect();
        assert_eq!(ways[1].action, Action::Go(apps(SECOND, false)));
        let found = desk.rows(Place::Home, "apps book");
        assert_eq!((found.len(), found[0].note.as_str()), (1, "book"));
        assert_eq!(found[0].action, ways[1].action);
    }

    #[test]
    fn many_windows_leave_room_for_other_computers() {
        let mut desk = Desk::new(&[
            (FIRST, "studio", &catalog(7)),
            (SECOND, "book", &catalog(5)),
        ]);
        desk.saved.machines[0]
            .settings
            .favorites
            .insert("com.apple.Notes".into());
        let rows = desk.rows(Place::Home, "");
        let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names[3..8],
            ["Title 4", "3 more windows", "Desktop", "Apps", "Title 1"]
        );
        // A row that says that there is one more takes as much room.
        assert_eq!(names[11..13], ["Title 5", "Desktop"]);
        let headings = rows.iter().filter_map(|r| r.heading.as_ref());
        let headings: Vec<_> = headings
            .map(|h| (h.name.as_str(), h.note.as_str()))
            .collect();
        assert_eq!(headings, [("studio", "12 ms"), ("book", "12 ms")]);
        let Action::Go(place) = &rows[4].action else {
            panic!()
        };
        assert_eq!(desk.rows(place.clone(), "").len(), 7);
    }

    #[test]
    fn computers_that_do_not_answer_come_last() {
        let mut desk = Desk::new(&[
            (FIRST, "studio", r#"{"apps":{},"windows":[]}"#),
            (SECOND, "book", &catalog(1)),
        ]);
        let first = desk.states.get_mut(FIRST).unwrap();
        first.status = None;
        let rows = desk.rows(Place::Home, "");
        assert_eq!(rows[0].action, Action::Wait);
        assert_eq!(rows[0].heading.as_ref().unwrap().note, "connecting…");
        let first = desk.states.get_mut(FIRST).unwrap();
        first.trouble = Some(Trouble::new(Kind::Missing, "studio", ""));
        let rows = desk.rows(Place::Home, "");
        let names: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.note.as_str()))
            .collect();
        let missing = ("Omaportal isn’t installed on studio", "Install…");
        let there = [("Title 1", "Notes"), ("Desktop", ""), ("Apps", "4")];
        assert_eq!((&names[..3], names[3]), (&there[..], missing));
        assert!(rows[3].heading.as_ref().unwrap().bad);
        // Everywhere else, it says so, too.
        for place in [
            apps(FIRST, false),
            Place::Windows {
                machine: None,
                bundle: None,
            },
        ] {
            assert_eq!(desk.rows(place, "")[0].action, Action::Trouble);
        }
    }

    #[test]
    fn a_search_says_who_has_not_answered() {
        let empty = r#"{"apps":{},"windows":[]}"#;
        let mut desk = Desk::new(&[
            (FIRST, "studio", empty),
            (SECOND, "book", &catalog(1)),
            ("aaaabbbbccccdddd", "attic", empty),
        ]);
        for state in desk
            .states
            .values_mut()
            .filter(|s| s.catalog.apps.is_empty())
        {
            state.status = None;
        }
        assert_eq!(desk.names(Place::Home, "zoom"), ["zoom.us"]);
        let waits = ["Connecting to studio…", "Connecting to attic…"];
        assert_eq!(desk.names(Place::Home, "paint"), waits);
        // Those that may still have it come first.
        let first = desk.states.get_mut(FIRST).unwrap();
        first.trouble = Some(Trouble::new(Kind::Missing, "studio", ""));
        let missing = "Omaportal isn’t installed on studio";
        assert_eq!(desk.names(Place::Home, "paint"), [waits[1], missing]);
        // Each place only asks the computers that it is about.
        assert_eq!(desk.names(apps(FIRST, false), "paint"), [missing]);
        assert!(desk.names(apps(SECOND, false), "paint").is_empty());
        assert!(desk.names(Place::Computers, "paint").is_empty());
        let windows = Place::Windows {
            machine: None,
            bundle: None,
        };
        assert_eq!(desk.names(windows, "paint"), [waits[1], missing]);
    }

    #[test]
    fn finds_everything_from_the_first_place() {
        let desk = Desk::new(&[
            (FIRST, "studio", &catalog(2)),
            (
                SECOND,
                "book",
                r#"{"apps":{"com.apple.Notes":{"name":"Notes","running":false,"icon":""}},"windows":[]}"#,
            ),
        ]);
        let found = |query: &str| -> Vec<(String, String)> {
            let rows = desk.rows(Place::Home, query).into_iter();
            rows.map(|r| (r.name, r.note)).collect()
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        // Apple's name for it, not the user's. Its only window would do the same.
        assert_eq!(found("mail"), [pair("信箱", "1 window · studio")]);
        assert_eq!(found("信"), [pair("信箱", "1 window · studio")]);
        assert_eq!(
            found("NOTES"),
            [pair("Notes", "1 window · studio"), pair("Notes", "book")]
        );
        assert_eq!(found("notes book"), [pair("Notes", "book")]);
        assert_eq!(found("title 2"), [pair("Title 2", "信箱 · studio")]);
        assert_eq!(found("zoom"), [pair("zoom.us", "studio")]);
        assert_eq!(found("desktop studio")[0], pair("Desktop", "studio"));
        assert_eq!(found("virtual")[0], pair("Virtual display", "studio"));
        assert_eq!(found("audio"), [pair("Audio", "studio")]);
        assert_eq!(found("studio")[0], pair("studio", "Computer"));
        assert_eq!(found("sett")[0], pair("Settings", ""));
        // The beginning of every identifier says nothing.
        let com = found("com");
        assert!(
            com.iter()
                .all(|(name, note)| name == "Computers" || note == "Computer")
        );
        assert!(found("nothing like that").is_empty());
    }

    #[test]
    fn ranks_what_is_meant() {
        assert_eq!(rank("mail", "Mail", ""), Some(0));
        assert_eq!(rank("mai", "Mail", ""), Some(1));
        assert_eq!(rank("mail", "Air Mail", ""), Some(2));
        assert_eq!(rank("mail", "Webmail", ""), Some(3));
        assert_eq!(rank("mail", "信箱", "apple mail"), Some(4));
        assert_eq!(rank("mail", "信箱", "webmail"), Some(5));
        assert_eq!(rank("mail web", "信箱", "webmail"), Some(5));
        assert_eq!(rank("mail x", "Mail", "studio"), None);
        assert_eq!(known_as("com.google.Chrome"), "google Chrome");
        assert_eq!(known_as("Chrome"), "Chrome");
    }

    #[test]
    fn a_chooser_only_has_what_was_asked_for() {
        let desk = Desk::new(&[
            (FIRST, "studio", &catalog(4)),
            (SECOND, "book", &catalog(4)),
        ]);
        let place = Place::Windows {
            machine: Some(SECOND.into()),
            bundle: Some("com.apple.mail".into()),
        };
        let rows = desk.rows(place.clone(), "");
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["Title 2", "Title 4"]
        );
        assert!(
            rows.iter()
                .all(|row| row.machine == Some(1) && row.heading.is_none())
        );
        // A choice must be made, even if the search leaves only one.
        assert_eq!(desk.names(place, "mail 4"), ["Title 4"]);
    }

    #[test]
    fn addresses_come_from_the_keyboard_or_ssh() {
        let desk = Desk::new(&[(FIRST, "studio", &catalog(0))]);
        let address = || Place::Address(None);
        assert_eq!(desk.names(address(), ""), ["desk"]);
        assert_eq!(desk.names(address(), "me@m5.local"), ["Add me@m5.local"]);
        assert_eq!(desk.names(address(), "des"), ["Add des", "desk"]);
        // It is there already.
        assert!(desk.names(address(), "studio").is_empty());
        assert!(desk.names(address(), "-oProxyCommand=x").is_empty());
        let change = Place::Address(Some(FIRST.into()));
        assert_eq!(desk.names(change.clone(), "book"), ["Change to book"]);
        assert_eq!(desk.names(change, "studio"), ["desk"]);
        assert_eq!(desk.names(Place::Remove(FIRST.into()), "")[0], "Keep it");
        // Whoever starts may want the other half.
        let new = Desk::new(&[]);
        assert_eq!(
            new.names(address(), ""),
            ["desk", "studio", "Share this computer"]
        );
        assert_eq!(new.names(address(), "me@m5"), ["Add me@m5"]);
        let computers = ["studio", "Add a computer", "Share this computer"];
        assert_eq!(desk.names(Place::Computers, ""), computers);
    }

    #[test]
    fn a_phone_is_added_by_its_cable() {
        let mut desk = Desk::new(&[(FIRST, "studio", &catalog(0))]);
        let address = || Place::Address(None);
        desk.phones = Some(Ok(vec![]));
        assert_eq!(desk.names(address(), ""), ["desk", "An iPhone"]);
        assert_eq!(desk.names(address(), "des"), ["Add des", "desk"]);
        let phone = |id: &str, name: &str| Phone {
            id: id.into(),
            name: name.into(),
        };
        desk.phones = Some(Ok(vec![phone(SECOND, "Sam’s phone"), phone(FIRST, "Old")]));
        let rows = desk.rows(address(), "");
        let names: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.note.as_str()))
            .collect();
        // The other one is saved already.
        assert_eq!(names, [("iPhone", "Sam’s phone"), ("desk", "")]);
        assert_eq!(rows[0].action, Action::SavePhone(SECOND.into()));
        assert_eq!(desk.names(address(), "sam"), ["Add sam", "iPhone"]);
        assert_eq!(desk.names(address(), "book"), ["Add book"]);
        desk.phones = Some(Err("usbmuxd is missing".into()));
        assert_eq!(desk.rows(address(), "")[1].action, Action::Wait);
        assert_eq!(
            desk.names(Place::Computers, "")[1],
            "Add a computer or an iPhone"
        );
    }

    #[test]
    fn a_phone_has_one_screen_and_a_name() {
        let mut desk = Desk::new(&[(FIRST, "iPhone", &catalog(0))]);
        desk.saved.machines[0].system = System::Iphone;
        let home = desk.names(Place::Home, "");
        assert_eq!(home, ["Screen", "Apps", "Settings", "Computers"]);
        assert!(desk.names(Place::Home, "virtual").is_empty());
        let phone = desk.names(Place::Computer(FIRST.into()), "");
        assert_eq!(phone[2], "Change the name");
        let name = Place::Address(Some(FIRST.into()));
        assert_eq!(desk.names(name.clone(), "Pocket"), ["Change to Pocket"]);
        assert!(desk.names(name, "").is_empty());
        let settings = desk.names(Place::Settings(FIRST.into()), "");
        assert!(settings.contains(&"View only".into()) && !settings.contains(&"Audio".into()));
    }

    #[test]
    fn settings_belong_to_one_computer() {
        let desk = Desk::new(&[
            (FIRST, "studio", &catalog(0)),
            (SECOND, "me@book", &catalog(0)),
        ]);
        let rows = desk.rows(Place::Settings(SECOND.into()), "");
        assert_eq!(
            (rows[0].name.as_str(), rows[0].note.as_str()),
            ("Computer", "book")
        );
        let known = |p: &&preferences::Preference| p.applies(&desk.saved.machines[1]);
        let settings = preferences::ALL.iter().filter(known).count();
        assert_eq!(rows.len(), settings + 1);
        assert!(rows.iter().all(|row| row.machine == Some(1)));
        let groups = rows.iter().filter_map(|r| r.heading.as_ref());
        let groups: Vec<_> = groups.map(|h| h.name.as_str()).collect();
        assert_eq!(groups, ["Picture", "Keyboard", "Sharing"]);
        assert_eq!(
            desk.names(Place::Settings(FIRST.into()), "cursor"),
            ["Cursor size"]
        );
        assert!(desk.rows(Place::Settings("gone".into()), "").is_empty());
    }

    #[test]
    fn a_mac_has_the_shortcuts_of_this_desktop() {
        let linux = catalog(0).replacen('{', r#"{"host":"9.9.9 linux","#, 1);
        let mut desk = Desk::new(&[(FIRST, "studio", &catalog(0)), (SECOND, "box", &linux)]);
        let notes = |desk: &Desk, place, query| -> Vec<_> {
            let rows = desk.rows(place, query).into_iter();
            let rows = rows.filter(|row| row.name == "Shortcuts with Super");
            rows.map(|row| row.note).collect()
        };
        let settings = |id: &str| Place::Settings(id.into());
        assert!(notes(&desk, settings(FIRST), "").is_empty());
        let list = serde_json::json!([
            {"modmask": 68, "key": "V", "description": "Clipboard manager"},
            {"modmask": 64, "key": "J", "description": "Toggle window split"},
            {"modmask": 64, "key": "T", "description": "Toggle window floating"},
        ]);
        desk.shortcuts = Some(List::of(shortcuts::parse(&list)));
        // Whether to share at all is only a question on Linux.
        if cfg!(target_os = "linux") {
            let names = desk.names(settings(FIRST), "");
            let switch = names.iter().position(|n| n == "Share Super with apps");
            assert_eq!(names[switch.unwrap() + 1], "Shortcuts with Super");
            assert_eq!(notes(&desk, settings(FIRST), ""), [""]);
            let owners = &mut desk.saved.machines[0].settings.shortcut_owners;
            owners.insert("super+j".into(), ShortcutOwner::App);
            assert_eq!(notes(&desk, settings(FIRST), ""), ["1 changed"]);
            assert_eq!(notes(&desk, Place::Home, "shortc"), ["1 changed · studio"]);
            desk.saved.machines[0].settings.capture_shortcuts = true;
            assert!(notes(&desk, settings(FIRST), "").is_empty());
        }
        assert!(notes(&desk, settings(SECOND), "").is_empty());
        let there = || Place::Shortcuts(FIRST.into());
        let rows = desk.rows(there(), "");
        let heading = |row: &Row| row.heading.as_ref().map(|h| h.name.clone());
        assert_eq!(
            rows.iter().map(heading).collect::<Vec<_>>(),
            [Some("Super".into()), None, Some("Super+Ctrl".into())]
        );
        assert_eq!(
            desk.names(there(), ""),
            ["Super+J", "Super+T", "Super+Ctrl+V"]
        );
        assert_eq!(rows[0].note, "Toggle window split");
        assert_eq!(desk.names(there(), "split"), ["Super+J"]);
        assert_eq!(desk.names(there(), "super+c"), ["Super+Ctrl+V"]);
    }

    #[test]
    fn a_row_stays_the_same_when_the_list_changes() {
        let few = Desk::new(&[(FIRST, "studio", &catalog(2))]);
        let many = Desk::new(&[(FIRST, "studio", &catalog(6))]);
        let old = few.rows(apps(FIRST, false), "");
        let new = many.rows(apps(FIRST, false), "");
        assert!(
            old.iter()
                .all(|row| new.iter().any(|other| row.same(other)))
        );
        let (old, new) = (few.rows(Place::Home, ""), many.rows(Place::Home, ""));
        assert_eq!(new.iter().position(|row| old[1].same(row)), Some(1));
        assert!(!old[0].same(&old[1]));
        assert!(old[2].can_pin() && !many.rows(Place::Home, "virtual")[0].can_pin());
    }
}
