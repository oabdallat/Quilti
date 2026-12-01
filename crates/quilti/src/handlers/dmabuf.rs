//! linux-dmabuf: GPU clients hand us buffers without copying.

use smithay::{
    backend::allocator::{dmabuf::Dmabuf, format::FormatSet},
    wayland::dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
};

use crate::{backend::Backend, state::Quilti};

impl Quilti {
    /// Advertises linux-dmabuf with the renderer's formats (once). With the
    /// render device's id, clients get v4 default feedback naming the GPU, which
    /// Mesa needs to pick hardware rendering instead of falling back to software.
    pub fn enable_dmabuf(&mut self, formats: FormatSet, render_dev: Option<libc::dev_t>) {
        if self.dmabuf_global.is_some() {
            return;
        }
        let feedback = render_dev.and_then(|dev| {
            DmabufFeedbackBuilder::new(dev, formats.clone())
                .build()
                .inspect_err(|err| tracing::warn!(?err, "dmabuf feedback; using v3"))
                .ok()
        });
        let dh = &self.display_handle;
        let global = match feedback {
            Some(fb) => self
                .dmabuf_state
                .create_global_with_default_feedback::<Quilti>(dh, &fb),
            None => self.dmabuf_state.create_global::<Quilti>(dh, formats),
        };
        self.dmabuf_global = Some(global);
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
