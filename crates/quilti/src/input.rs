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
            other => {
                if let Some(d) = other.strip_prefix("focus_") {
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
    ];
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
                let action = keyboard.input::<Action, _>(
                    self,
                    event.key_code(),
                    event.state(),
                    SERIAL_COUNTER.next_serial(),
                    event.time(),
                    |state, mods, handle| {
                        if pressed && let Some(sym) = handle.raw_latin_sym_or_raw_current_sym() {
                            let mods = Mods::from(mods);
                            if let Some((_, action)) =
                                state.bindings.iter().find(|(b, _)| b.matches(mods, sym))
                            {
                                return FilterResult::Intercept(action.clone());
                            }
                        }
                        FilterResult::Forward
                    },
                );
                if let Some(action) = action {
                    self.do_action(action);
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

    pub fn do_action(&mut self, action: Action) {
        tracing::debug!(?action, "action");
        let ws = &mut self.shell.workspace;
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
            Action::Close => {
                if let Some(t) = self.focused_window().and_then(|w| w.toplevel().cloned()) {
                    t.send_close();
                }
            }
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
