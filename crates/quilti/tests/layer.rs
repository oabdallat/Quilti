//! wlr-layer-shell: bars, launchers and wallpapers.
mod common;

use std::time::{Duration, Instant};

use common::{Session, pixel};
use serde_json::Value;

const BAR: &[&str] = &[
    "--layer",
    "--anchor",
    "top,left,right",
    "--size",
    "0,30",
    "--exclusive",
    "30",
];

fn rect(w: &Value) -> (i64, i64, i64, i64) {
    (
        w["x"].as_i64().unwrap(),
        w["y"].as_i64().unwrap(),
        w["w"].as_i64().unwrap(),
        w["h"].as_i64().unwrap(),
    )
}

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

fn layer_configures(s: &Session, pid: u32) -> Vec<Value> {
    s.client_output(pid)
        .into_iter()
        .filter_map(|v| v.get("layer_configure").cloned())
        .collect()
}

#[test]
fn layer_gets_configured() {
    let mut s = Session::start();
    let bar = s.client(BAR);
    until("bar configure", || !layer_configures(&s, bar).is_empty());
    let c = &layer_configures(&s, bar)[0];
    assert_eq!((c["w"].as_i64(), c["h"].as_i64()), (Some(1280), Some(30)));
}

#[test]
fn exclusive_zone_shrinks_tiles() {
    let mut s = Session::start();
    let bar = s.client(BAR);
    until("bar configure", || !layer_configures(&s, bar).is_empty());
    s.client(&["--app-id", "a"]);
    let w = s.wait_settled(1);
    assert_eq!(rect(&w[0]), (0, 30, 1280, 690));
}

#[test]
fn bar_closes_restores_area() {
    let mut s = Session::start();
    let mut args = BAR.to_vec();
    args.extend(["--exit-after-ms", "1500"]);
    s.client(&args);
    s.client(&["--app-id", "a"]);
    until("tile below the bar", || {
        let w = s.windows();
        w.len() == 1 && rect(&w[0]) == (0, 30, 1280, 690)
    });
    until("tile back to full height", || {
        let w = s.windows();
        w.len() == 1 && rect(&w[0]) == (0, 0, 1280, 720)
    });
}

#[test]
fn exclusive_keyboard_takes_focus_then_returns() {
    let mut s = Session::start();
    s.client(&["--app-id", "a"]);
    let w = s.wait_settled(1);
    let id = w[0]["id"].as_u64().unwrap();
    s.client(&[
        "--layer",
        "overlay",
        "--anchor",
        "top",
        "--size",
        "200,100",
        "--keyboard",
        "exclusive",
        "--namespace",
        "launcher",
        "--exit-after-ms",
        "1000",
    ]);
    until("launcher has keyboard focus", || {
        s.tree()["keyboard_focus"] == "layer:launcher"
    });
    until("focus back on the window", || {
        s.tree()["keyboard_focus"] == format!("window:{id}")
    });
}

#[test]
fn fullscreen_hides_top_layer() {
    let mut s = Session::start();
    let mut args = BAR.to_vec();
    args.extend(["--color", "00ff00"]);
    let bar = s.client(&args);
    until("bar configure", || !layer_configures(&s, bar).is_empty());
    s.client(&["--app-id", "a", "--color", "0000ff"]);
    s.wait_settled(1);
    let path = s.runtime_dir.path().join("shot.png");
    until("bar drawn", || {
        pixel(&s.screenshot(&path), 10, 10) == [0, 255, 0, 255]
    });
    s.action("fullscreen");
    until("fullscreen window covers the bar", || {
        pixel(&s.screenshot(&path), 10, 10) == [0, 0, 255, 255]
    });
}
