//! Pop/COSMIC features: workspaces, stacks, keyboard modes. Needs `test-hooks`.
#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::Session;
use serde_json::Value;

const T: Duration = Duration::from_secs(5);

fn rect(w: &Value) -> (i64, i64, i64, i64) {
    (
        w["x"].as_i64().unwrap(),
        w["y"].as_i64().unwrap(),
        w["w"].as_i64().unwrap(),
        w["h"].as_i64().unwrap(),
    )
}

fn by_app<'a>(ws: &'a [Value], app: &str) -> &'a Value {
    ws.iter()
        .find(|w| w["app_id"] == app)
        .unwrap_or_else(|| panic!("no {app} in {ws:#?}"))
}

fn open(s: &mut Session, apps: &[&str]) {
    for (i, app) in apps.iter().enumerate() {
        s.client(&["--app-id", app]);
        s.wait_settled(i + 1);
    }
}

#[test]
fn workspaces_switch_and_move() {
    let mut s = Session::start();
    open(&mut s, &["a", "b"]);
    s.action("move_to_workspace_2");
    let w = s.wait_settled(1);
    assert_eq!(w[0]["app_id"], "a");
    assert_eq!(rect(&w[0]), (0, 0, 1280, 720));
    assert_eq!(s.tree()["workspace"], 1);
    s.action("workspace_2");
    let w = s.wait_settled(1);
    assert_eq!(w[0]["app_id"], "b");
    assert_eq!(w[0]["focused"], true);
    assert_eq!(s.tree()["workspace"], 2);
    s.action("last_workspace");
    let w = s.wait_settled(1);
    assert_eq!(w[0]["app_id"], "a");
}

#[test]
fn super_s_stack_and_tabs() {
    let mut s = Session::start();
    open(&mut s, &["a", "b"]);
    s.action("toggle_stacking");
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "b")), (644, 28, 636, 692));
    s.client(&["--app-id", "c"]);
    s.wait_for(T, |w| w.iter().any(|x| x["app_id"] == "c"));
    let w = s.wait_settled(2);
    assert!(
        w.iter().all(|x| x["app_id"] != "b"),
        "inactive tab is not shown: {w:#?}"
    );
    assert_eq!(rect(by_app(&w, "c")), (644, 28, 636, 692));
    assert_eq!(s.tree()["layout"], "Row[1,S[2,3]]");
    s.action("focus_left");
    let w = s.wait_settled(2);
    assert_eq!(
        by_app(&w, "b")["focused"],
        true,
        "Left switches to the previous tab"
    );
}

#[test]
fn resize_mode_keys() {
    let mut s = Session::start();
    open(&mut s, &["a", "b"]);
    s.action("resize_mode");
    s.key("Left", &[]);
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "b")), (612, 0, 668, 720));
    s.key("Escape", &[]);
    s.key("Left", &[]);
    std::thread::sleep(Duration::from_millis(200));
    let w = s.wait_settled(2);
    assert_eq!(
        rect(by_app(&w, "b")),
        (612, 0, 668, 720),
        "outside the mode, keys go to the client"
    );
}

#[test]
fn swap_mode_swaps() {
    let mut s = Session::start();
    open(&mut s, &["a", "b"]);
    s.action("swap_mode");
    s.key("Left", &[]);
    s.key("Return", &[]);
    let w = s.wait_for(T, |w| {
        w.len() == 2 && w.iter().any(|x| x["app_id"] == "b" && x["x"] == 0)
    });
    assert_eq!(rect(by_app(&w, "a")), (644, 0, 636, 720));
}

#[test]
fn workspace_keys_go_through_bindings() {
    let mut s = Session::start();
    open(&mut s, &["a"]);
    s.key("2", &["super"]);
    s.wait_for(T, |w| w.is_empty());
    assert_eq!(s.tree()["workspace"], 2);
}
