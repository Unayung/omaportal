//! What this computer has installed. That is the version that all others get.
use super::{
    computer::{Computer, numbers},
    terminal::{Progress, hear},
};
use crate::settings;
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs, io,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub struct Source {
    pub folder: PathBuf,
    pub version: String,
    /// Names the very source that it was built from.
    pub id: String,
}

const INCOMPLETE: &str =
    "The installed files are incomplete. Install Omaportal on this computer again.";

impl Source {
    pub fn here() -> Result<Self> {
        let folder = settings::resources();
        let text = fs::read_to_string(folder.join("version")).context(INCOMPLETE)?;
        let (version, id) = text.trim().split_once(' ').context(INCOMPLETE)?;
        Ok(Self {
            version: version.into(),
            id: id.into(),
            folder: folder.clone(),
        })
    }

    pub fn archive(&self) -> Result<fs::File> {
        fs::File::open(self.folder.join("source.tar.gz")).context(INCOMPLETE)
    }

    /// This Mac's own app, if such a Mac can run it.
    pub fn app(&self, arch: &str) -> Option<PathBuf> {
        let app = self.folder.parent()?.parent()?;
        let same =
            cfg!(target_os = "macos") && arch == env::consts::ARCH.replace("aarch64", "arm64");
        (same && app.ends_with("Omaportal.app")).then(|| app.to_owned())
    }

    /// The names of what belongs to this version here, if such a computer can run it.
    pub fn programs(&self, arch: &str) -> Option<Vec<String>> {
        if !cfg!(target_os = "linux") || arch != env::consts::ARCH {
            return None;
        }
        let names = fs::read_dir(&self.folder).ok()?.flatten();
        let names = names.filter_map(|file| file.file_name().into_string().ok());
        // Where its updates come from is this computer's own business.
        Some(
            names
                .filter(|name| !name.starts_with('.') && name != "checkout")
                .collect(),
        )
    }

    /// Something that the installer has left for later.
    fn note(&self, name: &str) -> String {
        let text = fs::read_to_string(self.folder.join(name)).unwrap_or_default();
        text.trim().to_owned()
    }

    fn releases(&self) -> Option<String> {
        let given = env::var("OMAPORTAL_RELEASES").ok();
        given
            .or_else(|| Some(self.note("releases")))
            .filter(|address| !address.is_empty())
    }
}

/// Gets a file from the web, or says why not.
fn fetch(address: &str) -> Result<Vec<u8>> {
    let mut curl = Command::new("curl");
    let said = match hear(curl.args(["-fsSL", "--max-time", "600", "--", address])) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => bail!("This takes curl."),
        said => said?,
    };
    ensure!(said.status.success(), "{}", said.last());
    Ok(said.out)
}

struct Package {
    name: String,
    version: String,
    digest: String,
}

/// The package for a system and processor in a list of checksums.
fn listed(sums: &str, system: &str, arch: &str) -> Option<Package> {
    sums.lines().find_map(|line| {
        let (digest, file) = line.split_once("  ")?;
        let name = file.strip_suffix(".tar.gz")?;
        let version = name
            .strip_prefix("omaportal-")?
            .strip_suffix(&format!("-{system}-{arch}"))?;
        let numeric = version.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        numeric.then(|| Package {
            name: name.into(),
            version: version.into(),
            digest: digest.into(),
        })
    })
}

fn download(releases: &str, package: &Package) -> Result<Vec<u8>> {
    let Package {
        name,
        version,
        digest,
    } = package;
    let archive = fetch(&format!("{releases}/download/v{version}/{name}.tar.gz"))?;
    ensure!(
        omaportal_proto::quic::sha256_hex(&archive) == *digest,
        "The download is damaged, so try again."
    );
    Ok(archive)
}

/// The package of this very version for another processor, if this one came from a
/// release, too.
pub fn released(source: &Source, system: &str, arch: &str) -> Result<Option<Vec<u8>>> {
    let Some(releases) = source.releases() else {
        return Ok(None);
    };
    let sums = fetch(&format!(
        "{releases}/download/v{}/SHA256SUMS",
        source.version
    ));
    let Ok(sums) = sums else {
        return Ok(None);
    };
    match listed(&String::from_utf8_lossy(&sums), system, arch) {
        Some(package) => {
            println!("Getting {}", package.name);
            download(&releases, &package).map(Some)
        }
        None => Ok(None),
    }
}

fn writable(folder: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes());
    // SAFETY: The path is a string that outlives the call.
    path.is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
}

/// Installs a newer version here, then goes on with that one.
pub fn update() -> Result<()> {
    let source = Source::here()?;
    if !writable(&source.folder) {
        println!("This computer: your package manager updates Omaportal here.");
        return Ok(());
    }
    let checkout = PathBuf::from(source.note("checkout"));
    let updated = if checkout.is_absolute() && checkout.join("install-linux").is_file() {
        from_checkout(&source, &checkout)?
    } else {
        from_release(&source)?
    };
    if !updated {
        return Ok(());
    }
    println!("This computer: updated.");
    let mut next = Command::new(settings::program("omaportal"));
    Err(next
        .args(env::args_os().skip(1))
        .arg("--updated")
        .exec()
        .into())
}

/// Runs the installer of a newer version.
fn install(installer: &Path, label: &str) -> Result<()> {
    let mut progress = Progress::new(format!("This computer: {label}"))?;
    let mut run = Command::new("/bin/sh");
    // What it says is one story.
    run.args(["-c", r#"exec "$0" >&2"#]).arg(installer);
    let said = super::terminal::converse(&mut run, io::empty(), |line| progress.line(line))?;
    if !said.status.success() {
        let log = progress.path.display().to_string();
        drop(progress);
        bail!("{}\n\nThis computer: not updated. See {log}", said.reason());
    }
    Ok(())
}

/// The newest source of the checkout that this version came from.
fn from_checkout(source: &Source, checkout: &Path) -> Result<bool> {
    let git = |args: &[&str]| {
        let mut git = Command::new("git");
        git.arg("-C").arg(checkout).args(args);
        git
    };
    let upstream = hear(&mut git(&["rev-parse", "--abbrev-ref", "@{upstream}"]));
    if upstream.is_ok_and(|said| said.status.success()) {
        println!(
            "This computer: looking for a newer version of {}",
            checkout.display()
        );
        // It may ask for a passphrase, and says itself what is wrong.
        let mut pull = git(&["pull", "--ff-only", "--quiet"]);
        if !pull.stdin(Stdio::inherit()).status()?.success() {
            println!("This computer: could not get it. Using the source as it is.");
        }
    }
    let said = hear(Command::new(checkout.join("scripts/alpha-source")).arg("identify"))?;
    ensure!(said.status.success(), "{}", said.reason());
    if said.text().split_whitespace().nth(1) == Some(&source.id) {
        println!("This computer: already has this version.");
        return Ok(false);
    }
    install(&checkout.join("install-linux"), "building and testing")?;
    Ok(true)
}

fn from_release(source: &Source) -> Result<bool> {
    let Some(releases) = source.releases() else {
        println!(
            "This computer: this version was built locally, so there is no newer one to look for."
        );
        return Ok(false);
    };
    println!("This computer: looking for a newer version on {releases}");
    let mac = cfg!(target_os = "macos");
    let (system, arch) = match mac {
        true => ("macos", env::consts::ARCH.replace("aarch64", "arm64")),
        false => ("linux", env::consts::ARCH.to_owned()),
    };
    let sums = match fetch(&format!("{releases}/latest/download/SHA256SUMS")) {
        Ok(sums) => String::from_utf8_lossy(&sums).into_owned(),
        Err(problem) => {
            println!("This computer: could not get it. {problem}");
            return Ok(false);
        }
    };
    let Some(package) = listed(&sums, system, &arch) else {
        println!("This computer: the latest release has nothing for this processor.");
        return Ok(false);
    };
    if numbers(&package.version) <= numbers(&source.version) {
        println!("This computer: already has the latest version.");
        return Ok(false);
    }
    println!("This computer: getting version {}", package.version);
    let archive = download(&releases, &package).context("This computer: not updated")?;
    if mac {
        // Like on any other Mac, only without SSH.
        super::mac::adopt(&Computer::here(source)?, &archive, false)?;
        return Ok(true);
    }
    let folder = tempfile::tempdir()?;
    let mut tar = Command::new("tar");
    let unpacked = super::terminal::converse(
        tar.args(["-xzf", "-", "-C"]).arg(folder.path()),
        archive.as_slice(),
        |_| {},
    )?;
    ensure!(unpacked.status.success(), "{}", unpacked.reason());
    install(
        &folder.path().join(&package.name).join("install-linux"),
        "installing",
    )?;
    Ok(true)
}

#[test]
fn finds_its_package() {
    let sums = "aa  omaportal-0.4.0-linux-x86_64.tar.gz\nbb  omaportal-0.4.0-linux-aarch64.tar.gz\n\
                cc  omaportal-0.4.0-macos-arm64.tar.gz\ndd  install.sh\nee  omaportal-x-linux-riscv64.tar.gz";
    let found = |system, arch| listed(sums, system, arch).map(|p| (p.version, p.digest));
    let package = |digest: &str| Some(("0.4.0".to_owned(), digest.to_owned()));
    assert_eq!(found("linux", "aarch64"), package("bb"));
    assert_eq!(found("macos", "arm64"), package("cc"));
    assert_eq!(found("macos", "x86_64"), None);
    assert_eq!(found("linux", "riscv64"), None);
}
