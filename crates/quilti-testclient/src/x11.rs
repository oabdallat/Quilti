//! `--x11` mode: a plain X11 window (through XWayland).
//!
//! Flags: `--app-id CLASS`, `--title T`, `--color RRGGBB`, `--dialog`,
//! `--exit-after-ms N`. Prints `{"configure": {"w","h"}}` per ConfigureNotify
//! (size changes only) and `{"mapped": true}`.

use std::time::{Duration, Instant};

use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{
            AtomEnum, ChangeGCAux, ConnectionExt, CreateGCAux, CreateWindowAux, EventMask, PropMode,
            Rectangle, WindowClass,
        },
    },
    wrapper::ConnectionExt as _,
};

pub fn run() {
    let mut app_id = "quilti-x11".to_string();
    let mut title = "quilti x11".to_string();
    let mut color = 0xff0000u32;
    let mut dialog = false;
    let mut exit_after = None;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--app-id" => app_id = it.next().unwrap_or_default(),
            "--title" => title = it.next().unwrap_or_default(),
            "--color" => {
                color = it
                    .next()
                    .and_then(|c| u32::from_str_radix(&c, 16).ok())
                    .unwrap_or(color)
            }
            "--dialog" => dialog = true,
            "--exit-after-ms" => {
                exit_after = it.next().and_then(|v| v.parse().ok()).map(Duration::from_millis)
            }
            _ => {}
        }
    }

    let (conn, screen_num) = x11rb::connect(None).expect("connect to X server (DISPLAY)");
    let screen = &conn.setup().roots[screen_num];
    let win = conn.generate_id().unwrap();
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        win,
        screen.root,
        0,
        0,
        400,
        300,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new()
            .background_pixel(color)
            .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::EXPOSURE),
    )
    .unwrap();
    // WM_CLASS is "instance\0class\0".
    let class = format!("{app_id}\0{app_id}\0");
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        class.as_bytes(),
    )
    .unwrap();
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        title.as_bytes(),
    )
    .unwrap();
    if dialog {
        let atom = |name: &str| {
            conn.intern_atom(false, name.as_bytes())
                .unwrap()
                .reply()
                .unwrap()
                .atom
        };
        let ty = atom("_NET_WM_WINDOW_TYPE");
        let dlg = atom("_NET_WM_WINDOW_TYPE_DIALOG");
        conn.change_property32(PropMode::REPLACE, win, ty, AtomEnum::ATOM, &[dlg])
            .unwrap();
    }
    let gc = conn.generate_id().unwrap();
    conn.create_gc(gc, win, &CreateGCAux::new().foreground(color))
        .unwrap();
    conn.map_window(win).unwrap();
    conn.flush().unwrap();
    println!("{}", serde_json::json!({"mapped": true}));

    let start = Instant::now();
    let mut size = (0u16, 0u16);
    loop {
        while let Some(event) = conn.poll_for_event().expect("X connection") {
            match event {
                Event::ConfigureNotify(e) if (e.width, e.height) != size => {
                    size = (e.width, e.height);
                    println!(
                        "{}",
                        serde_json::json!({"configure": {"w": e.width, "h": e.height}})
                    );
                }
                Event::Expose(_) => {
                    let _ = conn.change_gc(gc, &ChangeGCAux::new().foreground(color));
                    let _ = conn.poly_fill_rectangle(
                        win,
                        gc,
                        &[Rectangle {
                            x: 0,
                            y: 0,
                            width: size.0.max(1),
                            height: size.1.max(1),
                        }],
                    );
                    let _ = conn.flush();
                }
                _ => {}
            }
        }
        if exit_after.is_some_and(|d| start.elapsed() >= d) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
