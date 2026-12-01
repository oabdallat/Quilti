//! JSON-lines IPC over a Unix socket.
//!
//! One request per line, one reply per line. The socket lives at
//! `$XDG_RUNTIME_DIR/quilti-$WAYLAND_DISPLAY.sock` with mode 0600, so only the
//! session's user can talk to it.

use std::{
    ffi::OsStr,
    io::{ErrorKind, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use smithay::reexports::calloop::{Interest, Mode, PostAction, generic::Generic};

use crate::state::Quilti;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    GetWindows,
    GetTree,
    Reload,
    Action {
        action: String,
    },
    /// Synthetic input for tests (only with the `test-hooks` feature).
    #[cfg(feature = "test-hooks")]
    TestInput {
        events: Vec<TestEvent>,
    },
    Screenshot {
        path: PathBuf,
    },
    /// Plug (`add`) or unplug (`remove`) a virtual monitor (headless, test hooks).
    #[cfg(feature = "test-hooks")]
    TestOutput {
        op: String,
        name: String,
        #[serde(default)]
        w: i32,
        #[serde(default)]
        h: i32,
    },
    Quit,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// 1-based visible workspace.
    pub workspace: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok,
    Windows(Vec<WindowInfo>),
    Tree(TreeInfo),
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WindowInfo {
    pub id: u64,
    pub app_id: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub focused: bool,
}

/// The layout as the workspace sees it (for tests and debugging).
#[derive(Debug, Clone, Serialize)]
pub struct TreeInfo {
    /// 1-based workspace number.
    pub workspace: usize,
    pub tiling: bool,
    pub focused: Option<u64>,
    /// Text form of the split tree, e.g. `Row[1,Col[2,3]]`.
    pub layout: String,
    /// Where a dragged tile would land, while dragging.
    pub drop_preview: Option<RectInfo>,
    pub placements: Vec<PlacementInfo>,
    /// `window:<id>`, `layer:<namespace>`, `lock` or null.
    pub keyboard_focus: Option<String>,
    /// Same format, for the surface under the pointer that has its focus.
    pub pointer_focus: Option<String>,
    /// A screen locker holds the session.
    pub locked: bool,
    /// The focused output.
    pub output: Option<String>,
    pub outputs: Vec<OutputInfo>,
    /// XWayland's X display (`:N`) once it is ready.
    pub xdisplay: Option<String>,
    /// Render passes so far (all outputs): lets tests see idle behaviour.
    pub frames: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RectInfo {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlacementInfo {
    pub id: u64,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub layer: &'static str,
}

#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestEvent {
    Key {
        keysym: String,
        pressed: bool,
        #[serde(default)]
        mods: Vec<String>,
    },
    PointerMove {
        x: f64,
        y: f64,
    },
    Button {
        button: u32,
        pressed: bool,
    },
}

pub fn parse_request(line: &str) -> Result<Request, String> {
    serde_json::from_str(line).map_err(|e| e.to_string())
}

pub fn socket_path(wayland_display: &OsStr) -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    runtime.join(format!("quilti-{}.sock", wayland_display.to_string_lossy()))
}

/// Starts listening; returns the socket path so the caller can remove it on exit.
pub fn init(state: &mut Quilti) -> anyhow::Result<PathBuf> {
    let path = socket_path(&state.socket_name);
    // A stale file from a crashed run would make bind() fail.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;

    state
        .loop_handle
        .insert_source(
            Generic::new(listener, Interest::READ, Mode::Level),
            |_, listener, state| {
                loop {
                    match listener.accept() {
                        Ok((stream, _)) => state.add_ipc_client(stream),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) => {
                            tracing::warn!(?e, "ipc accept failed");
                            break;
                        }
                    }
                }
                Ok(PostAction::Continue)
            },
        )
        .map_err(|e| anyhow::anyhow!("ipc source: {e}"))?;
    tracing::info!(path = %path.display(), "ipc listening");
    Ok(path)
}

impl Quilti {
    fn add_ipc_client(&mut self, stream: UnixStream) {
        if stream.set_nonblocking(true).is_err() {
            return;
        }
        let mut conn = Connection::default();
        // Edge-triggered for both directions: each wake-up drains reads and
        // writes until the socket would block, so nothing ever waits on a client.
        let res = self.loop_handle.insert_source(
            Generic::new(stream, Interest::BOTH, Mode::Edge),
            move |_, stream, state| {
                // SAFETY: we never drop or replace the stream through this reference.
                let stream = unsafe { stream.get_mut() };
                Ok(match conn.service(stream, |line| state.handle_ipc_line(line)) {
                    true => PostAction::Continue,
                    false => PostAction::Remove,
                })
            },
        );
        if let Err(e) = res {
            tracing::warn!(%e, "ipc client source");
        }
    }

    pub fn handle_ipc_line(&mut self, line: &str) -> Reply {
        match parse_request(line) {
            Ok(req) => {
                // Queries and screenshots change nothing on screen.
                let changes = !matches!(
                    req,
                    Request::GetWindows | Request::GetTree | Request::Screenshot { .. }
                );
                let reply = self.handle_request(req);
                if changes {
                    self.queue_redraw();
                }
                reply
            }
            Err(message) => Reply::Error { message },
        }
    }

    pub fn handle_request(&mut self, req: Request) -> Reply {
        match req {
            Request::GetWindows => Reply::Windows(self.window_infos()),
            Request::GetTree => Reply::Tree(self.tree_info()),
            Request::Reload => match self.reload_config() {
                Ok(_) => Reply::Ok,
                Err(message) => Reply::Error { message },
            },
            Request::Action { action } => match crate::input::Action::parse(&action) {
                Some(a) => {
                    self.do_action(a);
                    Reply::Ok
                }
                None => Reply::Error {
                    message: format!("unknown action {action:?}"),
                },
            },
            Request::Screenshot { path } => match self.screenshot(&path) {
                Ok(()) => Reply::Ok,
                Err(e) => Reply::Error {
                    message: format!("{e:#}"),
                },
            },
            #[cfg(feature = "test-hooks")]
            Request::TestOutput { op, name, w, h } => match op.as_str() {
                "add" if w > 0 && h > 0 => {
                    self.headless_add_output(&name, (w, h));
                    Reply::Ok
                }
                "remove" if self.headless_remove_output(&name) => Reply::Ok,
                _ => Reply::Error {
                    message: format!("test_output: bad request {op} {name}"),
                },
            },
            #[cfg(feature = "test-hooks")]
            Request::TestInput { events } => {
                for e in events {
                    match e {
                        TestEvent::Key {
                            keysym,
                            pressed,
                            mods,
                        } => {
                            use smithay::input::keyboard::xkb;
                            let sym = xkb::keysym_from_name(&keysym, xkb::KEYSYM_CASE_INSENSITIVE);
                            let mut m = crate::bindings::Mods::default();
                            for name in mods {
                                match name.to_ascii_lowercase().as_str() {
                                    "super" => m.logo = true,
                                    "shift" => m.shift = true,
                                    "ctrl" => m.ctrl = true,
                                    "alt" => m.alt = true,
                                    _ => {}
                                }
                            }
                            if let Some(cmd) = self.classify_key(m, sym, pressed) {
                                self.run_key(cmd);
                            }
                        }
                        TestEvent::PointerMove { x, y } => {
                            self.pointer_move_to((x, y).into(), smithay::backend::input::InputTime::now());
                        }
                        TestEvent::Button { button, pressed } => {
                            use smithay::backend::input::ButtonState;
                            let state = if pressed {
                                ButtonState::Pressed
                            } else {
                                ButtonState::Released
                            };
                            self.pointer_button(button, state, smithay::backend::input::InputTime::now());
                        }
                    }
                }
                Reply::Ok
            }
            Request::Quit => {
                self.loop_signal.stop();
                Reply::Ok
            }
        }
    }

    pub fn tree_info(&self) -> TreeInfo {
        use quilti_layout::Layer;
        let ws = self.ws_ref();
        let describe = |s: smithay::reexports::wayland_server::protocol::wl_surface::WlSurface| {
            if self.is_lock_surface(&s) {
                return Some("lock".to_string());
            }
            self.layer_namespace(&s)
                .map(|n| format!("layer:{n}"))
                .or_else(|| {
                    self.shell
                        .windows
                        .iter()
                        .find(|w| crate::shell::window_surface(w).as_ref() == Some(&s))
                        .and_then(Quilti::window_id)
                        .map(|id| format!("window:{}", id.0))
                })
        };
        let keyboard_focus = self
            .seat
            .get_keyboard()
            .and_then(|k| k.current_focus())
            .and_then(|f| f.surface())
            .and_then(describe);
        let pointer_focus = self
            .seat
            .get_pointer()
            .and_then(|p| p.current_focus())
            .and_then(|s| {
                let mut root = s;
                while let Some(parent) = smithay::wayland::compositor::get_parent(&root) {
                    root = parent;
                }
                describe(root)
            });
        TreeInfo {
            pointer_focus,
            xdisplay: self.xwayland.display.map(|n| format!(":{n}")),
            frames: self.frames,
            output: self.shell.screens.active_output().map(String::from),
            outputs: self
                .shell
                .screens
                .iter()
                .map(|(name, r, d)| OutputInfo {
                    name: name.to_string(),
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                    workspace: d.active() + 1,
                })
                .collect(),
            locked: self.is_locked(),
            keyboard_focus,
            workspace: self.shell.screens.active_desktop().active() + 1,
            tiling: ws.tiling(),
            focused: ws.focused().map(|id| id.0),
            layout: ws.describe(),
            drop_preview: self.drop_preview.map(|r| RectInfo {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
            }),
            placements: ws
                .placements()
                .into_iter()
                .map(|p| PlacementInfo {
                    id: p.id.0,
                    x: p.rect.x,
                    y: p.rect.y,
                    w: p.rect.w,
                    h: p.rect.h,
                    layer: match p.layer {
                        Layer::Tiled => "tiled",
                        Layer::Floating => "floating",
                        Layer::Maximized => "maximized",
                        Layer::Fullscreen => "fullscreen",
                        Layer::Hidden => "hidden",
                    },
                })
                .collect(),
        }
    }

    pub fn window_infos(&self) -> Vec<WindowInfo> {
        let focused = self.focused_window();
        self.space
            .elements()
            .filter_map(|w| {
                let id = Self::window_id(w)?;
                let geo = self.space.element_geometry(w)?;
                let (title, app_id) = Self::window_title_and_app_id(w);
                Some(WindowInfo {
                    id: id.0,
                    app_id,
                    title,
                    x: geo.loc.x,
                    y: geo.loc.y,
                    w: geo.size.w,
                    h: geo.size.h,
                    focused: focused.as_ref() == Some(w),
                })
            })
            .collect()
    }
}

/// Most unanswered request bytes we keep for one connection before dropping it.
const MAX_BUFFER: usize = 4 << 20;
/// Stop answering a connection while this much of its output is unread.
const HIGH_WATER: usize = 256 << 10;

/// Buffered state of one IPC connection.
#[derive(Default)]
struct Connection {
    incoming: Vec<u8>,
    outgoing: Vec<u8>,
}

impl Connection {
    /// Reads what is available, answers complete lines, writes what the socket
    /// accepts. Returns false when the connection should be dropped.
    fn service(&mut self, stream: &mut UnixStream, mut handle: impl FnMut(&str) -> Reply) -> bool {
        let mut chunk = [0u8; 4096];
        let mut eof = false;
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => self.incoming.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return false,
            }
            if self.incoming.len() > MAX_BUFFER {
                return false;
            }
        }
        loop {
            // Back-pressure: answer more requests only while the client keeps
            // reading what we already sent.
            while self.outgoing.len() < HIGH_WATER
                && let Some(nl) = self.incoming.iter().position(|&b| b == b'\n')
            {
                let line: Vec<u8> = self.incoming.drain(..=nl).collect();
                let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
                match serde_json::to_vec(&handle(&line)) {
                    Ok(mut bytes) => {
                        bytes.push(b'\n');
                        self.outgoing.extend_from_slice(&bytes);
                    }
                    Err(_) => return false,
                }
            }
            let before = self.outgoing.len();
            while !self.outgoing.is_empty() {
                match stream.write(&self.outgoing) {
                    Ok(0) => return false,
                    Ok(n) => {
                        self.outgoing.drain(..n);
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return false,
                }
            }
            let progressed = self.outgoing.len() < before;
            let more_lines = self.incoming.contains(&b'\n');
            if !(progressed && more_lines && self.outgoing.len() < HIGH_WATER) {
                break;
            }
        }
        !(eof && self.outgoing.is_empty())
    }
}

/// `quilti msg '<json>'`: sends one request and prints the reply.
pub fn send(request: &str) -> anyhow::Result<String> {
    let path = match std::env::var_os("QUILTI_SOCKET") {
        Some(p) => PathBuf::from(p),
        None => socket_path(
            &std::env::var_os("WAYLAND_DISPLAY").ok_or_else(|| anyhow::anyhow!("WAYLAND_DISPLAY not set"))?,
        ),
    };
    send_to(&path, request)
}

pub fn send_to(path: &Path, request: &str) -> anyhow::Result<String> {
    let mut stream =
        UnixStream::connect(path).map_err(|e| anyhow::anyhow!("connecting to {}: {e}", path.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.write_all(request.trim_end().as_bytes())?;
    stream.write_all(b"\n")?;
    let mut reply = Vec::new();
    let mut byte = [0u8; 1];
    while stream.read(&mut byte)? == 1 && byte[0] != b'\n' {
        reply.push(byte[0]);
    }
    Ok(String::from_utf8_lossy(&reply).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_get_windows() {
        assert_eq!(parse_request(r#"{"cmd":"get_windows"}"#), Ok(Request::GetWindows));
    }

    #[test]
    fn parses_screenshot() {
        assert_eq!(
            parse_request(r#"{"cmd":"screenshot","path":"/tmp/x.png"}"#),
            Ok(Request::Screenshot {
                path: "/tmp/x.png".into()
            })
        );
    }

    #[test]
    fn malformed_json_is_error_reply() {
        let err = parse_request("{nope").unwrap_err();
        let reply = serde_json::to_value(Reply::Error { message: err }).unwrap();
        assert!(reply["error"]["message"].as_str().is_some());
    }

    #[test]
    fn unknown_command_is_error() {
        assert!(parse_request(r#"{"cmd":"launch_missiles"}"#).is_err());
    }
}
