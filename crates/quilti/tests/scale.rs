//! HiDPI: decorations drawn at the output's scale; clients told the scale.
mod common;

use std::time::{Duration, Instant};

use common::{Session, pixel};

const GREEN: [u8; 4] = [0, 255, 0, 255];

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

fn scaled_session() -> Session {
    let s = Session::start();
    s.write_config("[[output]]\nname = \"HEADLESS-1\"\nscale = 2.0\n");
    assert_eq!(
        s.ipc(serde_json::json!({"cmd": "reload"})),
        serde_json::json!("ok")
    );
    s
}

#[test]
fn title_bar_physical_height_at_scale_2() {
    let mut s = scaled_session();
    s.client(&["--app-id", "a", "--ssd", "--color", "00ff00"]);
    // 1280x720 pixels at scale 2 = 640x360 logical; the bar is 28 logical px.
    s.wait_for(Duration::from_secs(5), |w| {
        w.len() == 1 && w[0]["y"] == 28 && w[0]["w"] == 640
    });
    let path = s.runtime_dir.path().join("shot.png");
    until("client drawn below the bar", || {
        pixel(&s.screenshot(&path), 640, 62) == GREEN
    });
    let img = s.screenshot(&path);
    for (x, y) in [(640, 50), (1200, 20), (20, 50)] {
        let px = pixel(&img, x, y);
        assert_ne!(px, GREEN, "({x},{y}) is title bar, not client");
        assert_ne!(px, [28, 28, 33, 255], "({x},{y}) is title bar, not background");
    }
}

#[test]
fn buffer_scale_announced() {
    let mut s = scaled_session();
    let pid = s.client(&["--app-id", "a"]);
    until("client told scale 2", || {
        s.client_output(pid).iter().any(|v| v["scale"] == 2)
    });
}
