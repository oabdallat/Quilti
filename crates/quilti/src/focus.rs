//! What the keyboard can focus: a Wayland surface or an X11 window.
//!
//! X11 windows need more than `wl_keyboard.enter` on their surface: the X
//! server must also be told which window has input focus. Smithay's
//! `X11Surface` does both, so the seat focuses this enum.

use std::borrow::Cow;

use smithay::{
    backend::input::{InputTime, KeyState},
    desktop::PopupKind,
    input::{
        Seat,
        keyboard::{KeyboardTarget, KeysymHandle, ModifiersState},
    },
    reexports::wayland_server::{backend::ObjectId, protocol::wl_surface::WlSurface},
    utils::{IsAlive, Serial},
    wayland::seat::WaylandFocus,
    xwayland::X11Surface,
};

use crate::state::Quilti;

#[derive(Debug, Clone, PartialEq)]
pub enum KbFocus {
    Wl(WlSurface),
    /// Boxed: an `X11Surface` is several hundred bytes.
    X11(Box<X11Surface>),
}

impl KbFocus {
    /// The Wayland surface behind this focus (an X11 window's once associated).
    pub fn surface(&self) -> Option<WlSurface> {
        WaylandFocus::wl_surface(self).map(Cow::into_owned)
    }
}

impl From<WlSurface> for KbFocus {
    fn from(s: WlSurface) -> Self {
        KbFocus::Wl(s)
    }
}

impl From<PopupKind> for KbFocus {
    fn from(p: PopupKind) -> Self {
        KbFocus::Wl(p.wl_surface().clone())
    }
}

/// Popup grabs move pointer focus to the keyboard focus. We only ever focus an
/// X11 window once XWayland has associated its surface, and popup roots are
/// Wayland surfaces, so an X11 focus without a surface never reaches here.
impl From<KbFocus> for WlSurface {
    fn from(f: KbFocus) -> Self {
        match f {
            KbFocus::Wl(s) => s,
            KbFocus::X11(x) => x
                .wl_surface()
                .expect("X11 window focused before its surface exists"),
        }
    }
}

impl IsAlive for KbFocus {
    fn alive(&self) -> bool {
        match self {
            KbFocus::Wl(s) => s.alive(),
            KbFocus::X11(x) => x.alive(),
        }
    }
}

impl WaylandFocus for KbFocus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            KbFocus::Wl(s) => Some(Cow::Borrowed(s)),
            KbFocus::X11(x) => x.wl_surface().map(Cow::Owned),
        }
    }

    fn same_client_as(&self, object_id: &ObjectId) -> bool {
        match self {
            KbFocus::Wl(s) => s.same_client_as(object_id),
            KbFocus::X11(x) => x.same_client_as(object_id),
        }
    }
}

impl KeyboardTarget<Quilti> for KbFocus {
    fn enter(&self, seat: &Seat<Quilti>, data: &mut Quilti, keys: Vec<KeysymHandle<'_>>, serial: Serial) {
        match self {
            KbFocus::Wl(s) => KeyboardTarget::enter(s, seat, data, keys, serial),
            KbFocus::X11(x) => KeyboardTarget::enter(&**x, seat, data, keys, serial),
        }
    }

    fn leave(&self, seat: &Seat<Quilti>, data: &mut Quilti, serial: Serial) {
        match self {
            KbFocus::Wl(s) => KeyboardTarget::leave(s, seat, data, serial),
            KbFocus::X11(x) => KeyboardTarget::leave(&**x, seat, data, serial),
        }
    }

    fn key(
        &self,
        seat: &Seat<Quilti>,
        data: &mut Quilti,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: InputTime,
    ) {
        match self {
            KbFocus::Wl(s) => KeyboardTarget::key(s, seat, data, key, state, serial, time),
            KbFocus::X11(x) => KeyboardTarget::key(&**x, seat, data, key, state, serial, time),
        }
    }

    fn modifiers(&self, seat: &Seat<Quilti>, data: &mut Quilti, modifiers: ModifiersState, serial: Serial) {
        match self {
            KbFocus::Wl(s) => KeyboardTarget::modifiers(s, seat, data, modifiers, serial),
            KbFocus::X11(x) => KeyboardTarget::modifiers(&**x, seat, data, modifiers, serial),
        }
    }
}
