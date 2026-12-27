//! What is different on macOS. Objective-C does the work, and Bridge.h says what
//! both sides promise each other.
use super::{Desktop, near, output::Feedback, service};
use crate::protocol::{COMMAND, MAC, Scale, Size};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    ffi::{CString, OsStr, c_char, c_void},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{self, Command},
};

unsafe extern "C" {
    fn omaportalSetup();
    fn inputFocused() -> bool;
    fn omaportalPatternAudio();
    fn omaportalMirror(bundle: *const c_char, rate: i32, allowed: bool, front: bool);
    fn omaportalWindow(id: u32, pid: i32, rate: i32, allowed: bool);
    fn focusWindow();
    fn admitBlockedWindow();
    fn closeWindow();
    fn omaportalDesktop(w: i32, h: i32) -> bool;
    fn omaportalPattern(w: i32, h: i32, rate: i32);
    fn omaportalStatus() -> u32;
    fn testInput() -> bool;
    fn omaportalUnlockConsole() -> i32;
    fn omaportalUnlockFinish(session_id: u64) -> i32;
    fn omaportalUnlockProbe(session_id: u64, display_id: u64) -> i32;
    fn omaportalStart(
        main: bool,
        bench: bool,
        w: i32,
        h: i32,
        rate: i32,
        audio: bool,
        allowed: bool,
    );
    fn watchClipboard();
    fn beginCopy();
    fn followDrag(down: bool);
    fn exportDrag() -> bool;
    fn importClipboard(data: *const u8, len: usize) -> bool;
    fn offerClipboard(kinds: u32, change: u32, heard: u32);
    fn clipboardArrives();
    fn provideClipboard(change: u32, data: *const u8, len: usize);
    fn postInput(screen: u32, kind: u8, a: i32, b: i32, c: i32, m: i32) -> bool;
    fn postText(screen: u32, text: *const u8, len: usize) -> bool;
    fn reportCaret(screen: u32, wait_ms: i32);
    fn acknowledgeFrame(ack_us: u64, decode_us: u64, queued_us: u64, bytes: u32);
    fn muteAudio(mute: bool);
    fn selectPicture(codec: i32);
    fn useMenu(number: u32);
    fn omaportalNotifications();
    fn openNotification(number: u32);
    fn requestResize(width: i32, height: i32, scale: i32);
    fn omaportalExit(code: i32) -> !;
    fn omaportalRunQueries();
    fn omaportalQuit(bundle: *const c_char) -> bool;
    fn omaportalQuery(kind: *const c_char, wid: u32, pid: i32, out: *mut c_void);
    fn openedByMirror(pid: i32) -> bool;
    fn linksComeHere() -> bool;
}

pub const ABILITIES: &str = MAC;
pub const NAME: &str = "mac";
/// Why there is nothing to see.
pub const BLIND: &str = "Enable Screen Recording for omaportal";
/// macOS shows by itself that someone sees the screen, but not who.
pub fn introduced(_system: &str, _name: &str) {}
/// The key that pastes, and what is held with it.
pub fn paste() -> (i32, i32) {
    (9, COMMAND)
}

// LaunchServices must start the signed GUI process to retain the app's TCC identity.
pub fn launch(args: &[impl AsRef<OsStr>]) -> Result<()> {
    let app = env::current_exe()?
        .ancestors()
        .nth(3)
        .context("missing omaportal bundle")?
        .to_owned();
    ensure!(
        Command::new("/usr/bin/open")
            .arg("-gn")
            .arg(app)
            .arg("--args")
            .args(args)
            .status()?
            .success(),
        "could not start Omaportal.app"
    );
    Ok(())
}

/// Sessions of SSH and of the desktop don't always share TMPDIR.
pub fn folder() -> PathBuf {
    format!("/tmp/omaportal-{}", near::user()).into()
}

/// What only this system is asked to do. None for everything else.
pub fn bridge(args: &[&str]) -> Option<Result<()>> {
    Some(match args {
        ["links", rest @ ..] => switch_links(rest),
        ["unlock-console"] => process::exit(unsafe { omaportalUnlockConsole() }),
        ["unlock-finish", session] => {
            identify(&[session], |id| unsafe { omaportalUnlockFinish(id[0]) })
        }
        ["unlock-probe", session, display] => identify(&[session, display], |id| unsafe {
            omaportalUnlockProbe(id[0], id[1])
        }),
        _ => return None,
    })
}

/// Ends with what comes out of it, if these are identifiers.
fn identify(ids: &[&str], unlock: impl FnOnce(&[u64]) -> i32) -> Result<()> {
    let ids: Vec<u64> = ids
        .iter()
        .map(|id| id.parse().context("Invalid unlock target"))
        .collect::<Result<_>>()?;
    ensure!(!ids.contains(&0), "Invalid unlock target");
    process::exit(unlock(&ids))
}

pub fn run(args: &[String]) -> Result<()> {
    match args {
        [command] if command == "--share" => share(),
        // Somebody opened the app.
        [] => other_half("omaportal-launcher", &[]).unwrap_or_else(share),
        [command, w, h] if command == "--desktop" => {
            let Size(w, h) = super::dimensions(w, h, "Invalid desktop size")?;
            ensure!(
                unsafe { omaportalDesktop(w, h) },
                "Could not keep omaportal desktop active"
            );
            Ok(())
        }
        _ => other_half("omaportal-viewer", args)
            .unwrap_or_else(|| bail!("Expected a PORTAL2 worker request")),
    }
}

/// Goes on as a program that opens windows of other computers. None if this
/// is a build without them.
fn other_half(name: &str, args: &[String]) -> Option<Result<()>> {
    let program = env::current_exe().ok()?.with_file_name(name);
    program.is_file().then(|| {
        let error = Command::new(&program).args(args).exec();
        Err(error).with_context(|| format!("Could not start {}", program.display()))
    })
}

/// What others need to open windows of this Mac.
fn share() -> Result<()> {
    unsafe { omaportalSetup() };
    // A running process may still see the previous macOS privacy grant.
    let _ = service::retire();
    Ok(())
}

/// The end of the session, from any thread.
pub fn exit(code: i32) -> ! {
    unsafe { omaportalExit(code) }
}

pub fn mirror(bundle: &str, rate: i32, allowed: bool, front: bool) -> Result<()> {
    let bundle = CString::new(bundle)?;
    unsafe { omaportalMirror(bundle.as_ptr(), rate, allowed, front) };
    Ok(())
}
pub fn window(id: u32, pid: i32, rate: i32, allowed: bool) -> Result<()> {
    unsafe { omaportalWindow(id, pid, rate, allowed) };
    Ok(())
}
pub fn desktop(d: Desktop) -> Result<()> {
    let Size(w, h) = d.size;
    unsafe { omaportalStart(d.main, d.bench, w, h, d.rate, d.audio, d.allowed) };
    Ok(())
}
/// Synthetic frames never need capture or input permission preflight.
pub fn pattern(Size(w, h): Size, rate: i32, sound: bool) -> Result<()> {
    if sound {
        unsafe { omaportalPatternAudio() };
    }
    unsafe { omaportalPattern(w, h, rate) };
    Ok(())
}
pub fn notifications() -> Result<()> {
    unsafe { omaportalNotifications() };
    Ok(())
}
pub fn open_notification(number: u32) {
    unsafe { openNotification(number) };
}

pub fn run_queries() -> Result<()> {
    unsafe { omaportalRunQueries() };
    Ok(())
}
pub fn status() -> u32 {
    unsafe { omaportalStatus() }
}
pub fn test_input() -> bool {
    unsafe { testInput() }
}
pub fn query(kind: &str, window: u32, pid: i32) -> Result<Vec<u8>> {
    let kind = CString::new(kind)?;
    let mut reply = Vec::new();
    unsafe {
        omaportalQuery(
            kind.as_ptr(),
            window,
            pid,
            std::ptr::from_mut(&mut reply).cast(),
        )
    };
    Ok(reply)
}

/// Asks an app to quit. It may ask about unsaved work first, or stay.
pub fn quit(bundle: &str) -> Result<()> {
    let name = CString::new(bundle)?;
    // SAFETY: It only reads the name.
    let asked = unsafe { omaportalQuit(name.as_ptr()) };
    anyhow::ensure!(asked, "This app can't be asked to quit");
    Ok(())
}

pub fn focused() -> bool {
    unsafe { inputFocused() }
}
pub fn focus() {
    unsafe { focusWindow() };
}
pub fn admit_blocked() {
    unsafe { admitBlockedWindow() };
}
pub fn close() {
    unsafe { closeWindow() };
}
pub fn post(screen: u32, kind: u8, a: i32, b: i32, c: i32, m: i32) -> bool {
    unsafe { postInput(screen, kind, a, b, c, m) }
}
pub fn text(screen: u32, text: &[u8]) -> bool {
    unsafe { postText(screen, text.as_ptr(), text.len()) }
}
pub fn caret(screen: u32, wait_ms: i32) {
    unsafe { reportCaret(screen, wait_ms) };
}
pub fn menu(row: u32) {
    unsafe { useMenu(row) };
}

pub fn watch_clipboard() {
    unsafe { watchClipboard() };
}
pub fn begin_copy() {
    unsafe { beginCopy() };
}
pub fn follow_drag(down: bool) {
    unsafe { followDrag(down) };
}
pub fn export_drag() -> bool {
    unsafe { exportDrag() }
}
pub fn import(data: &[u8]) -> bool {
    unsafe { importClipboard(data.as_ptr(), data.len()) }
}
pub fn offer(kinds: u32, change: u32, heard: u32) {
    unsafe { offerClipboard(kinds, change, heard) };
}
pub fn clipboard_arrives() {
    unsafe { clipboardArrives() };
}
pub fn provide(change: u32, data: &[u8]) {
    unsafe { provideClipboard(change, data.as_ptr(), data.len()) };
}

pub fn acknowledge(f: Feedback) {
    unsafe { acknowledgeFrame(f.ack_us, f.decode_us, f.queued_us, f.bytes) };
}
pub fn mute(mute: bool) {
    unsafe { muteAudio(mute) };
}
pub fn picture(codec: i32) {
    unsafe { selectPicture(codec) };
}
pub fn resize(Size(w, h): Size, Scale(scale): Scale) {
    unsafe { requestResize(w, h, scale) };
}

pub fn opened_by_mirror(pid: i32) -> bool {
    unsafe { openedByMirror(pid) }
}
/// A link that should have stayed on this Mac.
pub fn open_here(link: &str) -> Result<()> {
    run_links(&["here", link])
}

fn links_helper() -> Result<PathBuf> {
    let app = env::current_exe()?
        .ancestors()
        .nth(2)
        .map(|contents| contents.join("Helpers/Omaportal Links.app"));
    app.filter(|app| app.is_dir())
        .context("Install Omaportal.app again to open links on Linux")
}

fn run_links(args: &[&str]) -> Result<()> {
    start(&links_helper()?, args)
}

fn start(app: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("/usr/bin/open")
        .arg("-gn")
        .arg(app)
        .arg("--args")
        .args(args)
        .status()?;
    ensure!(status.success(), "Could not start Omaportal Links");
    Ok(())
}

/// Turns the helper into the default browser or back, once someone at this
/// Mac agrees. Without a word, says what it is.
fn switch_links(args: &[&str]) -> Result<()> {
    match args {
        [] => {
            links_helper()?;
            let here = unsafe { linksComeHere() };
            println!("{}", if here { "on" } else { "off" });
            Ok(())
        }
        ["on" | "off"] => run_links(args),
        _ => bail!("Expected links on or links off"),
    }
}

unsafe fn raw_bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

// The native caller owns its bytes only until these callbacks return.
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalSend(ptr: *const u8, len: usize) {
    super::send(unsafe { raw_bytes(ptr, len) });
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalRecord(kind: u32, ptr: *const u8, len: usize) {
    super::record(kind.to_be_bytes(), unsafe { raw_bytes(ptr, len) });
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalMedia(
    ptr: *const u8,
    len: usize,
    time_us: u64,
    geometry: u64,
    audio: bool,
) {
    super::media(unsafe { raw_bytes(ptr, len) }, time_us, geometry, audio);
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalClipboard(ptr: *const u8, len: usize, change: u32, drag: bool) {
    super::clipboard(unsafe { raw_bytes(ptr, len) }, change, drag);
}
#[unsafe(no_mangle)]
extern "C" fn omaportalReconnect() {
    super::reconnect();
}
#[unsafe(no_mangle)]
extern "C" fn omaportalRelease() {
    super::release();
}
#[unsafe(no_mangle)]
extern "C" fn omaportalRead(screen: u32, allowed: bool) {
    super::read(screen, allowed);
}
#[unsafe(no_mangle)]
extern "C" fn omaportalGeometryChanged() {
    super::output::geometry_changed();
}
#[unsafe(no_mangle)]
extern "C" fn omaportalGeometry() -> u64 {
    super::output::geometry()
}
// Called synchronously on the query worker, never from a late capture callback.
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalQueryReply(out: *mut Vec<u8>, bytes: *const u8, len: usize) {
    let reply = if len > service::MAX_REPLY {
        b"ERROR omaportal response too large\n"
    } else {
        unsafe { raw_bytes(bytes, len) }
    };
    unsafe { (*out).extend_from_slice(reply) };
}
