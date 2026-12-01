//! Small protocols that need only a little policy: clipboard managers, window
//! activation, scaling hints, idle and shortcut inhibition, cursor shapes.

use smithay::{
    input::Seat,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    wayland::{
        compositor::with_states,
        fractional_scale::{FractionalScaleHandler, with_fractional_scale},
        idle_inhibit::IdleInhibitHandler,
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
        keyboard_shortcuts_inhibit::{
            KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
        },
        selection::{
            ext_data_control,
            primary_selection::{PrimarySelectionHandler, PrimarySelectionState},
            wlr_data_control,
        },
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
};

use crate::state::Quilti;

impl PrimarySelectionHandler for Quilti {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.protocols.primary_selection
    }
}

impl wlr_data_control::DataControlHandler for Quilti {
    fn data_control_state(&mut self) -> &mut wlr_data_control::DataControlState {
        &mut self.protocols.wlr_data_control
    }
}

impl ext_data_control::DataControlHandler for Quilti {
    fn data_control_state(&mut self) -> &mut ext_data_control::DataControlState {
        &mut self.protocols.ext_data_control
    }
}

impl XdgActivationHandler for Quilti {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.protocols.activation
    }

    /// Tokens are only handed out for a recent input event of our seat, so a
    /// background app can't steal focus.
    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        let Some((serial, seat)) = data.serial else {
            return false;
        };
        if Seat::from_resource(&seat).as_ref() != Some(&self.seat) {
            return false;
        }
        let keyboard = self.seat.get_keyboard().and_then(|k| k.last_enter());
        let pointer = self.seat.get_pointer().and_then(|p| p.last_enter());
        [keyboard, pointer]
            .into_iter()
            .flatten()
            .any(|last| serial.is_no_older_than(&last))
    }

    fn request_activation(
        &mut self,
        _token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        if data.timestamp.elapsed().as_secs() >= 10 {
            return;
        }
        let window = self
            .space
            .elements()
            .find(|w| crate::shell::window_surface(w).as_ref() == Some(&surface))
            .cloned();
        if let Some(window) = window {
            self.shell_activate(&window);
        }
    }
}

impl FractionalScaleHandler for Quilti {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self
            .active_output()
            .map(|o| o.current_scale().fractional_scale())
            .unwrap_or(1.0);
        with_states(&surface, |states| {
            with_fractional_scale(states, |fs| fs.set_preferred_scale(scale));
        });
    }
}

// Cursor-shape requires the tablet seat handler; tablets share the pointer cursor.
impl smithay::input::tablet::TabletSeatHandler for Quilti {
    type ToolFocus = WlSurface;

    fn tablet_tool_image(
        &mut self,
        _tool: &smithay::backend::input::TabletToolDescriptor,
        image: smithay::input::pointer::CursorImageStatus,
    ) {
        self.cursor_status = image;
    }
}

impl IdleInhibitHandler for Quilti {
    fn inhibit(&mut self, surface: WlSurface) {
        self.protocols.idle_inhibitors.insert(surface);
        self.update_idle_inhibit();
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.protocols.idle_inhibitors.remove(&surface);
        self.update_idle_inhibit();
    }
}

impl IdleNotifierHandler for Quilti {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.protocols.idle_notifier
    }
}

impl KeyboardShortcutsInhibitHandler for Quilti {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.protocols.shortcuts_inhibit
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        // Remote desktops and VMs ask for this; Super+Alt+Escape and the VT
        // keys still work (see `classify_key`).
        inhibitor.activate();
    }
}

impl Quilti {
    /// Any live inhibitor surface (e.g. a playing video) keeps the session awake.
    pub fn update_idle_inhibit(&mut self) {
        self.protocols.idle_inhibitors.retain(|s| s.is_alive());
        let inhibited = !self.protocols.idle_inhibitors.is_empty();
        self.protocols.idle_notifier.set_is_inhibited(inhibited);
    }

    /// Activation (a notification click, a link opened in a browser): switch to
    /// the window's workspace and focus it.
    fn shell_activate(&mut self, window: &smithay::desktop::Window) {
        if let Some(id) = Self::window_id(window) {
            if let Some(name) = self.shell.screens.output_of(id).map(String::from) {
                self.shell.screens.focus_output(&name);
            }
            if let Some(desktop) = self.shell.screens.desktop_of_mut(id)
                && let Some(ws) = desktop.workspace_of(id)
            {
                desktop.switch_to(ws);
            }
        }
        self.focus_window(window);
    }
}

/// State of the protocols above, plus globals that need no handler at all
/// (kept here so they stay advertised).
pub struct Protocols {
    pub primary_selection: PrimarySelectionState,
    pub wlr_data_control: wlr_data_control::DataControlState,
    pub ext_data_control: ext_data_control::DataControlState,
    pub activation: XdgActivationState,
    pub idle_notifier: IdleNotifierState<Quilti>,
    pub idle_inhibitors: std::collections::HashSet<WlSurface>,
    pub shortcuts_inhibit: KeyboardShortcutsInhibitState,
    _keep: Vec<Box<dyn std::any::Any>>,
}

impl Protocols {
    pub fn new(
        dh: &smithay::reexports::wayland_server::DisplayHandle,
        loop_handle: smithay::reexports::calloop::LoopHandle<'static, Quilti>,
    ) -> Protocols {
        use smithay::wayland::{
            cursor_shape::CursorShapeManagerState, fractional_scale::FractionalScaleManagerState,
            idle_inhibit::IdleInhibitManagerState, pointer_constraints::PointerConstraintsState,
            presentation::PresentationState, relative_pointer::RelativePointerManagerState,
            single_pixel_buffer::SinglePixelBufferState, viewporter::ViewporterState,
        };
        let primary_selection = PrimarySelectionState::new::<Quilti>(dh);
        // Clipboard managers (wl-copy, KDE's Klipper on wlroots-style setups) are
        // trusted like any other local client of the session.
        let wlr_data_control =
            wlr_data_control::DataControlState::new::<Quilti, _>(dh, Some(&primary_selection), |_| true);
        let ext_data_control =
            ext_data_control::DataControlState::new::<Quilti, _>(dh, Some(&primary_selection), |_| true);
        let monotonic = libc::CLOCK_MONOTONIC as u32;
        let keep: Vec<Box<dyn std::any::Any>> = vec![
            Box::new(ViewporterState::new::<Quilti>(dh)),
            Box::new(FractionalScaleManagerState::new::<Quilti>(dh)),
            Box::new(PresentationState::new::<Quilti>(dh, monotonic)),
            Box::new(SinglePixelBufferState::new::<Quilti>(dh)),
            Box::new(CursorShapeManagerState::new::<Quilti>(dh)),
            Box::new(RelativePointerManagerState::new::<Quilti>(dh)),
            Box::new(PointerConstraintsState::new::<Quilti>(dh)),
            Box::new(IdleInhibitManagerState::new::<Quilti>(dh)),
        ];
        Protocols {
            primary_selection,
            wlr_data_control,
            ext_data_control,
            activation: XdgActivationState::new::<Quilti>(dh),
            idle_notifier: IdleNotifierState::new(dh, loop_handle),
            idle_inhibitors: Default::default(),
            shortcuts_inhibit: KeyboardShortcutsInhibitState::new::<Quilti>(dh),
            _keep: keep,
        }
    }
}
