//! Text for title bars and tabs, rasterised on the CPU with `ab_glyph`.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};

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
        let width = |s: &str| -> f32 {
            let mut x = 0.0;
            let mut prev = None;
            for c in s.chars() {
                let g = scaled.glyph_id(c);
                if let Some(p) = prev {
                    x += scaled.kern(p, g);
                }
                x += scaled.h_advance(g);
                prev = Some(g);
            }
            x
        };
        let mut shown: String = text.to_string();
        if width(&shown) > w as f32 {
            while !shown.is_empty() && width(&format!("{shown}…")) > w as f32 {
                shown.pop();
            }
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
