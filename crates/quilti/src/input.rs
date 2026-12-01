//! Turning backend input events into compositor actions or client input.

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent, KeyState,
        KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    input::{
        keyboard::FilterResult,
        pointer::{AxisFrame, ButtonEvent, MotionEvent, RelativeMotionEvent},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};

use quilti_layout::Direction;

use crate::{
    bindings::{Binding, Mods},
    state::Quilti,
};

/// Something the compositor does in response to a key binding or IPC request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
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
                        let Some(sym) = handle.raw_latin_sym_or_raw_current_sym() else {
                            return FilterResult::Forward;
                        };
                        match state.classify_key(Mods::from(mods), sym, pressed) {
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
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let under = self.surface_under(pos);
                pointer.motion(
                    self,
                    under,
                    &MotionEvent {
                        location: pos,
                        serial: SERIAL_COUNTER.next_serial(),
                        time: event.time(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerButton { event } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let serial = SERIAL_COUNTER.next_serial();
                if event.state() == ButtonState::Pressed && !pointer.is_grabbed() {
                    // Click to focus.
                    let window = self
                        .space
                        .element_under(pointer.current_location())
                        .map(|(w, _)| w.clone());
                    if let Some(window) = window {
                        self.focus_window(&window);
                    }
                }
                pointer.button(
                    self,
                    &ButtonEvent {
                        button: event.button_code(),
                        state: event.state(),
                        serial,
                        time: event.time(),
                    },
                );
                pointer.frame(self);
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
        if self.mode != KeyMode::Normal {
            if !pressed {
                return Some(KeyCmd::Swallow);
            }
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
        if !pressed {
            return None;
        }
        binding.map(KeyCmd::Action)
    }

    pub fn run_key(&mut self, cmd: KeyCmd) {
        match (cmd, self.mode) {
            (KeyCmd::Action(a), _) => self.do_action(a),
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

    pub fn do_action(&mut self, action: Action) {
        tracing::debug!(?action, "action");
        let desktop = &mut self.shell.desktop;
        let ws = desktop.current();
        match action {
            Action::Terminal => crate::spawn(&terminal_command()),
            Action::Quit => self.loop_signal.stop(),
            Action::Focus(d) => {
                ws.focus_dir(d);
            }
            Action::Move(d) => {
                ws.move_dir(d);
            }
            Action::ToggleOrientation => ws.toggle_orientation(),
            Action::ToggleFloating => ws.toggle_float(),
            Action::ToggleTiling => ws.toggle_tiling(),
            Action::Maximize => ws.toggle_maximize(),
            Action::Fullscreen => ws.toggle_fullscreen(),
            Action::ToggleStacking => ws.toggle_stack(),
            Action::Close => {
                if let Some(t) = self.focused_window().and_then(|w| w.toplevel().cloned()) {
                    t.send_close();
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

    fn clamp_to_outputs(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        let Some(geo) = self.primary_output().and_then(|o| self.space.output_geometry(&o)) else {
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
}
