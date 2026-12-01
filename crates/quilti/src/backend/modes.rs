//! Choosing a display mode for a monitor.

/// What we need to know about a connector mode to pick one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeInfo {
    pub w: u16,
    pub h: u16,
    pub refresh_hz: u32,
    pub preferred: bool,
}

/// Index of the mode to use: the monitor's preferred one, else the largest
/// (then fastest). Zero-sized modes are never chosen.
pub fn choose_mode(modes: &[ModeInfo]) -> Option<usize> {
    let usable = |m: &&(usize, &ModeInfo)| m.1.w > 0 && m.1.h > 0;
    let all: Vec<(usize, &ModeInfo)> = modes.iter().enumerate().collect();
    all.iter()
        .filter(usable)
        .find(|(_, m)| m.preferred)
        .or_else(|| {
            all.iter()
                .filter(usable)
                .max_by_key(|(_, m)| (m.w as u32 * m.h as u32, m.refresh_hz))
        })
        .map(|(i, _)| *i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(w: u16, h: u16, hz: u32, preferred: bool) -> ModeInfo {
        ModeInfo {
            w,
            h,
            refresh_hz: hz,
            preferred,
        }
    }

    #[test]
    fn choose_mode_prefers_preferred_then_largest() {
        let modes = [
            m(1280, 720, 60, false),
            m(1920, 1080, 144, true),
            m(2560, 1440, 60, false),
        ];
        assert_eq!(choose_mode(&modes), Some(1));
        let no_pref = [
            m(1280, 720, 60, false),
            m(1920, 1080, 60, false),
            m(1920, 1080, 144, false),
        ];
        assert_eq!(choose_mode(&no_pref), Some(2), "largest, then fastest");
    }

    #[test]
    fn choose_mode_skips_empty_and_zero_sized() {
        assert_eq!(choose_mode(&[]), None);
        assert_eq!(choose_mode(&[m(0, 0, 60, true)]), None);
        assert_eq!(choose_mode(&[m(0, 0, 60, true), m(800, 600, 60, false)]), Some(1));
    }
}
