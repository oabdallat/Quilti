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
    Screenshot { path: PathBuf },
    Quit,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok,
    Windows(Vec<WindowInfo>),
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
        let mut buf: Vec<u8> = Vec::new();
        let res = self.loop_handle.insert_source(
            Generic::new(stream, Interest::READ, Mode::Level),
            move |_, stream, state| {
                // SAFETY: we never drop or replace the stream through this reference.
                let stream = unsafe { stream.get_mut() };
                let mut chunk = [0u8; 4096];
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) => return Ok(PostAction::Remove),
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(_) => return Ok(PostAction::Remove),
                    }
                    if buf.len() > 1 << 20 {
                        // Refuse absurd requests instead of growing forever.
                        return Ok(PostAction::Remove);
                    }
                }
                while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=nl).collect();
                    let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
                    let reply = state.handle_ipc_line(&line);
                    if write_reply(stream, &reply).is_err() {
                        return Ok(PostAction::Remove);
                    }
                }
                Ok(PostAction::Continue)
            },
        );
        if let Err(e) = res {
            tracing::warn!(%e, "ipc client source");
        }
    }

    pub fn handle_ipc_line(&mut self, line: &str) -> Reply {
        match parse_request(line) {
            Ok(req) => self.handle_request(req),
            Err(message) => Reply::Error { message },
        }
    }

    pub fn handle_request(&mut self, req: Request) -> Reply {
        match req {
            Request::GetWindows => Reply::Windows(self.window_infos()),
            Request::Screenshot { path } => match self.screenshot(&path) {
                Ok(()) => Reply::Ok,
                Err(e) => Reply::Error {
                    message: format!("{e:#}"),
                },
            },
            Request::Quit => {
                self.loop_signal.stop();
                Reply::Ok
            }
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

fn write_reply(stream: &mut UnixStream, reply: &Reply) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(reply).map_err(std::io::Error::other)?;
    line.push(b'\n');
    // Replies are small; write them blocking with a timeout so a stuck reader
    // can't freeze the compositor.
    stream.set_nonblocking(false)?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let res = stream.write_all(&line);
    stream.set_nonblocking(true)?;
    res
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
