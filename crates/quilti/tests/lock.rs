//! ext-session-lock: screen lockers (swaylock, hyprlock, …).
mod common;

use std::time::{Duration, Instant};

use common::{Session, pixel};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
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

fn center(s: &Session) -> [u8; 4] {
    pixel(&s.screenshot(&s.runtime_dir.path().join("shot.png")), 640, 360)
}

/// A red window, then a blue locker; returns the locker's pid.
fn locked_session(s: &mut Session, locker_args: &[&str]) -> u32 {
    s.client(&["--app-id", "a"]);
    s.wait_settled(1);
    until("window drawn", || center(s) == RED);
    let mut args = vec!["--lock"];
    args.extend_from_slice(locker_args);
    let pid = s.client(&args);
    until("locked", || s.tree()["locked"] == true);
    pid
}

#[test]
fn lock_hides_windows() {
    let mut s = Session::start();
    locked_session(&mut s, &[]);
    until("lock surface drawn", || center(&s) == BLUE);
}

#[test]
fn input_goes_to_lock_surface() {
    let mut s = Session::start();
    locked_session(&mut s, &[]);
    until("lock surface has the keyboard", || {
        s.tree()["keyboard_focus"] == "lock"
    });
    s.click((640, 360));
    assert_eq!(s.tree()["keyboard_focus"], "lock");
}

#[test]
fn bindings_disabled_while_locked() {
    let mut s = Session::start();
    locked_session(&mut s, &[]);
    s.key("q", &["super"]); // close window
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        s.windows().len(),
        1,
        "Super+Q must not close windows behind the lock"
    );
}

#[test]
fn unlock_restores() {
    let mut s = Session::start();
    locked_session(&mut s, &["--unlock-after-ms", "800"]);
    until("unlocked", || s.tree()["locked"] == false);
    until("window visible again", || center(&s) == RED);
    until("window has the keyboard", || {
        s.tree()["keyboard_focus"]
            .as_str()
            .is_some_and(|f| f.starts_with("window:"))
    });
}

#[test]
fn locker_crash_stays_locked() {
    let mut s = Session::start();
    let locker = locked_session(&mut s, &[]);
    until("lock surface drawn", || center(&s) == BLUE);
    s.kill_client(locker);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(s.tree()["locked"], true);
    let px = center(&s);
    assert_ne!(px, RED, "nothing behind the lock may show");
    assert_eq!(px, [128, 0, 0, 255], "a dead locker leaves a dark red screen");
}

#[test]
fn new_locker_after_crash() {
    let mut s = Session::start();
    let locker = locked_session(&mut s, &[]);
    s.kill_client(locker);
    until("dark red", || center(&s) == [128, 0, 0, 255]);
    s.client(&["--lock", "--color", "00ff00"]);
    until("new locker drawn", || center(&s) == GREEN);
}
