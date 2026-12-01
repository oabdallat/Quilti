//! The pointer image drawn by the compositor in a real session.

/// A cursor image: premultiplied RGBA bytes (`Abgr8888` on little endian).
#[derive(Debug, Clone)]
pub struct CursorImage {
    pub width: i32,
    pub height: i32,
    pub hotspot: (i32, i32),
    pub pixels: Vec<u8>,
}

impl CursorImage {
    /// The theme's default arrow at `size`, or a drawn arrow if the theme is missing.
    pub fn load(theme: &str, size: u32) -> CursorImage {
        Self::from_theme(theme, size).unwrap_or_else(|| fallback_arrow(size as i32))
    }

    fn from_theme(theme: &str, size: u32) -> Option<CursorImage> {
        let theme = xcursor::CursorTheme::load(theme);
        let path = theme
            .load_icon("default")
            .or_else(|| theme.load_icon("left_ptr"))?;
        let bytes = std::fs::read(path).ok()?;
        let images = xcursor::parser::parse_xcursor(&bytes)?;
        let best = images
            .iter()
            .min_by_key(|i| (i.size as i64 - size as i64).abs())?;
        Some(CursorImage {
            width: best.width as i32,
            height: best.height as i32,
            hotspot: (best.xhot as i32, best.yhot as i32),
            pixels: best.pixels_rgba.clone(),
        })
    }
}

/// A plain white-outlined black arrow, used when no cursor theme is installed.
pub fn fallback_arrow(size: i32) -> CursorImage {
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        // The arrow widens by 0.6 px per row, down to 3/4 of the height.
        let width = if y < size * 3 / 4 {
            (y as f32 * 0.6) as i32 + 1
        } else {
            0
        };
        for x in 0..width.min(size) {
            let edge = x == 0 || x == width - 1 || y == size * 3 / 4 - 1;
            let v = if edge { 255 } else { 0 };
            let i = ((y * size + x) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    CursorImage {
        width: size,
        height: size,
        hotspot: (0, 0),
        pixels,
    }
}

/// What the pointer currently asks for, reduced to what decides the drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    Hidden,
    Named,
    Surface { alive: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorChoice {
    Hidden,
    /// The client's own cursor surface.
    Surface,
    /// Our theme image (or the drawn arrow).
    Theme,
}

/// A destroyed client cursor surface falls back to the theme cursor.
pub fn cursor_choice(kind: CursorKind) -> CursorChoice {
    match kind {
        CursorKind::Hidden => CursorChoice::Hidden,
        CursorKind::Surface { alive: true } => CursorChoice::Surface,
        CursorKind::Surface { alive: false } | CursorKind::Named => CursorChoice::Theme,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destroyed_cursor_surface_falls_back_to_theme() {
        assert_eq!(
            cursor_choice(CursorKind::Surface { alive: false }),
            CursorChoice::Theme
        );
        assert_eq!(
            cursor_choice(CursorKind::Surface { alive: true }),
            CursorChoice::Surface
        );
        assert_eq!(cursor_choice(CursorKind::Named), CursorChoice::Theme);
        assert_eq!(cursor_choice(CursorKind::Hidden), CursorChoice::Hidden);
    }

    #[test]
    fn fallback_cursor_has_pixels() {
        let c = fallback_arrow(24);
        assert_eq!((c.width, c.height), (24, 24));
        assert_eq!(c.pixels.len(), 24 * 24 * 4);
        let opaque = c.pixels.chunks(4).filter(|p| p[3] == 255).count();
        assert!(opaque > 40, "arrow is drawn ({opaque} px)");
        assert_eq!(c.pixels[3], 255, "hotspot corner is opaque");
    }

    #[test]
    fn missing_theme_falls_back() {
        let c = CursorImage::load("this-theme-does-not-exist", 24);
        assert_eq!((c.width, c.height), (24, 24));
    }
}
