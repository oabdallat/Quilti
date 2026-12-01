//! Things Quilti draws itself: active hint, title bars, tab bars.

mod common;

use std::time::Duration;

use common::{Session, pixel};

const T: Duration = Duration::from_secs(5);
const ACCENT: [u8; 4] = [0x4f, 0xc3, 0xf7, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn shot(s: &Session) -> (u32, u32, Vec<u8>) {
    std::thread::sleep(Duration::from_millis(150));
    s.screenshot(&s.runtime_dir.path().join("shot.png"))
}

#[test]
fn active_hint_drawn_on_focused_window_only() {
    let mut s = Session::start();
    s.client(&["--app-id", "a", "--color", "0000ff"]);
    s.wait_settled(1);
    s.client(&["--app-id", "b", "--color", "00ff00"]);
    s.wait_settled(2);
    let img = shot(&s);
    assert_eq!(
        pixel(&img, 645, 300),
        ACCENT,
        "focused b has the hint on its edge"
    );
    assert_eq!(pixel(&img, 900, 300), GREEN, "inside b is the client");
    assert_eq!(pixel(&img, 1, 300), BLUE, "unfocused a has no hint");
}

#[test]
fn ssd_title_bar_reserved_and_drawn() {
    let mut s = Session::start();
    s.client(&["--app-id", "a", "--ssd", "--color", "00ff00"]);
    let w = s.wait_for(T, |w| w.len() == 1 && w[0]["y"] == 28);
    assert_eq!(
        (w[0]["x"].as_i64(), w[0]["w"].as_i64(), w[0]["h"].as_i64()),
        (Some(0), Some(1280), Some(692))
    );
    let img = shot(&s);
    assert_eq!(pixel(&img, 640, 40), GREEN);
    let bar = pixel(&img, 640, 14);
    assert_ne!(bar, GREEN, "title bar above the client");
    assert_ne!(bar, [28, 28, 33, 255], "title bar is drawn, not background");
}

#[test]
fn tab_bar_drawn_for_stack() {
    let mut s = Session::start();
    s.client(&["--app-id", "a", "--color", "0000ff"]);
    s.wait_settled(1);
    s.client(&["--app-id", "b", "--color", "00ff00"]);
    s.wait_settled(2);
    s.action("toggle_stacking");
    s.wait_for(T, |w| w.iter().any(|x| x["app_id"] == "b" && x["y"] == 28));
    let img = shot(&s);
    assert_eq!(pixel(&img, 900, 300), GREEN);
    let bar = pixel(&img, 900, 14);
    assert_ne!(bar, GREEN);
    assert_ne!(bar, [28, 28, 33, 255], "tab bar is drawn");
}

#[test]
fn ssd_dialog_frame_wraps_its_content() {
    let mut s = Session::start();
    s.client(&["--app-id", "main"]);
    s.wait_settled(1);
    s.client(&["--app-id", "dlg", "--ssd", "--min", "300,200", "--max", "300,200"]);
    let w = s.wait_for(T, |w| {
        w.iter()
            .any(|x| x["app_id"] == "dlg" && x["w"] == 300 && x["h"] == 200)
    });
    let d = w.iter().find(|x| x["app_id"] == "dlg").unwrap();
    // Frame 300x228 (28 px title bar) centred on 1280x720: top at 246, content at 274.
    assert_eq!((d["x"].as_i64(), d["y"].as_i64()), (Some(490), Some(274)));
    let p = s.tree()["placements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["layer"] == "floating")
        .cloned()
        .unwrap();
    assert_eq!((p["y"].as_i64(), p["h"].as_i64()), (Some(246), Some(228)));
}
