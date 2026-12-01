mod backend;
mod bindings;
mod cli;
mod config;
mod grabs;
mod handlers;
mod input;
mod ipc;
mod process;
mod render;
mod shell;
mod state;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};

use crate::{cli::Command, state::Quilti};

fn main() -> anyhow::Result<()> {
    init_logging();
    let command = match cli::parse(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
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
        } => run(backend, command, socket),
    }
}

fn run(backend: cli::BackendKind, command: Option<String>, socket: Option<String>) -> anyhow::Result<()> {
    let mut event_loop: EventLoop<'static, Quilti> = EventLoop::try_new()?;
    let display: Display<Quilti> = Display::new()?;
    let mut state = Quilti::new(&mut event_loop, display, socket.as_deref())?;
    let mut autostart = Vec::new();

    match backend {
        cli::BackendKind::Headless => backend::headless::init(&mut state, (1280, 720))?,
        cli::BackendKind::Winit => backend::winit::init(&mut state)?,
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
    // SAFETY: single-threaded at this point; children inherit our socket name.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &state.socket_name) };
    for cmd in autostart {
        spawn(&cmd);
    }
    if let Some(cmd) = command {
        spawn(&cmd);
    }

    let signal = event_loop.get_signal();
    ctrlc_stop(&event_loop, signal)?;
    let result = event_loop.run(None, &mut state, |_| {});
    let _ = std::fs::remove_file(&ipc_path);
    result?;
    tracing::info!("bye");
    Ok(())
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

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}
