//! wlr-layer-shell: panels, launchers, notifications and wallpapers.
//!
//! Layer surfaces live in Smithay's per-output `LayerMap`. Exclusive zones
//! (a bar's height) shrink the area the tiling layout uses.

use smithay::{
    desktop::{LayerSurface, WindowSurfaceType, layer_map_for_output},
    output::Output,
    reexports::wayland_server::protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    wayland::{
        compositor::with_states,
        shell::wlr_layer::{
            KeyboardInteractivity, Layer, LayerSurface as WlrLayerSurface, LayerSurfaceData,
            WlrLayerShellHandler, WlrLayerShellState,
        },
    },
};

use crate::state::Quilti;

impl WlrLayerShellHandler for Quilti {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        wl_output: Option<WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        let output = wl_output
            .as_ref()
            .and_then(Output::from_resource)
            // A just-unplugged output's global lingers for a few seconds.
            .filter(|o| self.space.outputs().any(|s| s == o))
            .or_else(|| self.active_output());
        let Some(output) = output else {
            // Nowhere to show it (no monitor yet): the protocol says close it.
            surface.send_close();
            return;
        };
        tracing::info!(namespace, output = output.name(), "new layer surface");
        if let Err(err) = layer_map_for_output(&output).map_layer(&LayerSurface::new(surface, namespace)) {
            tracing::warn!(?err, "mapping layer surface");
        }
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        for output in self.space.outputs().cloned().collect::<Vec<_>>() {
            let mut map = layer_map_for_output(&output);
            let found = map.layers().find(|l| l.layer_surface() == &surface).cloned();
            if let Some(layer) = found {
                map.unmap_layer(&layer);
            }
        }
        if self.layer_focus.as_ref() == Some(surface.wl_surface()) {
            self.layer_focus = None;
        }
        self.arrange_layers();
    }
}

impl Quilti {
    /// On a layer surface's commit: lay out its output and send the initial
    /// configure. Returns `false` if `surface` is not a layer surface.
    pub fn layer_commit(&mut self, surface: &WlSurface) -> bool {
        let output = self.space.outputs().find(|o| {
            layer_map_for_output(o)
                .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
                .is_some()
        });
        let Some(output) = output.cloned() else {
            return false;
        };
        let initial_sent = with_states(surface, |states| {
            states
                .data_map
                .get::<LayerSurfaceData>()
                .is_some_and(|d| d.lock().unwrap().initial_configure_sent)
        });
        {
            let mut map = layer_map_for_output(&output);
            map.arrange();
            if !initial_sent && let Some(layer) = map.layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
            {
                layer.layer_surface().send_configure();
            }
        }
        self.arrange_layers();
        true
    }

    /// Re-arranges every output's layers and gives the tiling layout what the
    /// exclusive zones leave over.
    pub fn arrange_layers(&mut self) {
        let outputs: Vec<Output> = self.space.outputs().cloned().collect();
        for output in outputs {
            let Some(geo) = self.space.output_geometry(&output) else {
                continue;
            };
            let zone = {
                let mut map = layer_map_for_output(&output);
                map.arrange();
                map.non_exclusive_zone()
            };
            let area = quilti_layout::Rect::new(
                geo.loc.x + zone.loc.x,
                geo.loc.y + zone.loc.y,
                zone.size.w,
                zone.size.h,
            );
            self.shell.screens.set_area(&output.name(), area);
        }
        self.apply_layout();
    }

    /// The layer surface that should have the keyboard: an `Exclusive` one on
    /// the top or overlay layer (a launcher, a lock-ish dialog), else one the
    /// user clicked (`OnDemand`).
    pub fn layer_keyboard_target(&self) -> Option<WlSurface> {
        let output = self.active_output()?;
        let map = layer_map_for_output(&output);
        let exclusive = map
            .layers()
            .rev()
            .filter(|l| matches!(l.layer(), Layer::Top | Layer::Overlay))
            .find(|l| l.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive)
            .map(|l| l.wl_surface().clone());
        exclusive.or_else(|| {
            let focus = self.layer_focus.as_ref()?;
            map.layers()
                .find(|l| {
                    l.wl_surface() == focus
                        && l.cached_state().keyboard_interactivity == KeyboardInteractivity::OnDemand
                })
                .map(|l| l.wl_surface().clone())
        })
    }

    /// The namespace of the layer surface owning `surface`, if any.
    pub fn layer_namespace(&self, surface: &WlSurface) -> Option<String> {
        self.space.outputs().find_map(|o| {
            layer_map_for_output(o)
                .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
                .map(|l| l.namespace().to_string())
        })
    }

    /// A fullscreen window on `output` hides its top layer (bars) and takes its input.
    pub fn fullscreen_on(&self, output: &Output) -> bool {
        self.shell.screens.desktop(&output.name()).is_some_and(|d| {
            d.current_ref()
                .placements()
                .iter()
                .any(|p| p.layer == quilti_layout::Layer::Fullscreen)
        })
    }

    /// The layers drawn above windows on `output`, topmost first.
    pub fn upper_layers(&self, output: &Output) -> &'static [Layer] {
        if self.fullscreen_on(output) {
            &[Layer::Overlay]
        } else {
            &[Layer::Overlay, Layer::Top]
        }
    }

    /// Topmost surface of a layer in `layers` under the global point `pos`,
    /// with that surface's origin in global coordinates.
    pub fn layer_surface_under(
        &self,
        pos: smithay::utils::Point<f64, smithay::utils::Logical>,
        layers: &[Layer],
    ) -> Option<(WlSurface, smithay::utils::Point<f64, smithay::utils::Logical>)> {
        let output = self.space.output_under(pos).next()?;
        let out_loc = self.space.output_geometry(output)?.loc;
        let map = layer_map_for_output(output);
        for layer in layers {
            for surface in map.layers_on(*layer).rev() {
                let Some(geo) = map.layer_geometry(surface) else {
                    continue;
                };
                let origin = (out_loc + geo.loc).to_f64();
                if let Some((s, p)) = surface.surface_under(pos - origin, WindowSurfaceType::ALL) {
                    return Some((s, p.to_f64() + origin));
                }
            }
        }
        None
    }

    /// A click on a layer surface: `OnDemand` ones take the keyboard.
    /// Returns `true` if the click hit a layer above the windows.
    pub fn layer_click(&mut self, pos: smithay::utils::Point<f64, smithay::utils::Logical>) -> bool {
        let Some(output) = self.space.output_under(pos).next().cloned() else {
            return false;
        };
        let layers = self.upper_layers(&output);
        let Some((surface, _)) = self.layer_surface_under(pos, layers) else {
            return false;
        };
        let mut root = surface;
        while let Some(parent) = smithay::wayland::compositor::get_parent(&root) {
            root = parent;
        }
        self.layer_focus = Some(root);
        self.apply_layout();
        true
    }
}
