//! Window management glue: Smithay windows <-> the `quilti-layout` workspace.
//!
//! The layout decides where every window goes; this module tells clients
//! (configure: size + xdg states) and places them in the `Space`.

use std::collections::HashMap;

use quilti_layout::{FloatRules, Gaps, Layer, Rect, WindowId, WindowInfo, Workspace, should_float};
use smithay::{
    desktop::Window,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel, wayland_server::protocol::wl_surface::WlSurface,
    },
    wayland::{
        compositor::with_states,
        shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use crate::state::Quilti;

/// Window-management state that lives in [`Quilti`].
pub struct Shell {
    pub workspace: Workspace,
    pub float_rules: FloatRules,
    /// Toplevels that exist but are not in the `Space` (no buffer yet / unmapped).
    pub pending: Vec<Window>,
    /// Decisions and requests for windows that are not mapped yet.
    pub unmapped: HashMap<WindowId, Unmapped>,
    next_id: u64,
}

/// What we know about a window before it maps: whether it floats, and the
/// maximize/fullscreen state it asked for (e.g. `mpv --fs` before its first frame).
#[derive(Debug, Clone, Copy, Default)]
pub struct Unmapped {
    pub float: bool,
    pub maximized: bool,
    pub fullscreen: bool,
}

impl Default for Shell {
    fn default() -> Self {
        Shell {
            workspace: Workspace::new(Rect::default(), Gaps::default()),
            float_rules: FloatRules::default(),
            pending: Vec::new(),
            unmapped: HashMap::new(),
            next_id: 1,
        }
    }
}

impl Quilti {
    pub fn window_id(window: &Window) -> Option<WindowId> {
        window.user_data().get::<WindowId>().copied()
    }

    fn all_windows(&self) -> impl Iterator<Item = &Window> {
        self.space.elements().chain(self.shell.pending.iter())
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.all_windows()
            .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == surface))
            .cloned()
    }

    pub fn window_by_id(&self, id: WindowId) -> Option<Window> {
        self.all_windows()
            .find(|w| Self::window_id(w) == Some(id))
            .cloned()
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

    /// Keeps the workspace's area in sync with the primary output.
    pub fn output_changed(&mut self) {
        let Some(geo) = self.primary_output().and_then(|o| self.space.output_geometry(&o)) else {
            return;
        };
        let rect = Rect::new(geo.loc.x, geo.loc.y, geo.size.w, geo.size.h);
        self.shell.workspace.set_area(rect);
        self.shell.workspace.set_output(rect);
        self.apply_layout();
    }

    /// A new toplevel: give it an id; it joins the layout on its first commit.
    pub fn add_window(&mut self, window: Window) {
        let id = WindowId(self.shell.next_id);
        self.shell.next_id += 1;
        window.user_data().insert_if_missing(|| id);
        tracing::info!(id = id.0, "new toplevel");
        self.shell.pending.push(window);
    }

    /// The first (bufferless) commit: app id, parent and size limits are known
    /// now, so decide tiled vs floating and send the initial configure sized by
    /// a prediction. The window joins the real layout only when it maps, so a
    /// window that never draws neither takes space nor steals focus.
    pub fn place_new_window(&mut self, window: &Window) {
        let Some(id) = Self::window_id(window) else { return };
        let info = window_info(window);
        let float = should_float(&info, &self.shell.float_rules);
        let entry = self.shell.unmapped.entry(id).or_default();
        entry.float = float;
        let state = *entry;
        tracing::info!(id = id.0, app_id = info.app_id, float, "new window configured");
        if let Some(t) = window.toplevel() {
            let mut predicted = self.shell.workspace.clone();
            Self::join(&mut predicted, id, state);
            if let Some(p) = predicted.placements().into_iter().find(|p| p.id == id) {
                configure(
                    t,
                    p.rect,
                    p.layer,
                    true,
                    p.layer == Layer::Floating && state.float,
                );
            }
            if !t.is_initial_configure_sent() {
                t.send_configure();
            }
        }
    }

    /// Adds a window to a workspace with the state it asked for.
    fn join(ws: &mut Workspace, id: WindowId, state: Unmapped) {
        ws.add_window(id, state.float, None);
        if state.fullscreen {
            ws.set_fullscreen(id, true);
        } else if state.maximized {
            ws.set_maximized(id, true);
        }
    }

    /// Moves a pending window into the space and the layout once it has a buffer.
    pub fn map_if_ready(&mut self, window: &Window) {
        if !Self::has_buffer(window) {
            return;
        }
        let Some(pos) = self.shell.pending.iter().position(|w| w == window) else {
            return;
        };
        let window = self.shell.pending.remove(pos);
        let Some(id) = Self::window_id(&window) else {
            return;
        };
        let state = match self.shell.unmapped.remove(&id) {
            Some(state) => state,
            // A buffer without the initial bufferless commit: decide now.
            None => Unmapped {
                float: should_float(&window_info(&window), &self.shell.float_rules),
                ..Default::default()
            },
        };
        Self::join(&mut self.shell.workspace, id, state);
        self.space.map_element(window.clone(), (0, 0), false);
        if self.shell.workspace.is_floating(id) && state.float {
            let size = window.geometry().size;
            self.shell.workspace.center_floating(id, (size.w, size.h));
        }
        self.apply_layout();
    }

    /// Records a maximize/fullscreen request; applies it if the window is mapped.
    pub fn request_state(
        &mut self,
        surface: &ToplevelSurface,
        maximized: Option<bool>,
        fullscreen: Option<bool>,
    ) {
        let Some(id) = self.toplevel_id(surface) else {
            return;
        };
        if self.shell.workspace.contains(id) {
            if let Some(on) = fullscreen {
                self.shell.workspace.set_fullscreen(id, on);
            }
            if let Some(on) = maximized {
                self.shell.workspace.set_maximized(id, on);
            }
            self.apply_layout();
        } else {
            let entry = self.shell.unmapped.entry(id).or_default();
            if let Some(on) = fullscreen {
                entry.fullscreen = on;
            }
            if let Some(on) = maximized {
                entry.maximized = on;
            }
            // Already configured once: tell the client about the new state.
            if let Some(window) = self
                .window_for_surface(surface.wl_surface())
                .filter(|_| surface.is_initial_configure_sent())
            {
                self.place_new_window(&window);
                surface.send_pending_configure();
            }
        }
    }

    /// The client hid its window (e.g. minimised to tray). Per xdg-shell it must
    /// start over with a bufferless commit, which we answer with a fresh configure.
    pub fn unmap_by_client(&mut self, window: &Window) {
        let id = Self::window_id(window);
        tracing::info!(id = id.map(|i| i.0), "toplevel unmapped by client");
        self.space.unmap_elem(window);
        if let Some(id) = id {
            self.shell.workspace.remove_window(id);
            self.shell.unmapped.remove(&id);
        }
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
        self.shell.pending.push(window.clone());
        self.apply_layout();
    }

    pub fn remove_window(&mut self, surface: &WlSurface) {
        let Some(window) = self.window_for_surface(surface) else {
            return;
        };
        let id = Self::window_id(&window);
        tracing::info!(id = id.map(|i| i.0), "toplevel destroyed");
        self.shell.pending.retain(|w| w != &window);
        self.space.unmap_elem(&window);
        if let Some(id) = id {
            self.shell.workspace.remove_window(id);
            self.shell.unmapped.remove(&id);
        }
        self.apply_layout();
    }

    /// Pushes the workspace's placements to clients and the space: configure
    /// size and states, position, stacking order and keyboard focus.
    pub fn apply_layout(&mut self) {
        let placements = self.shell.workspace.placements();
        for p in &placements {
            let Some(window) = self.window_by_id(p.id) else {
                continue;
            };
            let Some(toplevel) = window.toplevel() else {
                continue;
            };
            // Dialogs and other always-floating windows keep the size they chose.
            let self_sized = p.layer == Layer::Floating && self.shell.workspace.is_always_float(p.id);
            configure(toplevel, p.rect, p.layer, p.focused, self_sized);
            if self.is_mapped(&window) {
                let geo = window.geometry();
                self.space.map_element(
                    window.clone(),
                    (p.rect.x - geo.loc.x, p.rect.y - geo.loc.y),
                    false,
                );
            }
        }
        for p in &placements {
            if let Some(window) = self.window_by_id(p.id).filter(|w| self.is_mapped(w)) {
                self.space.raise_element(&window, false);
            }
        }
        self.sync_keyboard_focus();
    }

    fn sync_keyboard_focus(&mut self) {
        let target = self
            .shell
            .workspace
            .focused()
            .and_then(|id| self.window_by_id(id))
            .filter(|w| self.is_mapped(w))
            .and_then(|w| w.toplevel().map(|t| t.wl_surface().clone()));
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if keyboard.current_focus() != target {
            keyboard.set_focus(self, target, smithay::utils::SERIAL_COUNTER.next_serial());
        }
    }

    /// Click to focus.
    pub fn focus_window(&mut self, window: &Window) {
        if let Some(id) = Self::window_id(window) {
            self.shell.workspace.focus(id);
            self.apply_layout();
        }
    }

    pub fn focused_window(&self) -> Option<Window> {
        self.shell
            .workspace
            .focused()
            .and_then(|id| self.window_by_id(id))
    }

    pub fn window_title_and_app_id(window: &Window) -> (String, String) {
        let info = window_info(window);
        (info.title, info.app_id)
    }

    pub fn toplevel_id(&self, toplevel: &ToplevelSurface) -> Option<WindowId> {
        self.window_for_surface(toplevel.wl_surface())
            .and_then(|w| Self::window_id(&w))
    }
}

/// Sets a toplevel's pending size and states for a placement and sends a
/// configure if anything changed.
fn configure(toplevel: &ToplevelSurface, rect: Rect, layer: Layer, focused: bool, self_sized: bool) {
    use xdg_toplevel::State;
    toplevel.with_pending_state(|s| {
        s.size = if self_sized {
            None
        } else {
            Some((rect.w, rect.h).into())
        };
        let tiled = layer == Layer::Tiled;
        for st in [
            State::TiledLeft,
            State::TiledRight,
            State::TiledTop,
            State::TiledBottom,
        ] {
            if tiled {
                s.states.set(st);
            } else {
                s.states.unset(st);
            }
        }
        let mut flag = |st, on: bool| {
            if on {
                s.states.set(st);
            } else {
                s.states.unset(st);
            }
        };
        flag(State::Maximized, layer == Layer::Maximized);
        flag(State::Fullscreen, layer == Layer::Fullscreen);
        flag(State::Activated, focused);
    });
    if toplevel.is_initial_configure_sent() {
        toplevel.send_pending_configure();
    }
}

/// What the layout needs to know about a toplevel to place it.
pub fn window_info(window: &Window) -> WindowInfo {
    let Some(t) = window.toplevel() else {
        return WindowInfo::default();
    };
    let (title, app_id, has_parent) = with_states(t.wl_surface(), |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|d| d.lock().ok())
            .map(|d| {
                (
                    d.title.clone().unwrap_or_default(),
                    d.app_id.clone().unwrap_or_default(),
                    d.parent.is_some(),
                )
            })
            .unwrap_or_default()
    });
    let (min, max) = with_states(t.wl_surface(), |states| {
        let mut cached = states
            .cached_state
            .get::<smithay::wayland::shell::xdg::SurfaceCachedState>();
        let c = cached.current();
        (c.min_size, c.max_size)
    });
    let size =
        |s: smithay::utils::Size<i32, smithay::utils::Logical>| (s.w > 0 || s.h > 0).then_some((s.w, s.h));
    WindowInfo {
        app_id,
        title,
        has_parent,
        modal: false,
        min_size: size(min),
        max_size: size(max),
    }
}
