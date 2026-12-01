//! Integration-test harness: runs a headless Quilti in a private runtime dir and
//! talks to it over IPC.
#![allow(dead_code)]

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde_json::Value;

pub struct Session {
    pub child: Child,
    pub runtime_dir: tempfile::TempDir,
    pub socket: String,
    clients: Vec<Child>,
    /// stdout lines of each client, by pid.
    outputs: Vec<(u32, Arc<Mutex<Vec<String>>>)>,
}

pub fn quilti_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_quilti"))
}

/// The test client lives in another crate of the workspace; build it once.
pub fn testclient_bin() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let status = Command::new(env!("CARGO"))
                .args(["build", "-q", "-p", "quilti-testclient"])
                .status()
                .expect("running cargo build");
            assert!(status.success(), "building quilti-testclient failed");
            quilti_bin().with_file_name("quilti-testclient")
        })
        .clone()
}

impl Session {
    pub fn start() -> Session {
        Self::start_with(&["--socket", "quilti-test"])
    }

    pub fn start_with(args: &[&str]) -> Session {
        Self::start_inner(args, false)
    }

    /// A session that also runs XWayland (other tests skip it: it is slow).
    pub fn start_x11() -> Session {
        Self::start_inner(&["--socket", "quilti-test"], true)
    }

    fn start_inner(args: &[&str], x11: bool) -> Session {
        let runtime_dir = tempfile::tempdir().expect("tempdir");
        std::fs::set_permissions(
            runtime_dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let child = Command::new(quilti_bin())
            .args(["--backend", "headless"])
            .args(args)
            .env("XDG_RUNTIME_DIR", runtime_dir.path())
            // Never read the developer's real config.
            .env("XDG_CONFIG_HOME", runtime_dir.path().join("config"))
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .envs((!x11).then_some(("QUILTI_NO_XWAYLAND", "1")))
            .env("RUST_LOG", "info")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawning quilti");
        let mut session = Session {
            child,
            runtime_dir,
            socket: String::new(),
            clients: vec![],
            outputs: vec![],
        };
        session.socket = session.wait_for_socket();
        session
    }

    /// Waits until an IPC socket appears and returns the Wayland socket name.
    fn wait_for_socket(&mut self) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(entries) = std::fs::read_dir(self.runtime_dir.path()) {
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if let Some(s) = name.strip_prefix("quilti-").and_then(|s| s.strip_suffix(".sock")) {
                        return s.to_string();
                    }
                }
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("quilti exited early: {status}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("quilti did not create its IPC socket");
    }

    pub fn ipc_path(&self) -> PathBuf {
        self.runtime_dir
            .path()
            .join(format!("quilti-{}.sock", self.socket))
    }

    pub fn ipc(&self, req: Value) -> Value {
        let mut s = UnixStream::connect(self.ipc_path()).expect("ipc connect");
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(format!("{req}\n").as_bytes()).unwrap();
        let mut out = Vec::new();
        let mut b = [0u8; 1];
        while s.read(&mut b).unwrap() == 1 && b[0] != b'\n' {
            out.push(b[0]);
        }
        serde_json::from_slice(&out).expect("ipc reply is json")
    }

    pub fn windows(&self) -> Vec<Value> {
        self.ipc(serde_json::json!({"cmd": "get_windows"}))["windows"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// Polls `get_windows` until `pred` holds or `timeout` passes.
    pub fn wait_for(&self, timeout: Duration, pred: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let deadline = Instant::now() + timeout;
        loop {
            let w = self.windows();
            if pred(&w) {
                return w;
            }
            assert!(Instant::now() < deadline, "timed out; windows = {w:#?}");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    pub fn client(&mut self, args: &[&str]) -> u32 {
        self.client_env(args, &[])
    }

    /// The X display XWayland serves for this session (`None` if it never
    /// became ready, e.g. Xwayland is not installed).
    pub fn xdisplay(&self) -> Option<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(d) = self.tree()["xdisplay"].as_str() {
                return Some(d.to_string());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// An X11 test client (`--x11` mode) on this session's XWayland.
    pub fn x11_client(&mut self, args: &[&str]) -> u32 {
        let display = self.xdisplay().expect("XWayland ready");
        let mut all = vec!["--x11"];
        all.extend_from_slice(args);
        self.client_env(&all, &[("DISPLAY", &display)])
    }

    pub fn client_env(&mut self, args: &[&str], env: &[(&str, &str)]) -> u32 {
        let child = Command::new(testclient_bin())
            .args(args)
            .envs(env.iter().copied())
            .env("XDG_RUNTIME_DIR", self.runtime_dir.path())
            .env("WAYLAND_DISPLAY", &self.socket)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawning test client");
        let pid = child.id();
        let mut child = child;
        let lines = Arc::new(Mutex::new(Vec::new()));
        if let Some(stdout) = child.stdout.take() {
            let lines = lines.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
                    lines.lock().unwrap().push(line);
                }
            });
        }
        self.outputs.push((pid, lines));
        self.clients.push(child);
        pid
    }

    /// JSON lines the client printed so far.
    /// Runs an external Wayland tool against this session; `None` if it isn't installed.
    pub fn tool(&self, cmd: &str, args: &[&str], stdin: Option<&str>) -> Option<std::process::Output> {
        // Output goes through files: tools like wl-copy fork a child that keeps
        // stdout open, so a pipe would never reach EOF.
        let out_path = self.runtime_dir.path().join("tool.out");
        let err_path = self.runtime_dir.path().join("tool.err");
        let mut child = Command::new(cmd)
            .args(args)
            .env("XDG_RUNTIME_DIR", self.runtime_dir.path())
            .env("WAYLAND_DISPLAY", &self.socket)
            .stdin(Stdio::piped())
            .stdout(std::fs::File::create(&out_path).unwrap())
            .stderr(std::fs::File::create(&err_path).unwrap())
            .spawn()
            .ok()?;
        if let Some(text) = stdin {
            child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        }
        drop(child.stdin.take());
        let status = child.wait().expect("waiting for tool");
        Some(std::process::Output {
            status,
            stdout: std::fs::read(&out_path).unwrap_or_default(),
            stderr: std::fs::read(&err_path).unwrap_or_default(),
        })
    }

    /// Interfaces the compositor advertises.
    pub fn globals(&self) -> Vec<String> {
        let out = Command::new(testclient_bin())
            .arg("--list-globals")
            .env("XDG_RUNTIME_DIR", self.runtime_dir.path())
            .env("WAYLAND_DISPLAY", &self.socket)
            .output()
            .expect("listing globals");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|v| v["global"].as_str().map(String::from))
            .collect()
    }

    pub fn client_output(&self, pid: u32) -> Vec<Value> {
        self.outputs
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, l)| {
                l.lock()
                    .unwrap()
                    .iter()
                    .filter_map(|s| serde_json::from_str(s).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The client's configure events.
    pub fn configures(&self, pid: u32) -> Vec<Value> {
        self.client_output(pid)
            .into_iter()
            .filter_map(|v| v.get("configure").cloned())
            .collect()
    }

    pub fn action(&self, name: &str) {
        let reply = self.ipc(serde_json::json!({"cmd": "action", "action": name}));
        assert_eq!(reply, serde_json::json!("ok"), "action {name}");
    }

    /// Synthetic input (needs the `test-hooks` feature).
    pub fn input(&self, events: Value) {
        let reply = self.ipc(serde_json::json!({"cmd": "test_input", "events": events}));
        assert_eq!(reply, serde_json::json!("ok"), "test_input {events}");
    }

    /// Moves the pointer to `from`, presses the left button, moves to `to` in
    /// a few steps, releases.
    pub fn drag(&self, from: (i32, i32), to: (i32, i32)) {
        let mut events = vec![
            serde_json::json!({"pointer_move": {"x": from.0, "y": from.1}}),
            serde_json::json!({"button": {"button": 0x110, "pressed": true}}),
        ];
        for i in 1..=4 {
            let x = from.0 + (to.0 - from.0) * i / 4;
            let y = from.1 + (to.1 - from.1) * i / 4;
            events.push(serde_json::json!({"pointer_move": {"x": x, "y": y}}));
        }
        events.push(serde_json::json!({"button": {"button": 0x110, "pressed": false}}));
        self.input(Value::Array(events));
    }

    pub fn click(&self, at: (i32, i32)) {
        self.drag(at, at);
    }

    /// Presses and releases a key, e.g. `key("Left", &[])` or `key("x", &["super"])`.
    pub fn key(&self, keysym: &str, mods: &[&str]) {
        self.input(serde_json::json!([
            {"key": {"keysym": keysym, "pressed": true, "mods": mods}},
            {"key": {"keysym": keysym, "pressed": false, "mods": mods}},
        ]));
    }

    /// Writes `config.toml` where this session's Quilti reads it.
    pub fn write_config(&self, text: &str) {
        let dir = self.runtime_dir.path().join("config/quilti");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), text).unwrap();
    }

    pub fn tree(&self) -> Value {
        self.ipc(serde_json::json!({"cmd": "get_tree"}))["tree"].clone()
    }

    /// Waits until the layout settles: every client has drawn at its placement.
    pub fn wait_settled(&self, n: usize) -> Vec<Value> {
        self.wait_for(Duration::from_secs(5), |w| {
            w.len() == n && {
                let tree = self.tree();
                w.iter().all(|win| {
                    tree["placements"].as_array().into_iter().flatten().any(|p| {
                        p["id"] == win["id"]
                            && p["x"] == win["x"]
                            && p["y"] == win["y"]
                            && p["w"] == win["w"]
                            && p["h"] == win["h"]
                    })
                })
            }
        })
    }

    pub fn kill_client(&mut self, pid: u32) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id() == pid) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn screenshot(&self, path: &Path) -> (u32, u32, Vec<u8>) {
        let reply = self.ipc(serde_json::json!({"cmd": "screenshot", "path": path}));
        assert_eq!(reply, serde_json::json!("ok"));
        read_png(path)
    }
}

/// Decodes a PNG to (width, height, RGBA8); RGB images get opaque alpha.
pub fn read_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    if info.color_type == png::ColorType::Rgb {
        buf = buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect();
    }
    (info.width, info.height, buf)
}

pub fn pixel(img: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.0 + x) * 4) as usize;
    [img.2[i], img.2[i + 1], img.2[i + 2], img.2[i + 3]]
}

impl Drop for Session {
    fn drop(&mut self) {
        for c in &mut self.clients {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
