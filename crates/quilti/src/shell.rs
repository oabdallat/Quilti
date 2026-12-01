//! Window management glue: Smithay `Window`s <-> Quilti window ids and placement.
//!
//! Phase 1 policy: every window fills the primary output. Phase 2 replaces
//! `arrange` with placements computed by `quilti-layout`.

use smithay::{
    desktop::Window,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel, wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Rectangle},
    wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData},
};

use crate::state::Quilti;

/// Stable id for a toplevel window, shared with IPC and the layout model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub u64);

/// Windows that exist but haven't attached a buffer yet.
#[derive(Default)]
pub struct PendingWindows(pub Vec<Window>);

impl Quilti {
    pub fn window_id(window: &Window) -> Option<WindowId> {
        window.user_data().get::<WindowId>().copied()
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.space
            .elements()
            .chain(self.pending.0.iter())
            .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == surface))
            .cloned()
    }

    /// The area windows may occupy on the primary output.
    pub fn work_area(&self) -> Option<Rectangle<i32, Logical>> {
        let output = self.primary_output()?;
        self.space.output_geometry(&output)
    }

    /// Registers a new toplevel; it becomes visible once it commits a buffer.
    pub fn add_window(&mut self, window: Window) {
        let id = WindowId(self.next_window_id);
        self.next_window_id += 1;
        window.user_data().insert_if_missing(|| id);
        self.prepare_toplevel(&window);
        tracing::info!(id = id.0, "new toplevel");
        self.pending.0.push(window);
    }

    /// Sets the pending configure state a window gets before it maps.
    fn prepare_toplevel(&self, window: &Window) {
        if let (Some(toplevel), Some(area)) = (window.toplevel(), self.work_area()) {
            toplevel.with_pending_state(|s| {
                s.size = Some(area.size);
                s.states.set(xdg_toplevel::State::Maximized);
            });
        }
    }

    pub fn is_mapped(&self, window: &Window) -> bool {
        self.space.elements().any(|w| w == window)
    }

    pub fn has_buffer(window: &Window) -> bool {
        window.toplevel().is_some_and(|t| {
            smithay::backend::renderer::utils::with_renderer_surface_state(t.wl_surface(), |s| {
                s.buffer().is_some()
            })
            .unwrap_or(false)
        })
    }

    /// Moves a pending window into the space once it has content, or back out of
    /// it when the client unmapped it by attaching a null buffer.
    pub fn map_if_ready(&mut self, window: &Window) {
        let has_buffer = Self::has_buffer(window);
        let Some(pos) = self.pending.0.iter().position(|w| w == window) else {
            return;
        };
        if !has_buffer {
            return;
        }
        let window = self.pending.0.remove(pos);
        let loc = self.work_area().map(|a| a.loc).unwrap_or_default();
        self.space.map_element(window.clone(), loc, true);
        self.focus_window(Some(&window));
    }

    /// The client hid its window (e.g. minimised to tray). Per xdg-shell it must
    /// start over with a bufferless commit, which we answer with a fresh configure.
    pub fn unmap_by_client(&mut self, window: &Window) {
        tracing::info!(
            id = Self::window_id(window).map(|i| i.0),
            "toplevel unmapped by client"
        );
        self.space.unmap_elem(window);
        if let Some(t) = window.toplevel() {
            with_states(t.wl_surface(), |states| {
                if let Some(mut data) = states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|d| d.lock().ok())
                {
                    data.initial_configure_sent = false;
                }
            });
        }
        self.prepare_toplevel(window);
        self.pending.0.push(window.clone());
        let next = self.space.elements().last().cloned();
        self.focus_window(next.as_ref());
    }

    pub fn remove_window(&mut self, surface: &WlSurface) {
        self.pending
            .0
            .retain(|w| w.toplevel().is_some_and(|t| t.wl_surface() != surface));
        let Some(window) = self.window_for_surface(surface) else {
            return;
        };
        tracing::info!(id = Self::window_id(&window).map(|i| i.0), "toplevel destroyed");
        self.space.unmap_elem(&window);
        let next = self.space.elements().last().cloned();
        self.focus_window(next.as_ref());
    }

    /// Re-applies the phase-1 policy (fill the output) after an output change.
    pub fn arrange(&mut self) {
        let Some(area) = self.work_area() else { return };
        let windows: Vec<Window> = self.space.elements().cloned().collect();
        for window in windows {
            self.space.map_element(window.clone(), area.loc, false);
            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|s| s.size = Some(area.size));
                toplevel.send_pending_configure();
            }
        }
    }

    /// Gives keyboard focus to `window` (or nothing), raising it and updating the
    /// activated state of every window.
    pub fn focus_window(&mut self, window: Option<&Window>) {
        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        if let Some(window) = window {
            self.space.raise_element(window, true);
        }
        for w in self.space.elements() {
            w.set_activated(Some(w) == window);
            if let Some(t) = w.toplevel() {
                t.send_pending_configure();
            }
        }
        let surface = window.and_then(|w| w.toplevel()).map(|t| t.wl_surface().clone());
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, surface, serial);
        }
    }

    pub fn focused_window(&self) -> Option<Window> {
        let focus = self.seat.get_keyboard()?.current_focus()?;
        self.window_for_surface(&focus)
    }

    pub fn window_title_and_app_id(window: &Window) -> (String, String) {
        window
            .toplevel()
            .map(|t| {
                with_states(t.wl_surface(), |states| {
                    states
                        .data_map
                        .get::<XdgToplevelSurfaceData>()
                        .and_then(|d| d.lock().ok())
                        .map(|d| {
                            (
                                d.title.clone().unwrap_or_default(),
                                d.app_id.clone().unwrap_or_default(),
                            )
                        })
                        .unwrap_or_default()
                })
            })
            .unwrap_or_default()
    }
}
