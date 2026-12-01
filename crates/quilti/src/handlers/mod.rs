//! Smithay protocol handler trait impls. Each protocol Smithay implements for us
//! needs a small trait impl telling it where its state lives and what to do on
//! the few events that need compositor policy.

pub mod capture;
mod compositor;
mod decoration;
mod dmabuf;
mod layer_shell;
pub mod protocols;
pub mod session_lock;
mod xdg_shell;

use smithay::{
    input::{
        Seat, SeatHandler, SeatState,
        dnd::{DnDGrab, DndGrabHandler, GrabType, Source},
        pointer::{CursorImageStatus, Focus},
    },
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::Serial,
    wayland::{
        output::OutputHandler,
        selection::{
            SelectionHandler,
            data_device::{DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler, set_data_device_focus},
        },
    },
};

use crate::state::Quilti;

impl SeatHandler for Quilti {
    type KeyboardFocus = crate::focus::KbFocus;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Quilti> {
        &mut self.seat_state
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor_status = image;
        self.queue_redraw();
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&crate::focus::KbFocus>) {
        let dh = &self.display_handle;
        let client = focused
            .and_then(|f| f.surface())
            .and_then(|s| dh.get_client(s.id()).ok());
        set_data_device_focus(dh, seat, client);
    }
}

impl SelectionHandler for Quilti {
    type SelectionUserData = ();

    /// A Wayland app copied something: offer it to X11 apps too.
    fn new_selection(
        &mut self,
        ty: smithay::wayland::selection::SelectionTarget,
        source: Option<smithay::wayland::selection::SelectionSource>,
        _seat: Seat<Self>,
    ) {
        if let Some(wm) = self.xwayland.wm.as_mut()
            && let Err(err) = wm.new_selection(ty, source.map(|s| s.mime_types()))
        {
            tracing::warn!(?err, ?ty, "offering the clipboard to X11");
        }
    }

    /// A Wayland app pastes what an X11 app copied.
    fn send_selection(
        &mut self,
        ty: smithay::wayland::selection::SelectionTarget,
        mime_type: String,
        fd: std::os::fd::OwnedFd,
        _seat: Seat<Self>,
        _user_data: &(),
    ) {
        if let Some(wm) = self.xwayland.wm.as_mut()
            && let Err(err) = wm.send_selection(ty, mime_type, fd)
        {
            tracing::warn!(?err, "reading the X11 clipboard");
        }
    }
}

impl DataDeviceHandler for Quilti {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.data_device_state
    }
}

impl DndGrabHandler for Quilti {}

impl WaylandDndGrabHandler for Quilti {
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        _icon: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        type_: GrabType,
    ) {
        match type_ {
            GrabType::Pointer => {
                let Some(ptr) = seat.get_pointer() else {
                    source.cancel();
                    return;
                };
                let Some(start_data) = ptr.grab_start_data() else {
                    source.cancel();
                    return;
                };
                let grab = DnDGrab::new_pointer(&self.display_handle, start_data, source, seat);
                ptr.set_grab(self, grab, serial, Focus::Keep);
            }
            GrabType::Touch => source.cancel(),
        }
    }
}

impl OutputHandler for Quilti {}

impl smithay::wayland::pointer_constraints::PointerConstraintsHandler for Quilti {}

smithay::delegate_dispatch2!(Quilti);
