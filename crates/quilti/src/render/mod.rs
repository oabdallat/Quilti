//! Rendering, generic over the renderer so GLES (winit/udev) and Pixman
//! (headless) share one code path.

use std::time::Duration;

use smithay::{
    backend::renderer::{ExportMem, ImportAll, ImportMem, Renderer, Texture, damage::OutputDamageTracker},
    output::Output,
    utils::{Physical, Rectangle},
};

pub mod elements;
pub mod text;

use elements::*;
pub use elements::{DecorCache, QuiltiElement};

use crate::state::Quilti;

pub const CLEAR_COLOR: [f32; 4] = [0.11, 0.11, 0.13, 1.0];

/// Draws `output` into `framebuffer`. Returns whether anything changed.
///
/// Elements are built window by window from the top, so each window's
/// decorations sit directly above it and below the windows stacked over it.
pub fn render_output<R>(
    state: &Quilti,
    decor: &mut DecorCache,
    output: &Output,
    renderer: &mut R,
    framebuffer: &mut R::Framebuffer<'_>,
    damage_tracker: &mut OutputDamageTracker,
    age: usize,
) -> anyhow::Result<bool>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Texture + Send + 'static,
{
    let elements = build_elements(state, decor, output, renderer);
    let result = damage_tracker
        .render_output(renderer, framebuffer, age, &elements, CLEAR_COLOR)
        .map_err(|e| anyhow::anyhow!("render failed: {e:?}"))?;
    Ok(result.damage.is_some())
}

pub fn build_elements<R>(
    state: &Quilti,
    decor: &mut DecorCache,
    output: &Output,
    renderer: &mut R,
) -> Vec<QuiltiElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Texture + Send + 'static,
{
    use quilti_layout::{Layer, TAB_BAR_HEIGHT};
    let mut out: Vec<QuiltiElement<R>> = Vec::new();
    let Some(out_geo) = state.space.output_geometry(output) else {
        return out;
    };
    let scale = output.current_scale().fractional_scale();
    let rel = |x: i32, y: i32, w: i32, h: i32| (x - out_geo.loc.x, y - out_geo.loc.y, w, h);
    decor.begin(scale);
    if state.is_locked() {
        // Only the locker. Behind it: black, or dark red if the locker died.
        if let Some(surface) = state.lock_surface(output) {
            out.extend(
                smithay::backend::renderer::element::surface::render_elements_from_surface_tree(
                    renderer,
                    &surface,
                    (0, 0),
                    scale,
                    1.0,
                    smithay::backend::renderer::element::Kind::Unspecified,
                )
                .into_iter()
                .map(QuiltiElement::Surface),
            );
        }
        let bg = if state.lock_abandoned() {
            [128.0 / 255.0, 0.0, 0.0, 1.0]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        out.push(
            decor
                .solid((0, 0), (0, 0, out_geo.size.w, out_geo.size.h), bg)
                .into(),
        );
        decor.end();
        return out;
    }
    let upper = state.upper_layers(output);
    layer_elements(output, renderer, upper, scale, &mut out);
    // X11 menus and tooltips, where they asked to be.
    for window in state.xwayland.overlays.iter().rev() {
        if let Some(loc) = state.space.element_location(window) {
            let loc = (loc - out_geo.loc).to_physical_precise_round(scale);
            let elements: Vec<QuiltiElement<R>> =
                smithay::backend::renderer::element::AsRenderElements::render_elements(
                    window,
                    renderer,
                    loc,
                    scale.into(),
                    1.0,
                );
            out.extend(elements);
        }
    }

    if let Some(r) = state.drop_preview {
        let a = state.accent;
        let c = [a[0] * 0.3, a[1] * 0.3, a[2] * 0.3, 0.3]; // premultiplied
        out.push(decor.solid((0, 0), rel(r.x, r.y, r.w, r.h), c).into());
    }

    // This output's visible workspace; only the focused output shows focus.
    let Some(desktop) = state.shell.screens.desktop(&output.name()) else {
        decor.end();
        return out;
    };
    let is_active = state.shell.screens.active_output() == Some(output.name().as_str());
    let ws = desktop.current_ref();
    let mut placements = ws.placements();
    placements.iter_mut().for_each(|p| p.focused &= is_active);
    let stacks = ws.stacks();
    let windows: Vec<_> = state.space.elements().cloned().collect();
    for window in windows.iter().rev() {
        let Some(id) = Quilti::window_id(window) else {
            continue;
        };
        let Some(p) = placements.iter().find(|p| p.id == id) else {
            continue;
        };
        let r = p.rect;
        let key = id.0;
        // Active hint: a 3 px accent border just inside the window's tile.
        if p.focused && state.active_hint && p.layer != Layer::Fullscreen {
            let hw = HINT_WIDTH;
            for (i, (x, y, w, h)) in [
                (r.x, r.y, r.w, hw),
                (r.x, r.bottom() - hw, r.w, hw),
                (r.x, r.y, hw, r.h),
                (r.right() - hw, r.y, hw, r.h),
            ]
            .into_iter()
            .enumerate()
            {
                out.push(
                    decor
                        .solid((key, 1 + i as u32), rel(x, y, w, h), state.accent)
                        .into(),
                );
            }
        }
        let (title, _) = Quilti::window_title_and_app_id(window);
        if let Some(stack) = stacks.iter().find(|s| s.windows.get(s.active) == Some(&id)) {
            // Tab bar: one tab per window, the active one highlighted.
            let b = stack.bar;
            let n = stack.windows.len() as i32;
            for (i, tab_id) in stack.windows.iter().enumerate() {
                let x0 = b.x + b.w * i as i32 / n;
                let x1 = b.x + b.w * (i as i32 + 1) / n;
                let active = i == stack.active;
                let tab_title = state
                    .window_by_id(*tab_id)
                    .map(|w| Quilti::window_title_and_app_id(&w).0)
                    .unwrap_or_default();
                let rgb = if active && p.focused {
                    TEXT_FOCUSED
                } else {
                    TEXT_UNFOCUSED
                };
                if let Some(t) = decor.text(
                    renderer,
                    &tab_title,
                    rel(x0 + 10, b.y, (x1 - x0 - 20).max(1), b.h),
                    rgb,
                ) {
                    out.push(t.into());
                }
                let bg = if active { TAB_ACTIVE } else { TAB_INACTIVE };
                out.push(
                    decor
                        .solid((key, 10 + i as u32), rel(x0, b.y, x1 - x0 - 1, b.h), bg)
                        .into(),
                );
            }
        } else if state.has_title_bar(id, p.layer) {
            let rgb = if p.focused { TEXT_FOCUSED } else { TEXT_UNFOCUSED };
            let h = TAB_BAR_HEIGHT;
            if let Some(t) = decor.text(renderer, "×", rel(r.right() - h + 8, r.y, h - 8, h), rgb) {
                out.push(t.into());
            }
            if let Some(t) = decor.text(
                renderer,
                &title,
                rel(r.x + 10, r.y, (r.w - h - 20).max(1), h),
                rgb,
            ) {
                out.push(t.into());
            }
            let bg = if p.focused { BAR_FOCUSED } else { BAR_UNFOCUSED };
            out.push(decor.solid((key, 5), rel(r.x, r.y, r.w, h), bg).into());
        }
        if let Some(loc) = state.space.element_location(window) {
            let loc = (loc - out_geo.loc).to_physical_precise_round(scale);
            let surfaces: Vec<QuiltiElement<R>> =
                smithay::backend::renderer::element::AsRenderElements::render_elements(
                    window,
                    renderer,
                    loc,
                    scale.into(),
                    1.0,
                );
            out.extend(surfaces);
        }
    }
    {
        use smithay::wayland::shell::wlr_layer::Layer as L;
        layer_elements(output, renderer, &[L::Bottom, L::Background], scale, &mut out);
    }
    decor.end();
    out
}

/// Appends the surfaces of `layers` (in that order, topmost surface first).
fn layer_elements<R>(
    output: &Output,
    renderer: &mut R,
    layers: &[smithay::wayland::shell::wlr_layer::Layer],
    scale: f64,
    out: &mut Vec<QuiltiElement<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Texture + Send + 'static,
{
    let map = smithay::desktop::layer_map_for_output(output);
    for layer in layers {
        for surface in map.layers_on(*layer).rev() {
            let Some(geo) = map.layer_geometry(surface) else {
                continue;
            };
            let loc = geo.loc.to_physical_precise_round(scale);
            let elements: Vec<QuiltiElement<R>> =
                smithay::backend::renderer::element::AsRenderElements::render_elements(
                    surface,
                    renderer,
                    loc,
                    scale.into(),
                    1.0,
                );
            out.extend(elements);
        }
    }
}

/// Tells clients on `output` that now is a good time to draw their next frame.
pub fn send_frames(state: &Quilti, output: &Output) {
    let now = state.start_time.elapsed();
    let scale = output.current_scale().fractional_scale();
    for window in state.space.elements() {
        if !state.space.outputs_for_element(window).contains(output) {
            continue;
        }
        window.send_frame(output, now, Some(Duration::ZERO), |_, _| Some(output.clone()));
        // Fractional-scale clients render for the monitor they are on.
        window.with_surfaces(|_, states| {
            smithay::wayland::fractional_scale::with_fractional_scale(states, |fs| {
                fs.set_preferred_scale(scale);
            });
        });
    }
    if let Some(surface) = state.lock_surface(output) {
        smithay::desktop::utils::send_frames_surface_tree(
            &surface,
            output,
            now,
            Some(Duration::ZERO),
            |_, _| Some(output.clone()),
        );
    }
    for layer in smithay::desktop::layer_map_for_output(output).layers() {
        layer.send_frame(output, now, Some(Duration::ZERO), |_, _| Some(output.clone()));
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
