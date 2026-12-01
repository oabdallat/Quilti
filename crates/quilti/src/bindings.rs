//! Key bindings: "Super+Shift+H" style strings matched against key presses.
//!
//! Keys are compared by their *unmodified* keysym name, lower-cased, so
//! "Super+Shift+1" matches the 1 key even though Shift turns it into "!".

use smithay::input::keyboard::{Keysym, ModifiersState, xkb};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub logo: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl From<&ModifiersState> for Mods {
    fn from(m: &ModifiersState) -> Self {
        Mods {
            logo: m.logo,
            shift: m.shift,
            ctrl: m.ctrl,
            alt: m.alt,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Binding {
    pub mods: Mods,
    /// Lower-cased keysym name, e.g. "t", "left", "escape".
    key: String,
}

impl Binding {
    pub fn parse(s: &str) -> Option<Binding> {
        let mut mods = Mods::default();
        let mut parts: Vec<&str> = s.split('+').map(str::trim).collect();
        let key = parts.pop()?;
        for m in parts {
            match m.to_ascii_lowercase().as_str() {
                "super" | "logo" | "mod4" | "meta" => mods.logo = true,
                "shift" => mods.shift = true,
                "ctrl" | "control" => mods.ctrl = true,
                "alt" | "mod1" => mods.alt = true,
                _ => return None,
            }
        }
        let sym = xkb::keysym_from_name(key, xkb::KEYSYM_CASE_INSENSITIVE);
        if sym.raw() == 0 {
            return None; // NoSymbol
        }
        Some(Binding {
            mods,
            key: key_name(sym),
        })
    }

    pub fn matches(&self, mods: Mods, sym: Keysym) -> bool {
        self.mods == mods && self.key == key_name(sym)
    }
}

fn key_name(sym: Keysym) -> String {
    xkb::keysym_get_name(sym).to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::input::keyboard::{Keysym, xkb};

    fn sym(name: &str) -> Keysym {
        xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS)
    }
    const SUPER: Mods = Mods {
        logo: true,
        shift: false,
        ctrl: false,
        alt: false,
    };

    #[test]
    fn parses_super_t() {
        let b = Binding::parse("Super+T").unwrap();
        assert!(b.matches(SUPER, sym("t")));
        assert!(!b.matches(Mods::default(), sym("t")));
    }

    #[test]
    fn parses_three_modifiers() {
        let b = Binding::parse("Super+Alt+Escape").unwrap();
        assert!(b.matches(Mods { alt: true, ..SUPER }, sym("Escape")));
    }

    #[test]
    fn extra_modifier_does_not_match() {
        let b = Binding::parse("Super+Q").unwrap();
        assert!(!b.matches(Mods { shift: true, ..SUPER }, sym("q")));
        assert!(!b.matches(
            Mods {
                shift: true,
                ..Mods::default()
            },
            sym("q")
        ));
    }

    #[test]
    fn digits_and_arrows() {
        assert!(
            Binding::parse("Super+Shift+1")
                .unwrap()
                .matches(Mods { shift: true, ..SUPER }, sym("1"))
        );
        assert!(Binding::parse("super+left").unwrap().matches(SUPER, sym("Left")));
    }

    #[test]
    fn rejects_unknown_key() {
        assert!(Binding::parse("Super+Blargh").is_none());
        assert!(Binding::parse("Hyper+T").is_none());
    }
}
