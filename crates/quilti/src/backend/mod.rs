//! Backends own the renderer and the outputs' framebuffers.
//!
//! - `headless`: Pixman CPU renderer into an offscreen image (tests, CI).
//! - `winit`: a window inside the host desktop (development).

pub mod cursor;
pub mod headless;
pub mod modes;
#[cfg(feature = "udev")]
pub mod udev;
pub mod winit;

use std::path::Path;

use crate::state::Quilti;

pub enum Backend {
    Headless(Box<headless::Headless>),
    Winit(Box<winit::Winit>),
    #[cfg(feature = "udev")]
    Udev(Box<udev::Udev>),
}

impl Quilti {
    /// Renders the current frame and writes it to `path` as PNG.
    pub fn screenshot(&mut self, path: &Path) -> anyhow::Result<()> {
        let output = self
            .primary_output()
            .ok_or_else(|| anyhow::anyhow!("no output"))?;
        let (w, h, rgba) = self.capture_output(&output)?;
        crate::render::write_png(path, w, h, &rgba)
    }

    /// Renders `output` offscreen as upright RGBA8: (width, height, pixels).
    pub fn capture_output(
        &mut self,
        output: &smithay::output::Output,
    ) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        let mut backend = self.backend.take().ok_or_else(|| anyhow::anyhow!("no backend"))?;
        let result = match &mut backend {
            Backend::Headless(h) => h.capture(self),
            Backend::Winit(w) => w.capture(self),
            #[cfg(feature = "udev")]
            Backend::Udev(u) => u.capture(self, output),
        };
        let _ = output;
        self.backend = Some(backend);
        result
    }
}
