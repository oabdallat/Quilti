//! ext-session-lock: screen lockers.
//!
//! While locked only the locker's surfaces are drawn and get input; key
//! bindings are off except console switching. If the locker dies the screen
//! stays locked (dark red) until a new locker takes over: a crash must never
//! reveal the session.

use smithay::{
    output::Output,
    reexports::{
        wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1,
        wayland_server::{
            Resource,
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
        },
    },
    wayland::session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker},
};

use crate::state::Quilti;

#[derive(Default)]
pub enum LockState {
    #[default]
    Unlocked,
    Locked {
        owner: ExtSessionLockV1,
        surfaces: Vec<(Output, LockSurface)>,
    },
}

impl SessionLockHandler for Quilti {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        if let LockState::Locked { owner, .. } = &self.lock
            && owner.is_alive()
        {
            // Another locker is running; dropping the confirmation refuses this one.
            tracing::warn!("refusing a second screen locker");
            return;
        }
        tracing::info!("session locked");
        let owner = confirmation.ext_session_lock().clone();
        self.lock = LockState::Locked {
            owner,
            surfaces: Vec::new(),
        };
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.unset_grab(
                self,
                smithay::utils::SERIAL_COUNTER.next_serial(),
                smithay::backend::input::InputTime::now(),
            );
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.unset_grab(self);
        }
        self.mode = crate::input::KeyMode::Normal;
        self.drop_preview = None;
        confirmation.lock();
        self.apply_layout();
        self.refocus_pointer_soon();
    }

    fn unlock(&mut self) {
        tracing::info!("session unlocked");
        self.lock = LockState::Unlocked;
        self.apply_layout();
        self.refocus_pointer_soon();
    }

    fn new_surface(&mut self, surface: LockSurface, wl_output: WlOutput) {
        let Some(output) = Output::from_resource(&wl_output) else {
            return;
        };
        let LockState::Locked { owner, surfaces } = &mut self.lock else {
            return;
        };
        if surface.ext_session_lock() != owner {
            return;
        }
        if let Some(geo) = self.space.output_geometry(&output) {
            surface.with_pending_state(|s| s.size = Some((geo.size.w as u32, geo.size.h as u32).into()));
        }
        surfaces.retain(|(o, s)| o != &output && s.alive());
        surfaces.push((output, surface));
        self.apply_layout();
        self.refocus_pointer_soon();
    }
}

impl Quilti {
    /// Gives the pointer to whatever is under it now (the pointer may not
    /// move, e.g. an idle lock). Deferred so it never runs inside a grab.
    pub fn refocus_pointer_soon(&mut self) {
        self.loop_handle.insert_idle(|state| {
            let Some(pointer) = state.seat.get_pointer() else {
                return;
            };
            if pointer.is_grabbed() {
                return;
            }
            let location = pointer.current_location();
            let under = state.surface_under(location);
            if pointer.current_focus() == under.as_ref().map(|(s, _)| s.clone()) {
                return;
            }
            pointer.motion(
                state,
                under,
                &smithay::input::pointer::MotionEvent {
                    location,
                    serial: smithay::utils::SERIAL_COUNTER.next_serial(),
                    time: smithay::backend::input::InputTime::now(),
                },
            );
            pointer.frame(state);
        });
    }

    pub fn is_locked(&self) -> bool {
        matches!(self.lock, LockState::Locked { .. })
    }

    /// The locker died without unlocking.
    pub fn lock_abandoned(&self) -> bool {
        matches!(&self.lock, LockState::Locked { owner, .. } if !owner.is_alive())
    }

    /// The live lock surface on `output`.
    pub fn lock_surface(&self, output: &Output) -> Option<WlSurface> {
        match &self.lock {
            LockState::Locked { surfaces, .. } => surfaces
                .iter()
                .find(|(o, s)| o == output && s.alive())
                .map(|(_, s)| s.wl_surface().clone()),
            LockState::Unlocked => None,
        }
    }

    pub fn is_lock_surface(&self, surface: &WlSurface) -> bool {
        match &self.lock {
            LockState::Locked { surfaces, .. } => surfaces.iter().any(|(_, s)| s.wl_surface() == surface),
            LockState::Unlocked => false,
        }
    }
}
