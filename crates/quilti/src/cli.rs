//! Command-line parsing (kept dependency-free).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Winit,
    Headless,
    /// The real session on the GPU (DRM/KMS).
    Udev,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run {
        backend: BackendKind,
        command: Option<String>,
        socket: Option<String>,
        /// Started as a login session: DRM backend, journald logging.
        session: bool,
    },
    Msg(String),
    Help,
}

pub const USAGE: &str =
    "usage: quilti [--backend winit|headless|udev] [--session] [--socket NAME] [-c COMMAND]
       quilti msg '<json request>'";

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let mut backend = BackendKind::Winit;
    let mut command = None;
    let mut socket = None;
    let mut session = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "msg" => {
                let rest: Vec<String> = args.collect();
                return Ok(Command::Msg(rest.join(" ")));
            }
            "--backend" => {
                backend = match args.next().as_deref() {
                    Some("winit") => BackendKind::Winit,
                    Some("headless") => BackendKind::Headless,
                    Some("udev") => BackendKind::Udev,
                    other => return Err(format!("unknown backend {other:?}")),
                }
            }
            "--session" => {
                session = true;
                backend = BackendKind::Udev;
            }
            "-c" | "--command" => command = Some(args.next().ok_or("-c needs a command")?),
            "--socket" => socket = Some(args.next().ok_or("--socket needs a name")?),
            "-h" | "--help" => return Ok(Command::Help),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(Command::Run {
        backend,
        command,
        socket,
        session,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Command, String> {
        parse(s.split_whitespace().map(String::from))
    }

    #[test]
    fn defaults_to_winit() {
        assert_eq!(
            p(""),
            Ok(Command::Run {
                backend: BackendKind::Winit,
                command: None,
                socket: None,
                session: false
            })
        );
    }

    #[test]
    fn headless_with_socket() {
        assert_eq!(
            p("--backend headless --socket q1"),
            Ok(Command::Run {
                backend: BackendKind::Headless,
                command: None,
                socket: Some("q1".into()),
                session: false
            })
        );
    }

    #[test]
    fn session_flag_uses_udev() {
        assert_eq!(
            p("--session"),
            Ok(Command::Run {
                backend: BackendKind::Udev,
                command: None,
                socket: None,
                session: true
            })
        );
    }

    #[test]
    fn msg_takes_rest() {
        assert_eq!(p("msg {\"cmd\": 1}"), Ok(Command::Msg("{\"cmd\": 1}".into())));
    }

    #[test]
    fn rejects_unknown() {
        assert!(p("--frobnicate").is_err());
    }
}
