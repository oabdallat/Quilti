# Phase 1 — Skeleton Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Smithay compositor that runs nested in KDE (winit) and headless (Pixman), shows xdg-shell windows, handles keyboard and mouse, spawns a terminal, and answers IPC queries — with a headless integration test proving a client maps and renders.

**Architecture:** Cargo workspace with `quilti` (compositor), `quilti-layout` (pure, empty this phase) and `quilti-testclient`. The compositor core (`Quilti` state + protocol handlers) is backend-agnostic; backends own the renderer and drive `Quilti::render_output<R>()`, which is generic over the renderer so GLES (winit) and Pixman (headless) share all render code.

**Tech Stack:** Rust 2024, Smithay git `57e69728632a5bff49a1f278d5fc1559e847e57e`, calloop, xkbcommon, serde/serde_json, png, tracing, smithay-client-toolkit 0.21 (test client).

**Spec:** `docs/superpowers/specs/2026-12-01-quilti-design.md`

## Global Constraints
- License MIT; never copy code from cosmic-comp, niri or sway (GPL). Smithay/anvil/smallvil code may be adapted.
- Smithay pinned to git rev `57e69728632a5bff49a1f278d5fc1559e847e57e`.
- No `unwrap()`/`expect()` on client-controlled data in the compositor.
- Logs: `tracing`; stderr when nested/headless.
- IPC socket `$XDG_RUNTIME_DIR/quilti-$WAYLAND_DISPLAY.sock`, mode 0600, JSON lines.
- Local builds that need pixman/libinput/etc. headers before the user's `dnf install`: `source <scratchpad>/env.sh`. CI installs the real packages.

## Review Focus
1. Client disconnects/crashes mid-session (killed with SIGKILL) → window removed from list, compositor keeps running. Test in Task 4.
2. Client commits before/without a buffer, or sends zero-sized geometry → no panic, window not listed until it has a buffer. Test in Task 4.
3. IPC client sends malformed JSON or disconnects mid-request → error reply / ignored, compositor keeps running. Test in Task 3.
4. `WAYLAND_DISPLAY` socket name already taken by KDE (`wayland-1`) → Quilti picks a free name and never touches the host's socket. Test in Task 2 (asserts name ≠ host's).
5. Nested window resized by the user → output mode updates and windows are reconfigured to the new size. Checked in Task 5 nested smoke.

---

### Task 1: Workspace, CI and empty crates

**Files:**
- Create: `Cargo.toml` (workspace, `resolver = "3"`, shared `[workspace.dependencies]` incl. smithay git rev above with `default-features = false`)
- Create: `crates/quilti/Cargo.toml`, `crates/quilti/src/main.rs`
- Create: `crates/quilti-layout/Cargo.toml`, `crates/quilti-layout/src/lib.rs`
- Create: `crates/quilti-testclient/Cargo.toml`, `crates/quilti-testclient/src/main.rs`
- Create: `.github/workflows/ci.yml`, `rustfmt.toml` (`max_width = 110`)

**Interfaces:**
- Produces: crate names `quilti` (bin), `quilti_layout` (lib), `quilti-testclient` (bin).
- smithay features for `quilti`: `wayland_frontend`, `desktop`, `backend_winit`, `renderer_gl`, `renderer_pixman`; feature `udev` (Phase 4) left out for now. Cargo feature `test-hooks` declared (empty) on `quilti`.

- [ ] **Step 1:** Write workspace + crates; `quilti-layout` has one test `it_builds` asserting `true`.
- [ ] **Step 2:** Run `cargo build --workspace && cargo test --workspace` → PASS.
- [ ] **Step 3:** CI: job on `ubuntu-latest` running container `fedora:45`; installs `rust cargo clippy rustfmt gcc pkgconf wayland-devel libxkbcommon-devel pixman-devel mesa-libEGL-devel mesa-libgbm-devel libinput-devel libseat-devel systemd-devel libdrm-devel libdisplay-info-devel`; runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --features quilti/test-hooks`. Cache `~/.cargo` and `target`.
- [ ] **Step 4:** Commit `chore: cargo workspace and CI`.

### Task 2: Compositor core + headless backend

**Files:**
- Create: `crates/quilti/src/state.rs` — `pub struct Quilti` (display handle, socket name, `Space<Window>`, protocol states: compositor, xdg-shell, shm, output+xdg-output, seat, data-device; popups; `loop_signal`; `outputs`), `Quilti::new(&mut EventLoop<Quilti>, Display<Quilti>) -> anyhow::Result<Quilti>`.
- Create: `crates/quilti/src/handlers/{mod,compositor,xdg_shell}.rs` (adapted from smallvil; xdg toplevel commit sends initial configure; new toplevel mapped at output origin sized to the output area — Phase 2 replaces with tiling).
- Create: `crates/quilti/src/render.rs` — `pub fn render_output<R>(state: &Quilti, output: &Output, renderer: &mut R, target: &mut R::Framebuffer<'_>, damage_tracker: &mut OutputDamageTracker, age: usize) -> Result<RenderOutputResult, ...>` generic over `R: Renderer + ImportAll + ImportMem`, `R::TextureId: Clone + 'static`; clear colour `[0.11, 0.11, 0.13, 1.0]`; then `send_frames(&self, output)`.
- Create: `crates/quilti/src/backend/{mod,headless}.rs` — `headless::run(state, size: (i32,i32))`: one virtual output `"HEADLESS-1"` 1280×720 @60Hz, `PixmanRenderer`, offscreen `Image` `Argb8888`, calloop `Timer` every 16 ms renders + sends frames. Exposes `Quilti::screenshot(path)` through a backend hook: `pub trait BackendHooks { fn screenshot(&mut self, state: &Quilti, path: &Path) -> anyhow::Result<()>; }`.
- Create: `crates/quilti/src/cli.rs` — args: `--backend <winit|headless>` (default winit), `-c/--command <cmd>` (spawn after start), `--socket <name>` (optional), subcommand `msg <json>`.
- Modify: `main.rs` — logging, parse args, create event loop/state, pick backend, set `WAYLAND_DISPLAY` for children, spawn command.

- [ ] **Step 1:** Unit test in `state.rs`: `socket_name_is_not_host` — create `Quilti` with `WAYLAND_DISPLAY=wayland-1` set and a temp `XDG_RUNTIME_DIR` containing a fake `wayland-1` lock; assert `state.socket_name != "wayland-1"`.
- [ ] **Step 2:** Run → FAIL (no state).
- [ ] **Step 3:** Implement the files above.
- [ ] **Step 4:** `cargo test -p quilti` → PASS; `cargo run -p quilti -- --backend headless` stays up, logs socket name; Ctrl+C exits 0.
- [ ] **Step 5:** Commit `feat: compositor core and headless backend`.

### Task 3: IPC

**Files:**
- Create: `crates/quilti/src/ipc.rs` — calloop `UnixListener` source at the socket path; per-connection line reader; `enum Request { GetWindows, Screenshot { path: PathBuf }, Quit }` (serde tag `"cmd"`, snake_case); `enum Reply { Ok, Windows(Vec<WindowInfo>), Error { message: String } }`; `struct WindowInfo { id: u64, app_id: String, title: String, x: i32, y: i32, w: i32, h: i32, focused: bool }`.
- Create: `crates/quilti/src/msg.rs` — `quilti msg '<json>'` client: connects, writes line, prints reply line.
- Windows get a stable `u64` id at map time (stored in the window's user data).

- [ ] **Step 1:** Unit tests in `ipc.rs`: `parses_get_windows` (`{"cmd":"get_windows"}` → `Request::GetWindows`), `malformed_json_is_error_reply` (handle_line("{nope") returns `Reply::Error` and does not panic).
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement; socket chmod 0600; remove stale socket file on start; delete on exit.
- [ ] **Step 4:** Run → PASS; manual: headless + `quilti msg '{"cmd":"get_windows"}'` prints `{"windows":[]}`-shaped reply.
- [ ] **Step 5:** Commit `feat: JSON IPC with get_windows, screenshot, quit`.

### Task 4: Test client + headless integration tests

**Files:**
- Create: `crates/quilti-testclient/src/main.rs` — sctk xdg window; args `--app-id`, `--title`, `--color RRGGBB` (default `ff0000`), `--min W,H`, `--max W,H`, `--exit-after-ms N`; draws solid colour into an shm buffer at each configure size (falls back to 400×300 when the compositor sends 0×0); prints one JSON line per configure: `{"configure":{"w":..,"h":..,"activated":bool}}`.
- Create: `crates/quilti/tests/common/mod.rs` — `struct Session { child, runtime_dir: TempDir, socket: String }`; `Session::start()` launches `quilti --backend headless --socket quilti-test-<pid>-<n>` with private `XDG_RUNTIME_DIR`; `Session::client(args) -> Child`; `Session::ipc(req: serde_json::Value) -> serde_json::Value`; `Session::wait_for(|windows| ..., timeout)`; kills on Drop.
- Create: `crates/quilti/tests/skeleton.rs`.

- [ ] **Step 1:** Write tests:
  - `client_maps_and_is_listed`: start, launch client `--app-id t1`, wait ≤5 s until `get_windows` has one window with `app_id == "t1"`, `w == 1280 && h == 720`.
  - `client_pixels_render`: client `--color 00ff00`; after listed, `screenshot` to temp PNG; decode; pixel (640,360) == (0,255,0).
  - `killed_client_is_removed`: client listed → SIGKILL it → within 5 s `get_windows` is empty and the compositor process is still alive.
  - `no_buffer_no_window`: raw `wayland-client` connection creating an xdg_toplevel and committing without a buffer, then holding 500 ms → `get_windows` empty, compositor alive.
- [ ] **Step 2:** `cargo test -p quilti --test skeleton` → FAIL.
- [ ] **Step 3:** Implement test client and harness; fix compositor to only list windows that have a buffer; handle client destroy (`toplevel_destroyed` unmaps from `Space`).
- [ ] **Step 4:** Run → PASS (4 tests).
- [ ] **Step 5:** Commit `test: headless integration harness and skeleton tests`.

### Task 5: Winit backend, input, terminal

**Files:**
- Create: `crates/quilti/src/backend/winit.rs` — `winit::init::<GlesRenderer>()`, output `"WINIT-1"` sized to the window, resize → `change_current_state` + reconfigure mapped windows to new area, redraw → `render_output` (Transform::Flipped180), `CloseRequested` → stop loop. `screenshot` hook via `ExportMem` on the GLES framebuffer.
- Create: `crates/quilti/src/input.rs` — `Quilti::process_input_event<I: InputBackend>`: keyboard forwarded through `KeyboardHandle::input` with a filter that intercepts compositor bindings; pointer motion (absolute for winit, relative for later), button with click-to-focus (raise + set keyboard focus + `set_activated`), axis. Bindings this phase: `Super+T` spawn terminal (`foot`, fallback `konsole`), `Super+Alt+Escape` quit.
- Modify: `handlers/mod.rs` — `SeatHandler::focus_changed` sets data-device focus; `cursor_image` stored on state and rendered (default: draw a small arrow via `xcursor`-less fallback: solid 8×8 element).

- [ ] **Step 1:** Unit test `input::tests::binding_matches` — `Binding::parse("Super+T")` matches mods {logo} + keysym `t`; `Super+Alt+Escape` parses; `Shift+Q` doesn't match Super+Q.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement `struct Binding { mods: Mods, keysym: Keysym }`, `Binding::parse(&str) -> Option<Binding>` (case-insensitive keysym names via `xkbcommon::xkb::keysym_from_name`, mods Super/Shift/Ctrl/Alt), winit backend and input.
- [ ] **Step 4:** Run tests → PASS. Nested smoke: `cargo run -p quilti -- -c foot` (or `konsole`) inside KDE: type `echo hello` in the terminal, `quilti msg` screenshot → image shows the terminal with text; resize the nested window → terminal fills new size (screenshot). Save evidence under `<scratchpad>/evidence/phase1/`.
- [ ] **Step 5:** Commit `feat: winit backend, keyboard/pointer input, terminal spawn`.

### Task 6: Phase close

- [ ] Update `README.md`: what Quilti is, build deps (`dnf install` line), `cargo run -p quilti -- -c foot`, IPC examples, status table by phase.
- [ ] `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace --features quilti/test-hooks` → all PASS.
- [ ] Push branch `phase-1-skeleton`, open PR, wait for CI green, review, merge.
