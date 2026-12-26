//! The apps in the Start menu of this computer, and which windows belong to them.
use super::{
    super::{names, pictures::still},
    windows::{Window, handle},
};
use ::windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, PROPERTYKEY, SIZE},
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
            DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP,
        },
        Storage::{
            EnhancedStorage::{
                PKEY_AppUserModel_ID, PKEY_FileDescription, PKEY_Link_TargetParsingPath,
            },
            Packaging::Appx::GetApplicationUserModelId,
        },
        System::{
            Com::{CoIncrementMTAUsage, CoTaskMemFree},
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::{
            Shell::{
                BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, IShellItemImageFactory,
                PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
                SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHCreateItemFromParsingName,
                SHELLEXECUTEINFOW, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
                SIIGBF_ICONONLY, ShellExecuteExW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, Interface, PCWSTR, PWSTR, w},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use names::{clean, code, shareable};
use std::{
    collections::BTreeMap,
    env,
    ffi::c_void,
    path::Path,
    ptr,
    sync::{Mutex, Once, PoisonError},
};

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    /// What Windows calls it.
    id: String,
    /// The program that it starts. Those from the Store don't say.
    program: String,
}

/// Every app under the name that viewers know it by.
#[derive(Default)]
pub struct Apps {
    all: BTreeMap<String, App>,
    /// The same names by what is known about a window, in small letters.
    known: BTreeMap<String, String>,
}

/// Side of an icon in pixels.
const ICON: i32 = 64;
/// The program and the name of File Explorer. Its windows don't say that, and its entry in the
/// Start menu doesn't say which program it starts.
const FOLDERS: (&str, &str) = ("explorer", "Microsoft.Windows.Explorer");
/// Windows' name for the list of all apps.
const FOLDER: &str = r"shell:AppsFolder";

/// Everything here needs COM, which stays until the end of this process.
fn com() {
    static BEGUN: Once = Once::new();
    BEGUN.call_once(|| {
        // SAFETY: Nothing in this process ever ends it.
        let _ = unsafe { CoIncrementMTAUsage() };
    });
}

/// Text that Windows made for us, or nothing.
fn text(made: ::windows::core::Result<PWSTR>) -> String {
    let Ok(made) = made else {
        return String::new();
    };
    // SAFETY: It ends with a zero, and belongs to nobody else.
    unsafe {
        let text = made.to_string().unwrap_or_default();
        CoTaskMemFree(Some(made.0.cast()));
        text
    }
}

fn item<T: Interface>(path: &str) -> ::windows::core::Result<T> {
    com();
    // SAFETY: It only looks.
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
}

/// What people call a program.
fn description(program: &str) -> String {
    let about = |key: &PROPERTYKEY| {
        let program: IShellItem2 = item(program).ok()?;
        // SAFETY: It only reads.
        Some(text(unsafe { program.GetString(key) }))
    };
    about(&PKEY_FileDescription).unwrap_or_default()
}

/// Without its folder and its end.
fn stem(program: &str) -> String {
    let stem = Path::new(program).file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

/// What is known about whoever a window belongs to.
struct Owner {
    /// How the window or its package calls itself.
    ids: Vec<String>,
    program: String,
}

impl Owner {
    fn of(window: &Window) -> Self {
        let mut ids = vec![];
        com();
        // SAFETY: Both buffers are as long as they say, and the process stays open for as
        // long as it is asked.
        unsafe {
            let store = SHGetPropertyStoreForWindow::<IPropertyStore>(handle(window.id));
            let says = store.and_then(|store| store.GetValue(&PKEY_AppUserModel_ID));
            ids.extend(says.map(|id| id.to_string()).ok());
            let mut program = String::new();
            let access = PROCESS_QUERY_LIMITED_INFORMATION;
            if let Ok(process) = OpenProcess(access, false, window.pid as u32) {
                program = path(process);
                let (mut id, mut len) = ([0; 256], 256);
                let id = PWSTR(id.as_mut_ptr());
                if GetApplicationUserModelId(process, &mut len, Some(id)).is_ok() {
                    ids.extend(id.to_string().ok());
                }
                let _ = CloseHandle(process);
            }
            if stem(&program).eq_ignore_ascii_case(FOLDERS.0) {
                ids.push(FOLDERS.1.into());
            }
            ids.retain(|id| !id.is_empty());
            Self { ids, program }
        }
    }
}

fn path(process: HANDLE) -> String {
    let (mut path, mut len) = (vec![0; 32768], 32768);
    let into = PWSTR(path.as_mut_ptr());
    // SAFETY: There is room for this many letters.
    let known = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, into, &mut len) };
    let len = known.map_or(0, |()| len as usize);
    String::from_utf16_lossy(&path[..len])
}

impl App {
    /// None for what only looks like an app, such as a guide or a way to remove one.
    fn of(item: &IShellItem2) -> Option<Self> {
        // SAFETY: It only reads.
        let (name, id, program) = unsafe {
            (
                text(item.GetDisplayName(SIGDN_NORMALDISPLAY)),
                text(item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)),
                text(item.GetString(&PKEY_Link_TargetParsingPath)),
            )
        };
        Self::new(&name, id, program)
    }

    fn new(name: &str, id: String, program: String) -> Option<Self> {
        let name = clean(name);
        let end = Path::new(&program).extension().unwrap_or_default();
        let runs = ["", "exe", "msc", "cpl", "bat", "cmd"];
        let runs = runs.iter().any(|kind| end.eq_ignore_ascii_case(kind));
        let site = program.contains("://");
        let file = stem(&program).to_lowercase();
        let removes = file.starts_with("unins") || name.to_lowercase().starts_with("uninstall");
        let ours = file.starts_with("omaportal");
        let app = !name.is_empty() && !id.is_empty() && runs && !site && !removes && !ours;
        app.then_some(Self { name, id, program })
    }

    /// Whether it came with Windows, and nobody had to add it. Its own folder says so, or
    /// the end that everything of Microsoft has in the Store.
    fn included(&self) -> bool {
        let (id, program) = (self.id.to_lowercase(), self.program.to_lowercase());
        let own = env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        program.starts_with(&format!("{}\\", own.to_lowercase()))
            || id.starts_with("microsoft.windows.")
            || ["_8wekyb3d8bbwe!", "_cw5n1h2txyewy!"]
                .iter()
                .any(|maker| id.contains(maker))
    }

    pub fn start(&self) -> Result<()> {
        com();
        let file = HSTRING::from(format!("{FOLDER}\\{}", self.id));
        let mut what = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: The name is there until the end.
        unsafe { ShellExecuteExW(&mut what) }.context("This app can't be started")
    }

    fn icon(&self) -> Option<Vec<u8>> {
        let images: IShellItemImageFactory = item(&format!("{FOLDER}\\{}", self.id)).ok()?;
        let size = SIZE { cx: ICON, cy: ICON };
        // SAFETY: The picture is ours, and goes when it was copied.
        unsafe {
            let picture = images.GetImage(size, SIIGBF_ICONONLY).ok()?;
            let copy = pixels(picture);
            let _ = DeleteObject(picture.into());
            let (pixels, width, height) = copy?;
            still::png(pixels, width, height)
        }
    }
}

/// The pixels of a picture from the top, as blue, green, red and alpha.
pub fn pixels(picture: HBITMAP) -> Option<(Vec<u8>, u32, u32)> {
    let mut about = BITMAP::default();
    // SAFETY: There is room for all of them, in the size that the header says.
    unsafe {
        let size = size_of::<BITMAP>() as i32;
        GetObjectW(
            picture.into(),
            size,
            Some((&raw mut about).cast::<c_void>()),
        );
        let (width, height) = (about.bmWidth, about.bmHeight.checked_abs()?);
        let side = |pixels: i32| usize::try_from(pixels).ok();
        let len = side(width)?.checked_mul(side(height)?)?.checked_mul(4)?;
        let mut pixels = vec![0; len];
        let mut wanted = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = CreateCompatibleDC(None);
        let into = Some(pixels.as_mut_ptr().cast());
        let lines = height as u32;
        let copied = GetDIBits(screen, picture, 0, lines, into, &mut wanted, DIB_RGB_COLORS);
        let _ = DeleteDC(screen);
        (len > 0 && copied == height).then_some((pixels, width as u32, lines))
    }
}

/// The list of all apps, as Windows has it.
fn listed() -> Result<Vec<App>> {
    let folder: IShellItem = item(FOLDER)?;
    let mut apps = vec![];
    // SAFETY: It only reads.
    unsafe {
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let (mut next, mut count) = ([None], 0);
            items.Next(&mut next, Some(ptr::from_mut(&mut count)))?;
            let [Some(next)] = next else {
                break;
            };
            apps.extend(App::of(&next.cast()?));
        }
    }
    ensure!(!apps.is_empty(), "Windows doesn't say which apps there are");
    Ok(apps)
}

impl Apps {
    pub fn installed() -> Self {
        let apps = listed().inspect_err(|error| eprintln!("No list of apps: {error}"));
        Self::of(apps.unwrap_or_default())
    }

    fn of(apps: Vec<App>) -> Self {
        let mut all = Self::default();
        for app in apps {
            if !shareable(&app.name, &app.id) {
                continue;
            }
            let known = code(&app.id);
            // The first one with the same program has it. Its name is the last resort.
            for says in [&app.id, &app.program, &app.name] {
                if !says.is_empty() {
                    let says = says.to_lowercase();
                    all.known.entry(says).or_insert_with(|| known.clone());
                }
            }
            all.all.insert(known, app);
        }
        all
    }

    /// The app that a window belongs to, if the viewer may see it.
    pub fn owner(&self, window: &Window) -> Option<String> {
        self.whose(&Owner::of(window), description)
    }

    fn whose(&self, owner: &Owner, describe: impl Fn(&str) -> String) -> Option<String> {
        let file = stem(&owner.program);
        // Mirrors here show windows of other computers.
        if !shareable(&file, "") || file.to_lowercase().starts_with("omaportal") {
            return None;
        }
        let find = |says: &str| self.known.get(&says.to_lowercase()).cloned();
        let mut ids = owner.ids.iter();
        let known = ids
            .find_map(|id| find(id))
            .or_else(|| find(&owner.program))
            .or_else(|| find(&describe(&owner.program)));
        known.or_else(|| Some(code(&file)).filter(|code| !code.is_empty()))
    }

    pub fn get(&self, id: &str) -> Option<&App> {
        self.all.get(id)
    }

    pub fn included(&self, id: &str) -> bool {
        self.all.get(id).is_some_and(App::included)
    }

    /// The icon of an app as text, or nothing. They stay for as long as this process.
    pub fn icon(&self, id: &str) -> String {
        static ICONS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
        let Some(app) = self.all.get(id) else {
            return String::new();
        };
        let mut icons = ICONS.lock().unwrap_or_else(PoisonError::into_inner);
        let icon = icons.entry(app.id.clone()).or_insert_with(|| {
            let icon = app.icon();
            icon.map_or(String::new(), |png| STANDARD.encode(png))
        });
        icon.clone()
    }

    /// What to call it.
    pub fn name(&self, id: &str, window: &Window) -> String {
        if let Some(app) = self.all.get(id) {
            return app.name.clone();
        }
        let program = Owner::of(window).program;
        let name = Some(clean(&description(&program))).filter(|name| !name.is_empty());
        name.unwrap_or_else(|| stem(&program))
    }

    /// The ones to choose from.
    pub fn menu(&self) -> impl Iterator<Item = (&String, &App)> {
        self.all.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, id: &str, program: &str) -> Option<App> {
        App::new(name, id.into(), program.into())
    }

    #[test]
    fn a_menu_has_only_apps() {
        assert!(app("Calculator", "Microsoft.WindowsCalculator_8we!App", "").is_some());
        assert!(app("Notes", "{6D8}\\Notes\\notes.exe", r"C:\Notes\notes.EXE").is_some());
        for (name, program) in [
            ("Guide", r"C:\Notes\guide.pdf"),
            ("Website", "https://example.org/"),
            ("Uninstall Notes", r"C:\Notes\remove.exe"),
            ("Remove Notes", r"C:\Notes\unins000.exe"),
            ("Files (studio)", r"C:\Omaportal\omaportal-viewer.exe"),
            ("", r"C:\Notes\notes.exe"),
        ] {
            assert_eq!(app(name, "x", program), None, "{name}");
        }
    }

    #[test]
    fn windows_says_what_it_brought_along() {
        let included = |id: &str, program: &str| app("x", id, program).unwrap().included();
        assert!(included("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", ""));
        assert!(included("Microsoft.Windows.Explorer", ""));
        assert!(included("{x}\\cmd.exe", r"C:\WINDOWS\system32\cmd.exe"));
        assert!(!included("Example.Chat_abc!App", ""));
        assert!(!included("Notes", r"C:\Program Files\Notes\notes.exe"));
    }

    #[test]
    fn windows_find_their_app() {
        let apps = [
            app("Calculator", "Microsoft.WindowsCalculator_8we!App", ""),
            app("Notes", "Example.Notes", r"C:\Notes\Notes.exe"),
            app("Chat", "com.squirrel.chat", r"C:\Chat\Update.exe"),
            app("KeePass", "keepass", r"C:\KeePass\KeePass.exe"),
        ];
        let apps = Apps::of(apps.into_iter().flatten().collect());
        let whose = |id: &str, program: &str| {
            let owner = Owner {
                ids: vec![id.to_owned()],
                program: program.into(),
            };
            apps.whose(&owner, stem)
        };
        let calculator = "Microsoft.WindowsCalculator_8we_21App";
        let host = r"C:\Windows\System32\ApplicationFrameHost.exe";
        let id = "microsoft.windowscalculator_8we!App";
        assert_eq!(whose(id, host).as_deref(), Some(calculator));
        let notes = whose("", r"c:\notes\notes.exe");
        assert_eq!(notes.as_deref(), Some("Example.Notes"));
        // This one starts through another program, but is called the same.
        let chat = whose("", r"C:\Chat\app-1.2\Chat.exe");
        assert_eq!(chat.as_deref(), Some("com.squirrel.chat"));
        let other = whose("", r"C:\Tools\My Tool.exe");
        assert_eq!(other.as_deref(), Some("My_20Tool"));
        for private in [r"C:\KeePass\KeePass.exe", r"C:\x\omaportal-viewer.exe", ""] {
            assert_eq!(whose("", private), None);
        }
        assert_eq!(apps.menu().count(), 3);
    }
}
