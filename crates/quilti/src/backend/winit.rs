//! Nested backend: Quilti runs inside a window on the host desktop.

use smithay::{
    backend::{
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    utils::{Rectangle, Transform},
};

use super::Backend;
use crate::{render, state::Quilti};

pub struct Winit {
    backend: WinitGraphicsBackend<GlesRenderer>,
    output: Output,
    damage_tracker: OutputDamageTracker,
    decor: render::DecorCache,
}

pub fn init(state: &mut Quilti) -> anyhow::Result<()> {
    let (mut backend, winit_loop) =
        winit::init::<GlesRenderer>().map_err(|e| anyhow::anyhow!("winit init: {e:?}"))?;
    let mode = Mode {
        size: backend.window_size(),
        refresh: 60_000,
    };
    let output = Output::new(
        "WINIT-1".into(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Quilti".into(),
            model: "Nested".into(),
            serial_number: "0".into(),
        },
    );
    output.change_current_state(Some(mode), Some(Transform::Flipped180), None, Some((0, 0).into()));
    output.set_preferred(mode);
    state.add_output(&output);
    // KWin and other hosts grab Super shortcuts, so nested Quilti uses Alt.
    let nested_super = std::env::var("QUILTI_NESTED_MOD").is_ok_and(|m| m.eq_ignore_ascii_case("super"));
    state.bindings = crate::input::default_bindings(!nested_super);
    state.nested = !nested_super;

    let damage_tracker = OutputDamageTracker::from_output(&output);
    let formats = smithay::backend::renderer::ImportDma::dmabuf_formats(backend.renderer());
    let render_dev =
        smithay::backend::egl::EGLDevice::device_for_display(backend.renderer().egl_context().display())
            .ok()
            .and_then(|d| d.try_get_render_node().ok().flatten())
            .map(|n| n.dev_id());
    state.enable_dmabuf(formats, render_dev);
    state.output_changed();
    state.backend = Some(Backend::Winit(Box::new(Winit {
        backend,
        output,
        damage_tracker,
        decor: render::DecorCache::new(),
    })));

    state
        .loop_handle
        .insert_source(winit_loop, |event, _, state| match event {
            WinitEvent::Resized { size, .. } => {
                if let Some(Backend::Winit(w)) = &state.backend {
                    let mode = Mode {
                        size,
                        refresh: 60_000,
                    };
                    w.output.change_current_state(Some(mode), None, None, None);
                    w.output.set_preferred(mode);
                }
                state.output_changed();
            }
            WinitEvent::Input(event) => state.process_input_event(event),
            WinitEvent::Redraw => state.render_winit(),
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            _ => {}
        })
        .map_err(|e| anyhow::anyhow!("winit source: {e}"))?;
    Ok(())
}

impl Quilti {
    fn render_winit(&mut self) {
        let Some(Backend::Winit(mut w)) = self.backend.take() else {
            return;
        };
        if let Err(err) = w.render(self) {
            tracing::warn!(?err, "winit render failed");
        }
        self.frames += 1;
        let output = w.output.clone();
        self.backend = Some(Backend::Winit(w));
        self.capture_rendered(&output);
        render::send_frames(self, &output);
        self.flush();
    }
}

impl Winit {
    /// Asks the host for a redraw event (rendered on `WinitEvent::Redraw`).
    pub fn request_redraw(&mut self) {
        self.backend.window().request_redraw();
    }

    pub fn renderer(&mut self) -> &mut GlesRenderer {
        self.backend.renderer()
    }

    fn render(&mut self, state: &Quilti) -> anyhow::Result<()> {
        let age = self.backend.buffer_age().unwrap_or(0);
        {
            let (renderer, mut fb) = self.backend.bind().map_err(|e| anyhow::anyhow!("bind: {e:?}"))?;
            render::render_output(
                state,
                &mut self.decor,
                &self.output,
                renderer,
                &mut fb,
                &mut self.damage_tracker,
                age,
            )?;
        }
        self.backend
            .submit(None)
            .map_err(|e| anyhow::anyhow!("submit: {e:?}"))?;
        Ok(())
    }

    /// The window's content as upright RGBA8: (width, height, pixels).
    pub fn capture(&mut self, state: &Quilti) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        let size = self.backend.window_size();
        let (renderer, mut fb) = self.backend.bind().map_err(|e| anyhow::anyhow!("bind: {e:?}"))?;
        // Render a full frame (age 0) so the readback is complete.
        render::render_output(
            state,
            &mut self.decor,
            &self.output,
            renderer,
            &mut fb,
            &mut self.damage_tracker,
            0,
        )?;
        let mut rgba = render::read_rgba(renderer, &fb, Rectangle::from_size(size))?;
        // GL reads bottom-up; flip rows so the PNG is upright.
        let row = size.w as usize * 4;
        let rows: Vec<Vec<u8>> = rgba.chunks_exact(row).rev().map(<[u8]>::to_vec).collect();
        rgba = rows.concat();
        Ok((size.w as u32, size.h as u32, rgba))
    }
}
