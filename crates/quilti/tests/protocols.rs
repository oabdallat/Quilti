//! Daily-driver protocols are advertised and work with real tools.
mod common;

use common::Session;

#[test]
fn advertises_daily_globals() {
    let s = Session::start();
    let globals = s.globals();
    for want in [
        "zwp_primary_selection_device_manager_v1",
        "zwlr_data_control_manager_v1",
        "ext_data_control_manager_v1",
        "xdg_activation_v1",
        "wp_viewporter",
        "wp_fractional_scale_manager_v1",
        "wp_presentation",
        "wp_single_pixel_buffer_manager_v1",
        "wp_cursor_shape_manager_v1",
        "zwp_relative_pointer_manager_v1",
        "zwp_pointer_constraints_v1",
        "zwp_idle_inhibit_manager_v1",
        "ext_idle_notifier_v1",
        "zwp_keyboard_shortcuts_inhibit_manager_v1",
        "zxdg_output_manager_v1",
    ] {
        assert!(
            globals.iter().any(|g| g == want),
            "{want} missing from {globals:?}"
        );
    }
}

#[test]
fn clipboard_roundtrip() {
    let s = Session::start();
    let Some(copy) = s.tool("wl-copy", &["hello from quilti"], None) else {
        eprintln!("wl-copy not installed; skipping");
        return;
    };
    assert!(copy.status.success(), "wl-copy failed: {copy:?}");
    let paste = s.tool("wl-paste", &["--no-newline"], None).expect("wl-paste");
    assert_eq!(
        String::from_utf8_lossy(&paste.stdout),
        "hello from quilti",
        "{paste:?}"
    );
}

#[test]
fn primary_selection_roundtrip() {
    let s = Session::start();
    let Some(copy) = s.tool("wl-copy", &["--primary", "middle click"], None) else {
        eprintln!("wl-copy not installed; skipping");
        return;
    };
    assert!(copy.status.success(), "wl-copy failed: {copy:?}");
    let paste = s
        .tool("wl-paste", &["--primary", "--no-newline"], None)
        .expect("wl-paste");
    assert_eq!(
        String::from_utf8_lossy(&paste.stdout),
        "middle click",
        "{paste:?}"
    );
}
