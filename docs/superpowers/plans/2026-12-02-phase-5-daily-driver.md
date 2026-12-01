# Phase 5 — Daily Driver Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Everything a KDE user needs to live in Quilti every day: bars/launchers/notifications (layer-shell), screen locking, screenshots and screen sharing, clipboard managers, several monitors with hot-plug, HiDPI, X11 apps, and an idle compositor that only redraws when something changed.

**Architecture:** Protocols come from Smithay (MIT) modules wired into `Quilti` with `delegate_dispatch2!`. Multi-output logic lands in `quilti-layout` first as a pure `Screens` type (one `Desktop` per output name, migration on unplug, return on replug), then the compositor maps Smithay `Output`s onto it. The headless backend gains extra outputs through a `test-hooks` IPC command so multi-output behaviour is tested in CI. The test client grows modes for layer-shell, session lock and globals listing; real tools (`grim`, `wl-copy`/`wl-paste`, `Xwayland`) are used in tests when present and skipped with a printed notice when not.

**Tech Stack:** Smithay (pinned rev) modules `shell::wlr_layer`, `session_lock`, `image_copy_capture` + `image_capture_source`, `selection::{primary_selection, wlr_data_control, ext_data_control}`, `xdg_activation`, `viewporter`, `fractional_scale`, `presentation`, `single_pixel_buffer`, `cursor_shape`, `relative_pointer`, `idle_inhibit`, `idle_notify`, `keyboard_shortcuts_inhibit`, `output` (xdg-output), `xwayland` + `xwm::X11Wm`; sctk 0.21 in the test client.

**Spec:** `docs/superpowers/specs/2026-12-01-quilti-design.md` (§4 table, §5.2, §5.4, §5.5, §7 phase 5)

## Global Constraints
- Never run the udev backend inside the live KDE session. Real-hardware behaviour is a user checklist, reported as **unverified** until run.
- No code copied from cosmic-comp/niri/sway (GPL). Smithay/anvil (MIT) may be adapted.
- No Claude attribution in commits/PRs.
- Every behaviour has an automated test where feasible; layout logic is pure and unit/property tested.
- Render order per output (spec §5.2): background layer → bottom layer → tiled → floating → maximized → top layer → fullscreen → overlay layer → lock surface → cursor. Fullscreen hides top and bottom layers while focused.
- Hot-plug policy (spec §5.4): windows of an unplugged output move to the same-numbered workspace of the first remaining output (tiled → new tiles, floating stays floating); each window remembers its home output and returns when it comes back.
- XWayland: started lazily (on first X11 connection), `DISPLAY` exported to children and to the activation environment.
- Bad config never prevents start-up.

## Review Focus
1. Locker client crashes while locked → screen stays locked (solid colour), nothing behind it is shown or reachable; a new locker can take over. Test in Task 3.
2. Last output unplugged while windows exist, then replugged → no panic, windows return to it. Test in Task 5.
3. Layer surface with exclusive zone on an output that later disappears → no panic, zone released. Test in Task 6.
4. X11 window closes during an interactive move/drag → grab released, no panic. Test in Task 8.
5. Copy-capture requested for a region/output that no longer exists → failed frame, client gets an error event, compositor keeps running. Test in Task 4.

---

### Task 1: Small protocols
**Files:** `state.rs`, `handlers/mod.rs` (+ new `handlers/selection.rs`), `crates/quilti-testclient` (`--list-globals`).
**Produces:** globals: primary selection, wlr + ext data control, xdg-activation (focus on valid token for a mapped window), viewporter, fractional-scale (preferred scale = output scale), presentation, single-pixel-buffer, cursor-shape (named cursor fed to existing cursor code), relative pointer (relative motion from libinput), idle-inhibit + idle-notify (activity from every input event; inhibited while an inhibitor's surface is visible), keyboard-shortcuts-inhibit (bindings skipped while an inhibiting surface has focus, except Super+Alt+Escape and VT keys), xdg-output.
- [ ] Integration `protocols.rs`: `advertises_daily_globals` (testclient `--list-globals` contains each interface name); `clipboard_roundtrip` (`wl-copy hello` then `wl-paste` prints `hello`; skipped if `wl-copy` missing).
- [ ] Implement; full suite green; commit `feat: clipboard, activation, scale, idle and other small protocols`.

### Task 2: Layer shell
**Files:** new `handlers/layer_shell.rs`; `shell.rs` (usable area = output geometry minus exclusive zones via `LayerMap`, pushed into `Desktop::set_area`); `render/mod.rs` (layer order above); `input.rs` (pointer hit-test includes layers; keyboard focus for `Exclusive` layers, `OnDemand` on click); testclient `--layer top|bottom|overlay|background --anchor top|bottom|left|right --size W H --exclusive N --keyboard none|exclusive|ondemand`.
- [ ] Integration `layer.rs`: `exclusive_zone_shrinks_tiles` (30 px top bar → single tile y = 30, height 690 at 1280×720 with outer gap 0); `layer_gets_configured`; `exclusive_keyboard_takes_focus_then_returns`; `fullscreen_hides_top_layer` (screenshot pixel under bar = window colour); `bar_closes_restores_area`.
- [ ] Implement; commit `feat: layer shell`.

### Task 3: Session lock
**Files:** new `handlers/session_lock.rs`; `state.rs` `lock: LockState{Unlocked, Pending, Locked{surfaces per output}}`; render draws only lock surface (or solid `#000000` before it commits; `#800000` after the locker died while locked) and cursor; input goes only to the lock surface; only VT switch keys work while locked. Testclient `--lock` (locks, draws a colour, `--unlock-after-ms`).
- [ ] Integration `lock.rs`: `lock_hides_windows` (pixel = lock colour); `input_goes_to_lock_surface`; `bindings_disabled_while_locked` (Super+Return spawns nothing → window count unchanged); `unlock_restores`; `locker_crash_stays_locked` (kill locker → pixel is not window colour, `get_tree` reports `locked: true`); `new_locker_after_crash`.
- [ ] Implement; commit `feat: ext-session-lock`.

### Task 4: Screen capture
**Files:** new `handlers/capture.rs` (`image_capture_source` output + toplevel sources, `image_copy_capture` sessions rendering into shm via the backend renderer; dmabuf buffers rejected with failure reason until supported); `backend/mod.rs` IPC `screenshot` on udev goes through the same render-to-buffer path; `resources/quilti-portals.conf` `ScreenCast=wlr;Screenshot=wlr`.
- [ ] Integration `capture.rs`: `grim_captures_output` (grim writes a PNG whose pixel at a window equals its colour; skipped if grim missing); `capture_of_removed_output_fails` (Review Focus 5, via test-hooks output removal in Task 6 — mark `#[ignore]` until Task 6 then enable).
- [ ] Implement; commit `feat: screen capture (ext-image-copy-capture)`.

### Task 5: Multiple outputs (layout)
**Files:** new `crates/quilti-layout/src/screens.rs`.
**Produces:** `Screens::new(gaps)`; `add_output(name, area)` (first output active; returning windows whose home is `name` move back to the same workspace numbers); `remove_output(name)` (windows → same-numbered workspace of first remaining output; tiled as new tiles, floating kept; if no output remains the windows are parked and restored on next `add_output`); `set_area(name, area)`; `active_output()`, `focus_output(name)`, `output_of(id)`; `desktop(name)`/`desktop_mut(name)`; `focus_dir`/`move_dir` that cross to the neighbouring output (by area position) at the root edge; `home_of(id)`; `check()`.
- [ ] Tests: `second_output_has_own_workspaces`; `unplug_moves_windows_same_number`; `replug_returns_windows`; `unplug_last_parks_then_restores` (Review Focus 2); `focus_crosses_output_at_edge`; `move_crosses_output_at_edge`; proptest of add/remove outputs + window ops with `check()`.
- [ ] Implement; commit `feat(layout): multiple outputs with hot-plug migration`.

### Task 6: Multiple outputs (compositor) and output config
**Files:** `shell.rs` owns `Screens` instead of one `Desktop`; `backend/udev.rs` connector add/remove → `add_output/remove_output`; outputs placed left-to-right unless configured; `config.rs` `[[output]] name, mode = "WxH@Hz", scale, position = [x, y], enabled`; `ipc.rs` `get_outputs`, test-hooks `test_output {add|remove, name, w, h}` on headless; workspace actions apply to the focused output; pointer motion moves focus between outputs.
- [ ] Integration `outputs.rs`: `two_outputs_tile_independently`; `unplug_migrates_and_replug_returns`; `layer_on_removed_output_is_closed` (Review Focus 3); `config_position_and_scale` (output 2 at x=1280, scale 2 → its tile is 640×360 logical); enable the Task 4 ignored test.
- [ ] Unit: `parse_output_section`, `mode_string_parses`.
- [ ] Implement; commit `feat: multi-output, hot-plug and output config`.

### Task 7: HiDPI and fractional scale
**Files:** `render/` (title bars, tabs, text and hint drawn at output scale: text rasterised at `size × scale`, solid rects in physical pixels rounded consistently); `handlers` (fractional-scale preferred scale + `wl_surface.preferred_buffer_scale` on output enter); cursor theme loaded at `24 × scale`.
- [ ] Integration `scale.rs`: `title_bar_physical_height_at_scale_2` (56 px bar in a scale-2 screenshot); `fractional_scale_announced` (testclient prints preferred scale 1.5 → `180` in 120ths).
- [ ] Implement; commit `feat: HiDPI and fractional scaling for decorations`.

### Task 8: XWayland
**Files:** new `xwayland.rs` (`XWayland::spawn` lazily, `X11Wm` start on ready, `DISPLAY` set for children and in `dbus-update-activation-environment`); `shell.rs` window type `Kind::Wayland(ToplevelSurface) | Kind::X11(X11Surface)` through a small trait (configure, close, title, app_id/class, float hints: override-redirect never tiled, transient-for/modal/dialog/fixed-size float); `handlers` `XwmHandler`. Testclient: new `--x11` mode using `x11rb` (create, map, colour, print configure sizes).
- [ ] Integration `xwayland.rs` (skipped if `Xwayland` missing): `x11_window_tiles_beside_wayland`; `x11_dialog_floats`; `x11_close_during_drag` (Review Focus 4); `display_exported` (spawned `sh -c 'echo $DISPLAY'` output non-empty).
- [ ] Implement; commit `feat: XWayland`.

### Task 9: On-demand redraw and phase close
**Files:** `backend/udev.rs` and `backend/winit.rs`: redraw only when scheduled (commit, layout change, cursor move, decoration change, animation), replacing per-refresh idle polling; `docs/testing/real-session.md` Phase 5 checklist (two monitors + hot-plug, waybar, fuzzel, swaylock, grim/spectacle via portal, wl-paste, Steam/an X11 app, scale 1.5); README protocols list.
- [ ] Integration: `idle_compositor_does_not_render` (headless frame counter in `get_tree` stays the same over 300 ms with a static window).
- [ ] fmt/clippy/test; PR `phase-5-daily-driver`; CI; final review; merge.
