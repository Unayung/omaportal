//! The apps in this computer's menu, and which windows belong to them.
use super::{
    super::{names, pictures::still},
    windows::Window,
};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
    time::SystemTime,
};

pub use names::clean;
use names::{code, shareable};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub name: String,
    pub icon: String,
    command: String,
    /// What its windows may call themselves, besides the name of the file.
    classes: Vec<String>,
    /// Needs a terminal.
    terminal: bool,
    /// Is one.
    emulator: bool,
    /// Not in the menu. Its windows have a name and an icon all the same.
    hidden: bool,
}

/// Every app under the name that viewers know it by.
#[derive(Default)]
pub struct Apps {
    all: BTreeMap<String, App>,
    /// The same names by what a window may say, in small letters.
    classes: BTreeMap<String, String>,
}

/// The folders that programs put their files in, those of the user first.
fn folders() -> Vec<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
    let own = env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from);
    let shared = env::var("XDG_DATA_DIRS").unwrap_or_default();
    let flatpak = [
        home.join(".local/share/flatpak/exports/share"),
        "/var/lib/flatpak/exports/share".into(),
    ];
    let usual = ["/usr/local/share", "/usr/share"].map(PathBuf::from);
    let shared = shared.split(':').filter(|dir| dir.starts_with('/'));
    let mut all = vec![own];
    for folder in shared.map(PathBuf::from).chain(flatpak).chain(usual) {
        if !all.contains(&folder) {
            all.push(folder);
        }
    }
    all
}

/// The languages to look for, the best one first, such as zh_TW and zh.
fn languages() -> Vec<String> {
    let set = |name| env::var(name).ok().filter(|value| !value.is_empty());
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set);
    let locale = locale.unwrap_or_default();
    let full = locale.split(['.', '@']).next().unwrap_or_default();
    let short = full.split('_').next().unwrap_or_default();
    let mut languages = vec![full.to_owned()];
    if short != full {
        languages.push(short.to_owned());
    }
    languages
}

/// What a value means in which some characters are written with a backslash.
fn unescape(value: &str) -> String {
    let mut plain = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\').1.then(|| chars.next()) {
            None => plain.push(c),
            Some(Some('s')) => plain.push(' '),
            Some(Some('n')) => plain.push('\n'),
            Some(Some('t')) => plain.push('\t'),
            Some(Some('r')) => plain.push('\r'),
            Some(Some(c)) => plain.push(c),
            Some(None) => plain.push('\\'),
        }
    }
    plain
}

/// The command without places for files, which it doesn't get.
fn without_files(command: &str) -> String {
    let mut plain = String::new();
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => {
                if chars.next() == Some('%') {
                    plain.push('%');
                }
            }
            c => plain.push(c),
        }
    }
    plain.trim().to_owned()
}

fn installed(program: &str) -> bool {
    let program = Path::new(program);
    if program.is_absolute() {
        return program.is_file();
    }
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path).any(|folder| folder.join(program).is_file())
}

/// What the window of a terminal says that only runs this command. Omarchy knows it
/// by this name, too.
fn tool(command: &str) -> String {
    let program = command.split_whitespace().next().unwrap_or_default();
    let name = program.rsplit('/').next().unwrap_or_default();
    format!("org.omarchy.{}", code(name))
}

impl App {
    /// None for what isn't an app, or isn't here anymore.
    fn parse(text: &str, languages: &[String], desktops: &[String]) -> Option<Self> {
        let mut values = BTreeMap::new();
        let mut inside = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                // Others are about single actions.
                if inside {
                    break;
                }
                inside = line == "[Desktop Entry]";
            } else if inside && let Some((key, value)) = line.split_once('=') {
                values.entry(key.trim_end()).or_insert(value.trim_start());
            }
        }
        let text = |key: &str| values.get(key).map(|value| unescape(value));
        let is = |key: &str| values.get(key) == Some(&"true");
        let named = |key: &str| {
            let list = values.get(key)?;
            let mut names = list.split(';').filter(|name| !name.is_empty());
            Some(names.any(|name| desktops.iter().any(|desktop| desktop == name)))
        };
        if text("Type")? != "Application" || is("Hidden") {
            return None;
        }
        let local = languages.iter().find_map(|l| text(&format!("Name[{l}]")));
        let gone = text("TryExec").is_some_and(|program| !installed(&program));
        let command = without_files(&text("Exec").unwrap_or_default());
        let mut classes: Vec<_> = text("StartupWMClass").into_iter().collect();
        for word in command.split_whitespace() {
            let mut names = ["--app-id=", "--class="].iter();
            classes.extend(names.find_map(|name| Some(word.strip_prefix(name)?.to_owned())));
        }
        if is("Terminal") {
            classes.push(tool(&command));
        }
        Some(Self {
            name: clean(&local.or_else(|| text("Name"))?),
            icon: text("Icon").unwrap_or_default(),
            command,
            classes,
            terminal: is("Terminal"),
            emulator: values
                .get("Categories")
                .is_some_and(|list| list.split(';').any(|name| name == "TerminalEmulator")),
            hidden: is("NoDisplay")
                || gone
                || named("OnlyShowIn") == Some(false)
                || named("NotShowIn") == Some(true),
        })
    }

    fn listed(&self) -> bool {
        !self.hidden && !self.name.is_empty() && !self.command.is_empty()
    }

    /// What a shell has to run.
    pub fn command(&self) -> Result<String> {
        let command = Some(&self.command).filter(|command| !command.is_empty());
        let command = command.context("This app can't be started")?;
        Ok(if self.terminal {
            format!("xdg-terminal-exec --app-id={} {command}", tool(command))
        } else {
            command.clone()
        })
    }
}

impl Apps {
    pub fn installed() -> Self {
        let desktops = env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "Hyprland".into());
        let desktops: Vec<_> = desktops.split(':').map(str::to_owned).collect();
        Self::read(&folders(), &languages(), &desktops)
    }

    fn read(folders: &[PathBuf], languages: &[String], desktops: &[String]) -> Self {
        let mut files = BTreeMap::new();
        for folder in folders {
            list(&folder.join("applications"), "", &mut files);
        }
        let mut apps = Self::default();
        for (id, path) in files {
            let Ok(text) = fs::read_to_string(path) else {
                continue;
            };
            if let Some(app) = App::parse(&text, languages, desktops)
                && shareable(&app.name, &id)
            {
                apps.add(&id, app);
            }
        }
        apps
    }

    fn add(&mut self, id: &str, app: App) {
        let known = code(id);
        let listed = app.listed();
        let classes = app.classes.clone();
        self.all.insert(known.clone(), app);
        // Some files are only there for windows, or for the links that they open.
        for class in classes.into_iter().chain([id.to_owned()]) {
            let class = class.to_lowercase();
            let other = self.classes.get(&class);
            if other.is_none_or(|other| !self.all[other].listed() && listed) {
                self.classes.insert(class, known.clone());
            }
        }
    }

    /// The app that a window belongs to, if the viewer may see it.
    pub fn owner(&self, window: &Window) -> Option<String> {
        let class = &window.class;
        if class.is_empty() || !shareable("", class) {
            return None;
        }
        let small = class.to_lowercase();
        // The window of a web app says its first address. All of them have the same
        // host, as in chrome-example.org__mail-Default.
        let site = || {
            let host = &small[..small.find("__").filter(|_| small.starts_with("chrome-"))? + 2];
            let (other, app) = self.classes.range(host.to_owned()..).next()?;
            other.starts_with(host).then_some(app)
        };
        let known = self.classes.get(&small).or_else(site);
        Some(known.cloned().unwrap_or_else(|| code(class)))
    }

    /// Whether a window is a terminal, or a program inside of one.
    pub fn terminal(&self, window: &Window) -> bool {
        let app = self.owner(window).and_then(|id| self.all.get(&id));
        app.is_some_and(|app| app.terminal || app.emulator)
    }

    pub fn get(&self, id: &str) -> Option<&App> {
        self.all.get(id)
    }

    /// The icon of an app as text, or nothing. Drawing them takes a while, so they stay
    /// for as long as this process.
    pub fn icon(&self, id: &str) -> String {
        type Drawn = BTreeMap<PathBuf, (Option<SystemTime>, String)>;
        static ICONS: Mutex<Drawn> = Mutex::new(BTreeMap::new());
        let Some(path) = self.all.get(id).and_then(|app| picture(&app.icon)) else {
            return String::new();
        };
        let changed = path.metadata().and_then(|m| m.modified()).ok();
        let mut icons = ICONS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((drawn, icon)) = icons.get(&path)
            && *drawn == changed
        {
            return icon.clone();
        }
        let icon = still::icon(&path).map_or(String::new(), |png| STANDARD.encode(png));
        icons.insert(path, (changed, icon.clone()));
        icon
    }

    /// What to call it.
    pub fn name(&self, id: &str, window: &Window) -> String {
        match self.all.get(id) {
            Some(app) if !app.name.is_empty() => app.name.clone(),
            _ => clean(&window.class),
        }
    }

    /// The ones to choose from.
    pub fn menu(&self) -> impl Iterator<Item = (&String, &App)> {
        self.all.iter().filter(|(_, app)| app.listed())
    }

    /// Whether it came with Omarchy, and nobody had to add it. Finding that out takes a
    /// while, so it stays for as long as this process.
    pub fn included(&self, id: &str) -> bool {
        static OMARCHY: OnceLock<BTreeSet<String>> = OnceLock::new();
        OMARCHY.get_or_init(|| omarchy(Path::new("/"))).contains(id)
    }
}

/// What Omarchy brings along: menu entries of its own, such as those of web apps, and those
/// in the packages that it installs. Other systems don't say.
fn omarchy(root: &Path) -> BTreeSet<String> {
    let inside = |folder: PathBuf| {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        entries.map(|entry| entry.path())
    };
    let share = root.join("usr/share/omarchy");
    let mut files = BTreeMap::new();
    list(&share.join("applications"), "", &mut files);
    let mut apps: BTreeSet<_> = files.keys().map(|id| code(id)).collect();
    let lists = inside(share.join("install"))
        .filter(|path| path.extension().is_some_and(|end| end == "packages"))
        .filter_map(|path| fs::read_to_string(path).ok());
    let lists: Vec<_> = lists.collect();
    let names = lists.iter().flat_map(|list| list.lines());
    let names = names.map(|line| line.split('#').next().unwrap_or_default().trim());
    let packages: BTreeSet<_> = names.filter(|name| !name.is_empty()).collect();
    for folder in inside(root.join("var/lib/pacman/local")) {
        // Behind the name are the version and the release.
        let name = folder.file_name().and_then(|name| name.to_str());
        let name = name.and_then(|name| name.rsplitn(3, '-').nth(2));
        if name.is_none_or(|name| !packages.contains(name)) {
            continue;
        }
        let files = fs::read_to_string(folder.join("files")).unwrap_or_default();
        apps.extend(files.lines().filter_map(|file| {
            let id = file.strip_prefix("usr/share/applications/")?;
            Some(code(&id.strip_suffix(".desktop")?.replace('/', "-")))
        }));
    }
    apps
}

/// Finds the files of a folder and those inside. The first one with a name counts.
fn list(folder: &Path, inside: &str, files: &mut BTreeMap<String, PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if let Some(name) = name.strip_suffix(".desktop") {
            files.entry(format!("{inside}{name}")).or_insert(path);
        } else if path.is_dir() && inside.len() < 64 {
            let inside = format!("{inside}{name}-");
            list(&path, &inside, files);
        }
    }
}

/// The best picture that hicolor has for this name. Every app has to put one there.
fn picture(icon: &str) -> Option<PathBuf> {
    find_picture(icon, &folders())
}

fn find_picture(icon: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    const SIZES: [&str; 11] = [
        "scalable",
        "128x128",
        "256x256",
        "512x512",
        "96x96",
        "72x72",
        "64x64",
        "48x48",
        "1024x1024",
        "36x36",
        "32x32",
    ];
    if icon.starts_with('/') {
        return Some(icon.into()).filter(|path: &PathBuf| path.is_file());
    }
    if icon.is_empty() || icon.contains('/') {
        return None;
    }
    let ends = ["svg", "png"].map(|end| format!("{icon}.{end}"));
    let exists = |folder: PathBuf| {
        let mut paths = ends.iter().map(|end| folder.join(end));
        paths.find(|path| path.is_file())
    };
    let icons = |folder: &PathBuf| folder.join("icons/hicolor");
    let places = folders.iter().flat_map(|folder| {
        let icons = icons(folder);
        SIZES.map(|size| icons.join(size).join("apps"))
    });
    let old = folders.iter().map(|folder| folder.join("pixmaps"));
    places.chain(old).find_map(exists)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(class: &str) -> Window {
        Window {
            class: class.into(),
            ..Window::default()
        }
    }

    #[test]
    fn reads_a_menu_entry() {
        let text = "\
# A comment
[Desktop Entry]
Type=Application
Name=Files
Name[zh]=檔案
Name[zh_TW]=檔案管理
Exec=files --new-window %U \"100%%\"
Icon=files
StartupWMClass=org.example.Files
OnlyShowIn=GNOME;Hyprland;
[Desktop Action new]
Name=New
Exec=other
";
        let languages = ["zh_TW", "zh"].map(str::to_owned);
        let desktops = ["Hyprland".to_owned()];
        let app = App::parse(text, &languages, &desktops).unwrap();
        assert_eq!(app.name, "檔案管理");
        assert_eq!(app.command().unwrap(), "files --new-window  \"100%\"");
        assert_eq!(app.classes, ["org.example.Files"]);
        assert!(app.listed());
        let app = App::parse(text, &languages[1..], &["KDE".into()]).unwrap();
        assert_eq!((app.name.as_str(), app.listed()), ("檔案", false));
        let hidden = text.replace("Icon=", "Hidden=true\nIcon=");
        assert_eq!(App::parse(&hidden, &[], &desktops), None);
        let gone = text.replace("Icon=", "TryExec=/no/such/program\nIcon=");
        assert!(!App::parse(&gone, &[], &desktops).unwrap().listed());
        let tool = "[Desktop Entry]\nType=Application\nName=Top\nTerminal=true\n\
                    Exec=/usr/bin/top -d 1 --class=ours\n";
        let tool = App::parse(tool, &[], &desktops).unwrap();
        let start = "xdg-terminal-exec --app-id=org.omarchy.top /usr/bin/top -d 1";
        assert!(tool.command().unwrap().starts_with(start));
        assert_eq!(tool.classes, ["ours", "org.omarchy.top"]);
        assert_eq!(unescape(r"a\sb\\n\"), "a b\\n\\");
    }

    #[test]
    fn windows_find_their_app() {
        let folder = tempfile::tempdir().unwrap();
        let (own, shared) = (folder.path().join("own"), folder.path().join("shared"));
        for folder in [&own, &shared] {
            fs::create_dir_all(folder.join("applications/kde")).unwrap();
        }
        let write = |path: PathBuf, more: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nExec=x\n{more}");
            fs::write(path, text).unwrap();
        };
        write(shared.join("applications/foot.desktop"), "Name=Shared\n");
        write(
            own.join("applications/foot.desktop"),
            "Name=Own\nStartupWMClass=foot\nCategories=System;TerminalEmulator;\n",
        );
        write(own.join("applications/kde/part.desktop"), "Name=Part\n");
        let class = "StartupWMClass=chrome-maps.example__-Default\n";
        write(
            shared.join("applications/Maps.desktop"),
            &format!("Name=Maps\n{class}"),
        );
        // It only takes links, and never shows in a menu.
        write(
            shared.join("applications/A-links.desktop"),
            &format!("Name=Links\nNoDisplay=true\n{class}"),
        );
        let apps = Apps::read(&[own, shared], &[], &[]);
        let owner = |class: &str| apps.owner(&window(class));
        assert_eq!(owner("Foot").as_deref(), Some("foot"));
        assert_eq!(apps.get("foot").unwrap().name, "Own");
        assert_eq!(owner("kde-part").as_deref(), Some("kde-part"));
        let terminal = |class: &str| apps.terminal(&window(class));
        assert!(terminal("Foot") && !terminal("kde-part") && !terminal("other"));
        for page in ["", "a_b", "z"] {
            let class = format!("chrome-maps.example__{page}-Default");
            assert_eq!(owner(&class).as_deref(), Some("Maps"));
        }
        for class in [
            "chrome-maps.exam__-Default",
            "chrome-n",
            "maps.example__-Default",
        ] {
            assert_eq!(owner(class).as_deref(), Some(class));
        }
        assert_eq!(owner("un known").as_deref(), Some("un_20known"));
        assert_eq!(apps.name("un_20known", &window("un known")), "un known");
        assert_eq!(owner(""), None);
        assert_eq!(owner("org.keepassxc.KeePassXC"), None);
        let menu: Vec<_> = apps.menu().map(|(id, _)| id.as_str()).collect();
        assert_eq!(menu, ["Maps", "foot", "kde-part"]);
    }

    #[test]
    fn omarchy_says_what_it_brought_along() {
        let root = tempfile::tempdir().unwrap();
        assert!(omarchy(root.path()).is_empty());
        let write = |path: &str, text: &str| {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("usr/share/omarchy/applications/Google Maps.desktop", "");
        write(
            "usr/share/omarchy/install/base.packages",
            "# Apps\nmy-files # new\n\n",
        );
        write("usr/share/omarchy/install/README", "other");
        for package in ["my-files", "my", "other"] {
            let files =
                format!("%FILES%\nusr/bin/x\nusr/share/applications/org.{package}.desktop\n");
            write(
                &format!("var/lib/pacman/local/{package}-1:2.0-1/files"),
                &files,
            );
        }
        let apps: Vec<_> = omarchy(root.path()).into_iter().collect();
        assert_eq!(apps, ["Google_20Maps", "org.my-files"]);
    }

    #[test]
    fn pictures_of_apps() {
        let folder = tempfile::tempdir().unwrap();
        let folders = [folder.path().join("own"), folder.path().join("shared")];
        let make = |path: PathBuf| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "").unwrap();
            path
        };
        let small = make(folders[0].join("icons/hicolor/48x48/apps/a.png"));
        let large = make(folders[1].join("icons/hicolor/scalable/apps/a.svg"));
        let old = make(folders[1].join("pixmaps/b.png"));
        // What the user put there comes first.
        assert_eq!(find_picture("a", &folders), Some(small));
        assert_eq!(find_picture("a", &folders[1..]), Some(large.clone()));
        assert_eq!(find_picture("b", &folders), Some(old));
        assert_eq!(find_picture(large.to_str().unwrap(), &[]), Some(large));
        for icon in ["", "../a", "c"] {
            assert_eq!(find_picture(icon, &folders), None);
        }
    }
}
