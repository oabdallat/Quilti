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

    /// Menus: while a popup is grabbed, clicks outside it dismiss it.
    fn grab(&mut self, surface: PopupSurface, seat: wl_seat::WlSeat, serial: Serial) {
        use smithay::{
            desktop::{PopupKeyboardGrab, PopupPointerGrab, PopupUngrabStrategy},
            input::{Seat, pointer::Focus},
        };
        let Some(seat) = Seat::<Quilti>::from_resource(&seat) else {
            return;
        };
        // A menu grab takes the keyboard: never while locked, and only in
        // answer to real input (a held button, or a key while focused).
        if self.is_locked() || !self.popup_grab_allowed(&seat, &surface, serial) {
            surface.send_popup_done();
            return;
        }
        let kind = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        if self.window_for_surface(&root).is_none() && self.layer_namespace(&root).is_none() {
            return;
        }
        let Ok(mut grab) = self.popups.grab_popup(root.into(), kind, &seat, serial) else {
            return;
        };
        if let Some(keyboard) = seat.get_keyboard() {
            if keyboard.is_grabbed()
                && !(keyboard.has_grab(serial) || keyboard.has_grab(grab.previous_serial().unwrap_or(serial)))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            keyboard.set_focus(self, grab.current_grab(), serial);
            keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        }
        if let Some(pointer) = seat.get_pointer() {
            if pointer.is_grabbed()
                && !(pointer.has_grab(serial)
                    || pointer.has_grab(grab.previous_serial().unwrap_or_else(|| grab.serial())))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
        }
    }

    /// A client dragging its own header (e.g. GTK): tiles drag onto tiles,
    /// floating windows move.
    fn move_request(&mut self, surface: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let Some((pointer, start)) = self.client_grab_start(&surface, &seat, serial) else {
            return;
        };
        let Some(id) = self
            .window_for_surface(surface.wl_surface())
            .and_then(|w| Self::window_id(&w))
        else {
            return;
        };
        let kind = self.move_grab_kind(id);
        pointer.set_grab(
            self,
            crate::grabs::QuiltiGrab::new(kind, start.button, start.location),
            serial,
            smithay::input::pointer::Focus::Clear,
        );
    }

    /// Edge resizes from clients: floating windows only (tiles resize at the gaps).
    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: wl_seat::WlSeat,
        serial: Serial,
        edges: smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge,
    ) {
        let Some((pointer, start)) = self.client_grab_start(&surface, &seat, serial) else {
            return;
        };
        let Some(id) = self
            .window_for_surface(surface.wl_surface())
            .and_then(|w| Self::window_id(&w))
        else {
            return;
        };
        let Some(rect) = self.ws_ref().floating_rect(id) else {
            return;
        };
        let kind = crate::grabs::GrabKind::ResizeFloat {
            id,
            start: rect,
            edges,
        };
        pointer.set_grab(
            self,
            crate::grabs::QuiltiGrab::new(kind, start.button, start.location),
            serial,
            smithay::input::pointer::Focus::Clear,
        );
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.request_state(&surface, Some(true), None);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.request_state(&surface, Some(false), None);
    }

    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        _output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>,
    ) {
        self.request_state(&surface, None, Some(true));
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        self.request_state(&surface, None, Some(false));
    }
}

impl Quilti {
    /// Validates a client's move/resize request: it must come with the serial of
    /// a button press on one of its own surfaces.
    fn client_grab_start(
        &self,
        surface: &ToplevelSurface,
        seat: &wl_seat::WlSeat,
        serial: Serial,
    ) -> Option<(
        smithay::input::pointer::PointerHandle<Quilti>,
        smithay::input::pointer::GrabStartData<Quilti>,
    )> {
        use smithay::reexports::wayland_server::Resource;
        let seat = smithay::input::Seat::<Quilti>::from_resource(seat)?;
        let pointer = seat.get_pointer()?;
        if !pointer.has_grab(serial) {
            return None;
        }
        let start = pointer.grab_start_data()?;
        let (focus, _) = start.focus.as_ref()?;
        if !focus.id().same_client_as(&surface.wl_surface().id()) {
            return None;
        }
        Some((pointer, start))
    }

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

    /// The serial must come from input the popup's client received: a press
    /// that is still held (click grab), or keyboard focus it has had since.
    fn popup_grab_allowed(
        &self,
        seat: &smithay::input::Seat<Quilti>,
        popup: &PopupSurface,
        serial: Serial,
    ) -> bool {
        use smithay::reexports::wayland_server::Resource;
        let client = popup.wl_surface().client();
        let same_client = |s: &WlSurface| s.client() == client;
        let pointer_ok = seat.get_pointer().is_some_and(|p| {
            p.has_grab(serial)
                && p.grab_start_data()
                    .and_then(|d| d.focus)
                    .is_some_and(|(s, _)| same_client(&s))
        });
        let keyboard_ok = seat.get_keyboard().is_some_and(|k| {
            k.current_focus()
                .and_then(|f| f.surface())
                .is_some_and(|s| same_client(&s))
                && k.last_enter()
                    .is_some_and(|enter| serial.is_no_older_than(&enter))
        });
        pointer_ok || keyboard_ok
    }

    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let output = self
            .window_for_surface(&root)
            .and_then(|w| self.space.outputs_for_element(&w).first().cloned())
            .or_else(|| self.active_output());
        let Some(output) = output else {
            return;
        };
        let Some(output_geo) = self.space.output_geometry(&output) else {
            return;
        };
        // Where the popup's root (a window or a layer surface such as a bar) sits.
        let root_loc = match self.window_for_surface(&root) {
            Some(window) => match self.space.element_geometry(&window) {
                Some(geo) => geo.loc,
                None => return,
            },
            None => {
                let map = smithay::desktop::layer_map_for_output(&output);
                let Some(layer) = map.layer_for_surface(&root, smithay::desktop::WindowSurfaceType::TOPLEVEL)
                else {
                    return;
                };
                match map.layer_geometry(layer) {
                    Some(geo) => output_geo.loc + geo.loc,
                    None => return,
                }
            }
        };
        let mut target = output_geo;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= root_loc;
        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}
