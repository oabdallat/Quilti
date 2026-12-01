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

fn open(s: &mut Session, apps: &[&str]) -> Vec<u32> {
    let mut pids = vec![];
    for (i, app) in apps.iter().enumerate() {
        pids.push(s.client(&["--app-id", app]));
        s.wait_settled(i + 1);
    }
    pids
}

#[test]
fn two_clients_side_by_side() {
    let mut s = Session::start();
    open(&mut s, &["a", "b"]);
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "a")), (0, 0, 636, 720));
    assert_eq!(rect(by_app(&w, "b")), (644, 0, 636, 720));
    assert_eq!(by_app(&w, "b")["focused"], true);
}

#[test]
fn three_clients_pop_split() {
    let mut s = Session::start();
    open(&mut s, &["a", "b", "c"]);
    let w = s.wait_settled(3);
    assert_eq!(rect(by_app(&w, "a")), (0, 0, 636, 720));
    assert_eq!(rect(by_app(&w, "b")), (644, 0, 636, 356));
    assert_eq!(rect(by_app(&w, "c")), (644, 364, 636, 356));
    assert_eq!(s.tree()["layout"], "Row[1,Col[2,3]]");
}

#[test]
fn close_action_collapses() {
    let mut s = Session::start();
    let pids = open(&mut s, &["a", "b"]);
    s.action("close");
    s.wait_for(T, |w| w.len() == 1);
    assert!(s.client_output(pids[1]).iter().any(|v| v["close"] == true));
    let w = s.wait_settled(1);
    assert_eq!(rect(&w[0]), (0, 0, 1280, 720));
}

#[test]
fn focus_and_move_actions() {
    let mut s = Session::start();
    open(&mut s, &["a", "b"]);
    s.action("focus_left");
    let w = s.wait_for(T, |w| {
        w.iter().any(|x| x["app_id"] == "a" && x["focused"] == true)
    });
    assert_eq!(by_app(&w, "b")["focused"], false);
    s.action("move_right");
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "a")), (644, 0, 636, 720));
    assert_eq!(rect(by_app(&w, "b")), (0, 0, 636, 720));
}

#[test]
fn orientation_float_and_tiling_actions() {
    let mut s = Session::start();
    open(&mut s, &["a", "b"]);
    s.action("toggle_orientation");
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "b")), (0, 364, 1280, 356));
    s.action("toggle_floating");
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "a")), (0, 0, 1280, 720));
    assert_eq!(rect(by_app(&w, "b")), (256, 144, 768, 432));
    s.action("toggle_tiling");
    assert_eq!(s.tree()["tiling"], false);
    s.action("toggle_tiling");
    assert_eq!(s.tree()["tiling"], true);
}

#[test]
fn dialog_floats() {
    let mut s = Session::start();
    open(&mut s, &["main"]);
    let pid = s.client(&["--app-id", "dialog", "--min", "300,200", "--max", "300,200"]);
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "dialog")), (490, 260, 300, 200));
    assert_eq!(rect(by_app(&w, "main")), (0, 0, 1280, 720));
    let layers: Vec<Value> = s.tree()["placements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["layer"].clone())
        .collect();
    assert_eq!(layers, vec!["tiled", "floating"]);
    assert!(s.configures(pid).iter().all(|c| c["tiled"] == false));
}

#[test]
fn maximize_and_fullscreen() {
    let mut s = Session::start();
    let pids = open(&mut s, &["a", "b"]);
    s.action("maximize");
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "b")), (0, 0, 1280, 720));
    assert_eq!(s.configures(pids[1]).last().unwrap()["maximized"], true);
    s.action("maximize");
    s.wait_settled(2);
    s.action("fullscreen");
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "b")), (0, 0, 1280, 720));
    assert_eq!(s.configures(pids[1]).last().unwrap()["fullscreen"], true);
    s.action("fullscreen");
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "b")), (644, 0, 636, 720));
}

#[test]
fn tiled_clients_are_told_they_are_tiled() {
    let mut s = Session::start();
    let pids = open(&mut s, &["a"]);
    let last = s.configures(pids[0]).last().cloned().unwrap();
    assert_eq!(
        (last["tiled"].clone(), last["activated"].clone()),
        (Value::Bool(true), Value::Bool(true))
    );
}

#[test]
fn min_size_larger_than_tile_is_stable() {
    let mut s = Session::start();
    let a = s.client(&["--app-id", "a", "--min", "900,100"]);
    s.wait_for(T, |w| w.len() == 1);
    let b = s.client(&["--app-id", "b", "--min", "900,100"]);
    s.wait_for(T, |w| w.len() == 2);
    std::thread::sleep(Duration::from_secs(1));
    assert!(s.configures(a).len() <= 4, "a: {:?}", s.configures(a));
    assert!(s.configures(b).len() <= 4, "b: {:?}", s.configures(b));
    assert!(s.is_alive());
}

#[test]
fn fullscreen_requested_before_first_commit() {
    let mut s = Session::start();
    open(&mut s, &["a"]);
    let pid = s.client(&["--app-id", "mpv", "--fullscreen"]);
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "mpv")), (0, 0, 1280, 720));
    let first = s.configures(pid).first().cloned().unwrap();
    assert_eq!(
        first["fullscreen"], true,
        "the very first configure is already fullscreen"
    );
    let layers: Vec<Value> = s.tree()["placements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["layer"].clone())
        .collect();
    assert!(layers.contains(&Value::from("fullscreen")));
}

#[test]
fn window_without_buffer_does_not_steal_focus_or_space() {
    let mut s = Session::start();
    open(&mut s, &["a"]);
    s.client(&["--app-id", "ghost", "--no-buffer"]);
    std::thread::sleep(Duration::from_millis(500));
    let w = s.wait_settled(1);
    assert_eq!(by_app(&w, "a")["focused"], true);
    assert_eq!(rect(by_app(&w, "a")), (0, 0, 1280, 720));
}

#[test]
fn reload_applies_gaps_and_reports_errors() {
    let mut s = Session::start();
    open(&mut s, &["a", "b"]);
    s.write_config("[general]\ngaps = [\n");
    let reply = s.ipc(serde_json::json!({"cmd": "reload"}));
    let msg = reply["error"]["message"].as_str().unwrap_or_default().to_string();
    assert!(msg.contains("line"), "reload error: {reply}");
    s.write_config("[general]\ngaps = [10, 20]\n");
    assert_eq!(
        s.ipc(serde_json::json!({"cmd": "reload"})),
        serde_json::json!("ok")
    );
    let w = s.wait_settled(2);
    assert_eq!(rect(by_app(&w, "a")), (10, 10, 620, 700));
    assert_eq!(rect(by_app(&w, "b")), (650, 10, 620, 700));
}
