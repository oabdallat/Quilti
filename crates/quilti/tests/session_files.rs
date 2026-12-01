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
