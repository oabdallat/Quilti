//! Screen capture through ext-image-copy-capture (grim, xdg-desktop-portal-wlr).
mod common;

use common::{Session, pixel, read_png};

#[test]
fn grim_captures_output() {
    let mut s = Session::start();
    s.client(&["--app-id", "a", "--color", "00ff00"]);
    s.wait_settled(1);
    let path = s.runtime_dir.path().join("grim.png");
    let Some(out) = s.tool("grim", &[path.to_str().unwrap()], None) else {
        eprintln!("grim not installed; skipping");
        return;
    };
    assert!(
        out.status.success(),
        "grim failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let img = read_png(&path);
    assert_eq!((img.0, img.1), (1280, 720));
    assert_eq!(
        pixel(&img, 640, 360),
        [0, 255, 0, 255],
        "window colour in the capture"
    );
}

#[test]
fn capture_of_locked_session_shows_only_the_lock() {
    // A screen grabber must not see what the lock hides.
    let mut s = Session::start();
    s.client(&["--app-id", "a", "--color", "00ff00"]);
    s.wait_settled(1);
    s.client(&["--lock", "--color", "0000ff"]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while s.tree()["locked"] != true {
        assert!(std::time::Instant::now() < deadline, "never locked");
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let path = s.runtime_dir.path().join("grim.png");
    let Some(out) = s.tool("grim", &[path.to_str().unwrap()], None) else {
        return;
    };
    if out.status.success() {
        assert_ne!(pixel(&read_png(&path), 640, 360), [0, 255, 0, 255]);
    }
}
