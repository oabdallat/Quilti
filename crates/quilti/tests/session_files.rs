//! The files that make Quilti a login session.

use std::process::Command;

fn repo() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn install_dry_run_lists_files_and_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("prefix");
    let datadir = tmp.path().join("share");
    let out = Command::new("sh")
        .arg(repo().join("resources/install.sh"))
        .args(["--dry-run", "--prefix"])
        .arg(&prefix)
        .arg("--datadir")
        .arg(&datadir)
        .current_dir(repo())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for f in [
        "bin/quilti",
        "bin/quilti-session",
        "wayland-sessions/quilti.desktop",
        "quilti-portals.conf",
    ] {
        assert!(text.contains(f), "dry run mentions {f}: {text}");
    }
    assert!(
        !prefix.exists() && !datadir.exists(),
        "dry run must not create anything"
    );
}

#[test]
fn scripts_are_valid_sh() {
    for s in [
        "resources/install.sh",
        "resources/uninstall.sh",
        "resources/quilti-session",
    ] {
        let status = Command::new("sh").arg("-n").arg(repo().join(s)).status().unwrap();
        assert!(status.success(), "{s} has a syntax error");
    }
}

#[test]
fn desktop_entry_is_a_plain_session() {
    let entry = std::fs::read_to_string(repo().join("resources/quilti.desktop")).unwrap();
    for line in [
        "[Desktop Entry]",
        "Name=Quilti",
        "Type=Application",
        "DesktopNames=Quilti;KDE",
    ] {
        assert!(entry.lines().any(|l| l == line), "missing {line}");
    }
    assert!(
        entry.lines().any(|l| l.starts_with("Exec=/")),
        "Exec must be an absolute path"
    );
}

/// Runs `quilti-session` with a fake `quilti` next to it and a fake
/// `dbus-run-session` on PATH; returns what the fake quilti saw.
fn run_session_script(session_type: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::copy(
        repo().join("resources/quilti-session"),
        dir.join("quilti-session"),
    )
    .unwrap();
    std::fs::write(
        dir.join("quilti"),
        "#!/bin/sh\necho \"args=$* private=${QUILTI_PRIVATE_BUS:-0} wrapped=${WRAPPED:-0}\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("dbus-run-session"),
        "#!/bin/sh\n[ \"$1\" = -- ] && shift\nWRAPPED=1 exec \"$@\"\n",
    )
    .unwrap();
    for f in ["quilti", "dbus-run-session", "quilti-session"] {
        std::fs::set_permissions(dir.join(f), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    // A parallel test forking while we wrote the scripts can briefly hold them
    // open for writing (ETXTBSY); retry.
    let out = (0..50)
        .find_map(|_| {
            match Command::new(dir.join("quilti-session"))
                .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
                .env("XDG_SESSION_TYPE", session_type)
                .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus")
                .output()
            {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    None
                }
                r => Some(r.unwrap()),
            }
        })
        .expect("script stayed busy");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn tty_start_uses_a_private_bus() {
    // From a text console the user's systemd/D-Bus environment is shared with the
    // running KDE session: Quilti must not overwrite it.
    let out = run_session_script("tty");
    assert!(out.contains("private=1") && out.contains("wrapped=1"), "{out}");
    assert!(out.contains("args=--session"), "{out}");
}

#[test]
fn login_manager_start_uses_the_session_bus() {
    let out = run_session_script("wayland");
    assert!(out.contains("private=0") && out.contains("wrapped=0"), "{out}");
}
