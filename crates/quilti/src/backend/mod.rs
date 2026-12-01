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
        let mut backend = self.backend.take().ok_or_else(|| anyhow::anyhow!("no backend"))?;
        let result = match &mut backend {
            Backend::Headless(h) => h.screenshot(self, path),
            Backend::Winit(w) => w.screenshot(self, path),
            #[cfg(feature = "udev")]
            Backend::Udev(_) => Err(anyhow::anyhow!(
                "screenshots of the real session arrive with screencopy (phase 5)"
            )),
        };
        self.backend = Some(backend);
        result
    }
}
