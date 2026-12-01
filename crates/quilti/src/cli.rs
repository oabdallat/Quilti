//! Command-line parsing (kept dependency-free).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Winit,
    Headless,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run {
        backend: BackendKind,
        command: Option<String>,
        socket: Option<String>,
    },
    Msg(String),
    Help,
}

pub const USAGE: &str = "usage: quilti [--backend winit|headless] [--socket NAME] [-c COMMAND]
       quilti msg '<json request>'";

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let mut backend = BackendKind::Winit;
    let mut command = None;
    let mut socket = None;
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
                    other => return Err(format!("unknown backend {other:?}")),
                }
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
                socket: None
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
                socket: Some("q1".into())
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
