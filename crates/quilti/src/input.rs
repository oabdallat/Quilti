//! Turning backend input events into compositor actions or client input.

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent, KeyState,
        KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    input::{
        keyboard::FilterResult,
        pointer::{AxisFrame, ButtonEvent, Focus, MotionEvent, RelativeMotionEvent},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};

use quilti_layout::Direction;

use crate::{
    bindings::{Binding, Mods},
    state::Quilti,
};

/// Remembers which key presses the compositor intercepted, so exactly those
/// releases are swallowed and every other release reaches the client.
#[derive(Debug, Default)]
pub struct KeyTracker {
    intercepted: std::collections::HashSet<u32>,
}

impl KeyTracker {
    pub fn press(&mut self, code: u32, intercepted: bool) {
        if intercepted {
            self.intercepted.insert(code);
        } else {
            self.intercepted.remove(&code);
        }
    }

    /// True if this release belongs to an intercepted press.
    pub fn release(&mut self, code: u32) -> bool {
        self.intercepted.remove(&code)
    }
}

/// Which part of our decorations was hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecorHit {
    Title(quilti_layout::WindowId),
    Close(quilti_layout::WindowId),
    Tab(quilti_layout::WindowId),
}

/// Something the compositor does in response to a key binding or IPC request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Run a shell command.
    Spawn(String),
    Terminal,
    Quit,
    Focus(Direction),
    Move(Direction),
    ToggleOrientation,
    ToggleFloating,
    ToggleTiling,
    Maximize,
    Fullscreen,
    Close,
    /// Switch to workspace (0-based).
    Workspace(usize),
    MoveToWorkspace(usize),
    LastWorkspace,
    MoveToLastWorkspace,
    NextWorkspace,
    PrevWorkspace,
    MoveToNextWorkspace,
    MoveToPrevWorkspace,
    ToggleStacking,
    SwapMode,
    /// Keyboard resize mode; `grow` (Super+R) or shrink (Super+Shift+R).
    ResizeMode {
        grow: bool,
    },
}

/// Keyboard modes entered with Super+R / Super+X.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyMode {
    #[default]
    Normal,
    Resize {
        grow: bool,
    },
    Swap {
        source: quilti_layout::WindowId,
    },
}

/// What a key press does once the keyboard handler has returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCmd {
    Action(Action),
    ModeDir(Direction),
    ModeConfirm,
    ModeCancel,
    /// Swallowed (a mode is active), nothing else to do.
    Swallow,
    /// Ctrl+Alt+Fn: switch virtual terminal.
    Vt(i32),
}

impl Action {
    /// Parses an IPC action name such as `focus_left` or `toggle_tiling`.
    pub fn parse(name: &str) -> Option<Action> {
        let dir = |d: &str| match d {
            "left" => Some(Direction::Left),
            "right" => Some(Direction::Right),
            "up" => Some(Direction::Up),
            "down" => Some(Direction::Down),
            _ => None,
        };
        if let Some(cmd) = name.strip_prefix("spawn ") {
            return Some(Action::Spawn(cmd.trim().to_string()));
        }
        Some(match name {
            "terminal" => Action::Terminal,
            "quit" => Action::Quit,
            "toggle_orientation" => Action::ToggleOrientation,
            "toggle_floating" => Action::ToggleFloating,
            "toggle_tiling" => Action::ToggleTiling,
            "maximize" => Action::Maximize,
            "fullscreen" => Action::Fullscreen,
            "close" => Action::Close,
            "last_workspace" => Action::LastWorkspace,
            "move_to_last_workspace" => Action::MoveToLastWorkspace,
            "next_workspace" => Action::NextWorkspace,
            "prev_workspace" => Action::PrevWorkspace,
            "move_to_next_workspace" => Action::MoveToNextWorkspace,
            "move_to_prev_workspace" => Action::MoveToPrevWorkspace,
            "toggle_stacking" => Action::ToggleStacking,
            "swap_mode" => Action::SwapMode,
            "resize_mode" => Action::ResizeMode { grow: true },
            "resize_mode_inward" => Action::ResizeMode { grow: false },
            other => {
                let ws_num = |n: &str| {
                    n.parse::<usize>()
                        .ok()
                        .filter(|n| (1..=9).contains(n))
                        .map(|n| n - 1)
                };
                if let Some(n) = other.strip_prefix("move_to_workspace_") {
                    Action::MoveToWorkspace(ws_num(n)?)
                } else if let Some(n) = other.strip_prefix("workspace_") {
                    Action::Workspace(ws_num(n)?)
                } else if let Some(d) = other.strip_prefix("focus_") {
                    Action::Focus(dir(d)?)
                } else {
                    Action::Move(dir(other.strip_prefix("move_")?)?)
                }
            }
        })
    }
}

/// COSMIC's default bindings. Nested inside another desktop the host grabs
/// Super combinations, so `nested` swaps Super for Alt.
/// Ctrl+Alt+F1…F12 arrive as `XF86Switch_VT_n` keysyms: the VT to switch to.
pub fn vt_for_keysym(sym: smithay::input::keyboard::Keysym) -> Option<i32> {
    use smithay::input::keyboard::xkb;
    let first = xkb::keysym_from_name("XF86Switch_VT_1", xkb::KEYSYM_NO_FLAGS).raw();
    let n = sym.raw().checked_sub(first)?;
    (n < 12).then_some(n as i32 + 1)
}

/// Keyboard resize step, in logical px.
pub const RESIZE_STEP: i32 = 32;

pub fn default_bindings(nested: bool) -> Vec<(Binding, Action)> {
    use Direction::*;
    let mut table: Vec<(String, Action)> = vec![
        ("Super+T".into(), Action::Terminal),
        ("Super+Alt+Escape".into(), Action::Quit),
        ("Super+O".into(), Action::ToggleOrientation),
        ("Super+G".into(), Action::ToggleFloating),
        ("Super+Y".into(), Action::ToggleTiling),
        ("Super+M".into(), Action::Maximize),
        ("Super+F11".into(), Action::Fullscreen),
        ("Super+Q".into(), Action::Close),
        ("Super+S".into(), Action::ToggleStacking),
        ("Super+X".into(), Action::SwapMode),
        ("Super+R".into(), Action::ResizeMode { grow: true }),
        ("Super+Shift+R".into(), Action::ResizeMode { grow: false }),
        ("Super+0".into(), Action::LastWorkspace),
        ("Super+Shift+0".into(), Action::MoveToLastWorkspace),
    ];
    for n in 1..=9 {
        table.push((format!("Super+{n}"), Action::Workspace(n - 1)));
        table.push((format!("Super+Shift+{n}"), Action::MoveToWorkspace(n - 1)));
    }
    for key in ["Left", "Up", "H", "K"] {
        table.push((format!("Super+Ctrl+{key}"), Action::PrevWorkspace));
        table.push((format!("Super+Shift+Ctrl+{key}"), Action::MoveToPrevWorkspace));
    }
    for key in ["Right", "Down", "L", "J"] {
        table.push((format!("Super+Ctrl+{key}"), Action::NextWorkspace));
        table.push((format!("Super+Shift+Ctrl+{key}"), Action::MoveToNextWorkspace));
    }
    for (keys, d) in [("Left", Left), ("Right", Right), ("Up", Up), ("Down", Down)] {
        table.push((format!("Super+{keys}"), Action::Focus(d)));
        table.push((format!("Super+Shift+{keys}"), Action::Move(d)));
    }
    for (key, d) in [("H", Left), ("J", Down), ("K", Up), ("L", Right)] {
        table.push((format!("Super+{key}"), Action::Focus(d)));
        table.push((format!("Super+Shift+{key}"), Action::Move(d)));
    }
    let main = if nested { "Alt+" } else { "Super+" };
    let mut out: Vec<(Binding, Action)> = table
        .into_iter()
        .filter_map(|(k, a)| Binding::parse(&k.replace("Super+", main)).map(|b| (b, a)))
        .collect();
    if let Some(b) = Binding::parse("Alt+F4") {
        out.push((b, Action::Close));
    }
    out
}

/// First terminal found on PATH: foot, then konsole, then alacritty.
pub fn terminal_command() -> String {
    for term in ["foot", "konsole", "alacritty"] {
        let found = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).any(|d| d.join(term).is_file()))
            .unwrap_or(false);
        if found {
            return term.to_string();
        }
    }
    "foot".to_string()
}

impl Quilti {
    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        let seat = self.seat.clone();
        self.protocols.idle_notifier.notify_activity(&seat);
        // The cursor moves, a drag preview changes, …
        self.queue_redraw();
        match event {
            InputEvent::Keyboard { event } => {
                let pressed = event.state() == KeyState::Pressed;
                let Some(keyboard) = self.seat.get_keyboard() else {
                    return;
                };
                let cmd = keyboard.input::<KeyCmd, _>(
                    self,
                    event.key_code(),
                    event.state(),
                    SERIAL_COUNTER.next_serial(),
                    event.time(),
                    |state, mods, handle| {
                        let code = handle.raw_code().raw();
                        if !pressed {
                            // Swallow a release only if we swallowed its press, so
                            // clients never see a modifier stuck down.
                            return match state.keys.release(code) {
                                true => FilterResult::Intercept(KeyCmd::Swallow),
                                false => FilterResult::Forward,
                            };
                        }
                        if let Some(vt) = vt_for_keysym(handle.modified_sym()) {
                            state.keys.press(code, true);
                            return FilterResult::Intercept(KeyCmd::Vt(vt));
                        }
                        let Some(sym) = handle.raw_latin_sym_or_raw_current_sym() else {
                            state.keys.press(code, false);
                            return FilterResult::Forward;
                        };
                        let cmd = state.classify_key(Mods::from(mods), sym, pressed);
                        state.keys.press(code, cmd.is_some());
                        match cmd {
                            Some(cmd) => FilterResult::Intercept(cmd),
                            None => FilterResult::Forward,
                        }
                    },
                );
                if let Some(cmd) = cmd {
                    self.run_key(cmd);
                }
            }
            InputEvent::PointerMotion { event } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let pos = self.clamp_to_outputs(pointer.current_location() + event.delta());
                let under = self.surface_under(pos);
                pointer.motion(
                    self,
                    under.clone(),
                    &MotionEvent {
                        location: pos,
                        serial: SERIAL_COUNTER.next_serial(),
                        time: event.time(),
                    },
                );
                pointer.relative_motion(
                    self,
                    under,
                    &RelativeMotionEvent {
                        delta: event.delta(),
                        delta_unaccel: event.delta_unaccel(),
                        time: event.time(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let Some(output) = self.primary_output() else {
                    return;
                };
                let Some(geo) = self.space.output_geometry(&output) else {
                    return;
                };
                let pos = event.position_transformed(geo.size) + geo.loc.to_f64();
                self.pointer_move_to(pos, event.time());
            }
            InputEvent::PointerButton { event } => {
                self.pointer_button(event.button_code(), event.state(), event.time());
            }
            InputEvent::PointerAxis { event } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let source = event.source();
                let amount = |axis| {
                    event
                        .amount(axis)
                        .unwrap_or_else(|| event.amount_v120(axis).unwrap_or(0.0) * 15.0 / 120.0)
                };
                let mut frame = AxisFrame::new(event.time()).source(source);
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let value = amount(axis);
                    if value != 0.0 {
                        frame = frame.value(axis, value);
                        if let Some(v120) = event.amount_v120(axis) {
                            frame = frame.v120(axis, v120 as i32);
                        }
                    } else if source == AxisSource::Finger && event.amount(axis) == Some(0.0) {
                        frame = frame.stop(axis);
                    }
                }
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            _ => {}
        }
    }

    /// Decides what a key does. `None` means: give it to the focused client.
    pub fn classify_key(
        &self,
        mods: Mods,
        sym: smithay::input::keyboard::Keysym,
        pressed: bool,
    ) -> Option<KeyCmd> {
        let binding = self
            .bindings
            .iter()
            .find(|(b, _)| b.matches(mods, sym))
            .map(|(_, a)| a.clone());
        if !pressed || self.is_locked() {
            // While locked every key goes to the locker (VT keys are handled earlier).
            return None;
        }
        // A focused remote desktop or VM asked for every key; only quitting stays ours.
        let inhibited = {
            use smithay::wayland::keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitorSeat;
            self.seat.keyboard_shortcuts_inhibited()
        };
        if inhibited && self.mode == KeyMode::Normal {
            return binding.filter(|a| *a == Action::Quit).map(KeyCmd::Action);
        }
        if self.mode != KeyMode::Normal {
            let name = smithay::input::keyboard::xkb::keysym_get_name(sym).to_ascii_lowercase();
            let dir = match name.as_str() {
                "left" | "h" => Some(Direction::Left),
                "right" | "l" => Some(Direction::Right),
                "up" | "k" => Some(Direction::Up),
                "down" | "j" => Some(Direction::Down),
                _ => None,
            };
            return Some(match (name.as_str(), dir, binding) {
                (_, Some(d), _) => KeyCmd::ModeDir(d),
                ("return" | "kp_enter", ..) | (_, _, Some(Action::SwapMode)) => KeyCmd::ModeConfirm,
                ("escape", ..) => KeyCmd::ModeCancel,
                _ => KeyCmd::Swallow,
            });
        }
        binding.map(KeyCmd::Action)
    }

    pub fn run_key(&mut self, cmd: KeyCmd) {
        match (cmd, self.mode) {
            (KeyCmd::Action(a), _) => self.do_action(a),
            (KeyCmd::Vt(vt), _) => {
                #[cfg(feature = "udev")]
                self.change_vt(vt);
                #[cfg(not(feature = "udev"))]
                let _ = vt;
            }
            (KeyCmd::ModeDir(d), KeyMode::Resize { grow }) => {
                self.ws()
                    .resize_focused(d, if grow { RESIZE_STEP } else { -RESIZE_STEP });
            }
            (KeyCmd::ModeDir(d), KeyMode::Swap { .. }) => {
                self.ws().focus_dir(d);
            }
            (KeyCmd::ModeConfirm, KeyMode::Swap { source }) => {
                if let Some(target) = self.ws_ref().focused() {
                    self.ws().swap(source, target);
                    self.ws().focus(source);
                }
                self.mode = KeyMode::Normal;
            }
            (KeyCmd::ModeCancel, KeyMode::Swap { source }) => {
                self.ws().focus(source);
                self.mode = KeyMode::Normal;
            }
            (KeyCmd::ModeConfirm | KeyCmd::ModeCancel, _) => self.mode = KeyMode::Normal,
            _ => {}
        }
        self.apply_layout();
    }

    /// Moves the pointer to an absolute position (real input and tests).
    pub fn pointer_move_to(&mut self, pos: Point<f64, Logical>, time: smithay::backend::input::InputTime) {
        self.queue_redraw();
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let pos = self.clamp_to_outputs(pos);
        let under = self.surface_under(pos);
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location: pos,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
    }

    /// A button press/release (real input and tests). Presses on our title bars,
    /// tabs and gaps start drags; Super+left drag moves, Super+right resizes.
    pub fn pointer_button(
        &mut self,
        button: u32,
        state: ButtonState,
        time: smithay::backend::input::InputTime,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        if state == ButtonState::Pressed && !pointer.is_grabbed() {
            let pos = pointer.current_location();
            let p = (pos.x.round() as i32, pos.y.round() as i32);
            let main_mod = self.seat.get_keyboard().is_some_and(|k| {
                let m = k.modifier_state();
                if self.nested { m.alt } else { m.logo }
            });
            let grab = self.press_target(p, button, main_mod);
            if let Some(kind) = grab {
                pointer.set_grab(
                    self,
                    crate::grabs::QuiltiGrab::new(kind, button, pos),
                    serial,
                    Focus::Clear,
                );
            }
        }
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state,
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    /// What a button press at `p` does: focus, close, or start a grab.
    fn press_target(&mut self, p: (i32, i32), button: u32, main_mod: bool) -> Option<crate::grabs::GrabKind> {
        use crate::grabs::GrabKind;
        const BTN_LEFT: u32 = 0x110;
        const BTN_RIGHT: u32 = 0x111;
        if self.is_locked() {
            return None;
        }
        // A click on another monitor moves keyboard focus there.
        let clicked = self
            .space
            .output_under((p.0 as f64, p.1 as f64))
            .next()
            .map(|o| o.name());
        if let Some(name) = clicked
            && self.shell.screens.active_output() != Some(name.as_str())
        {
            self.shell.screens.focus_output(&name);
            self.apply_layout();
        }
        if self.layer_click((p.0 as f64, p.1 as f64).into()) {
            return None;
        }
        match self.decoration_at(p) {
            Some(DecorHit::Close(id)) => {
                if let Some(w) = self.window_by_id(id) {
                    crate::shell::close_window(&w);
                }
                return None;
            }
            Some(DecorHit::Title(id) | DecorHit::Tab(id)) => {
                self.ws().focus(id);
                self.apply_layout();
                return (button == BTN_LEFT).then(|| self.move_grab_kind(id));
            }
            None => {}
        }
        // Gaps are only grabbable where no window (fullscreen, maximized, floating) covers them.
        let covered = self.ws_ref().placements().iter().any(|pl| {
            pl.layer != quilti_layout::Layer::Hidden
                && p.0 >= pl.rect.x
                && p.0 < pl.rect.right()
                && p.1 >= pl.rect.y
                && p.1 < pl.rect.bottom()
        });
        if let Some(b) = self
            .ws_ref()
            .boundary_at(p)
            .filter(|_| button == BTN_LEFT && !covered)
        {
            return Some(GrabKind::Boundary(b));
        }
        let window = self
            .space
            .element_under((p.0 as f64, p.1 as f64))
            .map(|(w, _)| w.clone());
        let id = window.as_ref().and_then(Quilti::window_id)?;
        // Clicking a window takes the keyboard back from a clicked bar.
        self.layer_focus = None;
        if let Some(w) = window {
            self.focus_window(&w);
        }
        if !main_mod {
            return None;
        }
        match button {
            BTN_LEFT => Some(self.move_grab_kind(id)),
            BTN_RIGHT => self.ws_ref().floating_rect(id).map(|start| GrabKind::ResizeFloat {
                id,
                start,
                edges: smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge::BottomRight,
            }),
            _ => None,
        }
    }

    /// Tiles are dragged onto other tiles; floating windows just move.
    pub fn move_grab_kind(&self, id: quilti_layout::WindowId) -> crate::grabs::GrabKind {
        match self.ws_ref().floating_rect(id) {
            Some(start) => crate::grabs::GrabKind::MoveFloat { id, start },
            None => crate::grabs::GrabKind::TileDrag { id },
        }
    }

    /// Our decoration under `p`, unless a window's content covers it.
    pub fn decoration_at(&self, p: (i32, i32)) -> Option<DecorHit> {
        use quilti_layout::{Layer, TAB_BAR_HEIGHT};
        let inside = |r: quilti_layout::Rect| p.0 >= r.x && p.0 < r.right() && p.1 >= r.y && p.1 < r.bottom();
        let ws = self.ws_ref();
        let stacks = ws.stacks();
        for pl in ws
            .placements()
            .iter()
            .rev()
            .filter(|pl| pl.layer != Layer::Hidden)
        {
            if let Some(stack) = stacks.iter().find(|s| s.windows.get(s.active) == Some(&pl.id))
                && inside(stack.bar)
            {
                let n = stack.windows.len() as i32;
                let i = ((p.0 - stack.bar.x) * n / stack.bar.w.max(1)).clamp(0, n - 1) as usize;
                return Some(DecorHit::Tab(stack.windows[i]));
            }
            let r = pl.rect;
            if self.has_title_bar(pl.id, pl.layer) {
                let bar = quilti_layout::Rect::new(r.x, r.y, r.w, TAB_BAR_HEIGHT);
                if inside(bar) {
                    return Some(if p.0 >= r.right() - TAB_BAR_HEIGHT {
                        DecorHit::Close(pl.id)
                    } else {
                        DecorHit::Title(pl.id)
                    });
                }
            }
            if inside(r) {
                return None; // the window itself is on top here
            }
        }
        None
    }

    pub fn do_action(&mut self, action: Action) {
        tracing::debug!(?action, "action");
        let screens = &mut self.shell.screens;
        if let Action::Focus(d) = action {
            screens.focus_dir(d);
            return self.apply_layout();
        }
        if let Action::Move(d) = action {
            screens.move_dir(d);
            return self.apply_layout();
        }
        let desktop = screens.active_desktop_mut();
        let ws = desktop.current();
        match action {
            Action::Spawn(cmd) => crate::spawn(&cmd),
            Action::Terminal => crate::spawn(&self.terminal.clone().unwrap_or_else(terminal_command)),
            Action::Quit => self.loop_signal.stop(),
            Action::Focus(_) | Action::Move(_) => {}
            Action::ToggleOrientation => ws.toggle_orientation(),
            Action::ToggleFloating => ws.toggle_float(),
            Action::ToggleTiling => ws.toggle_tiling(),
            Action::Maximize => ws.toggle_maximize(),
            Action::Fullscreen => ws.toggle_fullscreen(),
            Action::ToggleStacking => ws.toggle_stack(),
            Action::Close => {
                if let Some(w) = self.focused_window() {
                    crate::shell::close_window(&w);
                }
            }
            Action::Workspace(i) => desktop.switch_to(i),
            Action::LastWorkspace => desktop.switch_last(),
            Action::NextWorkspace => desktop.switch_next(),
            Action::PrevWorkspace => desktop.switch_prev(),
            Action::MoveToWorkspace(i) => {
                desktop.move_focused_to(i);
            }
            Action::MoveToLastWorkspace => {
                desktop.move_focused_last();
            }
            Action::MoveToNextWorkspace => {
                desktop.move_focused_next();
            }
            Action::MoveToPrevWorkspace => {
                desktop.move_focused_prev();
            }
            Action::SwapMode => {
                if let Some(source) = ws.focused() {
                    self.mode = KeyMode::Swap { source };
                }
            }
            Action::ResizeMode { grow } => self.mode = KeyMode::Resize { grow },
        }
        self.apply_layout();
    }

    /// Keeps the pointer on some output: inside any output it moves freely,
    /// otherwise it stops at the edge of the output it was on.
    fn clamp_to_outputs(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        if self.space.output_under(pos).next().is_some() {
            return pos;
        }
        let current = self
            .seat
            .get_pointer()
            .map(|p| p.current_location())
            .unwrap_or(pos);
        let output = self
            .space
            .output_under(current)
            .next()
            .cloned()
            .or_else(|| self.primary_output());
        let Some(geo) = output.and_then(|o| self.space.output_geometry(&o)) else {
            return pos;
        };
        let x = pos.x.clamp(geo.loc.x as f64, (geo.loc.x + geo.size.w - 1) as f64);
        let y = pos.y.clamp(geo.loc.y as f64, (geo.loc.y + geo.size.h - 1) as f64);
        (x, y).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::Mods;
    use quilti_layout::Direction;
    use smithay::input::keyboard::xkb;

    fn sym(n: &str) -> smithay::input::keyboard::Keysym {
        xkb::keysym_from_name(n, xkb::KEYSYM_NO_FLAGS)
    }
    fn lookup(b: &[(Binding, Action)], mods: Mods, key: &str) -> Option<Action> {
        b.iter()
            .find(|(b, _)| b.matches(mods, sym(key)))
            .map(|(_, a)| a.clone())
    }
    const SUPER: Mods = Mods {
        logo: true,
        shift: false,
        ctrl: false,
        alt: false,
    };
    const ALT: Mods = Mods {
        logo: false,
        shift: false,
        ctrl: false,
        alt: true,
    };

    #[test]
    fn action_names_roundtrip() {
        assert_eq!(Action::parse("focus_left"), Some(Action::Focus(Direction::Left)));
        assert_eq!(Action::parse("move_down"), Some(Action::Move(Direction::Down)));
        assert_eq!(Action::parse("toggle_tiling"), Some(Action::ToggleTiling));
        assert_eq!(Action::parse("close"), Some(Action::Close));
        assert_eq!(Action::parse("nope"), None);
    }

    #[test]
    fn cosmic_default_bindings() {
        let b = default_bindings(false);
        assert_eq!(lookup(&b, SUPER, "Left"), Some(Action::Focus(Direction::Left)));
        assert_eq!(lookup(&b, SUPER, "l"), Some(Action::Focus(Direction::Right)));
        assert_eq!(
            lookup(&b, Mods { shift: true, ..SUPER }, "k"),
            Some(Action::Move(Direction::Up))
        );
        assert_eq!(lookup(&b, SUPER, "o"), Some(Action::ToggleOrientation));
        assert_eq!(lookup(&b, SUPER, "g"), Some(Action::ToggleFloating));
        assert_eq!(lookup(&b, SUPER, "y"), Some(Action::ToggleTiling));
        assert_eq!(lookup(&b, SUPER, "m"), Some(Action::Maximize));
        assert_eq!(lookup(&b, SUPER, "F11"), Some(Action::Fullscreen));
        assert_eq!(lookup(&b, SUPER, "q"), Some(Action::Close));
        assert_eq!(lookup(&b, ALT, "F4"), Some(Action::Close));
    }

    #[test]
    fn nested_bindings_use_alt() {
        let b = default_bindings(true);
        assert_eq!(lookup(&b, ALT, "Left"), Some(Action::Focus(Direction::Left)));
        assert_eq!(
            lookup(&b, Mods { shift: true, ..ALT }, "h"),
            Some(Action::Move(Direction::Left))
        );
        assert_eq!(lookup(&b, SUPER, "Left"), None);
        assert_eq!(lookup(&b, ALT, "F4"), Some(Action::Close));
    }

    #[test]
    fn only_intercepted_presses_have_their_release_swallowed() {
        let mut t = KeyTracker::default();
        // Super pressed before a mode starts reaches the client...
        t.press(133, false);
        // ...then a key pressed inside the mode is intercepted.
        t.press(113, true);
        assert!(t.release(113), "release of an intercepted press is swallowed");
        assert!(!t.release(133), "Super's release must reach the client");
        assert!(!t.release(999), "unknown keys go to the client");
    }
}

#[cfg(test)]
mod vt_tests {
    use super::vt_for_keysym;
    use smithay::input::keyboard::xkb;

    #[test]
    fn vt_keys_map_to_1_to_12() {
        let k = |n: &str| xkb::keysym_from_name(n, xkb::KEYSYM_NO_FLAGS);
        assert_eq!(vt_for_keysym(k("XF86Switch_VT_1")), Some(1));
        assert_eq!(vt_for_keysym(k("XF86Switch_VT_12")), Some(12));
        assert_eq!(vt_for_keysym(k("F1")), None);
    }
}
