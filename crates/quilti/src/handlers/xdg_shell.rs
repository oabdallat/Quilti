use smithay::{
    desktop::{PopupKind, Window, find_popup_root_surface, get_popup_toplevel_coords},
    reexports::wayland_server::protocol::{wl_seat, wl_surface::WlSurface},
    utils::Serial,
    wayland::shell::xdg::{PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState},
};

use crate::state::Quilti;

impl XdgShellHandler for Quilti {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.add_window(Window::new_wayland_window(surface));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.remove_window(surface.wl_surface());
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        if let Err(err) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            tracing::warn!(?err, "failed to track popup");
        }
    }

    fn reposition_request(&mut self, surface: PopupSurface, positioner: PositionerState, token: u32) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: wl_seat::WlSeat, _serial: Serial) {
        // Popup grabs arrive with Phase 3's pointer grabs.
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.toplevel_id(&surface) {
            self.shell.workspace.set_maximized(id, true);
        }
        self.apply_layout();
        if !surface.is_initial_configure_sent() {
            return;
        }
        surface.send_configure();
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.toplevel_id(&surface) {
            self.shell.workspace.set_maximized(id, false);
        }
        self.apply_layout();
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        _output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>,
    ) {
        if let Some(id) = self.toplevel_id(&surface) {
            self.shell.workspace.set_fullscreen(id, true);
        }
        self.apply_layout();
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.toplevel_id(&surface) {
            self.shell.workspace.set_fullscreen(id, false);
        }
        self.apply_layout();
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }
}

impl Quilti {
    /// Called on every surface commit: sends initial configures and maps windows
    /// once they have a buffer.
    pub fn xdg_commit(&mut self, surface: &WlSurface) {
        if let Some(window) = self.window_for_surface(surface) {
            if self.is_mapped(&window) && !Self::has_buffer(&window) {
                // Unmapped by the client. The fresh initial configure waits for its
                // next bufferless commit, as xdg-shell requires.
                self.unmap_by_client(&window);
                return;
            }
            let initial_sent = window.toplevel().is_some_and(|t| t.is_initial_configure_sent());
            if !initial_sent {
                self.place_new_window(&window);
            }
            self.map_if_ready(&window);
        }

        self.popups.commit(surface);
        if let Some(PopupKind::Xdg(xdg)) = self.popups.find_popup(surface)
            && !xdg.is_initial_configure_sent()
            && let Err(err) = xdg.send_configure()
        {
            tracing::warn!(?err, "initial popup configure failed");
        }
    }

    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let Some(window) = self.window_for_surface(&root) else {
            return;
        };
        let Some(output) = self.primary_output() else {
            return;
        };
        let (Some(output_geo), Some(window_geo)) = (
            self.space.output_geometry(&output),
            self.space.element_geometry(&window),
        ) else {
            return;
        };
        let mut target = output_geo;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= window_geo.loc;
        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}
