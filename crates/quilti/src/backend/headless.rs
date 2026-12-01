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
    size: (i32, i32),
}

const FRAME: Duration = Duration::from_millis(16);

pub fn init(state: &mut Quilti, size: (i32, i32)) -> anyhow::Result<()> {
    let mut renderer = PixmanRenderer::new().map_err(|e| anyhow::anyhow!("pixman: {e:?}"))?;
    let image = renderer
        .create_buffer(Fourcc::Argb8888, size.into())
        .map_err(|e| anyhow::anyhow!("offscreen buffer: {e:?}"))?;

    let output = Output::new(
        "HEADLESS-1".into(),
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
    output.create_global::<Quilti>(&state.display_handle);
    output.change_current_state(Some(mode), Some(Transform::Normal), None, Some((0, 0).into()));
    output.set_preferred(mode);
    state.space.map_output(&output, (0, 0));

    let damage_tracker = OutputDamageTracker::from_output(&output);
    state.output_changed();
    state.backend = Some(Backend::Headless(Box::new(Headless {
        renderer,
        image,
        output,
        damage_tracker,
        size,
        decor: render::DecorCache::new(),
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

impl Quilti {
    fn render_headless(&mut self) {
        let Some(Backend::Headless(mut h)) = self.backend.take() else {
            return;
        };
        if let Err(err) = h.render(self) {
            tracing::warn!(?err, "headless render failed");
        }
        let output = h.output.clone();
        self.backend = Some(Backend::Headless(h));
        render::send_frames(self, &output);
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

    /// The output as upright RGBA8: (width, height, pixels).
    pub fn capture(&mut self, state: &Quilti) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        self.render(state)?;
        let fb = self
            .renderer
            .bind(&mut self.image)
            .map_err(|e| anyhow::anyhow!("bind: {e:?}"))?;
        let rgba = render::read_rgba(&mut self.renderer, &fb, Rectangle::from_size(self.size.into()))?;
        Ok((self.size.0 as u32, self.size.1 as u32, rgba))
    }
}
