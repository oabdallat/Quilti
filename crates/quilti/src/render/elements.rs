//! Quilti's own render elements: active hint, title bars, tab bars, drop preview.

use std::collections::HashMap;

use smithay::backend::renderer::{
    ImportAll, ImportMem, Renderer,
    element::{
        Kind,
        memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
        render_elements,
        solid::{SolidColorBuffer, SolidColorRenderElement},
        surface::WaylandSurfaceRenderElement,
    },
};
use smithay::{
    backend::allocator::Fourcc,
    utils::{Physical, Point, Transform},
};

use super::text::TextRenderer;

render_elements! {
    pub QuiltiElement<R> where R: ImportAll + ImportMem;
    Surface=WaylandSurfaceRenderElement<R>,
    Solid=SolidColorRenderElement,
    Text=MemoryRenderBufferRenderElement<R>,
}

pub const ACCENT: [f32; 4] = [0x4f as f32 / 255.0, 0xc3 as f32 / 255.0, 0xf7 as f32 / 255.0, 1.0];
pub const BAR_FOCUSED: [f32; 4] = [0.18, 0.18, 0.20, 1.0];
pub const BAR_UNFOCUSED: [f32; 4] = [0.12, 0.12, 0.14, 1.0];
pub const TAB_ACTIVE: [f32; 4] = [0.24, 0.24, 0.28, 1.0];
pub const TAB_INACTIVE: [f32; 4] = [0.14, 0.14, 0.16, 1.0];
pub const TEXT_FOCUSED: [u8; 3] = [0xe8, 0xe8, 0xea];
pub const TEXT_UNFOCUSED: [u8; 3] = [0x9a, 0x9a, 0xa0];
pub const HINT_WIDTH: i32 = 3;
pub const FONT_PX: f32 = 14.0;

/// A solid buffer with the size and colour it was last drawn with.
type CachedSolid = (SolidColorBuffer, (i32, i32), [f32; 4]);

/// Buffers for decorations, kept between frames so their ids stay stable and
/// damage tracking only redraws what changed.
pub struct DecorCache {
    solids: HashMap<(u64, u32), CachedSolid>,
    texts: HashMap<(String, i32, i32, [u8; 3]), MemoryRenderBuffer>,
    text: TextRenderer,
    used: Vec<(u64, u32)>,
}

impl DecorCache {
    pub fn new() -> DecorCache {
        DecorCache {
            solids: HashMap::new(),
            texts: HashMap::new(),
            text: TextRenderer::load(),
            used: Vec::new(),
        }
    }

    /// Call once per frame before building elements.
    pub fn begin(&mut self) {
        self.used.clear();
    }

    /// Call once per frame after building elements: drops buffers nobody used.
    pub fn end(&mut self) {
        let used = std::mem::take(&mut self.used);
        self.solids.retain(|k, _| used.contains(k));
        if self.texts.len() > 512 {
            self.texts.clear();
        }
        self.used = used;
    }

    pub fn solid(
        &mut self,
        key: (u64, u32),
        rect: (i32, i32, i32, i32),
        color: [f32; 4],
    ) -> SolidColorRenderElement {
        self.used.push(key);
        let size = (rect.2.max(0), rect.3.max(0));
        let entry = self
            .solids
            .entry(key)
            .or_insert_with(|| (SolidColorBuffer::new(size, color), size, color));
        if entry.1 != size || entry.2 != color {
            entry.0.update(size, color);
            entry.1 = size;
            entry.2 = color;
        }
        SolidColorRenderElement::from_buffer(&entry.0, (rect.0, rect.1), 1.0, 1.0, Kind::Unspecified)
    }

    pub fn text<R>(
        &mut self,
        renderer: &mut R,
        text: &str,
        rect: (i32, i32, i32, i32),
        rgb: [u8; 3],
    ) -> Option<MemoryRenderBufferRenderElement<R>>
    where
        R: Renderer + ImportMem,
        R::TextureId: Clone + Send + 'static,
    {
        let key = (text.to_string(), rect.2, rect.3, rgb);
        if !self.texts.contains_key(&key) {
            let pixels = self.text.render(text, FONT_PX, rgb, rect.2, rect.3)?;
            let buf = MemoryRenderBuffer::from_slice(
                &pixels,
                Fourcc::Argb8888,
                (rect.2, rect.3),
                1,
                Transform::Normal,
                None,
            );
            self.texts.insert(key.clone(), buf);
        }
        let buf = self.texts.get(&key)?;
        let loc: Point<f64, Physical> = (rect.0 as f64, rect.1 as f64).into();
        MemoryRenderBufferRenderElement::from_buffer(renderer, loc, buf, None, None, None, Kind::Unspecified)
            .ok()
    }
}

impl Default for DecorCache {
    fn default() -> Self {
        Self::new()
    }
}
