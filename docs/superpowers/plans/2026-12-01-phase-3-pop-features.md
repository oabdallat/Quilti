# Phase 3 — Pop Features Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The rest of Pop/COSMIC's tiling feel: workspaces 1–9, stacks with tabs, server-side title bars, mouse drag with drop preview, gap and keyboard resize, swap mode, active hint, popup grabs, and a config file.

**Architecture:** Behaviour lands in `quilti-layout` first (pure, tested): `Desktop` (9 workspaces), stack tiles, resize, swap, drop targets. The compositor then draws our own elements (title bars, tabs, active hint, drop preview) as render elements generic over the renderer, and adds pointer grabs and keyboard modes. A synthetic-input IPC command behind the `test-hooks` feature lets headless tests drag and type.

**Tech Stack:** Rust 2024, Smithay (pinned), `ab_glyph` (MIT/Apache) for text with a system font found via `fc-match`, `toml` + `serde` for config, `dirs`-free XDG path logic.

**Spec:** `docs/superpowers/specs/2026-12-01-quilti-design.md` (§4 table, §5.2)

## Global Constraints
- No Claude attribution in commits/PRs.
- Layout behaviour is unit-tested in `quilti-layout`; compositor behaviour by headless integration tests.
- Title bar height 28 px; tab bar height 28 px; active hint 3 px, colour `#4fc3f7`; drop-zone edge = 25% of tile side; keyboard resize step 32 px; minimum tile 64 px.
- Nested main modifier stays Alt; tests use IPC actions or `test_input` (never host input).
- Bad config never prevents start-up: log and fall back to defaults.

## Review Focus
1. Window closes while it is the active tab of a stack → next tab becomes active, stack with one window left stays a stack (COSMIC keeps it), no empty stacks. Test in Task 2.
2. Moving a window to a workspace that is not visible → it is unmapped from the space but not lost; switching there shows it. Test in Task 1 and Task 7.
3. Drag released outside any tile / outside the output → window returns to its original place. Test in Task 5.
4. Config file with a syntax error or unknown key → defaults used, warning logged, `reload` reports the error. Test in Task 9.
5. Popup (menu) opened, then its parent closes → no panic, grab released. Test in Task 7.

---

### Task 1: Desktop with workspaces 1–9 (layout)
**Files:** Create `crates/quilti-layout/src/desktop.rs`.
**Produces:** `Desktop::new(area, gaps)`; `active() -> usize` (0-based); `workspace(&self, i) -> &Workspace`, `current(&mut self) -> &mut Workspace`; `switch_to(i)` (remembers previous for `switch_last()`); `switch_next()/switch_prev()` (clamped 0..=8); `move_focused_to(i) -> bool` (window keeps floating/tiled kind; focus stays on current workspace — COSMIC); `move_focused_next/prev`; `workspace_of(id) -> Option<usize>`; `remove_window(id)` (any workspace); `set_area/set_output` (all workspaces); `visible_windows() -> Vec<WindowId>`.
- [ ] Tests: `switch_and_back` (switch_to 3, switch_last → 0); `move_window_to_other_workspace` (moved window absent from ws0 placements, present in ws2; focus on ws0 goes to previous window); `remove_from_hidden_workspace`; `tiling_toggle_is_per_workspace`; proptest of random switch/move/add/remove with `check()` on all 9.
- [ ] Implement; `cargo test -p quilti-layout` PASS; commit `feat(layout): nine workspaces`.

### Task 2: Stacks (layout)
**Files:** Modify `tree.rs` (`Node::Leaf` gains `Tile::Window(id) | Tile::Stack { windows, active }`), `workspace.rs`.
**Produces:** `Workspace::toggle_stack()` (Super+S: window → stack of one; stack → separate tiles split along the stack's longer side); moving a window into a stack neighbour joins it at the end and makes it active; `focus_dir` Left/Right inside a stack switches tabs before leaving; `Move` Left/Right at a stack's first/last tab moves the window out beside the stack; `Placement` gains `tabs: Option<Tabs { rect: Rect, ids: Vec<WindowId>, active: usize }>` and `Layer::Hidden` for inactive tabs; the window rect of a stack member excludes the 28 px tab bar.
- [ ] Tests: `super_s_makes_stack_of_one`; `move_into_stack_joins`; `focus_cycles_tabs_then_leaves`; `move_out_of_stack`; `close_active_tab` (Review Focus 1); `unstack_splits`; proptests updated to include ToggleStack.
- [ ] Implement; PASS; commit `feat(layout): stacks`.

### Task 3: Resize and swap (layout)
**Produces:** `Tree::resize(id, dir, px, area, gaps) -> bool` (grows the window's edge in `dir` by `px` by moving the nearest split boundary on that side; shrinks with negative px; clamps every tile ≥ 64 px); `Tree::boundary_at(point, area, gaps) -> Option<Boundary { split, index, axis }>` (point inside a gap between siblings) and `Tree::drag_boundary(b, point, area, gaps)`; `Workspace::swap(a, b)` (positions swap, works tiled↔tiled, tiled↔floating keeps kinds per position).
- [ ] Tests: `grow_right_moves_boundary` (Row[1,2], resize 1 Right 32 → 1 is 668 wide, 2 604); `shrink_clamps_at_min`; `resize_at_screen_edge_is_noop`; `boundary_hit_in_gap`; `drag_boundary_sets_weights`; `swap_two_tiles`.
- [ ] Implement; PASS; commit `feat(layout): resize and swap`.

### Task 4: Drop targets (layout)
**Produces:** `Workspace::drop_target(dragged, point) -> Option<DropTarget { kind: DropKind, preview: Rect }>` with `DropKind::{Swap(id), Beside(id, Direction), JoinStack(id), Root}`: over a tile's centre → Swap; within 25% of an edge → Beside (preview = half of that tile); over a stack's tab bar → JoinStack; empty area → Root (preview = area). `Workspace::drop_window(dragged, kind)`.
- [ ] Tests per kind with exact preview rects; `drop_on_itself_is_none`.
- [ ] Implement; PASS; commit `feat(layout): drop targets for tile dragging`.

### Task 5: Compositor — workspaces, stacks, modes, actions
**Files:** `shell.rs` (owns `Desktop`; windows on hidden workspaces are unmapped from `Space` but kept in a `hidden` list; switching maps/unmaps), `input.rs` (actions: `Workspace(n)`, `MoveToWorkspace(n)`, `LastWorkspace`, `MoveToLastWorkspace`, `NextWorkspace`, `PrevWorkspace`, `MoveToNextWorkspace`, `MoveToPrevWorkspace`, `ToggleStacking`, `SwapMode`, `ResizeMode(Outwards|Inwards)`; key-mode state machine: in resize mode arrows resize (`Super+R` grows, `Super+Shift+R` shrinks), Enter/Escape leave; in swap mode focus keys pick, Super+X/Enter swaps, Escape cancels), bindings per spec table.
**Test-hooks:** `ipc.rs` `Request::TestInput { events: Vec<TestEvent> }` with `TestEvent::{PointerMove{x,y}, Button{button:u32, pressed:bool}, Key{keysym:String, pressed:bool}, Mods{…}}` compiled only with `test-hooks`.
- [ ] Integration tests (`tests/pop.rs`): `workspaces_switch_and_move` (Review Focus 2); `super_s_stack_and_tabs` (two windows in one stack share a rect minus 28 px; inactive one not listed as visible); `resize_mode_keys` via `test_input`; `swap_mode_swaps`.
- [ ] Implement; PASS; commit `feat: workspaces, stacks, resize and swap modes`.

### Task 6: Drawing our own elements
**Files:** Create `crates/quilti/src/render/{mod,elements,text}.rs` (move `render.rs` into `render/mod.rs`). Elements: active hint (four `SolidColorRenderElement` strips, 3 px, around the focused window, tiled or floating), title bar for SSD windows (background, title text, close button "×"), stack tab bar (one tab per window, active highlighted), drop preview (translucent accent rect, 30% alpha). Text: `ab_glyph` rasterises into a `MemoryRenderBuffer` cached per (text, width, active) key; font path from `fc-match -f '%{file}' sans-serif`, fallback: no text.
**Decorations:** `xdg-decoration` global; prefer server-side; tiled and floating SSD windows get a 28 px title bar inside their placement rect (client rect shrinks by 28 px from the top).
- [ ] Integration tests (headless screenshots): `active_hint_drawn` (pixel at focused window's border = accent colour, unfocused border = not accent); `ssd_title_bar_reserved` (client with `--ssd` flag gets configure height = tile height − 28); `tab_bar_drawn_for_stack`.
- [ ] Implement; PASS; commit `feat: title bars, tabs, active hint`.

### Task 7: Pointer grabs
**Files:** Create `crates/quilti/src/grabs/{mod,tile_drag,resize,move_float}.rs`.
- Title-bar press-drag (our SSD bar or client `xdg_toplevel.move`) on a tiled window → `TileDragGrab`: window follows pointer at 60% scale preview, drop preview from `drop_target`, release → `drop_window` or restore (Review Focus 3).
- Floating window move/resize grabs (client requests, Super+left drag, Super+right drag).
- Pointer pressed in a gap → `BoundaryGrab` (drag_boundary); cursor shape set.
- Popup grabs: `PopupPointerGrab`/`PopupKeyboardGrab` from Smithay's `PopupManager::grab_popup`.
- [ ] Integration tests via `test_input`: `drag_title_to_swap`, `drag_to_edge_splits`, `drag_released_outside_restores`, `drag_gap_resizes`, `popup_parent_closes` (Review Focus 5: test client `--popup` flag opens an xdg_popup, then the parent is killed).
- [ ] Implement; PASS; commit `feat: mouse drag, drop preview, gap resize, popup grabs`.

### Task 8: Config file
**Files:** Create `crates/quilti/src/config.rs`: `~/.config/quilti/config.toml` (or `$XDG_CONFIG_HOME`): `[general] terminal, gaps = [outer, inner], active_hint = true, active_hint_color = "#4fc3f7", title_bars = true`, `[keyboard] layout, variant, options, repeat_rate, repeat_delay`, `[float_rules] app_ids = [...], titles = [...]`, `[bindings] "Super+Return" = "terminal"` (overrides/additions; `"none"` disables), `autostart = [...]`. IPC `reload` re-reads and applies.
- [ ] Unit tests: defaults; parse full example; unknown key → warning list, defaults kept; bad TOML → `Err` with line number; binding override replaces default. Integration: `reload_reports_error` (Review Focus 4).
- [ ] Implement; PASS; commit `feat: config file with reload`.

### Task 9: Phase close
- [ ] README (all bindings, config example); nested screenshots of stack tabs, title bars, active hint, drag preview, workspace switch in `<scratchpad>/evidence/phase3/`; clippy/fmt/test; PR `phase-3-pop-features`; CI; final review; merge.
