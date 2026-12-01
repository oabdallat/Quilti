# Quilti — design

Date: 2026-12-01 · Status: approved approach (A), owner: oabdallat

## 1. Intent

Quilti is a Wayland compositor in Rust on Smithay whose tiling behaves and
feels like Pop!_OS auto-tiling as it exists today in COSMIC (`cosmic-comp`).

Why it exists:
- **Learn compositor internals** — every layer is built up step by step and
  explained, small readable commits.
- **Own the code** — MIT, written from scratch; Smithay/anvil (MIT) are the only
  code sources. `cosmic-comp`, niri and sway (GPL) are read for behaviour only.
- **A daily-driver session where KDE apps feel at home** — Dolphin, Konsole,
  Kate etc. run with Breeze, server-side title bars, the KDE file dialogs via
  `xdg-desktop-portal-kde`. Panels/launchers are generic layer-shell clients
  (waybar, fuzzel, …). Plasma's own shell (`plasmashell`) is **not** a goal.

### Goals
- Pop/COSMIC tiling semantics (section 4) with the COSMIC default keybindings.
- Nested (winit) development inside KDE, then a real DRM/KMS session that can
  be picked in Plasma Login Manager.
- Never crash, freeze or lose windows: layout code is pure and heavily tested;
  the compositor never `unwrap`s on client-controlled data.

### Non-goals
- Plasma shell, KDE private protocols, KWin D-Bus emulation.
- NVIDIA / hybrid graphics (until Intel is solid).
- Animations beyond what is needed to feel smooth (may come later).
- COSMIC's own panel/launcher/settings app.

### Anti-goals (failure even if it "works")
- Anything that can break the KDE login: Quilti is never made the default
  session and its `.desktop` file is added only after nested is stable.
- Copying GPL code.
- Windows that disappear (unmapped but still alive and unreachable).

## 2. Constraints
- Machine: Intel Iris Xe (`/dev/dri/card1`, `renderD128`), Fedora 45, Rust 1.100.
- No sudo for the agent: system packages are installed by the user:
  `sudo dnf install libinput-devel libseat-devel systemd-devel mesa-libgbm-devel libdrm-devel pixman-devel libdisplay-info-devel foot xdg-desktop-portal-wlr`
- Real-session (TTY / login screen) verification needs the user at the machine;
  everything else must be verifiable nested or headless by the agent.

## 3. Approaches considered
- **A. New compositor on the Smithay crate, anvil as reference (chosen).** Clean
  layering, pure layout crate, code the owner understands. ~1 day slower to the
  first window.
- B. Fork anvil. Fast start, but floating-centric structure to tear out, and
  owning code you did not watch grow works against the learning goal.
- C. Single crate, tiling mixed with Smithay types. Less setup, but the layout
  can't be tested without a display (violates "pure, tested layout").

## 4. Behaviour to match (checked against cosmic-comp source)

Terminology: a **Split** is a tree node laying out children either in a
**Row** (side by side) or a **Column** (top/bottom). A **Tile** is a leaf: one
window or a **Stack** (tabbed group). The tree is n-ary like COSMIC's (a split
can have 3+ children), unlike the old 2-way Pop Shell tree.

| Behaviour | Rule |
|---|---|
| New window | Splits the focused tile: Row if that tile is wider than tall, else Column; new window goes after (right/below) and gets focus. No focus → split the root by output shape. Empty → becomes root. |
| Close | Window removed from its split; if the split is left with one child the child replaces the split (takes the space). Ratios renormalise. |
| Auto-tiling toggle Super+Y | **Per workspace** (user requirement; COSMIC defaults to global). Off → all tiled windows become floating at their current geometry; On → floating windows (except always-float ones) are inserted into the tree in focus order. |
| Focus Super+←↓↑→ / H J K L | Geometric: nearest window whose rect lies in that direction (overlap on the perpendicular axis preferred, then distance), across tiled and floating. Super+U / Super+I: focus parent split / back into child. |
| Move Super+Shift+arrows / HJKL | COSMIC algorithm: within a split of matching axis, swap with the neighbour, or enter a neighbouring sub-split; at the split's edge, move up a level; if the parent's axis doesn't match, wrap with the parent in a new split of the right axis; at root edge → next output (Phase 5), else no-op. Moving into a Stack adds the window to the stack; moving out of a stack at its edge pops it out next to the stack. Floating windows move by a step. |
| Super+O | Flip the focused window's parent split Row↔Column. |
| Super+G | Float / unfloat the focused window. Floating keeps last floating geometry or centres at 60%. |
| Super+M | Maximize toggle (covers the workspace area minus gaps, above tiles, keeps its tree slot). |
| Super+F11 | Fullscreen toggle (covers the whole output; also via client request). |
| Super+Q, Alt+F4 | Close (xdg_toplevel close request). |
| Super+S | Turn the focused window into a Stack of one, or break the focused stack into separate tiles. Windows join a stack by moving into it. Stack shows a tab bar; Super+arrows along the tabs switch tab before leaving the stack. |
| Super+X | Swap mode: pick a target with focus keys, Super+X again (or Enter) swaps, Esc cancels. |
| Super+R / Super+Shift+R | Keyboard resize mode: arrows grow (R) or shrink (Shift+R) the focused tile in that direction; Esc/Enter leaves. |
| Workspaces | Super+1…9 switch, Super+0 last used, Super+Shift+1…9/0 move window (follows COSMIC: focus stays, window moves). Super+Ctrl+←→/↑↓/HJKL prev/next, Super+Shift+Ctrl+… move window prev/next. Workspaces are per output, numbered 1–9. |
| Mouse | Drag a title bar (ours, or a client's own via xdg_toplevel.move) of a tiled window: a translucent **drop preview** shows the target; drop on a tile's centre = swap, on an edge zone = split that tile on that side and insert, on a stack's tab bar = join the stack. Drop outside any tile/onto empty workspace = append at root. Drag the gap between tiles to resize the split. Super+left-drag moves, Super+right-drag resizes (tiled: resizes splits; floating: free). |
| Always float | xdg_toplevel with a parent, modal dialog hint, fixed size (min == max, both set), X11 override-redirect/modal/non-normal types, plus config regex lists of app_ids and titles. Popups are never toplevels so never tiled. |
| Gaps | Config `gaps = [outer, inner]`, default `[0, 8]` (COSMIC theme default). |
| Active hint | Coloured border around the focused window, default on, 3 px, accent `#4fc3f7`-ish configurable. |
| Fullscreen | Covers output, ignores tiling and gaps, hides layer-shell top/bottom layers while focused. |

Differences from the user's original list (reported to user): global vs per-
workspace toggle; n-ary tree; Super+S semantics; extra bindings above.

## 5. Architecture

Cargo workspace:

```
quilti/
  crates/quilti-layout/   pure library, no Smithay, no IO
  crates/quilti/          the compositor binary (Smithay glue)
  crates/quilti-testclient/  tiny Wayland client for integration tests
  resources/quilti.desktop, resources/quilti-session, resources/quilti-portals.conf
  docs/
```

### 5.1 quilti-layout (pure)
- `WindowId(u64)` opaque handle owned by the compositor.
- `Rect { x, y, w, h }` i32 logical; `Direction`, `Axis {Row, Column}`.
- `Tree`: arena (`Vec<Option<Node>>` + free list, `NodeId(u32)` with
  generation) of `Node::Split { axis, children: Vec<NodeId>, weights: Vec<f64> }`
  and `Node::Tile(Tile)` where `Tile = Window(WindowId) | Stack { windows: Vec<WindowId>, active: usize }`.
  Parent pointers kept; invariants: splits have ≥2 children, weights sum to 1
  and are > min, every window appears exactly once.
- `Workspace { tiling: bool, tree, floating: Vec<Floating>, focus_history, maximized, fullscreen, mode }`.
- `Output`/`Desktop`: per-output list of 9 workspaces, active index, last index.
- API: commands in, `Layout` out. e.g. `insert_window(id, hints)`,
  `remove_window`, `focus(dir)`, `move_focused(dir) -> MoveOutcome`,
  `toggle_orientation`, `toggle_float`, `toggle_stack`, `toggle_tiling`,
  `resize(dir, px)`, `drag_begin/drag_update(point)/drag_drop`,
  `set_workspace`, `move_to_workspace`. `arrange(area, gaps) -> Vec<Placement { id, rect, visible, tab_bar }>`.
- Decision `should_float(WindowInfo, &Rules) -> bool` lives here too (pure).
- Tests: unit tests per behaviour row in section 4, plus `proptest` random
  command sequences checking invariants (no lost windows, no overlap of tiled
  rects, tiles cover the area minus gaps, focus always valid).

### 5.2 quilti (compositor)
Modelled on anvil's layering, rewritten:
- `state.rs`: `Quilti` state; Smithay delegates: compositor, xdg-shell,
  xdg-decoration (prefer SSD), shm, dmabuf, seat, data-device, primary
  selection, output + xdg-output, viewporter, fractional-scale, presentation
  time, xdg-activation, layer-shell, ext-session-lock, idle-inhibit, pointer
  constraints, relative pointer, keyboard-shortcuts-inhibit, wlr-data-control,
  wlr-screencopy, single-pixel-buffer, cursor-shape, XWayland.
- `shell/`: maps Smithay windows ↔ `WindowId`, applies `Placement`s by sending
  configures (size + tiled states), tracks mapped/unmapped, title/app_id.
- `input/`: xkb keyboard, keybinding table from config (defaults = COSMIC),
  pointer, grabs (move/resize/tile-drag), modes (resize, swap).
- `render/`: GlesRenderer; element order per output: background → bottom/
  background layers → tiled → floating → maximized → top layer → fullscreen →
  overlay layer → cursor. Our own elements: active hint border, SSD title bar
  (title text via `ab_glyph` + system font found with `fc-match`), stack tab
  bar, drop preview. Damage tracking via `OutputDamageTracker`.
- `backend/`: `winit` (nested, GLES), `headless` (Smithay **Pixman** CPU
  renderer into an offscreen image — no GPU needed, so it runs identically in
  CI; used by integration tests and PNG screenshots), `udev` (libseat session,
  DRM/GBM `DrmCompositor`, GLES, libinput, hot-plug). Our custom elements
  (borders, title bars, tabs, drop preview) are generic over the renderer
  (`SolidColorRenderElement`, `MemoryRenderBuffer`) so they work on both.
- `ipc.rs`: Unix socket `$XDG_RUNTIME_DIR/quilti-$WAYLAND_DISPLAY.sock`
  (mode 0600, same user only, like `swaymsg`), JSON lines: `get_tree`,
  `get_windows`, `action <name>`, `screenshot <path>`, `reload`. CLI:
  `quilti msg …`. Synthetic input injection (`test_input`) is compiled only with
  the cargo feature `test-hooks`, which integration tests enable; normal
  builds don't have it.
- `config.rs`: `~/.config/quilti/config.toml` (keybindings, gaps, active hint,
  colours, float rules, xkb, outputs scale/mode, autostart, terminal). Bad
  config never prevents startup: log the error, fall back to defaults.
- Logging: `tracing`; to `journald` when started as a session, to stderr
  nested.
- Robustness: no panics on client data; a panic hook logs to the journal; on
  `SIGTERM`/Super+Alt+Escape clean exit.

### 5.3 Session (Phase 4)
- `quilti-session` shell script: imports env into systemd --user / D-Bus
  activation env, sets `XDG_CURRENT_DESKTOP=Quilti:KDE` (so Qt apps use
  Breeze/KDE platform theme and portal-kde), exec's `quilti --session`.
- `/usr/share/wayland-sessions/quilti.desktop` installed by `make install`-like
  script run by the user with sudo; never the default.
- Portals: `quilti-portals.conf` → `default=kde;gtk`, `ScreenCast=wlr`,
  `Screenshot=wlr` (needs `xdg-desktop-portal-wlr`).

### 5.4 Outputs and hot-plug
Workspaces 1–9 belong to an output (by connector name). When an output is
unplugged, each of its workspaces' windows is moved into the same-numbered
workspace of the first remaining output (tiled windows inserted as new tiles,
floating kept floating); each window remembers its home output name, and when
that output returns its windows move back. A window is therefore never on a
workspace that isn't reachable. Nested (winit) has exactly one output.

### 5.5 XWayland
Smithay's built-in `X11Wm` (MIT), started lazily on first X11 client socket
connection, `DISPLAY` exported to the session environment (Phase 5).
`xwayland-satellite` is the fallback if Steam proves unworkable.

## 6. Testing
1. `quilti-layout` unit + property tests (cargo test, no display).
2. Integration: start `quilti --backend headless` on a private socket, run
   `quilti-testclient` instances (xdg toplevels with shm buffers, can set
   min/max size, parent, app_id), assert via IPC that the tree and the configure
   sizes the clients received match expectations; drive keybindings through IPC
   `action`, pointer drags via an IPC test-input command.
3. Nested smoke runs in the KDE session (winit) with foot/Konsole, evidence =
   screenshots taken via IPC `screenshot`.
4. CI (GitHub Actions, `fedora:45` container with the devel packages): build,
   clippy, `cargo test --workspace` including headless integration tests
   (Pixman, no GPU). "Green" = all of those pass.
5. Real session: checklist the user runs from TTY3, then login screen.

## 7. Phases and exit checks

| Phase | Content | Exit check (agent-verifiable) |
|---|---|---|
| 1 Skeleton | workspace, winit backend, xdg-shell, seat, keyboard/pointer, spawn terminal, IPC `get_windows`, headless backend, test client, CI | nested run shows foot/Konsole typing works (screenshot); headless integration test: client maps, gets configured |
| 2 Tiling core | `quilti-layout` tree + workspace focus/move/orientation/float/close/maximize/fullscreen; keybinding table; compositor applies placements | layout unit + property tests; integration: 3 clients → expected rects; actions via IPC change tree as expected; nested screenshots |
| 3 Pop features | workspaces 1–9, stacks + tab bar, SSD title bars, mouse drag with drop preview, gap resize, resize & swap modes, gaps, active hint, float rules, config file | unit tests per rule; integration drag tests via `test_input`; nested screenshots |
| 4 Real session | udev/DRM/GBM/libinput/libseat backend, `quilti-session`, `quilti.desktop`, install script, journald logging | builds; nested still green; **user**: TTY3 checklist, then login screen |
| 5 Daily driver | multi-output + hot-plug, XWayland, layer-shell, session lock, screencopy + portals, clipboard/primary/data-control, DnD, HiDPI/fractional, idle inhibit, pointer constraints, output config, autostart | integration tests per protocol where feasible (headless, multi-output headless); nested runs with waybar/fuzzel/swaylock/grim; **user**: real-hardware checklist |

The `.desktop` file is only *installed* (by the user, with sudo) after Phase 4's
TTY3 check passes; it is never made the default session.

## 8. Workflow
- Branch per phase (`phase-1-skeleton`, …), PR to `main`, merged by the agent
  once CI is green and the phase's agent-verifiable exit checks pass. The user
  asked for continuous execution, so the agent does not wait between phases;
  checks that need the user at the machine are written as a checklist in
  `docs/testing/real-session.md` and reported as **unverified** until run.
- Small commits, each building and passing tests.
- Smithay is pinned to git `57e69728632a5bff49a1f278d5fc1559e847e57e`
  (master, 2026-12-01) like cosmic-comp does: crates.io 0.7.0 is from 2025-06
  and 25k lines behind. (Changed from the earlier "use 0.7.0" call.)

## 9. Left to the builder
Exact visual metrics (title bar height 28 px, tab bar look), drop-zone sizes
(edge zone = 25% of the tile side), resize step (32 px keyboard), min tile size
(64 px), default colours — tune to feel like COSMIC.
