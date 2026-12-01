//! Text for title bars and tabs, rasterised on the CPU with `ab_glyph`.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};

/// Longest title we lay out; anything beyond is cut.
const MAX_CHARS: usize = 256;

/// How many leading glyphs fit in `max` px: all of them, or as many as fit
/// together with a trailing ellipsis.
pub fn fit_count(advances: &[f32], ellipsis: f32, max: f32) -> usize {
    let total: f32 = advances.iter().sum();
    if total <= max {
        return advances.len();
    }
    let mut x = 0.0;
    for (i, a) in advances.iter().enumerate() {
        if x + a + ellipsis > max {
            return i;
        }
        x += a;
    }
    advances.len()
}

/// A loaded UI font. Without one, decorations are drawn without text.
pub struct TextRenderer {
    font: Option<FontVec>,
}

impl TextRenderer {
    /// Loads the system sans-serif font via `fc-match`.
    pub fn load() -> TextRenderer {
        let path = std::process::Command::new("fc-match")
            .args(["-f", "%{file}", "sans-serif"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let font = path
            .and_then(|p| std::fs::read(&p).ok())
            .and_then(|bytes| FontVec::try_from_vec(bytes).ok());
        if font.is_none() {
            tracing::warn!("no UI font found (fc-match sans-serif); title bars will have no text");
        }
        TextRenderer { font }
    }

    /// Renders `text` left-aligned and vertically centred in a `w`×`h` box as
    /// premultiplied ARGB8888 (little-endian BGRA bytes). Too-long text ends in "…".
    pub fn render(&self, text: &str, px: f32, rgb: [u8; 3], w: i32, h: i32) -> Option<Vec<u8>> {
        let font = self.font.as_ref()?;
        if w <= 0 || h <= 0 {
            return None;
        }
        let scaled = font.as_scaled(PxScale::from(px));
        // Titles are client-controlled: cap them, then measure each glyph once.
        let chars: Vec<char> = text.chars().take(MAX_CHARS).collect();
        let advances: Vec<f32> = chars
            .iter()
            .map(|c| scaled.h_advance(scaled.glyph_id(*c)))
            .collect();
        let ellipsis = scaled.h_advance(scaled.glyph_id('…'));
        let n = fit_count(&advances, ellipsis, w as f32);
        let mut shown: String = chars[..n].iter().collect();
        if n < chars.len() || text.chars().nth(MAX_CHARS).is_some() {
            shown.push('…');
        }
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let baseline = (h as f32 + scaled.ascent() + scaled.descent()) / 2.0;
        let mut x = 0.0;
        let mut prev = None;
        for c in shown.chars() {
            let id = scaled.glyph_id(c);
            if let Some(p) = prev {
                x += scaled.kern(p, id);
            }
            let glyph = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(x, baseline));
            x += scaled.h_advance(id);
            prev = Some(id);
            let Some(outline) = font.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, coverage| {
                let px_x = bounds.min.x as i32 + gx as i32;
                let px_y = bounds.min.y as i32 + gy as i32;
                if px_x < 0 || px_y < 0 || px_x >= w || px_y >= h {
                    return;
                }
                let i = ((px_y * w + px_x) * 4) as usize;
                let a = (coverage.clamp(0.0, 1.0) * 255.0) as u32;
                let a = a.max(buf[i + 3] as u32);
                // Premultiplied BGRA.
                buf[i] = (rgb[2] as u32 * a / 255) as u8;
                buf[i + 1] = (rgb[1] as u32 * a / 255) as u8;
                buf[i + 2] = (rgb[0] as u32 * a / 255) as u8;
                buf[i + 3] = a as u8;
            });
        }
        Some(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_by_cumulative_advance() {
        let adv = [10.0, 10.0, 10.0, 10.0];
        assert_eq!(fit_count(&adv, 5.0, 100.0), 4, "everything fits");
        assert_eq!(fit_count(&adv, 5.0, 30.0), 2, "two glyphs plus the ellipsis");
        assert_eq!(fit_count(&adv, 5.0, 4.0), 0);
    }

    #[test]
    fn huge_titles_are_cheap() {
        let r = TextRenderer::load();
        let title = "x".repeat(100_000);
        let start = std::time::Instant::now();
        let _ = r.render(&title, 14.0, [255, 255, 255], 600, 28);
        assert!(
            start.elapsed() < std::time::Duration::from_millis(500),
            "took {:?}",
            start.elapsed()
        );
    }
}
