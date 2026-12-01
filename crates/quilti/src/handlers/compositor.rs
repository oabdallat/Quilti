use smithay::{
    backend::renderer::utils::on_commit_buffer_handler,
    reexports::wayland_server::{
        Client,
        protocol::{wl_buffer, wl_surface::WlSurface},
    },
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_parent, is_sync_subsurface,
        },
        shm::{ShmHandler, ShmState},
    },
};

use crate::state::{ClientState, Quilti};

impl CompositorHandler for Quilti {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        // Every client we accept is inserted with `ClientState`, but be defensive.
        match client.get_data::<ClientState>() {
            Some(data) => &data.compositor_state,
            None => {
                static FALLBACK: std::sync::OnceLock<CompositorClientState> = std::sync::OnceLock::new();
                FALLBACK.get_or_init(CompositorClientState::default)
            }
        }
    }

    /// A surface going away (a closed menu, a dead locker) changes the screen.
    fn destroyed(&mut self, _surface: &WlSurface) {
        self.queue_redraw();
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.queue_redraw();
        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            if let Some(window) = self.window_for_surface(&root) {
                window.on_commit();
            }
        }
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        // The locker drew: it takes the pointer even if the mouse never moves.
        if self.is_lock_surface(&root) {
            self.refocus_pointer_soon();
        }
        if self.layer_commit(&root) {
            return;
        }
        self.xdg_commit(surface);
    }
}

impl BufferHandler for Quilti {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

impl ShmHandler for Quilti {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}
