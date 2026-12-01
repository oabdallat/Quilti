//! linux-dmabuf: GPU clients hand us buffers without copying.

use smithay::{
    backend::allocator::{dmabuf::Dmabuf, format::FormatSet},
    wayland::dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
};

use crate::{backend::Backend, state::Quilti};

impl Quilti {
    /// Advertises linux-dmabuf with the renderer's formats (once).
    pub fn enable_dmabuf(&mut self, formats: FormatSet) {
        if self.dmabuf_global.is_none() {
            let global = self
                .dmabuf_state
                .create_global::<Quilti>(&self.display_handle, formats);
            self.dmabuf_global = Some(global);
        }
    }
}

impl DmabufHandler for Quilti {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(&mut self, _global: &DmabufGlobal, dmabuf: Dmabuf, notifier: ImportNotifier) {
        use smithay::backend::renderer::ImportDma;
        let ok = match self.backend.as_mut() {
            Some(Backend::Winit(w)) => w.renderer().import_dmabuf(&dmabuf, None).is_ok(),
            #[cfg(feature = "udev")]
            Some(Backend::Udev(_)) => self.import_dmabuf_udev(&dmabuf).unwrap_or(false),
            _ => false,
        };
        if ok {
            let _ = notifier.successful::<Quilti>();
        } else {
            notifier.failed();
        }
    }
}
