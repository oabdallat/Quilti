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
