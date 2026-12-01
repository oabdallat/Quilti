//! xdg-decoration: we prefer drawing title bars ourselves (server-side), so
//! tiled KDE/Qt apps look uniform and can be dragged by their title bar.

use smithay::{
    reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
    wayland::shell::xdg::{ToplevelSurface, decoration::XdgDecorationHandler},
};

use crate::state::Quilti;

impl Quilti {
    fn set_server_side(&mut self, toplevel: &ToplevelSurface) {
        if !self.title_bars {
            toplevel.with_pending_state(|s| s.decoration_mode = Some(Mode::ClientSide));
            if toplevel.is_initial_configure_sent() {
                toplevel.send_pending_configure();
            }
            return;
        }
        toplevel.with_pending_state(|s| s.decoration_mode = Some(Mode::ServerSide));
        if let Some(id) = self
            .window_for_surface(toplevel.wl_surface())
            .and_then(|w| Self::window_id(&w))
        {
            self.shell.ssd.insert(id);
        }
        if toplevel.is_initial_configure_sent() {
            self.apply_layout();
            toplevel.send_pending_configure();
        }
    }
}

impl XdgDecorationHandler for Quilti {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        self.set_server_side(&toplevel);
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, _mode: Mode) {
        // The compositor decides; we always draw title bars for windows that ask.
        self.set_server_side(&toplevel);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        self.set_server_side(&toplevel);
    }

    fn decoration_destroyed(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|s| s.decoration_mode = None);
        if let Some(id) = self
            .window_for_surface(toplevel.wl_surface())
            .and_then(|w| Self::window_id(&w))
        {
            self.shell.ssd.remove(&id);
            self.apply_layout();
        }
    }
}
