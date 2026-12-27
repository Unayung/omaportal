//! What a Mac needs: an app that is signed there, and permissions that only the user
//! can give, on its own screen.
use super::{
    computer::{Computer, Facts, System, numbers},
    here,
    terminal::{agree, attended, converse, hear, wait_until},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

const OLDEST_RUST: [u64; 2] = [1, 100];

/// What it lacks to build an app.
fn missing(mac: &Computer) -> Vec<&'static str> {
    let needs = [
        ("clang", !mac.known("clang").is_empty()),
        (
            "rust",
            numbers(mac.known("cargo")).as_slice() >= OLDEST_RUST.as_slice(),
        ),
        ("opus", !mac.known("opus").is_empty()),
    ];
    needs
        .into_iter()
        .filter(|(_, there)| !there)
        .map(|(name, _)| name)
        .collect()
}

pub fn can_build(mac: &Computer) -> bool {
    missing(mac).is_empty()
}

/// A text from an Info.plist, which is XML in every app of ours.
fn value<'a>(plist: &'a str, key: &str) -> &'a str {
    let rest = plist
        .split_once(&format!("<key>{key}</key>"))
        .map_or("", |(_, rest)| rest);
    let text = rest.trim_start().strip_prefix("<string>");
    text.and_then(|text| text.split_once("</string>"))
        .map_or("", |(value, _)| value)
}

fn fits(plist: &str, mac: &Computer) -> bool {
    numbers(mac.known("macos")) >= numbers(value(plist, "LSMinimumSystemVersion"))
        && value(plist, "OmaportalSource") == mac.source.id
}

fn packed_one_fits(app: &[u8], mac: &Computer) -> bool {
    let mut tar = Command::new("tar");
    let plist = tar.args(["-xzOf", "-", "Omaportal.app/Contents/Info.plist"]);
    converse(plist, app, |_| {}).is_ok_and(|said| fits(&said.text(), mac))
}

enum Ready {
    /// The one that this computer uses itself.
    App(PathBuf),
    /// One that came with this version.
    Archive(Vec<u8>),
}

/// An app that fits this Mac and doesn't have to be built first.
fn ready(mac: &Computer) -> Option<Ready> {
    let arch = mac.known("arch");
    let own = mac.source.app(arch).filter(|app| {
        fs::read_to_string(app.join("Contents/Info.plist")).is_ok_and(|plist| fits(&plist, mac))
    });
    own.map(Ready::App).or_else(|| {
        let archive = format!("omaportal-macos-{arch}.tar.gz");
        let app = fs::read(mac.source.folder.join(archive)).ok()?;
        packed_one_fits(&app, mac).then_some(Ready::Archive(app))
    })
}

pub fn has_ready_app(mac: &Computer) -> bool {
    mac.source.releases().is_some() || ready(mac).is_some()
}

fn pack(app: &Path) -> Result<Vec<u8>> {
    let folder = app.parent().context("Omaportal.app is nowhere")?;
    let mut tar = Command::new("tar");
    // Without what only counts on this computer.
    tar.env("COPYFILE_DISABLE", "1")
        .args(["--no-xattrs", "-czf", "-", "-C"])
        .arg(folder);
    let said = hear(tar.arg("Omaportal.app"))?;
    ensure!(
        said.status.success(),
        "Could not pack the app of this computer. {}",
        said.last()
    );
    Ok(said.out)
}

/// Gets what building takes, as far as that is possible from here.
fn get_tools(mac: &Computer) -> Result<()> {
    let name = &mac.name;
    let missing = missing(mac);
    if missing.contains(&"clang") {
        bail!(
            "{name} needs Apple's command line tools to build its app. Run xcode-select --install \
             in Terminal there, then repeat this."
        );
    }
    // That one comes before any other.
    if missing.contains(&"rust") && !mac.known("rustup").is_empty() {
        bail!(
            "The Rust on {name} is too old to build its app. Run rustup update there, then repeat this."
        );
    }
    if missing.is_empty() {
        return Ok(());
    }
    if mac.known("brew").is_empty() {
        bail!(
            "{name} needs Rust and Opus to build its app. Install Homebrew from brew.sh there, then repeat this."
        );
    }
    let question =
        format!("{name} needs Rust and Opus to build its app. Install them there with Homebrew?");
    ensure!(agree(&question), "Nothing was installed.");
    mac.work("installing Rust and Opus", |work| {
        work.step(&["tools"], io::empty()).map(drop)
    })?;
    // Homebrew may be behind.
    let now = mac.facts(&["probe"])?;
    let enough = |now: &Facts| {
        numbers(now.get("cargo").map_or("", |v| v)).as_slice() >= OLDEST_RUST.as_slice()
    };
    ensure!(
        enough(&now) && now.contains_key("opus"),
        "Homebrew on {name} has no recent enough Rust yet. Run brew update there."
    );
    Ok(())
}

fn build(mac: &Computer) -> Result<Vec<u8>> {
    let id = mac.source.id.as_str();
    let mut app = vec![];
    mac.work("building the app", |work| {
        work.step(&["unpack", id], mac.source.archive()?)?;
        work.step(&["build", id], io::empty())?;
        app = work.step(&["fetch"], io::empty())?.out;
        Ok(())
    })?;
    Ok(app)
}

/// Puts the app there. If there is none that fits, one gets built, on that Mac if
/// possible.
pub fn install(mac: &Computer, others: &[&Computer]) -> Result<Option<Facts>> {
    let ready = match ready(mac) {
        Some(Ready::App(app)) => Some(pack(&app)?),
        Some(Ready::Archive(app)) => Some(app),
        // The package for Windows has none.
        None => here::released(mac.source, "macos", mac.known("arch"))?
            .filter(|app| packed_one_fits(app, mac)),
    };
    let (app, built_there) = match ready {
        Some(app) => (app, false),
        // The app of another Mac only fits the same processor.
        None => {
            let builder = others.iter().find(|other| {
                other.is(System::Mac)
                    && can_build(other)
                    && other.known("arch") == mac.known("arch")
            });
            match builder {
                Some(builder) if !can_build(mac) => (build(builder)?, false),
                _ => {
                    get_tools(mac)?;
                    (build(mac)?, true)
                }
            }
        }
    };
    adopt(mac, &app, built_there).map(Some)
}

/// Has the Mac sign and install an app.
pub fn adopt(mac: &Computer, app: &[u8], built_there: bool) -> Result<Facts> {
    let name = &mac.name;
    // macOS ties the permissions to a signature of that Mac's own.
    let signer = if mac.known("signer").contains("anchor apple") {
        ""
    } else {
        "local"
    };
    let step = ["adopt", signer, if built_there { "built" } else { "" }];
    let result = match mac.give(&step, &[], app) {
        Err(problem) if problem.to_string().contains("another signer") => {
            let question =
                format!("{name}: macOS will ask for Omaportal's permissions again. Continue?");
            ensure!(agree(&question), "Kept the installed version.");
            mac.give(&step, &[("OMAPORTAL_NEW_SIGNER", "1")], app)?
        }
        result => result?,
    };
    if result
        .get("signature")
        .is_some_and(|signature| signature == "adhoc")
    {
        println!(
            "{name}: could not sign it, so macOS will ask for its permissions after every update."
        );
        match mac.known("clang") {
            "" => println!("Running xcode-select --install there changes that."),
            _ => println!(
                "It said: {}",
                result.get("reason").map_or("", |reason| reason)
            ),
        }
    }
    Ok(result)
}

/// The permissions by the word of the host for each.
const PERMISSIONS: [(&str, &str); 2] = [
    ("capture", "Screen & System Audio Recording"),
    ("AX", "Accessibility"),
];

fn permissions(mac: &Computer) -> Result<HashMap<String, bool>> {
    let text = mac.run(&["status"])?.text();
    let words = text
        .split_whitespace()
        .filter_map(|word| word.split_once('='));
    Ok(words
        .map(|(word, value)| (word.to_owned(), value == "1"))
        .collect())
}

/// Waits until macOS lets Omaportal do its work, and says whether it does.
pub fn allow(mac: &Computer) -> Result<bool> {
    let is_given = |given: &HashMap<_, _>, word: &str| given.get(word) == Some(&true);
    let mut given = permissions(mac)?;
    let missing = PERMISSIONS
        .iter()
        .filter(|(word, _)| !is_given(&given, word));
    let missing: Vec<_> = missing.map(|(_, name)| *name).collect();
    if missing.is_empty() {
        return Ok(true);
    }
    mac.run(&["permissions"])?;
    println!(
        "\nOn {}, allow {} in the window that just opened there.",
        mac.name,
        missing.join(" and ")
    );
    if !attended() {
        return Ok(false);
    }
    let words = "Waiting for that. Ctrl+C stops waiting. You can allow it any time later.";
    wait_until(words, || {
        let now = permissions(mac)?;
        for (word, name) in PERMISSIONS {
            if is_given(&now, word) && !is_given(&given, word) {
                println!("{name} is allowed.");
            }
        }
        given = now;
        Ok(PERMISSIONS.iter().all(|(word, _)| is_given(&given, word)))
    })
}

pub fn prepare(mac: &Computer) -> Result<bool> {
    let allowed = allow(mac)?;
    let name = &mac.name;
    if !mac.known("firewall").is_empty() {
        println!(
            "\nThe firewall of {name} is on. When it asks whether omaportal may accept incoming \
             connections, allow it.\nWithout that, mirrors use SSH alone, which is less smooth."
        );
    }
    offer(
        mac,
        "console",
        &format!(
            "\nUnlock {name} from here, too, whenever it is locked? For that, its Screen Sharing has to be on."
        ),
        &["sharing"],
        "\nOn that Mac, turn on Screen Sharing in the window that just opened there. With the ⓘ \
         beside\nit, limit access to your account. Waiting for that. Ctrl+C stops waiting.",
        &format!(
            "Screen Sharing is on. When {name} is locked, Omaportal now asks for your password there."
        ),
    )?;
    // A link in a mirror opens a browser on the Mac, out of sight.
    offer(
        mac,
        "links",
        &format!(
            "\nWhen you click a link in an app of {name} here, open it in the browser of this \
             computer? For that,\nOmaportal Links has to be the default browser there. It hands all \
             other links on to the one you have now."
        ),
        &["links", "on"],
        "\nmacOS now asks about the default browser on that Mac's screen. Choose Omaportal Links \
         there.\nWaiting for that. Ctrl+C stops waiting.",
        "Links open here now.",
    )?;
    Ok(allowed)
}

/// Something that isn't needed, and that somebody has to turn on over there.
fn offer(
    mac: &Computer,
    state: &str,
    question: &str,
    step: &[&str],
    then: &str,
    done: &str,
) -> Result<()> {
    let on = || {
        let text = mac.run(&[state])?.text();
        Ok(matches!(text.trim(), "on") || text.replace(' ', "").contains(r#""sharing":true"#))
    };
    if on()? || !agree(question) {
        return Ok(());
    }
    mac.run(step)?;
    if wait_until(then, on)? {
        println!("{done}");
    }
    Ok(())
}

#[test]
fn reads_what_an_app_says_about_itself() {
    let plist = "<dict>\n\t<key>CFBundleName</key>\n\t<string>Omaportal</string>\n\t\
                 <key>LSUIElement</key>\n\t<true/>\n\t<key>LSMinimumSystemVersion</key>\n\t\
                 <string>15.0</string>\n</dict>";
    assert_eq!(value(plist, "LSMinimumSystemVersion"), "15.0");
    for other in ["LSUIElement", "OmaportalSource"] {
        assert_eq!(value(plist, other), "");
    }
}
