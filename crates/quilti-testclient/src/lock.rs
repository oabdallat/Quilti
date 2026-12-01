//! `--lock` mode: an ext-session-lock client (a fake screen locker).
//!
//! Flags: `--color RRGGBB`, `--unlock-after-ms N`.
//! Prints `{"locked": true}`, `{"lock_configure": {"w","h"}}`, `{"unlocked": true}`
//! and `{"finished": true}` (the compositor refused or ended the lock).

use std::time::Duration;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{calloop::EventLoop, calloop_wayland_source::WaylandSource},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    session_lock::{
        SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface, SessionLockSurfaceConfigure,
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, QueueHandle,
    globals::GlobalList,
    protocol::{wl_output, wl_shm, wl_surface},
};

pub fn run(conn: Connection, globals: GlobalList, queue: wayland_client::EventQueue<LockApp>) {
    let mut color = 0x0000ffu32;
    let mut unlock_after = None;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--color" => {
                color = it
                    .next()
                    .and_then(|c| u32::from_str_radix(&c, 16).ok())
                    .unwrap_or(color)
            }
            "--unlock-after-ms" => {
                unlock_after = it.next().and_then(|v| v.parse().ok()).map(Duration::from_millis)
            }
            _ => {}
        }
    }
    let qh = queue.handle();
    let mut event_loop: EventLoop<LockApp> = EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), queue)
        .insert(event_loop.handle())
        .expect("wayland source");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let state = SessionLockState::new(&globals, &qh);
    let mut app = LockApp {
        registry: RegistryState::new(&globals),
        output: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).expect("wl_compositor"),
        pool: SlotPool::new(256 * 256 * 4, &shm).expect("shm pool"),
        shm,
        lock: None,
        surfaces: Vec::new(),
        color,
        exit: false,
    };
    // Learn the outputs first: lock surfaces are per output.
    event_loop
        .dispatch(Duration::from_millis(100), &mut app)
        .expect("dispatch");
    app.lock = Some(state.lock(&qh).expect("ext_session_lock_manager_v1"));

    let start = std::time::Instant::now();
    let mut unlocked = false;
    while !app.exit {
        event_loop
            .dispatch(Duration::from_millis(16), &mut app)
            .expect("dispatch");
        if !unlocked && unlock_after.is_some_and(|d| start.elapsed() >= d) {
            if let Some(lock) = app.lock.take() {
                lock.unlock();
                let _ = conn.roundtrip();
                println!("{}", serde_json::json!({"unlocked": true}));
            }
            unlocked = true;
            app.exit = true;
        }
    }
    let _ = conn.flush();
}

pub struct LockApp {
    registry: RegistryState,
    output: OutputState,
    compositor: CompositorState,
    shm: Shm,
    pool: SlotPool,
    lock: Option<SessionLock>,
    surfaces: Vec<SessionLockSurface>,
    color: u32,
    exit: bool,
}

impl SessionLockHandler for LockApp {
    fn locked(&mut self, _: &Connection, qh: &QueueHandle<Self>, lock: SessionLock) {
        println!("{}", serde_json::json!({"locked": true}));
        for output in self.output.outputs() {
            let surface = self.compositor.create_surface(qh);
            self.surfaces.push(lock.create_lock_surface(surface, &output, qh));
        }
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        println!("{}", serde_json::json!({"finished": true}));
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _serial: u32,
    ) {
        let (w, h) = (configure.new_size.0.max(1), configure.new_size.1.max(1));
        println!("{}", serde_json::json!({"lock_configure": {"w": w, "h": h}}));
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
        let s = surface.wl_surface();
        s.damage_buffer(0, 0, w as i32, h as i32);
        if buffer.attach_to(s).is_ok() {
            s.commit();
        }
    }
}

impl CompositorHandler for LockApp {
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

impl OutputHandler for LockApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for LockApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(LockApp);

impl ProvidesRegistryState for LockApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

smithay_client_toolkit::delegate_dispatch2!(LockApp);
