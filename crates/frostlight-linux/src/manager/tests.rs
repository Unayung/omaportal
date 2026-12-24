use super::*;
use std::os::unix::fs::symlink;

#[test]
fn upgrade_owned_runtime_directory_only() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("frostlight");
    fs::create_dir(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))?;
    let link = root.path().join("link");
    symlink(&dir, &link)?;
    assert!(setup_dir(&link).is_err());
    assert_eq!(dir.metadata()?.mode() & 0o777, 0o755);
    setup_dir(&dir)?;
    assert_eq!(dir.metadata()?.mode() & 0o777, 0o700);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o777))?;
    assert!(setup_dir(&dir).is_err());
    Ok(())
}

#[test]
fn socket_checks_reject_links_and_plain_files() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("s");
    let link = root.path().join("alias");
    let _listener = UnixListener::bind(&path)?;
    client::socket_file(&path)?;
    symlink(&path, &link)?;
    assert!(client::socket_file(&link).is_err());
    fs::remove_file(&path)?;
    fs::write(&path, b"")?;
    assert!(client::socket_file(&path).is_err());
    Ok(())
}

#[test]
fn local_requests_are_bounded_and_may_be_fragmented() -> Result<()> {
    let (mut writer, reader) = UnixStream::pair()?;
    let mut pending = Pending::new(reader)?;
    writer.write_all(br#"{"op":"sum"#)?;
    assert!(pending.read()?.is_none());
    writer.write_all(b"mary\"}\n")?;
    assert_eq!(pending.read()?.unwrap().op, "summary");

    for bad in [
        vec![b' '; 1025],
        b"{\"op\":\"summary\",\"extra\":0}\n".to_vec(),
    ] {
        let (mut writer, reader) = UnixStream::pair()?;
        let mut pending = Pending::new(reader)?;
        writer.write_all(&bad)?;
        drop(writer);
        while let Ok(request) = pending.read() {
            assert!(request.is_none());
        }
    }
    Ok(())
}

#[test]
fn only_read_only_metadata_can_enter_the_cache() {
    for op in ["catalog", "targets", "status"] {
        assert!(client::metadata(op));
    }
    for op in [
        "ping",
        "test",
        "preview 1 2",
        "mirror",
        "ensure",
        "wire2",
        "catalog\nstatus",
    ] {
        assert!(!client::metadata(op));
    }
}

#[test]
fn direct_and_resident_ssh_have_explicit_ownership() {
    use crate::connection::transport;
    for master in [true, false] {
        let cmd = transport("studio", Some(Path::new("/private/socket")), master);
        let args = cmd
            .get_args()
            .map(|a| a.to_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(&args[..2], &["-S", "/private/socket"]);
        assert!(args.contains(&if master {
            "-oControlMaster=yes"
        } else {
            "-oControlMaster=no"
        }));
        for option in [
            "-oControlPersist=no",
            "-oForkAfterAuthentication=no",
            "-oStrictHostKeyChecking=yes",
            "-oBatchMode=yes",
            "-oForwardAgent=no",
            "-oClearAllForwardings=yes",
        ] {
            assert!(args.contains(&option));
        }
    }
}

#[test]
fn notifications_come_from_connected_macs_that_should() {
    use crate::settings::Notifications;
    let mut m = Machine {
        id: "0123456789abcdef".into(),
        host: "studio".into(),
        ..Machine::default()
    };
    let socket = Some(Path::new("/private/socket"));
    let ssh = |m: &Machine| {
        let source = notifications::source(m, socket).unwrap();
        let argv = source["command"].as_array().unwrap().clone();
        let last = argv.last().unwrap().as_str().unwrap().to_owned();
        assert_eq!(argv[..3], ["ssh", "-S", "/private/socket"]);
        (
            source["all"] == true,
            last.split(" --bridge ").last().unwrap().to_owned(),
        )
    };
    assert_eq!(ssh(&m), (false, "wire2 control notifications".into()));
    m.settings.view_only = true;
    m.settings.notifications = Notifications::All;
    assert_eq!(ssh(&m), (true, "wire2 view notifications".into()));
    let waiting = notifications::source(&m, None).unwrap();
    assert!(waiting["command"].is_null() && waiting["id"] == *m.id && waiting["host"] == "studio");
    m.settings.notifications = Notifications::Off;
    assert!(notifications::source(&m, socket).is_none());
}

#[test]
fn notification_helper_runs_while_it_is_needed() -> Result<()> {
    let root = tempfile::tempdir()?;
    let script = |name: &str, text: &str| -> Result<PathBuf> {
        let path = root.path().join(name);
        fs::write(&path, format!("#!/bin/sh\n{text}\n"))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        Ok(path)
    };
    let heard = root.path().join("heard");
    let program = script(
        "helper",
        &format!("echo start >> {0}; exec cat >> {0}", heard.display()),
    )?;
    let wait = |expected: &str| {
        for _ in 0..500 {
            if fs::read_to_string(&heard).is_ok_and(|text| text == expected) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{:?} instead of {expected}", fs::read_to_string(&heard));
    };
    let source = |command| serde_json::json!({ "command": command });
    let mut helper = notifications::Helper::default();
    helper.update(&program, vec![source(None)]);
    assert!(!heard.exists());
    for command in [Some("ssh one"), Some("ssh one"), None, Some("ssh two")] {
        helper.update(&program, vec![source(command)]);
    }
    let lines = r#"start
[{"command":"ssh one"}]
[{"command":null}]
[{"command":"ssh two"}]
"#;
    wait(lines);
    // Nobody wants any. Later, a new one has to hear everything again.
    helper.update(&program, vec![]);
    helper.update(&program, vec![source(Some("ssh two"))]);
    wait(&format!("{lines}start\n[{{\"command\":\"ssh two\"}}]\n"));

    // Something is missing here, so it ends right away.
    let count = root.path().join("count");
    let broken = script("broken", &format!("echo >> {}", count.display()))?;
    let mut helper = notifications::Helper::default();
    for _ in 0..20 {
        helper.update(&broken, vec![source(Some("ssh"))]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read_to_string(&count)?, "\n");
    let mut helper = notifications::Helper::default();
    helper.update(&root.path().join("missing"), vec![source(Some("ssh"))]);
    Ok(())
}
