//! XWayland: X11 apps (Steam, older toolkits) as ordinary tiled windows.
//!
//! Smithay's `XWayland` runs the X server and `X11Wm` is the window manager
//! side. Normal X11 windows go through the same layout as Wayland ones;
//! override-redirect windows (menus, tooltips) are shown where they ask.

use std::os::fd::OwnedFd;

use smithay::{
    desktop::Window,
    reexports::wayland_server::Client,
    utils::{Logical, Rectangle},
    wayland::{
        selection::{
            SelectionTarget,
            data_device::{
                clear_data_device_selection, current_data_device_selection_userdata,
                request_data_device_client_selection, set_data_device_selection,
            },
            primary_selection::{
                clear_primary_selection, current_primary_selection_userdata,
                request_primary_client_selection, set_primary_selection,
            },
        },
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        X11Surface, X11Wm, XWayland, XWaylandEvent, XwmHandler,
        xwm::{Reorder, ResizeEdge, XwmId},
    },
};

use crate::{focus::KbFocus, state::Quilti};

/// XWayland state kept in [`Quilti`].
pub struct Xwayland {
    pub shell: XWaylandShellState,
    pub wm: Option<X11Wm>,
    /// `:N` once the X server is ready.
    pub display: Option<u32>,
    /// Menus and tooltips: shown at their own position, never tiled.
    pub overlays: Vec<Window>,
}

impl Xwayland {
    pub fn new(dh: &smithay::reexports::wayland_server::DisplayHandle) -> Xwayland {
        Xwayland {
            shell: XWaylandShellState::new::<Quilti>(dh),
            wm: None,
            display: None,
            overlays: Vec::new(),
        }
    }
}

impl Quilti {
    /// Starts the X server. `DISPLAY` is exported once it is ready.
    pub fn start_xwayland(&mut self) {
        if std::env::var_os("QUILTI_NO_XWAYLAND").is_some() {
            return;
        }
        // systemd-tmpfiles creates the X socket directory on desktops; minimal
        // systems (containers) may lack it, and XWayland can't listen without it.
        ensure_x11_socket_dir();
        let spawned = XWayland::spawn(
            &self.display_handle,
            None,
            std::iter::empty::<(String, String)>(),
            std::iter::empty::<String>(),
            true,
            std::process::Stdio::null(),
            std::process::Stdio::null(),
            |_| (),
        );
        let (xwayland, client) = match spawned {
            Ok(x) => x,
            Err(err) => {
                tracing::warn!(?err, "XWayland not started (is Xwayland installed?)");
                return;
            }
        };
        let dh = self.display_handle.clone();
        let inserted = self
            .loop_handle
            .insert_source(xwayland, move |event, _, state| match event {
                XWaylandEvent::Ready {
                    x11_socket,
                    display_number,
                } => state.xwayland_ready(&dh, x11_socket, display_number, client.clone()),
                XWaylandEvent::Error => tracing::warn!("XWayland failed to start"),
            });
        if let Err(err) = inserted {
            tracing::warn!(?err, "XWayland event source");
        }
    }

    fn xwayland_ready(
        &mut self,
        dh: &smithay::reexports::wayland_server::DisplayHandle,
        socket: std::os::unix::net::UnixStream,
        display_number: u32,
        client: Client,
    ) {
        match X11Wm::start_wm(self.loop_handle.clone(), dh, socket, client) {
            Ok(wm) => self.xwayland.wm = Some(wm),
            Err(err) => {
                tracing::warn!(?err, "X11 window manager failed to start");
                return;
            }
        }
        self.xwayland.display = Some(display_number);
        let x_display = format!(":{display_number}");
        tracing::info!(x_display, "XWayland ready");
        // SAFETY: the compositor is single-threaded; children inherit DISPLAY.
        unsafe { std::env::set_var("DISPLAY", &x_display) };
        if self.session {
            crate::spawn("dbus-update-activation-environment --systemd DISPLAY");
        }
    }

    fn x11_window(&self, surface: &X11Surface) -> Option<Window> {
        self.shell
            .windows
            .iter()
            .find(|w| w.x11_surface() == Some(surface))
            .cloned()
    }

    /// An X11 window left: from the layout, or from the overlays.
    fn x11_gone(&mut self, surface: &X11Surface) {
        self.queue_redraw();
        self.xwayland.overlays.retain(|w| {
            let keep = w.x11_surface() != Some(surface);
            if !keep {
                self.space.unmap_elem(w);
            }
            keep
        });
        if let Some(window) = self.x11_window(surface) {
            let id = Self::window_id(&window);
            tracing::info!(id = id.map(|i| i.0), "X11 window gone");
            self.shell.windows.retain(|w| w != &window);
            self.space.unmap_elem(&window);
            if let Some(id) = id {
                self.shell.screens.remove_window(id);
                self.shell.ssd.remove(&id);
            }
            self.apply_layout();
        }
    }
}

/// `/tmp/.X11-unix`, world-writable and sticky like the X server makes it.
fn ensure_x11_socket_dir() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::path::Path::new("/tmp/.X11-unix");
    if dir.is_dir() {
        return;
    }
    match std::fs::create_dir(dir) {
        Ok(()) => {
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o1777));
            tracing::info!("created /tmp/.X11-unix");
        }
        Err(err) => tracing::warn!(?err, "can't create /tmp/.X11-unix; X11 apps won't work"),
    }
}

impl XWaylandShellHandler for Quilti {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland.shell
    }

    /// The X11 window now has a surface: it can take keyboard focus.
    fn surface_associated(
        &mut self,
        _xwm: XwmId,
        _wl_surface: smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        _surface: X11Surface,
    ) {
        self.apply_layout();
    }
}

impl XwmHandler for Quilti {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwayland
            .wm
            .as_mut()
            .expect("X11 events only arrive while the WM runs")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}
    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Err(err) = surface.set_mapped(true) {
            tracing::warn!(?err, "mapping X11 window");
            return;
        }
        let window = Window::new_x11_window(surface.clone());
        self.add_window(window.clone());
        let Some(id) = Self::window_id(&window) else {
            return;
        };
        // Classic X11 apps without their own decorations get our title bar.
        if !surface.is_decorated() {
            self.shell.ssd.insert(id);
        }
        let info = crate::shell::window_info(&window);
        let float = quilti_layout::should_float(&info, &self.shell.float_rules);
        tracing::info!(id = id.0, class = info.app_id, float, "X11 window mapped");
        self.ws().add_window(id, float, None);
        if float {
            let size = surface.geometry().size;
            let bar = if self.shell.ssd.contains(&id) {
                quilti_layout::TAB_BAR_HEIGHT
            } else {
                0
            };
            self.ws()
                .center_floating(id, (size.w.max(1), size.h.max(1) + bar));
        }
        self.apply_layout();
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        let loc = surface.geometry().loc;
        let window = Window::new_x11_window(surface);
        self.space.map_element(window.clone(), loc, true);
        self.xwayland.overlays.push(window);
        self.queue_redraw();
    }

    fn unmapped_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11_gone(&surface);
        if !surface.is_override_redirect() {
            let _ = surface.set_mapped(false);
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11_gone(&surface);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        surface: X11Surface,
        _x: Option<i32>,
        _y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        // Managed windows get the size of their placement; before mapping (or
        // for floating dialogs choosing their size) honour the request.
        let managed = self.x11_window(&surface).and_then(|w| Self::window_id(&w));
        let tiled = managed.is_some_and(|id| !self.ws_ref().is_floating(id));
        if tiled {
            self.apply_layout();
            let _ = surface.configure(None);
            return;
        }
        let mut geo = surface.geometry();
        if let Some(w) = w {
            geo.size.w = w as i32;
        }
        if let Some(h) = h {
            geo.size.h = h as i32;
        }
        let _ = surface.configure(geo);
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        surface: X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<u32>,
    ) {
        if let Some(w) = self
            .xwayland
            .overlays
            .iter()
            .find(|w| w.x11_surface() == Some(&surface))
        {
            self.space.map_element(w.clone(), geometry.loc, true);
            self.queue_redraw();
        }
    }

    fn maximize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11_state_request(&surface, |ws, id| ws.set_maximized(id, true));
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11_state_request(&surface, |ws, id| ws.set_maximized(id, false));
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11_state_request(&surface, |ws, id| ws.set_fullscreen(id, true));
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11_state_request(&surface, |ws, id| ws.set_fullscreen(id, false));
    }

    fn resize_request(&mut self, _xwm: XwmId, _surface: X11Surface, _button: u32, _edge: ResizeEdge) {
        // Tiled windows resize by dragging the gap; floating via Super+right-drag.
    }

    fn move_request(&mut self, _xwm: XwmId, surface: X11Surface, _button: u32) {
        // Like xdg_toplevel.move: only while a button pressed on this window is
        // still held (the click grab), and never while locked.
        if self.is_locked() {
            return;
        }
        let Some(id) = self.x11_window(&surface).and_then(|w| Self::window_id(&w)) else {
            return;
        };
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(start) = pointer.grab_start_data() else {
            return;
        };
        let pressed_here = match (&start.focus, surface.wl_surface()) {
            (Some((focus, _)), Some(own)) => *focus == own,
            _ => false,
        };
        if !pressed_here {
            return;
        }
        let kind = self.move_grab_kind(id);
        pointer.set_grab(
            self,
            crate::grabs::QuiltiGrab::new(kind, start.button, start.location),
            smithay::utils::SERIAL_COUNTER.next_serial(),
            smithay::input::pointer::Focus::Clear,
        );
    }

    fn allow_selection_access(&mut self, xwm: XwmId, _selection: SelectionTarget) -> bool {
        // Only the focused X11 app may read the Wayland clipboard.
        let focused = self.seat.get_keyboard().and_then(|k| k.current_focus());
        matches!(focused, Some(KbFocus::X11(x)) if x.xwm_id() == Some(xwm))
    }

    fn send_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_type: String, fd: OwnedFd) {
        let failed = match selection {
            SelectionTarget::Clipboard => request_data_device_client_selection(&self.seat, mime_type, fd)
                .err()
                .map(|e| format!("{e:?}")),
            SelectionTarget::Primary => request_primary_client_selection(&self.seat, mime_type, fd)
                .err()
                .map(|e| format!("{e:?}")),
        };
        if let Some(err) = failed {
            tracing::warn!(err, "X11 app reading the Wayland clipboard");
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        match selection {
            SelectionTarget::Clipboard => {
                set_data_device_selection(&self.display_handle, &self.seat, mime_types, ())
            }
            SelectionTarget::Primary => {
                set_primary_selection(&self.display_handle, &self.seat, mime_types, ())
            }
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => {
                if current_data_device_selection_userdata(&self.seat).is_some() {
                    clear_data_device_selection(&self.display_handle, &self.seat)
                }
            }
            SelectionTarget::Primary => {
                if current_primary_selection_userdata(&self.seat).is_some() {
                    clear_primary_selection(&self.display_handle, &self.seat)
                }
            }
        }
    }

    fn disconnected(&mut self, _xwm: XwmId) {
        // XWayland died. Keep the X11Wm value (pending clipboard transfers may
        // still call `xwm_state`), and drop every X11 window it managed.
        tracing::warn!("XWayland disconnected; its windows are gone");
        self.xwayland.display = None;
        for w in std::mem::take(&mut self.xwayland.overlays) {
            self.space.unmap_elem(&w);
        }
        let x11: Vec<Window> = self
            .shell
            .windows
            .iter()
            .filter(|w| w.x11_surface().is_some())
            .cloned()
            .collect();
        for window in x11 {
            self.shell.windows.retain(|w| w != &window);
            self.space.unmap_elem(&window);
            if let Some(id) = Self::window_id(&window) {
                self.shell.screens.remove_window(id);
                self.shell.ssd.remove(&id);
            }
        }
        self.apply_layout();
    }
}

impl Quilti {
    fn x11_state_request(
        &mut self,
        surface: &X11Surface,
        f: impl FnOnce(&mut quilti_layout::Workspace, quilti_layout::WindowId),
    ) {
        let Some(id) = self.x11_window(surface).and_then(|w| Self::window_id(&w)) else {
            return;
        };
        if let Some(desktop) = self.shell.screens.desktop_of_mut(id)
            && let Some(i) = desktop.workspace_of(id)
        {
            f(desktop.workspace_mut(i), id);
        }
        self.apply_layout();
    }
}
