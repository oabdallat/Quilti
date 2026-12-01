mod common;

use std::time::Duration;

use common::{Session, pixel};

const T: Duration = Duration::from_secs(5);

#[test]
fn client_maps_and_is_listed() {
    let mut s = Session::start();
    s.client(&["--app-id", "t1"]);
    let w = s.wait_for(T, |w| w.len() == 1);
    assert_eq!(w[0]["app_id"], "t1");
    assert_eq!((w[0]["w"].as_i64(), w[0]["h"].as_i64()), (Some(1280), Some(720)));
    assert_eq!(w[0]["focused"], true);
}

#[test]
fn client_pixels_render() {
    let mut s = Session::start();
    s.client(&["--app-id", "green", "--color", "00ff00"]);
    s.wait_for(T, |w| w.len() == 1);
    // Give the client one more frame to attach the configured-size buffer.
    std::thread::sleep(Duration::from_millis(200));
    let path = s.runtime_dir.path().join("shot.png");
    let img = s.screenshot(&path);
    assert_eq!((img.0, img.1), (1280, 720));
    assert_eq!(pixel(&img, 640, 360), [0, 255, 0, 255]);
}

#[test]
fn killed_client_is_removed() {
    let mut s = Session::start();
    let pid = s.client(&["--app-id", "doomed"]);
    s.wait_for(T, |w| w.len() == 1);
    s.kill_client(pid);
    s.wait_for(T, |w| w.is_empty());
    assert!(s.is_alive());
}

#[test]
fn no_buffer_no_window() {
    let mut s = Session::start();
    s.client(&["--app-id", "empty", "--no-buffer"]);
    std::thread::sleep(Duration::from_millis(500));
    assert!(s.windows().is_empty());
    assert!(s.is_alive());
}

#[test]
fn half_ipc_request_does_not_hurt() {
    use std::io::Write;
    let mut s = Session::start();
    {
        let mut c = std::os::unix::net::UnixStream::connect(s.ipc_path()).unwrap();
        c.write_all(b"{\"cmd\":\"get_wi").unwrap();
    } // hang up mid-request
    assert!(s.windows().is_empty());
    assert!(s.is_alive());
}

#[test]
fn auto_socket_skips_taken_name() {
    // Two compositors sharing a runtime dir without --socket must pick different names.
    let a = Session::start_with(&[]);
    let b = std::process::Command::new(common::quilti_bin())
        .args(["--backend", "headless"])
        .env("XDG_RUNTIME_DIR", a.runtime_dir.path())
        .env_remove("WAYLAND_DISPLAY")
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut b = scopeguard(b);
    let deadline = std::time::Instant::now() + T;
    let names = loop {
        let socks: Vec<String> = std::fs::read_dir(a.runtime_dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("quilti-") && n.ends_with(".sock"))
            .collect();
        if socks.len() == 2 || std::time::Instant::now() > deadline {
            break socks;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(names.len(), 2, "{names:?}");
    assert_ne!(names[0], names[1]);
    let _ = b.0.kill();
}

struct Guard(std::process::Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn scopeguard(c: std::process::Child) -> Guard {
    Guard(c)
}

#[test]
fn hidden_window_can_come_back() {
    // Apps that hide to the tray unmap with a null buffer and later remap.
    let mut s = Session::start();
    s.client(&[
        "--app-id",
        "tray",
        "--hide-after-ms",
        "400",
        "--show-after-ms",
        "1000",
    ]);
    s.wait_for(T, |w| w.len() == 1);
    s.wait_for(T, |w| w.is_empty());
    let w = s.wait_for(T, |w| w.len() == 1);
    assert_eq!(w[0]["app_id"], "tray");
    assert_eq!((w[0]["w"].as_i64(), w[0]["h"].as_i64()), (Some(1280), Some(720)));
}

#[test]
fn stuck_ipc_readers_do_not_freeze_compositor() {
    use std::io::Write;
    let mut s = Session::start();
    let long_title = "x".repeat(4000);
    for _ in 0..3 {
        s.client(&["--title", &long_title]);
    }
    s.wait_for(T, |w| w.len() == 3);
    // Five connections that ask for big replies and never read them.
    let mut stuck = Vec::new();
    for _ in 0..5 {
        let mut c = std::os::unix::net::UnixStream::connect(s.ipc_path()).unwrap();
        c.set_nonblocking(true).unwrap();
        let req = "{\"cmd\":\"get_windows\"}\n".repeat(400);
        let _ = c.write_all(req.as_bytes());
        stuck.push(c);
    }
    std::thread::sleep(Duration::from_millis(200));
    let start = std::time::Instant::now();
    assert_eq!(s.windows().len(), 3);
    assert!(
        start.elapsed() < Duration::from_millis(400),
        "ipc took {:?}",
        start.elapsed()
    );
    assert!(s.is_alive());
}

#[test]
fn fatal_startup_error_is_logged() {
    // A session logs to the journal, so a failure to start must go through
    // tracing, not only main's Result.
    let tmp = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(common::quilti_bin())
        .args(["--backend", "headless", "--socket", "no/such/dir"])
        .env("XDG_RUNTIME_DIR", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path().join("config"))
        .env_remove("WAYLAND_DISPLAY")
        .env("RUST_LOG", "info")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("ERROR") && err.contains("Wayland socket"), "{err}");
}
