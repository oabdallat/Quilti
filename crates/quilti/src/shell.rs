//! Window management glue: Smithay windows <-> the `quilti-layout` desktop.
//!
//! The layout decides where every window goes; this module tells clients
//! (configure: size + xdg states) and keeps the `Space` showing exactly the
//! visible windows of the current workspace.

use std::collections::HashMap;

use quilti_layout::{
    FloatRules, Gaps, Layer, Placement, Rect, WindowId, WindowInfo, Workspace, should_float,
};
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
    /// Every output's nine workspaces (and windows parked while there is none).
    pub screens: quilti_layout::Screens,
    pub float_rules: FloatRules,
    /// Every toplevel we know, mapped or not.
    pub windows: Vec<Window>,
    /// Decisions and requests for windows that are not mapped yet.
    pub unmapped: HashMap<WindowId, Unmapped>,
    /// Windows using server-side decorations (we draw their title bar).
    pub ssd: std::collections::HashSet<WindowId>,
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
            screens: quilti_layout::Screens::new(Gaps::default()),
            float_rules: FloatRules::default(),
            windows: Vec::new(),
            unmapped: HashMap::new(),
            ssd: Default::default(),
            next_id: 1,
        }
    }
}

impl Quilti {
    pub fn window_id(window: &Window) -> Option<WindowId> {
        window.user_data().get::<WindowId>().copied()
    }

    /// The visible workspace of the focused output.
    pub fn ws(&mut self) -> &mut Workspace {
        self.shell.screens.active_desktop_mut().current()
    }

    pub fn ws_ref(&self) -> &Workspace {
        self.shell.screens.active_desktop().current_ref()
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.shell
            .windows
            .iter()
            .find(|w| window_surface(w).as_ref() == Some(surface))
            .cloned()
    }

    pub fn window_by_id(&self, id: WindowId) -> Option<Window> {
        self.shell
            .windows
            .iter()
            .find(|w| Self::window_id(w) == Some(id))
            .cloned()
    }

    /// Mapped = the client has shown it and it is part of the layout (on any workspace).
    pub fn is_mapped(&self, window: &Window) -> bool {
        Self::window_id(window).is_some_and(|id| self.shell.screens.contains(id))
    }

    pub fn has_buffer(window: &Window) -> bool {
        window_surface(window).is_some_and(|s| {
            smithay::backend::renderer::utils::with_renderer_surface_state(&s, |s| s.buffer().is_some())
                .unwrap_or(false)
        })
    }

    /// Keeps the workspaces' area in sync with the primary output.
    /// Outputs appeared, vanished, moved or changed size: bring the layout's
    /// outputs in line with the space's.
    pub fn output_changed(&mut self) {
        let outputs: Vec<(String, Rect)> = self
            .space
            .outputs()
            .filter_map(|o| {
                let geo = self.space.output_geometry(o)?;
                Some((o.name(), Rect::new(geo.loc.x, geo.loc.y, geo.size.w, geo.size.h)))
            })
            .collect();
        let gone: Vec<String> = self
            .shell
            .screens
            .outputs()
            .filter(|n| !outputs.iter().any(|(o, _)| o == n))
            .map(String::from)
            .collect();
        for name in gone {
            self.shell.screens.remove_output(&name);
        }
        for (name, rect) in outputs {
            // Adds new outputs; updates the rectangle of known ones.
            self.shell.screens.add_output(&name, rect);
        }
        // Bars' exclusive zones shrink each tiling area (also applies the layout).
        self.arrange_layers();
    }

    /// A new toplevel: give it an id; it joins the layout when it maps.
    pub fn add_window(&mut self, window: Window) {
        let id = WindowId(self.shell.next_id);
        self.shell.next_id += 1;
        window.user_data().insert_if_missing(|| id);
        tracing::info!(id = id.0, "new toplevel");
        self.shell.windows.push(window);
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
            let mut predicted = self.ws_ref().clone();
            Self::join(&mut predicted, id, state);
            if let Some(p) = predicted.placements().into_iter().find(|p| p.id == id) {
                let content = self.content_rect(id, p.rect, p.layer, predicted.in_stack(id));
                configure(
                    t,
                    content,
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

    /// Puts a window into the layout once it has a buffer.
    pub fn map_if_ready(&mut self, window: &Window) {
        if !Self::has_buffer(window) || self.is_mapped(window) {
            return;
        }
        let Some(id) = Self::window_id(window) else { return };
        let state = match self.shell.unmapped.remove(&id) {
            Some(state) => state,
            // A buffer without the initial bufferless commit: decide now.
            None => Unmapped {
                float: should_float(&window_info(window), &self.shell.float_rules),
                ..Default::default()
            },
        };
        Self::join(self.ws(), id, state);
        if self.ws_ref().is_floating(id) && state.float {
            let size = window.geometry().size;
            // The frame includes our title bar above the content.
            let bar = if self.shell.ssd.contains(&id) {
                quilti_layout::TAB_BAR_HEIGHT
            } else {
                0
            };
            self.ws().center_floating(id, (size.w, size.h + bar));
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
        let Some(window) = self.window_for_surface(surface.wl_surface()) else {
            return;
        };
        let Some(id) = Self::window_id(&window) else {
            return;
        };
        let desktop = self.shell.screens.desktop_of_mut(id);
        if let Some((i, desktop)) = desktop.and_then(|d| Some((d.workspace_of(id)?, d))) {
            let ws = desktop.workspace_mut(i);
            if let Some(on) = fullscreen {
                ws.set_fullscreen(id, on);
            }
            if let Some(on) = maximized {
                ws.set_maximized(id, on);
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
            if surface.is_initial_configure_sent() {
                self.place_new_window(&window);
                surface.send_pending_configure();
            }
        }
    }

    /// The client hid its window (e.g. minimised to tray). It must start over
    /// with a bufferless commit, which gets a fresh configure.
    pub fn unmap_by_client(&mut self, window: &Window) {
        let id = Self::window_id(window);
        tracing::info!(id = id.map(|i| i.0), "toplevel unmapped by client");
        if let Some(id) = id {
            self.shell.screens.remove_window(id);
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
        self.apply_layout();
    }

    pub fn remove_window(&mut self, surface: &WlSurface) {
        let Some(window) = self.window_for_surface(surface) else {
            return;
        };
        let id = Self::window_id(&window);
        tracing::info!(id = id.map(|i| i.0), "toplevel destroyed");
        self.shell.windows.retain(|w| w != &window);
        self.space.unmap_elem(&window);
        if let Some(id) = id {
            self.shell.screens.remove_window(id);
            self.shell.unmapped.remove(&id);
        }
        self.apply_layout();
    }

    /// Pushes the visible workspace's placements to clients and the space:
    /// configure size and states, position, stacking order, which windows are
    /// shown at all, and keyboard focus.
    pub fn apply_layout(&mut self) {
        // Every output shows its current workspace; only the focused output's
        // focused window is "activated".
        let active = self.shell.screens.active_output().map(String::from);
        let mut placements: Vec<(Placement, bool)> = Vec::new();
        for (name, _, desktop) in self.shell.screens.iter() {
            let ws = desktop.current_ref();
            for mut p in ws.placements() {
                p.focused &= active.as_deref() == Some(name);
                placements.push((p, ws.is_always_float(p.id) && p.layer == Layer::Floating));
            }
        }
        let visible: Vec<WindowId> = placements
            .iter()
            .filter(|(p, _)| p.layer != Layer::Hidden)
            .map(|(p, _)| p.id)
            .collect();
        // Hide windows that are not on screen (other workspaces, inactive tabs).
        let shown: Vec<Window> = self.space.elements().cloned().collect();
        for w in shown {
            if self.xwayland.overlays.contains(&w) {
                continue;
            }
            if !Self::window_id(&w).is_some_and(|id| visible.contains(&id)) {
                self.space.unmap_elem(&w);
            }
        }
        for (p, self_sized) in &placements {
            let Some(window) = self.window_by_id(p.id) else {
                continue;
            };
            // Dialogs and other always-floating windows keep the size they chose.
            let stacked = self.in_stack_anywhere(p.id);
            let content = self.content_rect(p.id, p.rect, p.layer, stacked);
            if let Some(toplevel) = window.toplevel() {
                configure(toplevel, content, p.layer, p.focused, *self_sized);
            } else if let Some(x11) = window.x11_surface() {
                configure_x11(x11, content, p.layer, p.focused, *self_sized);
            }
            if p.layer != Layer::Hidden {
                let geo = window.geometry();
                self.space.map_element(
                    window.clone(),
                    (content.x - geo.loc.x, content.y - geo.loc.y),
                    false,
                );
            }
        }
        for (p, _) in placements.iter().filter(|(p, _)| p.layer != Layer::Hidden) {
            if let Some(window) = self.window_by_id(p.id) {
                self.space.raise_element(&window, false);
            }
        }
        // X11 menus and tooltips stay above everything, for input too.
        for w in self.xwayland.overlays.clone() {
            self.space.raise_element(&w, false);
        }
        // The focused output's windows go on top (where outputs overlap).
        if let Some(id) = self.ws_ref().focused()
            && let Some(window) = self.window_by_id(id)
            && self.space.elements().any(|w| w == &window)
        {
            self.space.raise_element(&window, false);
        }
        self.sync_keyboard_focus();
        self.queue_redraw();
    }

    /// Whether `id` is a tab of a stack, on whichever output it lives.
    fn in_stack_anywhere(&self, id: WindowId) -> bool {
        self.shell
            .screens
            .iter()
            .any(|(_, _, d)| d.current_ref().contains(id) && d.current_ref().in_stack(id))
            || self.ws_ref().in_stack(id)
    }

    fn sync_keyboard_focus(&mut self) {
        use crate::focus::KbFocus;
        let lock = self.is_locked().then(|| {
            self.active_output()
                .and_then(|o| self.lock_surface(&o))
                .map(KbFocus::Wl)
        });
        let target = lock.unwrap_or_else(|| {
            self.layer_keyboard_target().map(KbFocus::Wl).or_else(|| {
                self.ws_ref()
                    .focused()
                    .and_then(|id| self.window_by_id(id))
                    .and_then(|w| window_focus(&w))
            })
        });
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if keyboard.current_focus() != target {
            keyboard.set_focus(self, target, smithay::utils::SERIAL_COUNTER.next_serial());
        }
    }

    /// Whether we draw a title bar for this window: it asked for server-side
    /// decorations, isn't a tab of a stack, and isn't fullscreen.
    pub fn has_title_bar(&self, id: WindowId, layer: Layer) -> bool {
        self.shell.ssd.contains(&id)
            && matches!(layer, Layer::Tiled | Layer::Floating | Layer::Maximized)
            && !self.in_stack_anywhere(id)
    }

    /// The part of a placement the client draws in (below our title bar).
    fn content_rect(&self, id: WindowId, rect: Rect, layer: Layer, stacked: bool) -> Rect {
        let bar = quilti_layout::TAB_BAR_HEIGHT;
        if self.shell.ssd.contains(&id)
            && matches!(layer, Layer::Tiled | Layer::Floating | Layer::Maximized)
            && !stacked
            && rect.h > bar
        {
            Rect::new(rect.x, rect.y + bar, rect.w, rect.h - bar)
        } else {
            rect
        }
    }

    /// Click to focus.
    pub fn focus_window(&mut self, window: &Window) {
        if let Some(id) = Self::window_id(window) {
            self.ws().focus(id);
            self.apply_layout();
        }
    }

    pub fn focused_window(&self) -> Option<Window> {
        self.ws_ref().focused().and_then(|id| self.window_by_id(id))
    }

    pub fn window_title_and_app_id(window: &Window) -> (String, String) {
        let info = window_info(window);
        (info.title, info.app_id)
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
        let tiled = matches!(layer, Layer::Tiled | Layer::Hidden);
        let mut flag = |st, on: bool| {
            if on {
                s.states.set(st);
            } else {
                s.states.unset(st);
            }
        };
        for st in [
            State::TiledLeft,
            State::TiledRight,
            State::TiledTop,
            State::TiledBottom,
        ] {
            flag(st, tiled);
        }
        flag(State::Maximized, layer == Layer::Maximized);
        flag(State::Fullscreen, layer == Layer::Fullscreen);
        flag(State::Activated, focused);
    });
    if toplevel.is_initial_configure_sent() {
        toplevel.send_pending_configure();
    }
}

/// The Wayland surface of a window (an X11 window's once XWayland associated it).
pub fn window_surface(window: &Window) -> Option<WlSurface> {
    use smithay::wayland::seat::WaylandFocus;
    window.wl_surface().map(std::borrow::Cow::into_owned)
}

/// What the keyboard focuses for this window.
pub fn window_focus(window: &Window) -> Option<crate::focus::KbFocus> {
    use crate::focus::KbFocus;
    if let Some(x) = window.x11_surface() {
        // Not before XWayland tied it to a surface (keys would go nowhere).
        return x
            .wl_surface()
            .is_some()
            .then(|| KbFocus::X11(Box::new(x.clone())));
    }
    window.toplevel().map(|t| KbFocus::Wl(t.wl_surface().clone()))
}

/// Asks a window to close (xdg close, or WM_DELETE_WINDOW for X11).
pub fn close_window(window: &Window) {
    if let Some(t) = window.toplevel() {
        t.send_close();
    } else if let Some(x) = window.x11_surface()
        && let Err(err) = x.close()
    {
        tracing::warn!(?err, "closing X11 window");
    }
}

/// Places an X11 window: geometry plus the EWMH states.
fn configure_x11(
    x: &smithay::xwayland::X11Surface,
    rect: Rect,
    layer: Layer,
    focused: bool,
    self_sized: bool,
) {
    let size = if self_sized {
        x.geometry().size
    } else {
        (rect.w, rect.h).into()
    };
    let geo = smithay::utils::Rectangle::new((rect.x, rect.y).into(), size);
    let _ = x.set_maximized(layer == Layer::Maximized);
    let _ = x.set_fullscreen(layer == Layer::Fullscreen);
    let _ = x.set_activated(focused);
    if x.geometry() != geo
        && let Err(err) = x.configure(geo)
    {
        tracing::debug!(?err, "configuring X11 window");
    }
}

/// What the layout needs to know about an X11 window to place it.
fn x11_window_info(x: &smithay::xwayland::X11Surface) -> WindowInfo {
    use smithay::xwayland::xwm::WmWindowType as T;
    let size = |s: Option<smithay::utils::Size<i32, smithay::utils::Logical>>| {
        s.filter(|s| s.w > 0 || s.h > 0).map(|s| (s.w, s.h))
    };
    let kind_floats = matches!(
        x.window_type(),
        Some(T::Dialog | T::Utility | T::Toolbar | T::Splash | T::Menu | T::PopupMenu | T::DropdownMenu)
    );
    WindowInfo {
        app_id: x.class(),
        title: x.title(),
        has_parent: x.is_transient_for().is_some() || kind_floats,
        modal: x.is_modal(),
        min_size: size(x.min_size()),
        max_size: size(x.max_size()),
    }
}

/// What the layout needs to know about a toplevel to place it.
pub fn window_info(window: &Window) -> WindowInfo {
    if let Some(x) = window.x11_surface() {
        return x11_window_info(x);
    }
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
