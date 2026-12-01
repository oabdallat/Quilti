//! Backends own the renderer and the outputs' framebuffers.
//!
//! - `headless`: Pixman CPU renderer into an offscreen image (tests, CI).
//! - `winit`: a window inside the host desktop (development).

pub mod headless;

use std::path::Path;

use crate::state::Quilti;

pub enum Backend {
    Headless(headless::Headless),
}

impl Quilti {
    /// Renders the current frame and writes it to `path` as PNG.
    pub fn screenshot(&mut self, path: &Path) -> anyhow::Result<()> {
        let mut backend = self.backend.take().ok_or_else(|| anyhow::anyhow!("no backend"))?;
        let result = match &mut backend {
            Backend::Headless(h) => h.screenshot(self, path),
        };
        self.backend = Some(backend);
        result
    }
}
