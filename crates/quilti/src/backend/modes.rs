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

/// Like [`choose_mode`], but a configured `(width, height, refresh mHz)` wins:
/// that size with the closest refresh (the fastest if none is given).
pub fn choose_mode_with(modes: &[ModeInfo], wanted: Option<(i32, i32, Option<i32>)>) -> Option<usize> {
    if let Some((w, h, refresh)) = wanted {
        let found = modes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.w as i32 == w && m.h as i32 == h)
            .min_by_key(|(_, m)| match refresh {
                Some(r) => (m.refresh_hz as i64 * 1000 - r as i64).abs(),
                None => -(m.refresh_hz as i64),
            })
            .map(|(i, _)| i);
        if found.is_some() {
            return found;
        }
    }
    choose_mode(modes)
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
    fn configured_mode_wins_with_closest_refresh() {
        let modes = [
            m(1920, 1080, 60, true),
            m(2560, 1440, 60, false),
            m(2560, 1440, 144, false),
            m(2560, 1440, 120, false),
        ];
        assert_eq!(
            choose_mode_with(&modes, Some((2560, 1440, Some(144_000)))),
            Some(2)
        );
        assert_eq!(
            choose_mode_with(&modes, Some((2560, 1440, Some(119_880)))),
            Some(3)
        );
        assert_eq!(
            choose_mode_with(&modes, Some((2560, 1440, None))),
            Some(2),
            "fastest"
        );
        assert_eq!(
            choose_mode_with(&modes, Some((800, 600, None))),
            Some(0),
            "unknown size: preferred"
        );
        assert_eq!(choose_mode_with(&modes, None), Some(0));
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
