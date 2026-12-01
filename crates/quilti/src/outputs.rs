//! Outputs (monitors) coming and going, and their `[[output]]` settings.

use smithay::{
    desktop::layer_map_for_output,
    output::{Output, Scale},
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point},
};

use crate::{config::OutputConfig, state::Quilti};

impl Quilti {
    fn output_config(&self, name: &str) -> Option<OutputConfig> {
        self.output_configs.iter().find(|c| c.name == name).cloned()
    }

    /// Right of every existing output, at y = 0.
    fn next_free_position(&self, except: &Output) -> Point<i32, Logical> {
        let x = self
            .space
            .outputs()
            .filter(|o| *o != except)
            .filter_map(|o| self.space.output_geometry(o))
            .map(|g| g.loc.x + g.size.w)
            .max()
            .unwrap_or(0);
        (x, 0).into()
    }

    /// Applies `[[output]]` scale and position (or places it to the right).
    fn place_output(&mut self, output: &Output) {
        let cfg = self.output_config(&output.name());
        if let Some(scale) = cfg
            .as_ref()
            .and_then(|c| c.scale)
            .filter(|s| *s >= 0.25 && *s <= 8.0)
        {
            output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        }
        let pos = match cfg.and_then(|c| c.position) {
            Some([x, y]) => (x, y).into(),
            None => self
                .space
                .output_geometry(output)
                .map(|g| g.loc)
                .unwrap_or_else(|| self.next_free_position(output)),
        };
        output.change_current_state(None, None, None, Some(pos));
        self.space.map_output(output, pos);
    }

    /// A monitor appeared: advertise it, place it, give it workspaces.
    pub fn add_output(&mut self, output: &Output) {
        let name = output.name();
        tracing::info!(output = name, "output added");
        let global = output.create_global::<Quilti>(&self.display_handle);
        if let Some(old) = self.output_globals.insert(name, global) {
            self.display_handle.remove_global::<Quilti>(old);
        }
        self.place_output(output);
        self.output_changed();
    }

    /// A monitor went away: close its bars, stop its captures, withdraw its
    /// global; its windows move to the remaining outputs.
    pub fn remove_output(&mut self, output: &Output) {
        let name = output.name();
        tracing::info!(output = name, "output removed");
        {
            let mut map = layer_map_for_output(output);
            let layers: Vec<_> = map.layers().cloned().collect();
            for layer in layers {
                layer.layer_surface().send_close();
                map.unmap_layer(&layer);
            }
        }
        // Frames waiting for this output fail (dropping a Frame tells the client).
        self.capture.pending.retain(|(o, _)| o != output);
        // Dropping a capture session stops it (the client is told).
        self.capture
            .sessions
            .retain(|s| crate::handlers::capture::source_output(&s.source()).is_some_and(|o| &o != output));
        if let Some(global) = self.output_globals.remove(&name) {
            // Clients get a moment to stop binding it before it is destroyed.
            self.display_handle.disable_global::<Quilti>(global.clone());
            let _ = self.loop_handle.insert_source(
                Timer::from_duration(std::time::Duration::from_secs(5)),
                move |_, _, state| {
                    state.display_handle.remove_global::<Quilti>(global.clone());
                    TimeoutAction::Drop
                },
            );
        }
        self.space.unmap_output(output);
        self.output_changed();
    }

    /// After a config reload: re-apply scale and position to every output.
    pub fn reconfigure_outputs(&mut self) {
        let outputs: Vec<Output> = self.space.outputs().cloned().collect();
        for output in outputs {
            self.place_output(&output);
        }
        self.output_changed();
    }
}
