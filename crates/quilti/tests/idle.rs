//! Nothing changes on screen → nothing is rendered (no busy loop at idle).
mod common;

use std::time::Duration;

use common::Session;

fn frames(s: &Session) -> u64 {
    s.tree()["frames"].as_u64().expect("frames counter")
}

#[test]
fn idle_compositor_does_not_render() {
    let mut s = Session::start();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    std::thread::sleep(Duration::from_millis(200));
    let before = frames(&s);
    std::thread::sleep(Duration::from_millis(400));
    let after = frames(&s);
    assert!(
        after - before <= 1,
        "rendered {} frames while idle",
        after - before
    );
}

#[test]
fn changes_still_render() {
    let mut s = Session::start();
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    std::thread::sleep(Duration::from_millis(200));
    let before = frames(&s);
    s.client(&["--app-id", "b"]);
    s.wait_settled(2);
    std::thread::sleep(Duration::from_millis(100));
    assert!(frames(&s) > before, "a new window was drawn");
}
