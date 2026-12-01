//! `--layer` mode: a wlr-layer-shell surface (a fake bar, launcher or wallpaper).
//!
//! Flags: `--layer background|bottom|top|overlay`, `--anchor top,left,...`,
//! `--size W,H`, `--exclusive N`, `--keyboard none|exclusive|ondemand`,
//! `--namespace NAME`, `--color RRGGBB`, `--exit-after-ms N`.
//! Prints `{"layer_configure": {"w", "h"}}` per configure and `{"closed": true}`.

use std::time::Duration;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{calloop::EventLoop, calloop_wayland_source::WaylandSource},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, QueueHandle,
    globals::GlobalList,
    protocol::{wl_output, wl_shm, wl_surface},
};

pub fn run(conn: Connection, globals: GlobalList, queue: wayland_client::EventQueue<LayerApp>) {
    let mut layer = Layer::Top;
    let mut anchor = Anchor::empty();
    let mut size = (0u32, 0u32);
    let mut exclusive = 0;
    let mut keyboard = KeyboardInteractivity::None;
    let mut namespace = "quilti-test".to_string();
    let mut color = 0x00ff00u32;
    let mut exit_after = None;
    let mut it = std::env::args().skip(1).peekable();
    while let Some(arg) = it.next() {
        // `--layer` alone selects this mode; `--layer NAME` also picks the layer.
        if arg == "--layer" && it.peek().is_none_or(|v| v.starts_with("--")) {
            continue;
        }
        let mut val = || it.next().unwrap_or_default();
        match arg.as_str() {
            "--layer" => {
                layer = match val().as_str() {
                    "background" => Layer::Background,
                    "bottom" => Layer::Bottom,
                    "overlay" => Layer::Overlay,
                    _ => Layer::Top,
                }
            }
            "--anchor" => {
                for a in val().split(',') {
                    anchor |= match a {
                        "top" => Anchor::TOP,
                        "bottom" => Anchor::BOTTOM,
                        "left" => Anchor::LEFT,
                        "right" => Anchor::RIGHT,
                        _ => Anchor::empty(),
                    };
                }
            }
            "--size" => {
                let v = val();
                if let Some((w, h)) = v.split_once(',') {
                    size = (w.parse().unwrap_or(0), h.parse().unwrap_or(0));
                }
            }
            "--exclusive" => exclusive = val().parse().unwrap_or(0),
            "--keyboard" => {
                keyboard = match val().as_str() {
                    "exclusive" => KeyboardInteractivity::Exclusive,
                    "ondemand" => KeyboardInteractivity::OnDemand,
                    _ => KeyboardInteractivity::None,
                }
            }
            "--namespace" => namespace = val(),
            "--color" => color = u32::from_str_radix(&val(), 16).unwrap_or(color),
            "--exit-after-ms" => exit_after = val().parse().ok().map(Duration::from_millis),
            _ => {}
        }
    }

    let qh = queue.handle();
    let mut event_loop: EventLoop<LayerApp> = EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn, queue)
        .insert(event_loop.handle())
        .expect("wayland source");
    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let shell = LayerShell::bind(&globals, &qh).expect("zwlr_layer_shell_v1");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let surface =
        shell.create_layer_surface(&qh, compositor.create_surface(&qh), layer, Some(namespace), None);
    surface.set_anchor(anchor);
    surface.set_size(size.0, size.1);
    surface.set_exclusive_zone(exclusive);
    surface.set_keyboard_interactivity(keyboard);
    surface.commit();

    let mut app = LayerApp {
        registry: RegistryState::new(&globals),
        output: OutputState::new(&globals, &qh),
        pool: SlotPool::new(256 * 256 * 4, &shm).expect("shm pool"),
        shm,
        _surface: surface,
        color,
        exit: false,
    };
    let start = std::time::Instant::now();
    while !app.exit {
        event_loop
            .dispatch(Duration::from_millis(16), &mut app)
            .expect("dispatch");
        if exit_after.is_some_and(|d| start.elapsed() >= d) {
            break;
        }
    }
}

pub struct LayerApp {
    registry: RegistryState,
    output: OutputState,
    shm: Shm,
    pool: SlotPool,
    _surface: LayerSurface,
    color: u32,
    exit: bool,
}

impl LayerShellHandler for LayerApp {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        println!("{}", serde_json::json!({"closed": true}));
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let (w, h) = (configure.new_size.0.max(1), configure.new_size.1.max(1));
        println!("{}", serde_json::json!({"layer_configure": {"w": w, "h": h}}));
        let Ok((buffer, canvas)) =
            self.pool
                .create_buffer(w as i32, h as i32, w as i32 * 4, wl_shm::Format::Argb8888)
        else {
            return;
        };
        let px = (0xff00_0000 | self.color).to_le_bytes();
        for chunk in canvas.as_chunks_mut::<4>().0 {
            *chunk = px;
        }
        layer.wl_surface().damage_buffer(0, 0, w as i32, h as i32);
        if buffer.attach_to(layer.wl_surface()).is_ok() {
            layer.commit();
        }
    }
}

impl CompositorHandler for LayerApp {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for LayerApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for LayerApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(LayerApp);

impl ProvidesRegistryState for LayerApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

smithay_client_toolkit::delegate_dispatch2!(LayerApp);
