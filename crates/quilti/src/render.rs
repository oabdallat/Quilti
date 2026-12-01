//! Rendering, generic over the renderer so GLES (winit/udev) and Pixman
//! (headless) share one code path.

use std::time::Duration;

use smithay::{
    backend::renderer::{
        ExportMem, ImportAll, ImportMem, Renderer, Texture, damage::OutputDamageTracker,
        element::solid::SolidColorRenderElement,
    },
    output::Output,
    utils::{Physical, Rectangle},
};

use crate::state::Quilti;

pub const CLEAR_COLOR: [f32; 4] = [0.11, 0.11, 0.13, 1.0];

/// Draws `output` into `framebuffer`. Returns whether anything changed.
pub fn render_output<R>(
    state: &Quilti,
    output: &Output,
    renderer: &mut R,
    framebuffer: &mut R::Framebuffer<'_>,
    damage_tracker: &mut OutputDamageTracker,
    age: usize,
) -> anyhow::Result<bool>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Texture + 'static,
{
    let result = smithay::desktop::space::render_output::<_, SolidColorRenderElement, _, _>(
        output,
        renderer,
        framebuffer,
        1.0,
        age,
        [&state.space],
        &[],
        damage_tracker,
        CLEAR_COLOR,
    )
    .map_err(|e| anyhow::anyhow!("render failed: {e:?}"))?;
    Ok(result.damage.is_some())
}

/// Tells clients on `output` that now is a good time to draw their next frame.
pub fn send_frames(state: &Quilti, output: &Output) {
    let now = state.start_time.elapsed();
    for window in state.space.elements() {
        window.send_frame(output, now, Some(Duration::ZERO), |_, _| Some(output.clone()));
    }
}

/// Reads back `region` of the bound framebuffer as tightly packed RGBA8.
pub fn read_rgba<R>(
    renderer: &mut R,
    framebuffer: &R::Framebuffer<'_>,
    region: Rectangle<i32, Physical>,
) -> anyhow::Result<Vec<u8>>
where
    R: Renderer + ExportMem,
{
    use smithay::backend::allocator::Fourcc;
    let buffer_region = Rectangle::new(
        (region.loc.x, region.loc.y).into(),
        (region.size.w, region.size.h).into(),
    );
    // Abgr8888 is R,G,B,A in memory order on little-endian.
    let mapping = renderer
        .copy_framebuffer(framebuffer, buffer_region, Fourcc::Abgr8888)
        .map_err(|e| anyhow::anyhow!("copy_framebuffer: {e:?}"))?;
    let bytes = renderer
        .map_texture(&mapping)
        .map_err(|e| anyhow::anyhow!("map_texture: {e:?}"))?;
    Ok(bytes.to_vec())
}

pub fn write_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}
