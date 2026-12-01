//! Several monitors: independent tiling, hot-plug migration, output config.
mod common;

use std::time::{Duration, Instant};

use common::Session;
use serde_json::{Value, json};

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("timed out waiting for {what}");
}

fn add_output(s: &Session, name: &str, w: i32, h: i32) {
    let r = s.ipc(json!({"cmd": "test_output", "op": "add", "name": name, "w": w, "h": h}));
    assert_eq!(r, json!("ok"), "{r}");
}

fn remove_output(s: &Session, name: &str) {
    let r = s.ipc(json!({"cmd": "test_output", "op": "remove", "name": name}));
    assert_eq!(r, json!("ok"), "{r}");
}

fn rect_of(s: &Session, app: &str) -> Option<(i64, i64, i64, i64)> {
    s.windows()
        .into_iter()
        .find(|w| w["app_id"] == app)
        .map(|w: Value| {
            (
                w["x"].as_i64().unwrap(),
                w["y"].as_i64().unwrap(),
                w["w"].as_i64().unwrap(),
                w["h"].as_i64().unwrap(),
            )
        })
}

/// Output 2 to the right of the 1280x720 headless output, window `a` on
/// output 1 and `b` on output 2.
fn two_screens(s: &mut Session) {
    add_output(s, "HEADLESS-2", 1280, 720);
    s.client(&["--app-id", "a"]);
    until("a tiled on output 1", || {
        rect_of(s, "a") == Some((0, 0, 1280, 720))
    });
    s.click((1900, 300)); // focus output 2
    until("output 2 focused", || s.tree()["output"] == "HEADLESS-2");
    s.client(&["--app-id", "b"]);
    until("b tiled on output 2", || {
        rect_of(s, "b") == Some((1280, 0, 1280, 720))
    });
}

#[test]
fn two_outputs_tile_independently() {
    let mut s = Session::start();
    two_screens(&mut s);
    assert_eq!(
        rect_of(&s, "a"),
        Some((0, 0, 1280, 720)),
        "a keeps the whole first output"
    );
    let outputs = s.tree()["outputs"].as_array().cloned().unwrap();
    assert_eq!(outputs.len(), 2, "{outputs:?}");
}

#[test]
fn unplug_migrates_and_replug_returns() {
    let mut s = Session::start();
    two_screens(&mut s);
    remove_output(&s, "HEADLESS-2");
    until("b moved beside a", || {
        rect_of(&s, "b").is_some_and(|r| r.0 < 1280) && rect_of(&s, "a").is_some_and(|r| r.2 < 1280)
    });
    add_output(&s, "HEADLESS-2", 1280, 720);
    until("b back on output 2", || {
        rect_of(&s, "b") == Some((1280, 0, 1280, 720))
    });
    until("a whole again", || rect_of(&s, "a") == Some((0, 0, 1280, 720)));
}

#[test]
fn unplug_last_output_and_back() {
    let mut s = Session::start();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    remove_output(&s, "HEADLESS-1");
    std::thread::sleep(Duration::from_millis(200));
    assert!(s.is_alive(), "compositor survives losing every output");
    add_output(&s, "HEADLESS-1", 1280, 720);
    until("a back", || rect_of(&s, "a") == Some((0, 0, 1280, 720)));
}

#[test]
fn layer_on_removed_output_is_closed() {
    let mut s = Session::start();
    add_output(&s, "HEADLESS-2", 1280, 720);
    s.click((1900, 300));
    until("output 2 focused", || s.tree()["output"] == "HEADLESS-2");
    let bar = s.client(&[
        "--layer",
        "--anchor",
        "top,left,right",
        "--size",
        "0,30",
        "--exclusive",
        "30",
    ]);
    until("bar configured", || {
        s.client_output(bar)
            .iter()
            .any(|v| v.get("layer_configure").is_some())
    });
    remove_output(&s, "HEADLESS-2");
    until("bar told to close", || {
        s.client_output(bar).iter().any(|v| v["closed"] == true)
    });
    assert!(s.is_alive());
}

#[test]
fn config_position_and_scale() {
    let mut s = Session::start();
    s.write_config("[[output]]\nname = \"HEADLESS-2\"\nposition = [2000, 0]\nscale = 2.0\n");
    assert_eq!(s.ipc(json!({"cmd": "reload"})), json!("ok"));
    add_output(&s, "HEADLESS-2", 1280, 720);
    s.click((2100, 100));
    until("output 2 focused", || s.tree()["output"] == "HEADLESS-2");
    s.client(&["--app-id", "b"]);
    until("b fills the scaled output", || {
        rect_of(&s, "b") == Some((2000, 0, 640, 360))
    });
}

#[test]
fn capture_after_output_removed_keeps_running() {
    let mut s = Session::start();
    add_output(&s, "HEADLESS-2", 1280, 720);
    let path = s.runtime_dir.path().join("g.png");
    remove_output(&s, "HEADLESS-2");
    if let Some(out) = s.tool("grim", &["-o", "HEADLESS-2", path.to_str().unwrap()], None) {
        assert!(!out.status.success(), "no such output any more");
    }
    assert!(s.is_alive());
    let ok = s.tool("grim", &[path.to_str().unwrap()], None);
    if let Some(out) = ok {
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
}
