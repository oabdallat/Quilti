# Phase 2 — Tiling Core Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pop/COSMIC auto-tiling on one workspace: new windows split the focused tile, closing collapses, focus/move by direction, flip orientation, float, toggle tiling, maximize, fullscreen, close — as a pure tested `quilti-layout` crate driven by the compositor.

**Architecture:** `quilti-layout` holds a `Tree` (arena of splits and tiles) and a `Workspace` (tree + floating list + focus history + maximized/fullscreen) and exposes commands and `placements()`. The compositor owns one `Workspace`, translates xdg events and key bindings into commands, and applies placements (position, size, xdg states) to Smithay windows.

**Tech Stack:** Rust 2024; `quilti-layout` depends only on `regex` (float rules) and dev-dep `proptest`.

**Spec:** `docs/superpowers/specs/2026-12-01-quilti-design.md` (§4 behaviour table, §5.1)

## Global Constraints
- `quilti-layout` has no Smithay/IO dependency; every behaviour has a unit test there.
- Coordinates are logical `i32`; `Rect { x, y, w, h }`.
- Gaps default `Gaps { outer: 0, inner: 8 }` (COSMIC default).
- New window: split focused tile — `Row` (side by side) if that tile's `w > h`, else `Column`; new window after (right/below), focused. No focus → split root by area shape. Empty → becomes root.
- Close: remove; a split left with one child is replaced by that child.
- Tree is n-ary; weights per split sum to 1.0.
- MIT; never copy cosmic-comp code (behaviour only).
- Nested (winit) default main modifier is **Alt** (KWin swallows Super); `QUILTI_NESTED_MOD=super` restores Super. Real sessions use Super.

## Review Focus
1. Window closes while it is maximized or fullscreen → state cleared, remaining windows re-tiled, no dangling id. Test in Task 2 (`close_maximized_clears_state`).
2. Client's minimum size larger than its tile → compositor must not loop configuring; window keeps its tile rect, overflow clipped later (Phase 3). Test in Task 4 (`min_size_larger_than_tile_is_stable`).
3. Every window closed in random order / random command sequences → no panic, invariants hold, focus valid. Proptest in Task 1 and Task 3.
4. Client sets fullscreen then unmaps without unsetting → workspace has no fullscreen, others visible. Test in Task 2 (`remove_fullscreen_window`).
5. Toggling tiling off then on with a dialog open → dialog stays floating. Test in Task 2 (`toggle_tiling_keeps_always_float`).

---

### Task 1: Geometry and split tree

**Files:**
- Create: `crates/quilti-layout/src/geometry.rs` — `Rect { x, y, w, h }` (+`center()`, `shrink(px)`), `Direction { Left, Right, Up, Down }` (+`axis() -> Axis`, `forward() -> bool` true for Right/Down), `Axis { Row, Column }` (+`flip()`), `Gaps { outer, inner }`.
- Create: `crates/quilti-layout/src/tree.rs` — `WindowId(pub u64)`, private `NodeId(usize)`; `pub struct Tree` (arena `Vec<Option<Node>>`, free list, `root: Option<NodeId>`); `Node::Split { axis, children: Vec<NodeId>, weights: Vec<f64>, parent: Option<NodeId> }`, `Node::Leaf { window: WindowId, parent: Option<NodeId> }`.
- Modify: `crates/quilti-layout/src/lib.rs` — re-exports.

**Interfaces (Produces):**
- `Tree::new() -> Tree`, `is_empty()`, `contains(WindowId) -> bool`, `windows() -> Vec<WindowId>` (tree order)
- `Tree::insert(&mut self, new: WindowId, target: Option<WindowId>, area: Rect, gaps: Gaps)` — applies the new-window rule using target's arranged rect (or `area` when no target)
- `Tree::insert_beside(&mut self, new: WindowId, target: WindowId, dir: Direction)` — split target on that side
- `Tree::remove(&mut self, id: WindowId) -> bool`
- `Tree::arrange(&self, area: Rect, gaps: Gaps) -> Vec<(WindowId, Rect)>` — outer gap shrinks area; inner gap between siblings; integer pixels distributed so the last child absorbs rounding; tiles never overlap.
- `Tree::parent_axis(id) -> Option<Axis>`, `Tree::flip_parent(id) -> bool`
- `Tree::check(&self) -> Result<(), String>` — invariants: splits have ≥2 children; weights len matches and sum within 1e-6 of 1; parent pointers consistent; each window once.

- [ ] **Step 1: Write failing tests** in `tree.rs`:
  - `one_window_fills_area`: insert 1 into empty, area 1280×720, gaps(0,8) → `[(1, Rect{0,0,1280,720})]`.
  - `second_window_splits_wide_tile_side_by_side`: insert 1, then 2 target 1 → rects `{0,0,636,720}` and `{644,0,636,720}`.
  - `third_window_splits_tall_tile_top_bottom`: then 3 target 2 → 2 = `{644,0,636,356}`, 3 = `{644,364,636,356}`.
  - `close_gives_space_to_sibling`: remove 3 → layout equals the two-window case; `check()` ok.
  - `closing_middle_of_three_way_split_renormalises`: build Row [1,2,4] via `insert_beside(4, 2, Right)`; remove 2 → weights sum 1, 1 and 4 each 636 wide.
  - `outer_gap_shrinks_area`: gaps(10,8), one window → `{10,10,1260,700}`.
  - `flip_parent_turns_row_into_column`.
  - `proptest random_insert_remove_keeps_invariants`: ≤40 ops of insert(target = random existing) / remove(random existing); after each op `check()` ok, rects pairwise non-overlapping, each rect w,h ≥ 1 when area ≥ 1280×720 and ≤ 12 windows, sum of areas ≤ area.
- [ ] **Step 2:** `cargo test -p quilti-layout` → FAIL (types missing).
- [ ] **Step 3:** Implement. New child weight = 1/n, existing weights scaled by (1−1/n).
- [ ] **Step 4:** `cargo test -p quilti-layout` → PASS.
- [ ] **Step 5:** Commit `feat(layout): split tree with arrange, insert and remove`.

### Task 2: Workspace — focus, float, tiling toggle, maximize, fullscreen, float rules

**Files:**
- Create: `crates/quilti-layout/src/rules.rs` — `WindowInfo { app_id: String, title: String, has_parent: bool, modal: bool, min_size: Option<(i32,i32)>, max_size: Option<(i32,i32)> }`; `FloatRules { app_ids: Vec<Regex>, titles: Vec<Regex> }` (Default empty); `pub fn should_float(info: &WindowInfo, rules: &FloatRules) -> bool` — true if parent, modal, `min == max` with both set and non-zero, or regex match.
- Create: `crates/quilti-layout/src/workspace.rs`.

**Interfaces (Produces):**
- `Layer { Tiled, Floating, Maximized, Fullscreen }`; `Placement { id: WindowId, rect: Rect, layer: Layer, focused: bool }`
- `Workspace::new(area: Rect, gaps: Gaps) -> Workspace` (tiling on)
- `add_window(&mut self, id, float: bool, size_hint: Option<(i32,i32)>)` → tiled via `Tree::insert(target = focused tiled window)` or floating centred at `size_hint` or 60% of area; focuses it; clears maximized/fullscreen of other windows.
- `remove_window(&mut self, id)` → focus goes to most-recently-focused remaining window.
- `focus(&mut self, id)`, `focused() -> Option<WindowId>`, `focus_dir(&mut self, dir) -> bool` (geometric, below)
- `toggle_float(&mut self)`, `toggle_tiling(&mut self)`, `tiling() -> bool`, `toggle_maximize(&mut self)`, `set_fullscreen(&mut self, id, on: bool)`, `toggle_orientation(&mut self)`
- `set_area(&mut self, area: Rect)`; `placements(&self) -> Vec<Placement>` bottom-to-top: tiled (tree order), floating (stack order), maximized, fullscreen.
- `check(&self) -> Result<(), String>` — tree check + every window in exactly one of tree/floating + focus valid.

Geometric focus algorithm (`focus_dir`): candidates = all visible placements except focused whose rect lies in `dir` (e.g. Left: `c.x + c.w <= f.x + 8`); rank by (1) overlaps focused on the perpendicular axis first, (2) edge distance along the axis, (3) most recently focused. Focusing a floating window raises it to the top of the stack.

Maximize/fullscreen rule (ruling-worthy, matches "never lose windows"): focusing or adding a different window clears `maximized`; fullscreen is cleared likewise unless the newly focused window is floating (dialogs of a fullscreen app stay above it).

- [ ] **Step 1: Write failing tests** in `workspace.rs` / `rules.rs`:
  - `new_window_is_focused`; `close_focuses_previous` (add 1,2,3; focus 1; remove 1 → focused 3).
  - `focus_right_picks_most_recent_in_column`: tiles 1 | [2 / 3]; focus 3 then 1; `focus_dir(Right)` → 3.
  - `focus_left_from_right_column` → 1; `focus_dir(Up)` at top → false, focus unchanged.
  - `float_and_unfloat_roundtrip`: 2 tiled, toggle_float on 2 → layer Floating, 1 fills area; toggle again → back to split.
  - `toggle_tiling_off_keeps_positions`: rects equal before/after, layers Floating; on again → tiled.
  - `toggle_tiling_keeps_always_float` (Review Focus 5): dialog added with float=true stays Floating after off→on.
  - `maximize_covers_area_above_tiles`; `close_maximized_clears_state` (Review Focus 1); `remove_fullscreen_window` (Review Focus 4): fullscreen rect == area passed as `output` (Workspace stores `output: Rect` separately from work area via `set_output(rect)`), others visible after removal.
  - `dialog_rules`: parent → float; modal → float; min==max → float; app_id regex `^pavucontrol$` → float; normal → tile.
  - `proptest random_workspace_commands`: random add(float?)/remove/focus_dir/toggle_* sequences, `check()` after each.
- [ ] **Step 2:** Run → FAIL.  **Step 3:** Implement.  **Step 4:** `cargo test -p quilti-layout` → PASS.
- [ ] **Step 5:** Commit `feat(layout): workspace focus, floating, maximize, fullscreen, float rules`.

### Task 3: Move window by direction

**Interfaces (Produces):** `Tree::move_window(&mut self, id, dir) -> MoveOutcome` with `enum MoveOutcome { Moved, AtEdge }`; `Workspace::move_dir(&mut self, dir) -> MoveOutcome` (floating: shift by 32 px, clamped to area).

Algorithm (behaviour after COSMIC, own implementation). Let `L` be the leaf, `A = dir.axis()`:
1. Walk up from `L` to find the first ancestor split `G` with `G.axis == A` whose child `C` on the path from `L` has a sibling in `dir`.
2. If found and `C == L`: let `N` be that sibling. If `N` is a leaf → swap `L` and `N` positions (weights stay with positions). If `N` is a split → remove `L` and insert it into `N`: at index 0 (moving forward) / end (moving backward) when `N.axis == A`, else at `N.len()/2`.
3. If found and `C != L`: remove `L` from where it is and insert it into `G` directly beside `C` on the `dir` side.
4. Not found: if the root is a split with `axis != A` → remove `L`, make a new root split with axis `A` holding `[rest, L]` (forward) or `[L, rest]`. Otherwise → `AtEdge`.
After any removal, collapse single-child splits.

- [ ] **Step 1: Write failing tests** in `tree.rs`:
  - `move_right_swaps_in_row`: Row[1,2], move 1 Right → Row[2,1].
  - `move_left_at_edge_is_noop`: Row[1,2], move 1 Left → AtEdge, unchanged.
  - `move_right_out_of_column`: Row[1, Col[2,3]], move 1 Right → 1 enters Col at index 0: Row[Col[1,2,3]] collapsed to Col[1,2,3]? — expected: `Col[1,2,3]`... (no: with rule 2, N is Col with axis ≠ Row so insert at len/2 → Col[2,1,3]; Row now has one child → collapses) → assert windows order `[2,1,3]` and root axis Column.
  - `move_right_from_column_into_parent_row`: Row[Col[1,2],3], move 2 Right → Row[1,2,3].
  - `move_right_wraps_column_root`: Col[1,2], move 2 Right → Row[1,2].
  - `move_down_in_column_swaps`: Col[1,2], move 1 Down → Col[2,1].
  - `proptest random_moves_keep_invariants`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat(layout): move windows by direction`.

### Task 4: Compositor drives the layout

**Files:**
- Modify: `crates/quilti/Cargo.toml` (dep `quilti-layout`), `shell.rs` (replace phase-1 fill policy with a `Workspace`; `shell::WindowId` replaced by `quilti_layout::WindowId`), `handlers/xdg_shell.rs` (maximize/fullscreen/unmaximize/unfullscreen requests, min/max size → `WindowInfo`), `input.rs` (`Action` gains `Focus(Direction)`, `Move(Direction)`, `ToggleOrientation`, `ToggleFloating`, `ToggleTiling`, `Maximize`, `Fullscreen`, `Close`), `bindings.rs` (default table below), `ipc.rs` (`Request::Action { action: String }`, `Request::GetTree` → `{"tiling":bool,"focused":id,"placements":[{id,x,y,w,h,layer}]}`), `backend/winit.rs` (nested modifier).
- Test: `crates/quilti/tests/tiling.rs`.

`Quilti::apply_layout()`: for each placement → `space.map_element(window, rect.loc - window.geometry().loc, false)`; pending state size = rect size, states: Tiled{Left,Right,Top,Bottom} for `Layer::Tiled`, Maximized, Fullscreen accordingly, Activated for focused; `send_pending_configure()` (Smithay only sends when changed). Raise elements in placement order. Keyboard focus follows `ws.focused()`.

Default bindings (Super = Alt when nested): Super+←↓↑→/H J K L focus; Super+Shift+same move; Super+O orientation; Super+G float; Super+Y tiling; Super+M maximize; Super+F11 fullscreen; Super+Q and Alt+F4 close; Super+T terminal; Super+Alt+Escape quit. Action names for IPC: `focus_left|right|up|down`, `move_left|…`, `toggle_orientation`, `toggle_floating`, `toggle_tiling`, `maximize`, `fullscreen`, `close`.

- [ ] **Step 1: Write failing integration tests** (`tests/tiling.rs`, harness from Phase 1):
  - `two_clients_side_by_side`: rects `{0,0,636,720}`, `{644,0,636,720}`.
  - `three_clients_pop_split`: third splits the focused right tile top/bottom.
  - `close_action_collapses`: `action close` → client prints `{"close":true}` and exits → remaining window fills 1280×720.
  - `focus_and_move_actions`: 2 clients; `focus_left` → focused id 1; `move_right` → id 1 now at x=644.
  - `dialog_floats`: client `--min 300,200 --max 300,200` → layer Floating, centred, size 300×200; tiled window still full size.
  - `maximize_and_fullscreen`: `maximize` → focused rect 1280×720 layer Maximized, client got `maximized:true`; `fullscreen` likewise.
  - `min_size_larger_than_tile_is_stable` (Review Focus 2): clients with `--min 900,100` ×2 → within 1 s each client printed ≤ 3 configures.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** `cargo test --workspace --features quilti/test-hooks` → PASS.
- [ ] **Step 5:** Commit `feat: compositor tiles windows with quilti-layout`.

### Task 5: Phase close
- [ ] Nested smoke in KDE: 3 Konsoles via Alt+T (or `-c`), screenshots after: open 3, `focus_left`, `move_right`, `toggle_orientation`, `toggle_floating`, `toggle_tiling` (via `quilti msg`), saved to `<scratchpad>/evidence/phase2/`.
- [ ] README keybinding table + nested Alt note; clippy/fmt/test green; push `phase-2-tiling-core`, PR, CI green, final review, merge.
