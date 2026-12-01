//! Mouse: title-bar drag and drop, gap resize, close button, popups. Needs `test-hooks`.
#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::Session;
use serde_json::Value;

const T: Duration = Duration::from_secs(5);

fn layout(s: &Session) -> String {
    s.tree()["layout"].as_str().unwrap_or_default().to_string()
}

/// Opens `n` clients with server-side title bars: 1 | [2 / 3].
fn open_ssd(s: &mut Session, n: usize) {
    for i in 0..n {
        s.client(&["--app-id", &format!("w{}", i + 1), "--ssd"]);
        s.wait_for(T, |w| w.len() == i + 1);
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn drag_title_to_swap() {
    let mut s = Session::start();
    open_ssd(&mut s, 2);
    assert_eq!(layout(&s), "Row[1,2]");
    s.drag((300, 14), (962, 360));
    assert_eq!(layout(&s), "Row[2,1]");
    assert_eq!(s.tree()["focused"], 1);
}

#[test]
fn drag_to_edge_splits() {
    let mut s = Session::start();
    open_ssd(&mut s, 3);
    assert_eq!(layout(&s), "Row[1,Col[2,3]]");
    s.drag((300, 14), (650, 600));
    assert_eq!(layout(&s), "Col[2,Row[1,3]]");
}

#[test]
fn drop_preview_shown_while_dragging() {
    let mut s = Session::start();
    open_ssd(&mut s, 2);
    s.input(serde_json::json!([
        {"pointer_move": {"x": 300, "y": 14}},
        {"button": {"button": 0x110, "pressed": true}},
        {"pointer_move": {"x": 962, "y": 360}},
    ]));
    assert_eq!(
        s.tree()["drop_preview"],
        serde_json::json!({"x": 644, "y": 0, "w": 636, "h": 720})
    );
    s.input(serde_json::json!([{"button": {"button": 0x110, "pressed": false}}]));
    assert_eq!(s.tree()["drop_preview"], Value::Null);
}

#[test]
fn drag_released_over_itself_changes_nothing() {
    let mut s = Session::start();
    open_ssd(&mut s, 2);
    s.drag((300, 14), (320, 300));
    assert_eq!(layout(&s), "Row[1,2]");
}

#[test]
fn drag_gap_resizes() {
    let mut s = Session::start();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    s.client(&["--app-id", "b"]);
    s.wait_settled(2);
    s.drag((640, 300), (404, 300));
    let w = s.wait_settled(2);
    let a = w.iter().find(|x| x["app_id"] == "a").unwrap();
    assert_eq!(a["w"], 400);
}

#[test]
fn close_button_closes() {
    let mut s = Session::start();
    open_ssd(&mut s, 1);
    s.click((1280 - 10, 14));
    s.wait_for(T, |w| w.is_empty());
}

#[test]
fn click_focuses_and_tab_click_switches() {
    let mut s = Session::start();
    open_ssd(&mut s, 2);
    s.click((300, 300));
    assert_eq!(s.tree()["focused"], 1);
    s.action("move_right"); // 1 joins nothing: swap
    s.action("toggle_stacking");
    s.client(&["--app-id", "w3"]);
    s.wait_for(T, |w| w.iter().any(|x| x["app_id"] == "w3"));
    std::thread::sleep(Duration::from_millis(100));
    // The stack holds [1, 3]; its tab bar spans the stack's tile width.
    let stack_tile_x = s.tree()["placements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == 1)
        .unwrap()["x"]
        .as_i64()
        .unwrap() as i32;
    s.click((stack_tile_x + 10, 14));
    assert_eq!(s.tree()["focused"], 1, "clicking the first tab shows it");
}

#[test]
fn popup_parent_closes() {
    let mut s = Session::start();
    let pid = s.client(&["--app-id", "menu", "--popup"]);
    s.wait_for(T, |w| w.len() == 1);
    let deadline = std::time::Instant::now() + T;
    while !s.client_output(pid).iter().any(|v| v["popup"] == "configured") {
        assert!(std::time::Instant::now() < deadline, "popup never configured");
        std::thread::sleep(Duration::from_millis(20));
    }
    s.kill_client(pid);
    s.wait_for(T, |w| w.is_empty());
    assert!(s.is_alive());
}

#[test]
fn drag_released_in_gap_restores() {
    let mut s = Session::start();
    open_ssd(&mut s, 3);
    s.drag((300, 14), (640, 300));
    assert_eq!(layout(&s), "Row[1,Col[2,3]]");
}

#[test]
fn click_on_fullscreen_window_over_a_gap_is_not_a_resize() {
    let mut s = Session::start();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    s.client(&["--app-id", "b"]);
    s.wait_settled(2);
    s.action("fullscreen");
    s.wait_settled(2);
    s.drag((640, 300), (404, 300));
    s.action("fullscreen");
    let w = s.wait_settled(2);
    let a = w.iter().find(|x| x["app_id"] == "a").unwrap();
    assert_eq!(a["w"], 636, "the hidden gap did not move");
}
