//! The compositor's global state.
//!
//! Everything the Wayland protocol handlers need lives in [`Quilti`]. Smithay is
//! callback-driven: calloop wakes up on a client message, input event or timer and
//! calls us with `&mut Quilti`, so this struct is the single source of truth.

use std::{ffi::OsString, sync::Arc, time::Instant};

use anyhow::Context;
use smithay::{
    desktop::{PopupManager, Space, Window, WindowSurfaceType},
    input::{Seat, SeatState, pointer::CursorImageStatus},
    output::Output,
    reexports::{
        calloop::{EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, generic::Generic},
        wayland_server::{
            Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        output::OutputManagerState,
        selection::data_device::DataDeviceState,
        shell::xdg::XdgShellState,
        shm::ShmState,
        socket::ListeningSocketSource,
    },
};

use crate::backend::Backend;

pub struct Quilti {
    pub start_time: Instant,
    pub socket_name: OsString,
    pub display_handle: DisplayHandle,
    pub loop_handle: LoopHandle<'static, Quilti>,
    pub loop_signal: LoopSignal,

    /// The 2D plane windows and outputs are placed on.
    pub space: Space<Window>,
    pub popups: PopupManager,

    // Protocol state owned by Smithay.
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub shm_state: ShmState,
    /// Kept alive so the xdg-output global stays advertised.
    pub _output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Quilti>,
    pub data_device_state: DataDeviceState,

    pub seat: Seat<Quilti>,
    pub cursor_status: CursorImageStatus,

    /// Set by `main` once a backend exists. `None` only during start-up.
    pub backend: Option<Backend>,
    /// Window management: the layout workspace and window bookkeeping.
    pub shell: crate::shell::Shell,
    /// Compositor key bindings, checked before keys reach clients.
    pub bindings: Vec<(crate::bindings::Binding, crate::input::Action)>,
    /// Resize/swap keyboard mode.
    pub mode: crate::input::KeyMode,
    /// Key presses we intercepted (their releases are swallowed too).
    pub keys: crate::input::KeyTracker,
    /// Where a dragged tile would land, drawn as a translucent preview.
    pub drop_preview: Option<quilti_layout::Rect>,
    /// Draw the accent border around the focused window.
    pub active_hint: bool,
    /// Running nested in another desktop (main modifier is Alt).
    pub nested: bool,
    /// Configured terminal (Super+T); `None` = first of foot/konsole/alacritty.
    pub terminal: Option<String>,
    /// Active hint colour (premultiplied RGBA).
    pub accent: [f32; 4],
    /// Draw title bars for apps that ask for server-side decorations.
    pub title_bars: bool,
    pub _xdg_decoration_state: smithay::wayland::shell::xdg::decoration::XdgDecorationState,
    pub dmabuf_state: smithay::wayland::dmabuf::DmabufState,
    pub dmabuf_global: Option<smithay::wayland::dmabuf::DmabufGlobal>,
    /// Clipboard managers, activation, idle, scaling and other small protocols.
    pub protocols: crate::handlers::protocols::Protocols,
    pub layer_shell_state: smithay::wayland::shell::wlr_layer::WlrLayerShellState,
    /// A layer surface the user clicked (keyboard `OnDemand`), e.g. a bar's search box.
    pub layer_focus: Option<WlSurface>,
    pub session_lock_state: smithay::wayland::session_lock::SessionLockManagerState,
    /// Screen lock: while locked only the locker is drawn and gets input.
    pub lock: crate::handlers::session_lock::LockState,
    /// Screen capture (ext-image-copy-capture).
    pub capture: crate::handlers::capture::Capture,
    /// `[[output]]` sections of the config.
    pub output_configs: Vec<crate::config::OutputConfig>,
    /// Each output's wl_output global, by output name.
    pub output_globals:
        std::collections::HashMap<String, smithay::reexports::wayland_server::backend::GlobalId>,
    /// X11 apps.
    pub xwayland: crate::xwayland::Xwayland,
    /// Started as a login session (`--session`).
    pub session: bool,
    /// Render passes so far (all outputs).
    pub frames: u64,
    /// Bumped whenever something on screen may have changed; backends render
    /// only when their last rendered generation is behind.
    pub redraw_gen: u64,
}

impl Quilti {
    /// Creates the state, registers the protocol globals and starts listening for
    /// clients on `socket` (or the first free `wayland-N` name).
    pub fn new(
        event_loop: &mut EventLoop<'static, Quilti>,
        display: Display<Quilti>,
        socket: Option<&str>,
    ) -> anyhow::Result<Quilti> {
        let dh = display.handle();

        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let xdg_decoration_state =
            smithay::wayland::shell::xdg::decoration::XdgDecorationState::new::<Self>(&dh);

        let protocols = crate::handlers::protocols::Protocols::new(&dh, event_loop.handle());
        let capture = crate::handlers::capture::Capture::new(&dh);
        let xwayland = crate::xwayland::Xwayland::new(&dh);
        let session_lock_state =
            smithay::wayland::session_lock::SessionLockManagerState::new::<Self, _>(&dh, |_| true);
        let layer_shell_state = smithay::wayland::shell::wlr_layer::WlrLayerShellState::new::<Self>(&dh);
        let mut seat_state = SeatState::new();
        let mut seat: Seat<Self> = seat_state.new_wl_seat(&dh, "seat0");
        seat.add_keyboard(Default::default(), 600, 25)
            .context("creating keyboard (xkb keymap)")?;
        seat.add_pointer();

        let socket_name = Self::listen(display, event_loop, socket)?;

        Ok(Quilti {
            start_time: Instant::now(),
            socket_name,
            display_handle: dh,
            loop_handle: event_loop.handle(),
            loop_signal: event_loop.get_signal(),
            space: Space::default(),
            popups: PopupManager::default(),
            compositor_state,
            xdg_shell_state,
            shm_state,
            _output_manager_state: output_manager_state,
            seat_state,
            data_device_state,
            seat,
            cursor_status: CursorImageStatus::default_named(),
            backend: None,
            shell: Default::default(),
            bindings: crate::input::default_bindings(false),
            mode: Default::default(),
            keys: Default::default(),
            drop_preview: None,
            active_hint: true,
            nested: false,
            terminal: None,
            accent: crate::render::elements::ACCENT,
            title_bars: true,
            _xdg_decoration_state: xdg_decoration_state,
            dmabuf_state: smithay::wayland::dmabuf::DmabufState::new(),
            dmabuf_global: None,
            protocols,
            layer_shell_state,
            layer_focus: None,
            session_lock_state,
            lock: Default::default(),
            capture,
            output_configs: Vec::new(),
            output_globals: Default::default(),
            xwayland,
            session: false,
            frames: 0,
            redraw_gen: 1,
        })
    }

    fn listen(
        display: Display<Quilti>,
        event_loop: &mut EventLoop<'static, Quilti>,
        socket: Option<&str>,
    ) -> anyhow::Result<OsString> {
        // `new_auto` skips names whose lock file is held, so we never steal the host
        // compositor's socket (KDE uses `wayland-0`/`wayland-1`).
        let source = match socket {
            Some(name) => ListeningSocketSource::with_name(name),
            None => ListeningSocketSource::new_auto(),
        }
        .context("binding the Wayland socket")?;
        let name = source.socket_name().to_os_string();

        let handle = event_loop.handle();
        handle
            .insert_source(source, |stream, _, state| {
                if let Err(err) = state
                    .display_handle
                    .insert_client(stream, Arc::new(ClientState::default()))
                {
                    tracing::warn!(?err, "failed to add client");
                }
            })
            .map_err(|e| anyhow::anyhow!("inserting socket source: {e}"))?;

        handle
            .insert_source(
                Generic::new(display, Interest::READ, Mode::Level),
                |_, display, state| {
                    // SAFETY: the display is owned by this source and never dropped while
                    // the source is alive.
                    if let Err(err) = unsafe { display.get_mut().dispatch_clients(state) } {
                        tracing::error!(?err, "dispatching clients failed");
                    }
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|e| anyhow::anyhow!("inserting display source: {e}"))?;

        Ok(name)
    }

    /// Something may have changed on screen: render again (soon, once).
    pub fn queue_redraw(&mut self) {
        self.redraw_gen = self.redraw_gen.wrapping_add(1);
        match &mut self.backend {
            Some(crate::backend::Backend::Winit(w)) => w.request_redraw(),
            #[cfg(feature = "udev")]
            Some(crate::backend::Backend::Udev(_)) => self.udev_kick(),
            _ => {}
        }
    }

    /// The output with keyboard focus (where new windows open), else the first.
    pub fn active_output(&self) -> Option<Output> {
        let name = self.shell.screens.active_output();
        self.space
            .outputs()
            .find(|o| Some(o.name().as_str()) == name)
            .or_else(|| self.space.outputs().next())
            .cloned()
    }

    /// The first output (the only one nested).
    pub fn primary_output(&self) -> Option<Output> {
        self.space.outputs().next().cloned()
    }

    /// Topmost surface under `pos`, with that surface's origin in global coordinates.
    /// Order: overlay and top layers (top hidden under fullscreen), windows,
    /// then bottom and background layers.
    pub fn surface_under(&self, pos: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        use smithay::wayland::shell::wlr_layer::Layer;
        if self.is_locked() {
            let output = self.space.output_under(pos).next()?;
            let origin = self.space.output_geometry(output)?.loc.to_f64();
            let surface = self.lock_surface(output)?;
            return smithay::desktop::utils::under_from_surface_tree(
                &surface,
                pos - origin,
                (0, 0),
                WindowSurfaceType::ALL,
            )
            .map(|(s, p)| (s, p.to_f64() + origin));
        }
        let upper = match self.space.output_under(pos).next() {
            Some(o) => self.upper_layers(o),
            None => &[],
        };
        self.layer_surface_under(pos, upper)
            .or_else(|| {
                self.space.element_under(pos).and_then(|(window, location)| {
                    window
                        .surface_under(pos - location.to_f64(), WindowSurfaceType::ALL)
                        .map(|(s, p)| (s, (p + location).to_f64()))
                })
            })
            .or_else(|| self.layer_surface_under(pos, &[Layer::Bottom, Layer::Background]))
    }

    /// Flushes pending events to clients. Called after every render.
    pub fn flush(&mut self) {
        self.space.refresh();
        self.popups.cleanup();
        if let Err(err) = self.display_handle.flush_clients() {
            tracing::warn!(?err, "flushing clients failed");
        }
    }
}

/// Per-client data.
#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}
