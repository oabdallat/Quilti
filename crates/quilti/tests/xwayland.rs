//! X11 apps through XWayland (skipped when Xwayland is not installed).
mod common;

use std::time::{Duration, Instant};

use common::Session;
use serde_json::Value;

fn have_xwayland() -> bool {
    let found = std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("Xwayland").exists()));
    if !found {
        eprintln!("Xwayland not installed; skipping");
    }
    found
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("timed out waiting for {what}");
}

fn rect(w: &Value) -> (i64, i64, i64, i64) {
    (
        w["x"].as_i64().unwrap(),
        w["y"].as_i64().unwrap(),
        w["w"].as_i64().unwrap(),
        w["h"].as_i64().unwrap(),
    )
}

fn by_app(s: &Session, app: &str) -> Option<Value> {
    s.windows().into_iter().find(|w| w["app_id"] == app)
}

#[test]
fn x11_window_tiles_beside_wayland() {
    if !have_xwayland() {
        return;
    }
    let mut s = Session::start_x11();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    let x = s.x11_client(&["--app-id", "xapp"]);
    until("x11 window tiled on the right", || {
        by_app(&s, "xapp").is_some_and(|w| w["x"] == 644 && w["w"] == 636)
    });
    until("a redrawn at half width", || {
        by_app(&s, "a").is_some_and(|w| rect(&w) == (0, 0, 636, 720))
    });
    let id = by_app(&s, "xapp").unwrap()["id"].as_u64().unwrap();
    until("x11 window has the keyboard", || {
        s.tree()["keyboard_focus"] == format!("window:{id}")
    });
    until("x11 client got its tile size", || {
        s.configures(x).iter().any(|c| c["w"] == 636)
    });
}

#[test]
fn x11_dialog_floats() {
    if !have_xwayland() {
        return;
    }
    let mut s = Session::start_x11();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    s.x11_client(&["--app-id", "xdlg", "--dialog"]);
    until("dialog listed", || by_app(&s, "xdlg").is_some());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        rect(&by_app(&s, "a").unwrap()),
        (0, 0, 1280, 720),
        "dialog did not take a tile"
    );
}

#[test]
fn x11_close_during_drag() {
    if !have_xwayland() {
        return;
    }
    let mut s = Session::start_x11();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    let x = s.x11_client(&["--app-id", "xapp"]);
    until("x11 window tiled", || {
        by_app(&s, "xapp").is_some_and(|w| w["x"] == 644)
    });
    // Grab its title bar, start dragging, then the app dies mid-drag.
    s.input(serde_json::json!([
        {"pointer_move": {"x": 900, "y": 14}},
        {"button": {"button": 0x110, "pressed": true}},
        {"pointer_move": {"x": 300, "y": 300}},
    ]));
    s.kill_client(x);
    until("x11 window gone", || by_app(&s, "xapp").is_none());
    s.input(serde_json::json!([{"button": {"button": 0x110, "pressed": false}}]));
    assert!(s.is_alive());
    assert_eq!(s.tree()["drop_preview"], Value::Null);
    until("a whole again", || {
        by_app(&s, "a").is_some_and(|w| rect(&w) == (0, 0, 1280, 720))
    });
}

#[test]
fn display_exported_to_children() {
    if !have_xwayland() {
        return;
    }
    let s = Session::start_x11();
    let display = s.xdisplay().expect("XWayland ready");
    let out = s.runtime_dir.path().join("display.txt");
    s.action(&format!("spawn sh -c 'echo $DISPLAY > {}'", out.display()));
    until("child wrote DISPLAY", || {
        std::fs::read_to_string(&out).is_ok_and(|t| !t.trim().is_empty())
    });
    assert_eq!(std::fs::read_to_string(&out).unwrap().trim(), display);
}

#[test]
fn x11_client_move_starts_a_drag() {
    if !have_xwayland() {
        return;
    }
    let mut s = Session::start_x11();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    let x = s.x11_client(&["--app-id", "xapp", "--move-on-press"]);
    until("x11 window tiled", || {
        by_app(&s, "xapp").is_some_and(|w| w["x"] == 644)
    });
    s.input(serde_json::json!([
        {"pointer_move": {"x": 900, "y": 300}},
        {"button": {"button": 0x110, "pressed": true}},
    ]));
    until("client asked to move", || {
        s.client_output(x).iter().any(|v| v["move_requested"] == true)
    });
    s.input(serde_json::json!([{"pointer_move": {"x": 300, "y": 300}}]));
    until("drag preview shown", || s.tree()["drop_preview"] != Value::Null);
    s.input(serde_json::json!([{"button": {"button": 0x110, "pressed": false}}]));
    until("drag finished", || s.tree()["drop_preview"] == Value::Null);
}

#[test]
fn x11_menu_keeps_input_after_relayout() {
    if !have_xwayland() {
        return;
    }
    let mut s = Session::start_x11();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    let x = s.x11_client(&["--app-id", "xapp", "--or-menu"]);
    until("x11 window tiled", || by_app(&s, "xapp").is_some());
    std::thread::sleep(Duration::from_millis(300));
    s.client(&["--app-id", "c"]); // re-layout
    until("c tiled", || by_app(&s, "c").is_some());
    std::thread::sleep(Duration::from_millis(300));
    s.click((150, 150));
    until("menu got the click", || {
        s.client_output(x).iter().any(|v| v["or_click"] == true)
    });
}

#[test]
fn xwayland_crash_removes_its_windows() {
    if !have_xwayland() {
        return;
    }
    let mut s = Session::start_x11();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    let display = s.xdisplay().unwrap();
    s.x11_client(&["--app-id", "xapp"]);
    until("x11 window tiled", || {
        by_app(&s, "xapp").is_some_and(|w| w["x"] == 644)
    });
    // Find this session's Xwayland in /proc (no pkill in minimal containers).
    let pid = std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .find_map(|e| {
            let cmd = std::fs::read(e.path().join("cmdline")).ok()?;
            let args: Vec<String> = cmd
                .split(|b| *b == 0)
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
            let is_ours =
                args.first().is_some_and(|a| a.ends_with("Xwayland")) && args.iter().any(|a| *a == display);
            is_ours.then(|| e.file_name().to_string_lossy().into_owned())
        })
        .expect("found the Xwayland process");
    let killed = std::process::Command::new("sh")
        .args(["-c", &format!("kill -9 {pid}")])
        .status()
        .unwrap();
    assert!(killed.success());
    until("ghost tile gone", || s.tree()["layout"] == "1");
    assert!(s.is_alive());
    until("a whole again", || {
        by_app(&s, "a").is_some_and(|w| rect(&w) == (0, 0, 1280, 720))
    });
}
