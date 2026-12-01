//! Minimal xdg-shell client for Quilti's integration tests.
//!
//! Draws a solid colour at whatever size the compositor configures and prints one
//! JSON line per configure to stdout.

mod layer;
mod lock;
mod x11;

use std::{num::NonZeroU32, time::Duration};

use smithay_client_toolkit::reexports::csd_frame::WindowState;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{calloop::EventLoop, calloop_wayland_source::WaylandSource},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        xdg::{
            XdgPositioner, XdgShell, XdgSurface,
            popup::{Popup, PopupConfigure, PopupHandler},
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
};

#[derive(Debug, Clone)]
struct Args {
    app_id: String,
    title: String,
    color: u32,
    min: Option<(u32, u32)>,
    max: Option<(u32, u32)>,
    no_buffer: bool,
    exit_after: Option<Duration>,
    hide_after: Option<Duration>,
    show_after: Option<Duration>,
    fullscreen: bool,
    maximized: bool,
    ssd: bool,
    popup: bool,
    /// Open a popup and grab with a made-up serial after this long.
    popup_grab_after: Option<Duration>,
}

fn parse_args() -> Args {
    let mut a = Args {
        app_id: "quilti-testclient".into(),
        title: "quilti test".into(),
        color: 0xff0000,
        min: None,
        max: None,
        no_buffer: false,
        exit_after: None,
        hide_after: None,
        show_after: None,
        fullscreen: false,
        maximized: false,
        ssd: false,
        popup: false,
        popup_grab_after: None,
    };
    let mut it = std::env::args().skip(1);
    let size = |s: Option<String>| -> Option<(u32, u32)> {
        let s = s?;
        let (w, h) = s.split_once(',')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    };
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--app-id" => a.app_id = it.next().unwrap_or_default(),
            "--title" => a.title = it.next().unwrap_or_default(),
            "--color" => {
                a.color = it
                    .next()
                    .and_then(|c| u32::from_str_radix(&c, 16).ok())
                    .unwrap_or(a.color)
            }
            "--min" => a.min = size(it.next()),
            "--max" => a.max = size(it.next()),
            "--no-buffer" => a.no_buffer = true,
            "--list-globals" => {}
            "--fullscreen" => a.fullscreen = true,
            "--ssd" => a.ssd = true,
            "--popup" => a.popup = true,
            "--maximized" => a.maximized = true,
            "--exit-after-ms" => {
                a.exit_after = it.next().and_then(|v| v.parse().ok()).map(Duration::from_millis)
            }
            "--hide-after-ms" => {
                a.hide_after = it.next().and_then(|v| v.parse().ok()).map(Duration::from_millis)
            }
            "--popup-grab-after-ms" => {
                a.popup_grab_after = it.next().and_then(|v| v.parse().ok()).map(Duration::from_millis)
            }
            "--show-after-ms" => {
                a.show_after = it.next().and_then(|v| v.parse().ok()).map(Duration::from_millis)
            }
            other => {
                eprintln!("quilti-testclient: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    a
}

fn main() {
    if std::env::args().any(|a| a == "--x11") {
        return x11::run();
    }
    if std::env::args().any(|a| a == "--layer") {
        let conn = Connection::connect_to_env().expect("connect to compositor");
        let (globals, queue) = registry_queue_init(&conn).expect("registry");
        return layer::run(conn, globals, queue);
    }
    if std::env::args().any(|a| a == "--lock") {
        let conn = Connection::connect_to_env().expect("connect to compositor");
        let (globals, queue) = registry_queue_init(&conn).expect("registry");
        return lock::run(conn, globals, queue);
    }
    let args = parse_args();
    let conn = Connection::connect_to_env().expect("connect to compositor");
    let (globals, queue) = registry_queue_init(&conn).expect("registry");
    if std::env::args().any(|a| a == "--list-globals") {
        // One JSON line per advertised global, then exit.
        for g in globals.contents().clone_list() {
            println!(
                "{}",
                serde_json::json!({"global": g.interface, "version": g.version})
            );
        }
        return;
    }
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), queue)
        .insert(event_loop.handle())
        .expect("wayland source");

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let xdg = XdgShell::bind(&globals, &qh).expect("xdg_wm_base");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");

    // Client-side by default so tests see exact tile rects; --ssd asks for title bars.
    let decorations = if args.ssd {
        WindowDecorations::RequestServer
    } else {
        WindowDecorations::ClientOnly
    };
    let window = xdg.create_window(compositor.create_surface(&qh), decorations, &qh);
    window.set_title(args.title.clone());
    window.set_app_id(args.app_id.clone());
    window.set_min_size(args.min);
    window.set_max_size(args.max);
    // Like `mpv --fs`: ask for the state before the first commit.
    if args.fullscreen {
        window.set_fullscreen(None);
    }
    if args.maximized {
        window.set_maximized();
    }
    window.commit();

    let pool = SlotPool::new(400 * 300 * 4, &shm).expect("shm pool");
    let mut app = App {
        registry: RegistryState::new(&globals),
        output: OutputState::new(&globals, &qh),
        seat: smithay_client_toolkit::seat::SeatState::new(&globals, &qh),
        seats: Vec::new(),
        shm,
        pool,
        window,
        compositor,
        xdg,
        popup: None,
        size: (400, 300),
        args: args.clone(),
        exit: false,
        hidden: false,
        shown_again: false,
    };

    let start = std::time::Instant::now();
    let mut grabbed = false;
    while !app.exit {
        event_loop
            .dispatch(Duration::from_millis(16), &mut app)
            .expect("dispatch");
        if args.exit_after.is_some_and(|d| start.elapsed() >= d) {
            break;
        }
        if !grabbed && args.popup_grab_after.is_some_and(|d| start.elapsed() >= d) {
            grabbed = true;
            // A misbehaving app: a menu grab without any recent input (serial 0).
            // The grab must come before the popup's first commit.
            let seat = app.seat.seats().next().or_else(|| app.seats.first().cloned());
            app.open_popup_with(&qh, |popup| {
                if let Some(seat) = &seat {
                    popup.xdg_popup().grab(seat, 0);
                }
            });
            println!("{}", serde_json::json!({"popup_grab": seat.is_some()}));
        }
        if args.hide_after.is_some_and(|d| start.elapsed() >= d) && !app.hidden && !app.shown_again {
            // Unmap: attach a null buffer. Remapping must start with a bufferless commit.
            app.window.wl_surface().attach(None, 0, 0);
            app.window.commit();
            app.hidden = true;
            println!("{}", serde_json::json!({"hidden": true}));
        }
        if app.hidden && args.show_after.is_some_and(|d| start.elapsed() >= d) {
            app.hidden = false;
            app.shown_again = true;
            // Unmapping reset the toplevel's state, so describe it again.
            app.window.set_title(args.title.clone());
            app.window.set_app_id(args.app_id.clone());
            app.window.commit();
            println!("{}", serde_json::json!({"shown": true}));
        }
    }
}

struct App {
    registry: RegistryState,
    output: OutputState,
    seat: smithay_client_toolkit::seat::SeatState,
    seats: Vec<wayland_client::protocol::wl_seat::WlSeat>,
    shm: Shm,
    pool: SlotPool,
    window: Window,
    compositor: CompositorState,
    xdg: XdgShell,
    popup: Option<Popup>,
    size: (u32, u32),
    args: Args,
    exit: bool,
    hidden: bool,
    shown_again: bool,
}

impl App {
    fn draw(&mut self) {
        if self.args.no_buffer || self.hidden {
            return;
        }
        let (w, h) = self.size;
        let stride = w as i32 * 4;
        let Ok((buffer, canvas)) =
            self.pool
                .create_buffer(w as i32, h as i32, stride, wl_shm::Format::Argb8888)
        else {
            eprintln!("quilti-testclient: buffer allocation failed");
            return;
        };
        let px = (0xff00_0000 | self.args.color).to_le_bytes();
        for chunk in canvas.as_chunks_mut::<4>().0 {
            *chunk = px;
        }
        let surface = self.window.wl_surface();
        surface.damage_buffer(0, 0, w as i32, h as i32);
        if buffer.attach_to(surface).is_ok() {
            self.window.commit();
        }
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        println!("{}", serde_json::json!({"close": true}));
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let mut w = configure.new_size.0.map(NonZeroU32::get).unwrap_or(400);
        let mut h = configure.new_size.1.map(NonZeroU32::get).unwrap_or(300);
        // Like real toolkits, never draw outside our own min/max size.
        if let Some((min_w, min_h)) = self.args.min {
            w = w.max(min_w);
            h = h.max(min_h);
        }
        if let Some((max_w, max_h)) = self.args.max {
            w = w.min(max_w.max(1));
            h = h.min(max_h.max(1));
        }
        self.size = (w, h);
        println!(
            "{}",
            serde_json::json!({"configure": {
                "w": w, "h": h,
                "activated": configure.state.contains(WindowState::ACTIVATED),
                "maximized": configure.state.contains(WindowState::MAXIMIZED),
                "fullscreen": configure.state.contains(WindowState::FULLSCREEN),
                "tiled": configure.state.intersects(WindowState::TILED),
            }})
        );
        self.draw();
        if self.args.popup && self.popup.is_none() {
            self.open_popup(qh);
        }
    }
}

impl App {
    fn open_popup(&mut self, qh: &QueueHandle<Self>) {
        self.open_popup_with(qh, |_| {});
    }

    fn open_popup_with(&mut self, qh: &QueueHandle<Self>, before_commit: impl FnOnce(&Popup)) {
        let Ok(positioner) = XdgPositioner::new(&self.xdg) else {
            return;
        };
        positioner.set_size(100, 100);
        positioner.set_anchor_rect(0, 0, 10, 10);
        if let Ok(popup) = Popup::new(
            self.window.xdg_surface(),
            &positioner,
            qh,
            &self.compositor,
            &self.xdg,
        ) {
            before_commit(&popup);
            popup.wl_surface().commit();
            self.popup = Some(popup);
        }
    }
}

impl PopupHandler for App {
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup, _config: PopupConfigure) {
        let Ok((buffer, canvas)) = self.pool.create_buffer(100, 100, 400, wl_shm::Format::Argb8888) else {
            return;
        };
        for chunk in canvas.as_chunks_mut::<4>().0 {
            *chunk = 0xffff_ff00u32.to_le_bytes();
        }
        if buffer.attach_to(popup.wl_surface()).is_ok() {
            popup.wl_surface().damage_buffer(0, 0, 100, 100);
            popup.wl_surface().commit();
        }
        println!("{}", serde_json::json!({"popup": "configured"}));
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Popup) {
        self.popup = None;
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        factor: i32,
    ) {
        println!("{}", serde_json::json!({"scale": factor}));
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

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, smithay_client_toolkit::seat::SeatState];
}

impl smithay_client_toolkit::seat::SeatHandler for App {
    fn seat_state(&mut self) -> &mut smithay_client_toolkit::seat::SeatState {
        &mut self.seat
    }
    fn new_seat(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: wayland_client::protocol::wl_seat::WlSeat,
    ) {
        self.seats.push(seat);
    }
    fn new_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wayland_client::protocol::wl_seat::WlSeat,
        _: smithay_client_toolkit::seat::Capability,
    ) {
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wayland_client::protocol::wl_seat::WlSeat,
        _: smithay_client_toolkit::seat::Capability,
    ) {
    }
    fn remove_seat(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wayland_client::protocol::wl_seat::WlSeat,
    ) {
    }
}

smithay_client_toolkit::delegate_dispatch2!(App);
