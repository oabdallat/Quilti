//! Headless backend: one virtual output rendered with Pixman into memory.

use std::time::Duration;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{Bind, Offscreen, damage::OutputDamageTracker, pixman::PixmanRenderer},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        pixman,
    },
    utils::{Rectangle, Transform},
};

use super::Backend;
use crate::{render, state::Quilti};

pub struct Headless {
    renderer: PixmanRenderer,
    image: pixman::Image<'static, 'static>,
    output: Output,
    damage_tracker: OutputDamageTracker,
    decor: render::DecorCache,
    /// The redraw generation last rendered (see `Quilti::queue_redraw`).
    rendered_gen: u64,
}

const FRAME: Duration = Duration::from_millis(16);

pub fn init(state: &mut Quilti, size: (i32, i32)) -> anyhow::Result<()> {
    let mut renderer = PixmanRenderer::new().map_err(|e| anyhow::anyhow!("pixman: {e:?}"))?;
    let image = renderer
        .create_buffer(Fourcc::Argb8888, size.into())
        .map_err(|e| anyhow::anyhow!("offscreen buffer: {e:?}"))?;

    let output = virtual_output("HEADLESS-1", size);
    state.add_output(&output);

    let damage_tracker = OutputDamageTracker::from_output(&output);
    state.backend = Some(Backend::Headless(Box::new(Headless {
        renderer,
        image,
        output,
        damage_tracker,
        decor: render::DecorCache::new(),
        rendered_gen: 0,
    })));

    state
        .loop_handle
        .insert_source(Timer::from_duration(FRAME), |_, _, state| {
            state.render_headless();
            TimeoutAction::ToDuration(FRAME)
        })
        .map_err(|e| anyhow::anyhow!("frame timer: {e}"))?;
    Ok(())
}

/// A virtual monitor of `size` pixels.
fn virtual_output(name: &str, size: (i32, i32)) -> Output {
    let output = Output::new(
        name.into(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Quilti".into(),
            model: "Headless".into(),
            serial_number: "0".into(),
        },
    );
    let mode = Mode {
        size: size.into(),
        refresh: 60_000,
    };
    output.change_current_state(Some(mode), Some(Transform::Normal), None, None);
    output.set_preferred(mode);
    output
}

impl Quilti {
    /// Test hook: plug in another virtual monitor.
    #[cfg(feature = "test-hooks")]
    pub fn headless_add_output(&mut self, name: &str, size: (i32, i32)) {
        let output = virtual_output(name, size);
        self.add_output(&output);
    }

    /// Test hook: unplug a monitor by name.
    #[cfg(feature = "test-hooks")]
    pub fn headless_remove_output(&mut self, name: &str) -> bool {
        let output = self.space.outputs().find(|o| o.name() == name).cloned();
        match output {
            Some(o) => {
                self.remove_output(&o);
                true
            }
            None => false,
        }
    }

    fn render_headless(&mut self) {
        let Some(Backend::Headless(mut h)) = self.backend.take() else {
            return;
        };
        if h.rendered_gen == self.redraw_gen {
            // Nothing changed since the last frame.
            self.backend = Some(Backend::Headless(h));
            return;
        }
        h.rendered_gen = self.redraw_gen;
        if let Err(err) = h.render(self) {
            tracing::warn!(?err, "headless render failed");
        }
        self.frames += 1;
        self.backend = Some(Backend::Headless(h));
        let outputs: Vec<Output> = self.space.outputs().cloned().collect();
        for output in outputs {
            self.capture_rendered(&output);
            render::send_frames(self, &output);
        }
        self.flush();
    }
}

impl Headless {
    fn render(&mut self, state: &Quilti) -> anyhow::Result<()> {
        let mut fb = self
            .renderer
            .bind(&mut self.image)
            .map_err(|e| anyhow::anyhow!("bind: {e:?}"))?;
        render::render_output(
            state,
            &mut self.decor,
            &self.output,
            &mut self.renderer,
            &mut fb,
            &mut self.damage_tracker,
            0,
        )?;
        Ok(())
    }

    /// `output` rendered offscreen as upright RGBA8: (width, height, pixels).
    pub fn capture(&mut self, state: &Quilti, output: &Output) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        let size = output
            .current_mode()
            .ok_or_else(|| anyhow::anyhow!("output has no mode"))?
            .size;
        let mut image = self
            .renderer
            .create_buffer(
                Fourcc::Argb8888,
                size.to_logical(1).to_buffer(1, Transform::Normal),
            )
            .map_err(|e| anyhow::anyhow!("offscreen buffer: {e:?}"))?;
        let mut tracker = OutputDamageTracker::from_output(output);
        let mut fb = self
            .renderer
            .bind(&mut image)
            .map_err(|e| anyhow::anyhow!("bind: {e:?}"))?;
        render::render_output(
            state,
            &mut self.decor,
            output,
            &mut self.renderer,
            &mut fb,
            &mut tracker,
            0,
        )?;
        let rgba = render::read_rgba(&mut self.renderer, &fb, Rectangle::from_size(size))?;
        Ok((size.w as u32, size.h as u32, rgba))
    }
}
