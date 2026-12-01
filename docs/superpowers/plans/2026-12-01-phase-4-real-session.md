# Phase 4 — Real Session Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Quilti runs as a real Wayland session on the Intel GPU (DRM/KMS, libinput, libseat), can be started from a TTY and from Plasma Login Manager, logs to the journal, and never becomes the default session.

**Architecture:** A `udev` backend (cargo feature `udev`, on by default) adapted from Smithay's anvil (MIT): libseat session, udev device discovery, one DRM device + GBM + EGL + `GlesRenderer` for the primary GPU, a `DrmOutputManager` output per connected connector (preferred mode), VBlank-driven rendering through the same `render::build_elements`, a software cursor (client cursor surface or xcursor theme image), libinput input, VT switching (Ctrl+Alt+F1…F12) and session pause/resume. Session glue is shell + desktop files installed by a script the user runs with sudo.

**Tech Stack:** Smithay features `backend_drm backend_gbm backend_libinput backend_udev backend_session_libseat backend_egl renderer_gl`, `smithay-drm-extras` (same git rev, `display-info`), `xcursor`, `tracing-journald`.

**Spec:** `docs/superpowers/specs/2026-12-01-quilti-design.md` (§5.2 backend, §5.3 session)

## Global Constraints
- Never break the KDE login: the agent never runs the udev backend inside the live KDE session; `quilti.desktop` is only installed by the user's own `sudo ./resources/install.sh`; no default-session setting is touched.
- Intel first (`/dev/dri/card1`, `renderD128`); `QUILTI_DRM_DEVICE=/dev/dri/cardN` overrides.
- No Claude attribution in commits/PRs.
- Real-hardware checks are a user checklist, reported as **unverified** until run.

## Review Focus
1. VT switch away and back (Ctrl+Alt+F3 / F1) → session pauses and resumes, outputs re-render, input works again. User checklist.
2. A monitor's connector reports no modes / zero size → skipped, no panic. Unit test on `choose_mode`.
3. Seat unavailable (another compositor owns it) → clear error and non-zero exit, no panic. Code review (cannot be run safely here).
4. Client sets a cursor surface then destroys it → falls back to the default cursor, no panic. Code path shared with nested; unit test on `cursor_choice`.
5. Missing xcursor theme → a simple drawn arrow is used. Unit test.

---

### Task 1: udev backend
**Files:** `crates/quilti/Cargo.toml` (feature `udev`), `src/backend/udev.rs`, `src/backend/cursor.rs`, `src/backend/mod.rs`, `src/cli.rs` (`--backend udev`, `--session`), `src/input.rs` (VT switch keysyms `XF86Switch_VT_1..12`, relative motion already handled).
**Produces:** `udev::init(state) -> anyhow::Result<()>`; `cursor::CursorTheme::load(name, size)`, `cursor::cursor_choice(&CursorImageStatus) -> Cursor{Surface|Named|Hidden}`; `udev::choose_mode(&[Mode]) -> Option<Mode>`; `input::vt_for_keysym(Keysym) -> Option<i32>`.
- [ ] Unit tests: `choose_mode_prefers_preferred_then_largest`, `choose_mode_empty_is_none`, `vt_keys_map_to_1_to_12`, `fallback_cursor_has_pixels`.
- [ ] Implement; `cargo build`, `cargo test` (all features) pass; nested + headless suites still green.
- [ ] Commit `feat: DRM/KMS session backend`.

### Task 2: Session files and logging
**Files:** `resources/quilti-session` (env: `XDG_CURRENT_DESKTOP=Quilti:KDE`, `XDG_SESSION_TYPE=wayland`, `QT_QPA_PLATFORM=wayland`, `QT_QPA_PLATFORMTHEME=kde`, `MOZ_ENABLE_WAYLAND=1`; runs `quilti --session` under `dbus-run-session` when no session bus), `resources/quilti.desktop` (absolute `Exec=/usr/local/bin/quilti-session`, `DesktopNames=Quilti;KDE`), `resources/quilti-portals.conf` (`default=kde;gtk`), `resources/install.sh`, `resources/uninstall.sh`; `src/main.rs`: `--session` → udev backend, journald logging (fallback stderr), panic hook logging to the journal, after start `dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE`.
- [ ] Test: `install.sh --dry-run` prints the exact files it would install and touches nothing; shellcheck-clean scripts (if shellcheck present).
- [ ] Commit `feat: session launcher, desktop entry, install script`.

### Task 3: Docs and phase close
- [ ] `docs/testing/real-session.md`: TTY3 checklist (login on TTY3, `quilti-session`, expected log lines via `journalctl --user -t quilti` / stderr, keys to try, Ctrl+Alt+F1 back to KDE and F3 again, Super+Alt+Escape to quit), then login-screen checklist (pick "Quilti", log out returns to the login screen, KDE still the default).
- [ ] README: real session section + dnf line.
- [ ] fmt/clippy/test; PR `phase-4-real-session`; CI; review; merge.
