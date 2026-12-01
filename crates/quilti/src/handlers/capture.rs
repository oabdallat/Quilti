//! ext-image-copy-capture: screenshots and screen sharing (grim,
//! xdg-desktop-portal-wlr). Each requested frame renders the output offscreen
//! and copies it into the client's shm buffer.

use smithay::{
    output::{Output, WeakOutput},
    reexports::wayland_server::protocol::wl_shm,
    utils::{IsAlive, Transform},
    wayland::{
        image_capture_source::{
            ImageCaptureSource, ImageCaptureSourceHandler, OutputCaptureSourceHandler,
            OutputCaptureSourceState,
        },
        image_copy_capture::{
            BufferConstraints, CaptureFailureReason, Frame, ImageCopyCaptureHandler, ImageCopyCaptureState,
            Session, SessionRef,
        },
        shm::with_buffer_contents_mut,
    },
};

use crate::state::Quilti;

impl ImageCaptureSourceHandler for Quilti {
    fn source_destroyed(&mut self, _source: ImageCaptureSource) {}
}

impl OutputCaptureSourceHandler for Quilti {
    fn output_capture_source_state(&mut self) -> &mut OutputCaptureSourceState {
        &mut self.capture.output_sources
    }

    fn output_source_created(&mut self, source: ImageCaptureSource, output: &Output) {
        source.user_data().insert_if_missing(|| output.downgrade());
    }
}

pub fn source_output(source: &ImageCaptureSource) -> Option<Output> {
    source.user_data().get::<WeakOutput>()?.upgrade()
}

impl ImageCopyCaptureHandler for Quilti {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.capture.copy
    }

    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        let output = source_output(source).filter(|o| self.space.outputs().any(|s| s == o))?;
        let size = output.current_mode()?.size;
        Some(BufferConstraints {
            size: (size.w, size.h).into(),
            shm: vec![wl_shm::Format::Argb8888, wl_shm::Format::Xrgb8888],
            dma: None,
        })
    }

    fn new_session(&mut self, session: Session) {
        // Dropping a session stops it, so keep it until the client ends it.
        self.capture.sessions.retain(|s| s.alive());
        self.capture.sessions.push(session);
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        self.capture.sessions.retain(|s| *s != session);
        self.capture.served.retain(|s| *s != session);
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        // An unplugged output stays reachable for a few seconds (its global
        // is withdrawn lazily); it has nothing to show.
        let output = source_output(&session.source()).filter(|o| self.space.outputs().any(|s| s == o));
        let Some(output) = output else {
            frame.fail(CaptureFailureReason::Stopped);
            return;
        };
        // A session's first frame is immediate (screenshots); later ones wait
        // for the output to change, so screen sharing runs at most at the
        // render rate instead of in a busy loop.
        if self.capture.served.contains(session) {
            self.capture.pending.push((output, frame));
            return;
        }
        self.capture.served.push(session.clone());
        self.complete_frame(&output, frame);
    }
}

impl Quilti {
    /// The output was just rendered: deliver the frames waiting for it.
    pub fn capture_rendered(&mut self, output: &Output) {
        if self.capture.pending.is_empty() {
            return;
        }
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.capture.pending)
            .into_iter()
            .partition(|(o, _)| o == output);
        self.capture.pending = later;
        for (output, frame) in now {
            self.complete_frame(&output, frame);
        }
    }

    fn complete_frame(&mut self, output: &Output, frame: Frame) {
        let output = output.clone();
        let (w, h, rgba) = match self.capture_output(&output) {
            Ok(img) => img,
            Err(err) => {
                tracing::warn!(?err, "capture failed");
                frame.fail(CaptureFailureReason::Unknown);
                return;
            }
        };
        let copied = with_buffer_contents_mut(&frame.buffer(), |ptr, len, data| {
            if data.width as u32 != w || data.height as u32 != h || data.stride < (w * 4) as i32 {
                return false;
            }
            let offset = data.offset as usize;
            let stride = data.stride as usize;
            if offset + stride * h as usize > len {
                return false;
            }
            // SAFETY: bounds checked above; the pool mapping is valid for `len` bytes.
            let dst = unsafe { std::slice::from_raw_parts_mut(ptr.add(offset), stride * h as usize) };
            for (row, src) in rgba.chunks_exact(w as usize * 4).enumerate() {
                let line = &mut dst[row * stride..row * stride + w as usize * 4];
                // RGBA -> little-endian ARGB/XRGB (B, G, R, A in memory).
                for (d, s) in line.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                    *d = [s[2], s[1], s[0], s[3]];
                }
            }
            true
        });
        match copied {
            Ok(true) => {
                let now = std::time::Duration::from(
                    smithay::utils::Clock::<smithay::utils::Monotonic>::new().now(),
                );
                frame.success(Transform::Normal, None, now);
            }
            _ => frame.fail(CaptureFailureReason::BufferConstraints),
        }
    }
}

/// Capture protocol state.
pub struct Capture {
    pub output_sources: OutputCaptureSourceState,
    pub copy: ImageCopyCaptureState,
    pub sessions: Vec<Session>,
    /// Sessions that got their first frame.
    pub served: Vec<SessionRef>,
    /// Frames waiting for their output to render again.
    pub pending: Vec<(Output, Frame)>,
    _sources: smithay::wayland::image_capture_source::ImageCaptureSourceState,
}

impl Capture {
    pub fn new(dh: &smithay::reexports::wayland_server::DisplayHandle) -> Capture {
        Capture {
            output_sources: OutputCaptureSourceState::new::<Quilti>(dh),
            copy: ImageCopyCaptureState::new::<Quilti>(dh),
            sessions: Vec::new(),
            served: Vec::new(),
            pending: Vec::new(),
            _sources: smithay::wayland::image_capture_source::ImageCaptureSourceState::new(),
        }
    }
}
