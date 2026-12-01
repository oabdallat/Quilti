mod backend;
mod bindings;
mod cli;
mod config;
mod focus;
mod grabs;
mod handlers;
mod input;
mod ipc;
mod outputs;
mod process;
mod render;
mod shell;
mod state;
mod xwayland;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};

use crate::{cli::Command, state::Quilti};

fn main() -> anyhow::Result<()> {
    let command = match cli::parse(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    let session = matches!(command, Command::Run { session: true, .. });
    init_logging(session);
    match command {
        Command::Help => {
            println!("{}", cli::USAGE);
            Ok(())
        }
        Command::Msg(req) => {
            println!("{}", ipc::send(&req)?);
            Ok(())
        }
        Command::Run {
            backend,
            command,
            socket,
            session,
        } => {
            // Logged through tracing so a session's failure reaches the journal.
            if let Err(err) = run(backend, command, socket, session) {
                tracing::error!("{err:#}");
                std::process::exit(1);
            }
            Ok(())
        }
    }
}

fn run(
    backend: cli::BackendKind,
    command: Option<String>,
    socket: Option<String>,
    session: bool,
) -> anyhow::Result<()> {
    let mut event_loop: EventLoop<'static, Quilti> = EventLoop::try_new()?;
    let display: Display<Quilti> = Display::new()?;
    let mut state = Quilti::new(&mut event_loop, display, socket.as_deref())?;
    state.session = session;
    let mut autostart = Vec::new();

    match backend {
        cli::BackendKind::Headless => backend::headless::init(&mut state, (1280, 720))?,
        cli::BackendKind::Winit => backend::winit::init(&mut state)?,
        #[cfg(feature = "udev")]
        cli::BackendKind::Udev => backend::udev::init(&mut state)?,
        #[cfg(not(feature = "udev"))]
        cli::BackendKind::Udev => anyhow::bail!("built without the udev feature"),
    }

    match config::Config::load() {
        Ok((cfg, warnings)) => {
            warnings.iter().for_each(|w| tracing::warn!("config: {w}"));
            state.apply_config(&cfg);
            autostart = cfg.autostart;
        }
        Err(e) => tracing::error!("{e}; using defaults"),
    }
    tracing::info!(socket = ?state.socket_name, "listening");
    let ipc_path = ipc::init(&mut state)?;
    state.start_xwayland();
    // SAFETY: single-threaded at this point; children inherit our socket name.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &state.socket_name) };
    if session {
        // Let D-Bus/systemd-activated services (portals, notifications) find us.
        spawn(activation_env_command(
            std::env::var_os("QUILTI_PRIVATE_BUS").is_some(),
        ));
    }
    for cmd in autostart {
        spawn(&cmd);
    }
    if let Some(cmd) = command {
        spawn(&cmd);
    }

    let signal = event_loop.get_signal();
    ctrlc_stop(&event_loop, signal)?;
    // After every batch of events: send what we queued for clients. Rendering
    // is on demand now, so it can't be relied on to flush.
    let result = event_loop.run(None, &mut state, |state| state.flush());
    let _ = std::fs::remove_file(&ipc_path);
    result?;
    tracing::info!("bye");
    Ok(())
}

/// Exports our variables to D-Bus activation. On a private bus (started from a
/// TTY next to a running KDE session) the shared systemd user environment is
/// left alone, so KDE's services never point at our socket.
fn activation_env_command(private_bus: bool) -> &'static str {
    if private_bus {
        "dbus-update-activation-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP \
         XDG_SESSION_TYPE XDG_SESSION_DESKTOP QT_QPA_PLATFORMTHEME"
    } else {
        "dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP \
         XDG_SESSION_TYPE XDG_SESSION_DESKTOP QT_QPA_PLATFORMTHEME"
    }
}

/// Spawns a shell command detached from us.
pub fn spawn(cmd: &str) {
    match process::spawn(cmd) {
        Ok(pid) => tracing::info!(cmd, pid, "spawned"),
        Err(err) => tracing::warn!(cmd, ?err, "spawn failed"),
    }
}

/// Stops the loop cleanly on SIGINT/SIGTERM.
fn ctrlc_stop(
    event_loop: &EventLoop<'static, Quilti>,
    signal: smithay::reexports::calloop::LoopSignal,
) -> anyhow::Result<()> {
    use calloop::signals::{Signal, Signals};
    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM])?;
    event_loop
        .handle()
        .insert_source(signals, move |_, _, _| signal.stop())
        .map_err(|e| anyhow::anyhow!("signal source: {e}"))?;
    Ok(())
}

/// Logs to stderr; a login session logs to the systemd journal instead
/// (`journalctl --user -t quilti`), and panics are logged before exiting.
fn init_logging(session: bool) {
    use tracing_subscriber::prelude::*;
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"))
    };
    let journald =
        session.then(|| tracing_journald::layer().map(|l| l.with_syslog_identifier("quilti".into())));
    match journald {
        Some(Ok(layer)) => tracing_subscriber::registry().with(filter()).with(layer).init(),
        _ => tracing_subscriber::fmt()
            .with_env_filter(filter())
            .with_writer(std::io::stderr)
            .init(),
    }
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default_hook(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_bus_never_touches_systemd_environment() {
        assert!(!activation_env_command(true).contains("--systemd"));
        assert!(activation_env_command(false).contains("--systemd"));
        assert!(activation_env_command(true).contains("WAYLAND_DISPLAY"));
    }
}
