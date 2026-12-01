//! A workspace: the tiling tree plus floating windows, focus and fullscreen.

use std::collections::{HashMap, HashSet};

use crate::{Direction, Gaps, Rect, Tree, WindowId};

/// A stack's window area: its tile minus the tab bar.
fn below_bar(r: Rect) -> Rect {
    let bar = crate::TAB_BAR_HEIGHT.min(r.h - 1).max(0);
    Rect::new(r.x, r.y + bar, r.w, r.h - bar)
}

/// Where a window is drawn. Placements are returned bottom-to-top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Tiled,
    Floating,
    Maximized,
    Fullscreen,
    /// An inactive tab of a stack: not drawn.
    Hidden,
}

/// What dropping a dragged window at a point does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropKind {
    /// Trade places with this window.
    Swap(WindowId),
    /// Split this window's tile and go on that side of it.
    Beside(WindowId, Direction),
    /// Become a tab of the stack holding this window.
    JoinStack(WindowId),
    /// Append to the layout's root (empty space or a gap).
    Root,
}

/// A drop target and the rectangle to preview it with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropTarget {
    pub kind: DropKind,
    pub preview: Rect,
}

/// A stack's tab bar, for drawing tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackInfo {
    pub bar: Rect,
    pub windows: Vec<WindowId>,
    pub active: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub id: WindowId,
    pub rect: Rect,
    pub layer: Layer,
    pub focused: bool,
}

#[derive(Debug, Clone, Copy)]
struct Floating {
    id: WindowId,
    rect: Rect,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    /// Where tiles and maximized windows go (output minus panels).
    area: Rect,
    /// The whole output, for fullscreen windows.
    output: Rect,
    gaps: Gaps,
    tiling: bool,
    pub(crate) tree: Tree,
    /// Bottom to top.
    floating: Vec<Floating>,
    /// Focus history; the last entry is the focused window.
    focus: Vec<WindowId>,
    maximized: Option<WindowId>,
    fullscreen: Option<WindowId>,
    /// Windows that float no matter what (dialogs, fixed-size, rules).
    always_float: HashSet<WindowId>,
    /// Last floating geometry, restored when a window floats again.
    float_memory: HashMap<WindowId, Rect>,
}

impl Workspace {
    pub fn new(area: Rect, gaps: Gaps) -> Workspace {
        Workspace {
            area,
            output: area,
            gaps,
            tiling: true,
            tree: Tree::new(),
            floating: Vec::new(),
            focus: Vec::new(),
            maximized: None,
            fullscreen: None,
            always_float: HashSet::new(),
            float_memory: HashMap::new(),
        }
    }

    pub fn tiling(&self) -> bool {
        self.tiling
    }

    pub fn area(&self) -> Rect {
        self.area
    }

    pub fn set_area(&mut self, area: Rect) {
        self.area = area;
    }

    pub fn set_output(&mut self, output: Rect) {
        self.output = output;
    }

    pub fn set_gaps(&mut self, gaps: Gaps) {
        self.gaps = gaps;
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.tree.contains(id) || self.floating.iter().any(|f| f.id == id)
    }

    /// Dialogs, fixed-size and rule-matched windows: they float and keep their size.
    pub fn is_always_float(&self, id: WindowId) -> bool {
        self.always_float.contains(&id)
    }

    pub fn is_floating(&self, id: WindowId) -> bool {
        self.floating.iter().any(|f| f.id == id)
    }

    /// All windows, in focus-history order (oldest first).
    pub fn windows(&self) -> Vec<WindowId> {
        self.focus.clone()
    }

    /// Text form of the tiling tree, e.g. `Row[1,Col[2,3]]`.
    pub fn describe(&self) -> String {
        self.tree.describe()
    }

    pub fn focused(&self) -> Option<WindowId> {
        self.focus.last().copied()
    }

    fn centered(&self, size: (i32, i32)) -> Rect {
        let w = size.0.clamp(1, self.area.w.max(1));
        let h = size.1.clamp(1, self.area.h.max(1));
        Rect::new(
            self.area.x + (self.area.w - w) / 2,
            self.area.y + (self.area.h - h) / 2,
            w,
            h,
        )
    }

    fn default_float_rect(&self, id: WindowId, size_hint: Option<(i32, i32)>) -> Rect {
        if let Some(r) = self.float_memory.get(&id) {
            return *r;
        }
        let size = size_hint.unwrap_or((self.area.w * 6 / 10, self.area.h * 6 / 10));
        self.centered(size)
    }

    fn last_focused_tiled(&self) -> Option<WindowId> {
        self.focus
            .iter()
            .rev()
            .copied()
            .find(|id| self.tree.contains(*id))
    }

    /// Adds a window: tiled (splitting the focused tile) unless `float` is set or
    /// tiling is off. The new window gets focus.
    pub fn add_window(&mut self, id: WindowId, float: bool, size_hint: Option<(i32, i32)>) {
        if self.contains(id) {
            return;
        }
        if float {
            self.always_float.insert(id);
        }
        if float || !self.tiling {
            let rect = self.default_float_rect(id, size_hint);
            self.floating.push(Floating { id, rect });
        } else {
            let target = self.last_focused_tiled();
            self.tree.insert(id, target, self.area, self.gaps);
        }
        self.focus.push(id);
        self.focus(id);
    }

    pub fn remove_window(&mut self, id: WindowId) {
        self.tree.remove(id);
        self.floating.retain(|f| f.id != id);
        self.focus.retain(|f| *f != id);
        self.always_float.remove(&id);
        self.float_memory.remove(&id);
        if self.maximized == Some(id) {
            self.maximized = None;
        }
        if self.fullscreen == Some(id) {
            self.fullscreen = None;
        }
    }

    /// Focuses `id`, raising it if floating. Focusing another window ends a
    /// maximized state; fullscreen survives only for floating (dialog) windows,
    /// so nothing ever stays hidden behind a fullscreen window by accident.
    pub fn focus(&mut self, id: WindowId) {
        if !self.contains(id) {
            return;
        }
        self.focus.retain(|f| *f != id);
        self.focus.push(id);
        self.tree.set_active(id);
        if let Some(pos) = self.floating.iter().position(|f| f.id == id) {
            let f = self.floating.remove(pos);
            self.floating.push(f);
        }
        if self.maximized.is_some_and(|m| m != id) {
            self.maximized = None;
        }
        if self.fullscreen.is_some_and(|f| f != id) && !self.is_floating(id) {
            self.fullscreen = None;
        }
    }

    /// Moves focus to the nearest window in `dir`. Returns false if there is none.
    pub fn focus_dir(&mut self, dir: Direction) -> bool {
        // Inside a stack, Left/Right switch tabs before leaving it.
        if let Some(id) = self.focused()
            && dir.axis() == crate::Axis::Row
            && let Some(tab) = self.tree.stack_step(id, dir.forward())
        {
            self.focus(tab);
            return true;
        }
        let placements: Vec<Placement> = self
            .placements()
            .into_iter()
            .filter(|p| p.layer != Layer::Hidden)
            .collect();
        let Some(cur) = placements.iter().find(|p| p.focused).map(|p| p.rect) else {
            return false;
        };
        let rank = |id: WindowId| self.focus.iter().position(|f| *f == id).unwrap_or(0);
        let best = placements
            .iter()
            .filter(|p| !p.focused)
            .filter_map(|p| {
                let r = p.rect;
                let (c, f) = (r.center(), cur.center());
                let (ahead, dist, overlap) = match dir {
                    Direction::Left => (
                        c.0 < f.0 && r.x < cur.x,
                        cur.x - r.right(),
                        r.y < cur.bottom() && cur.y < r.bottom(),
                    ),
                    Direction::Right => (
                        c.0 > f.0 && r.right() > cur.right(),
                        r.x - cur.right(),
                        r.y < cur.bottom() && cur.y < r.bottom(),
                    ),
                    Direction::Up => (
                        c.1 < f.1 && r.y < cur.y,
                        cur.y - r.bottom(),
                        r.x < cur.right() && cur.x < r.right(),
                    ),
                    Direction::Down => (
                        c.1 > f.1 && r.bottom() > cur.bottom(),
                        r.y - cur.bottom(),
                        r.x < cur.right() && cur.x < r.right(),
                    ),
                };
                ahead.then_some((p.id, !overlap, dist.max(0), std::cmp::Reverse(rank(p.id))))
            })
            .min_by_key(|(_, no_overlap, dist, recency)| (*no_overlap, *dist, *recency));
        match best {
            Some((id, ..)) => {
                self.focus(id);
                true
            }
            None => false,
        }
    }

    /// Moves the focused window: tiles move through the tree, floating windows
    /// shift by 32 px within the work area.
    pub fn move_dir(&mut self, dir: Direction) -> crate::MoveOutcome {
        let Some(id) = self.focused() else {
            return crate::MoveOutcome::AtEdge;
        };
        if self.tree.contains(id) {
            return self.tree.move_window(id, dir);
        }
        let area = self.area;
        let Some(f) = self.floating.iter_mut().find(|f| f.id == id) else {
            return crate::MoveOutcome::AtEdge;
        };
        const STEP: i32 = 32;
        let (dx, dy) = match dir {
            Direction::Left => (-STEP, 0),
            Direction::Right => (STEP, 0),
            Direction::Up => (0, -STEP),
            Direction::Down => (0, STEP),
        };
        let before = f.rect;
        f.rect.x = (f.rect.x + dx).clamp(area.x, (area.right() - f.rect.w).max(area.x));
        f.rect.y = (f.rect.y + dy).clamp(area.y, (area.bottom() - f.rect.h).max(area.y));
        if f.rect == before {
            crate::MoveOutcome::AtEdge
        } else {
            crate::MoveOutcome::Moved
        }
    }

    /// Places a floating window (mouse move/resize).
    pub fn set_floating_rect(&mut self, id: WindowId, rect: Rect) {
        if let Some(f) = self.floating.iter_mut().find(|f| f.id == id) {
            f.rect = Rect {
                w: rect.w.max(1),
                h: rect.h.max(1),
                ..rect
            };
        }
    }

    pub fn floating_rect(&self, id: WindowId) -> Option<Rect> {
        self.floating.iter().find(|f| f.id == id).map(|f| f.rect)
    }

    /// Centres a floating window at `size` (used once a dialog's real size is known).
    pub fn center_floating(&mut self, id: WindowId, size: (i32, i32)) {
        let rect = self.centered(size);
        if let Some(f) = self.floating.iter_mut().find(|f| f.id == id) {
            f.rect = rect;
        }
    }

    /// Float the focused tiled window, or tile the focused floating one.
    pub fn toggle_float(&mut self) {
        let Some(id) = self.focused() else { return };
        if self.tree.contains(id) {
            let rect = self.default_float_rect(id, None);
            self.tree.remove(id);
            self.floating.push(Floating { id, rect });
        } else if self.tiling {
            if let Some(pos) = self.floating.iter().position(|f| f.id == id) {
                let f = self.floating.remove(pos);
                self.float_memory.insert(id, f.rect);
            }
            self.always_float.remove(&id);
            let target = self.last_focused_tiled();
            self.tree.insert(id, target, self.area, self.gaps);
        }
    }

    /// Auto-tiling on/off for this workspace (Super+Y).
    pub fn toggle_tiling(&mut self) {
        if self.tiling {
            for (id, rect) in self.tree.arrange(self.area, self.gaps) {
                self.floating.insert(0, Floating { id, rect });
            }
            self.tree = Tree::new();
            self.tiling = false;
        } else {
            self.tiling = true;
            let order: Vec<WindowId> = self.focus.clone();
            let mut last = None;
            for id in order {
                if self.always_float.contains(&id) {
                    continue;
                }
                if let Some(pos) = self.floating.iter().position(|f| f.id == id) {
                    let f = self.floating.remove(pos);
                    self.float_memory.insert(id, f.rect);
                    self.tree.insert(id, last, self.area, self.gaps);
                    last = Some(id);
                }
            }
        }
    }

    pub fn toggle_maximize(&mut self) {
        let Some(id) = self.focused() else { return };
        self.maximized = if self.maximized == Some(id) {
            None
        } else {
            Some(id)
        };
    }

    pub fn set_maximized(&mut self, id: WindowId, on: bool) {
        if !self.contains(id) {
            return;
        }
        if on {
            self.focus(id);
            self.maximized = Some(id);
        } else if self.maximized == Some(id) {
            self.maximized = None;
        }
    }

    pub fn set_fullscreen(&mut self, id: WindowId, on: bool) {
        if !self.contains(id) {
            return;
        }
        if on {
            self.focus(id);
            self.fullscreen = Some(id);
        } else if self.fullscreen == Some(id) {
            self.fullscreen = None;
        }
    }

    pub fn toggle_fullscreen(&mut self) {
        if let Some(id) = self.focused() {
            let on = self.fullscreen != Some(id);
            self.set_fullscreen(id, on);
        }
    }

    pub fn toggle_orientation(&mut self) {
        if let Some(id) = self.focused() {
            self.tree.flip_parent(id);
        }
    }

    /// Every window's rectangle and layer, bottom to top.
    pub fn placements(&self) -> Vec<Placement> {
        let focused = self.focused();
        let special = |id: WindowId| self.maximized == Some(id) || self.fullscreen == Some(id);
        let mut out: Vec<Placement> = Vec::with_capacity(self.focus.len());
        let mk = |id, rect, layer| Placement {
            id,
            rect,
            layer,
            focused: focused == Some(id),
        };
        let mut hidden = Vec::new();
        for tile in self.tree.tiles(self.area, self.gaps) {
            let rect = if tile.stacked {
                below_bar(tile.rect)
            } else {
                tile.rect
            };
            for (i, id) in tile.windows.iter().enumerate() {
                if special(*id) {
                    continue;
                }
                if i == tile.active {
                    out.push(mk(*id, rect, Layer::Tiled));
                } else {
                    hidden.push(mk(*id, rect, Layer::Hidden));
                }
            }
        }
        // Hidden tabs first: they are never drawn, so their order doesn't matter.
        out.splice(0..0, hidden);
        let mut above_fullscreen = Vec::new();
        for f in &self.floating {
            if special(f.id) {
                continue;
            }
            // Floating windows focused after the fullscreen one (its dialogs) go above it.
            let fs_rank = self
                .fullscreen
                .and_then(|fs| self.focus.iter().position(|x| *x == fs));
            let rank = self.focus.iter().position(|x| *x == f.id);
            if fs_rank.is_some() && rank > fs_rank {
                above_fullscreen.push(mk(f.id, f.rect, Layer::Floating));
            } else {
                out.push(mk(f.id, f.rect, Layer::Floating));
            }
        }
        if let Some(id) = self.maximized.filter(|m| self.fullscreen != Some(*m)) {
            out.push(mk(id, self.area, Layer::Maximized));
        }
        if let Some(id) = self.fullscreen {
            out.push(mk(id, self.output, Layer::Fullscreen));
        }
        out.extend(above_fullscreen);
        out
    }

    /// Grows the focused tile's edge in `dir` by `px` (negative shrinks).
    pub fn resize_focused(&mut self, dir: Direction, px: i32) -> bool {
        let Some(id) = self.focused() else { return false };
        self.tree.resize(id, dir, px, self.area, self.gaps)
    }

    pub fn boundary_at(&self, point: (i32, i32)) -> Option<crate::Boundary> {
        self.tree.boundary_at(point, self.area, self.gaps)
    }

    pub fn drag_boundary(&mut self, b: crate::Boundary, point: (i32, i32)) {
        self.tree.drag_boundary(b, point, self.area, self.gaps);
    }

    /// Exchanges two windows' places. A tiled and a floating window also trade
    /// kinds: the floating one takes the tile, the tiled one floats where it was.
    pub fn swap(&mut self, a: WindowId, b: WindowId) {
        if a == b || !self.contains(a) || !self.contains(b) {
            return;
        }
        match (self.tree.contains(a), self.tree.contains(b)) {
            (true, true) => self.tree.swap_windows(a, b),
            (false, false) => {
                let ra = self.floating.iter().position(|f| f.id == a);
                let rb = self.floating.iter().position(|f| f.id == b);
                if let (Some(i), Some(j)) = (ra, rb) {
                    let (x, y) = (self.floating[i].rect, self.floating[j].rect);
                    self.floating[i].rect = y;
                    self.floating[j].rect = x;
                }
            }
            (tiled_a, _) => {
                let (tiled, floating) = if tiled_a { (a, b) } else { (b, a) };
                let Some(pos) = self.floating.iter().position(|f| f.id == floating) else {
                    return;
                };
                let rect = self.floating[pos].rect;
                // Put the floating window in the tile, then float the tiled one.
                self.floating[pos] = Floating { id: tiled, rect };
                self.tree.rename(tiled, floating);
                self.always_float.remove(&floating);
            }
        }
    }

    /// Where `dragged` would land if dropped at `point`; `None` cancels the drag.
    pub fn drop_target(&self, dragged: WindowId, point: (i32, i32)) -> Option<DropTarget> {
        let inside =
            |r: Rect| point.0 >= r.x && point.0 < r.right() && point.1 >= r.y && point.1 < r.bottom();
        if !self.tiling || !inside(self.area) {
            return None;
        }
        let tile = self
            .tree
            .tiles(self.area, self.gaps)
            .into_iter()
            .find(|t| inside(t.rect));
        let Some(tile) = tile else {
            // In a gap: only an otherwise empty workspace takes the window at its root.
            let others = self.tree.windows().into_iter().any(|w| w != dragged);
            return (!others).then_some(DropTarget {
                kind: DropKind::Root,
                preview: self.area,
            });
        };
        let target = tile.windows[tile.active];
        if tile.windows == [dragged] {
            return None; // over its own tile
        }
        let r = tile.rect;
        if tile.stacked && point.1 < r.y + crate::TAB_BAR_HEIGHT {
            return Some(DropTarget {
                kind: DropKind::JoinStack(target),
                preview: r,
            });
        }
        if tile.windows.contains(&dragged) {
            return None;
        }
        // Edge zones are the outer 25% of each side; the closest edge wins.
        let fx = (point.0 - r.x) as f64 / r.w.max(1) as f64;
        let fy = (point.1 - r.y) as f64 / r.h.max(1) as f64;
        let edges = [
            (fx, Direction::Left),
            (1.0 - fx, Direction::Right),
            (fy, Direction::Up),
            (1.0 - fy, Direction::Down),
        ];
        let (dist, dir) = edges
            .into_iter()
            .fold((f64::MAX, Direction::Left), |a, b| if b.0 < a.0 { b } else { a });
        if dist < 0.25 {
            let preview = match dir {
                Direction::Left => Rect::new(r.x, r.y, r.w / 2, r.h),
                Direction::Right => Rect::new(r.x + r.w - r.w / 2, r.y, r.w / 2, r.h),
                Direction::Up => Rect::new(r.x, r.y, r.w, r.h / 2),
                Direction::Down => Rect::new(r.x, r.y + r.h - r.h / 2, r.w, r.h / 2),
            };
            return Some(DropTarget {
                kind: DropKind::Beside(target, dir),
                preview,
            });
        }
        Some(DropTarget {
            kind: DropKind::Swap(target),
            preview: r,
        })
    }

    /// Finishes a drag: puts `dragged` where `kind` says and focuses it.
    pub fn drop_window(&mut self, dragged: WindowId, kind: DropKind) {
        if !self.tiling || !self.contains(dragged) {
            return;
        }
        if let DropKind::Swap(other) = kind {
            self.swap(dragged, other);
        } else {
            if let DropKind::Beside(t, _) | DropKind::JoinStack(t) = kind
                && (t == dragged || !self.tree.contains(t))
            {
                return;
            }
            // Take it out of wherever it is, then put it back in the tree.
            self.tree.remove(dragged);
            self.floating.retain(|f| f.id != dragged);
            self.always_float.remove(&dragged);
            match kind {
                DropKind::Beside(t, dir) => self.tree.insert_beside(dragged, t, dir),
                DropKind::JoinStack(t) => self.tree.join_stack(dragged, t),
                _ => self.tree.insert(dragged, None, self.area, self.gaps),
            }
        }
        self.focus(dragged);
    }

    /// Whether `id` is a tab of a stack.
    pub fn in_stack(&self, id: WindowId) -> bool {
        self.tree.in_stack(id)
    }

    /// Tab bars of the stacks on this workspace.
    pub fn stacks(&self) -> Vec<StackInfo> {
        self.tree
            .tiles(self.area, self.gaps)
            .into_iter()
            .filter(|t| t.stacked && !t.windows.iter().any(|w| self.fullscreen == Some(*w)))
            .map(|t| StackInfo {
                bar: Rect::new(t.rect.x, t.rect.y, t.rect.w, crate::TAB_BAR_HEIGHT.min(t.rect.h)),
                windows: t.windows,
                active: t.active,
            })
            .collect()
    }

    /// Super+S: stack the focused window, or unstack its stack.
    pub fn toggle_stack(&mut self) {
        if let Some(id) = self.focused().filter(|id| self.tree.contains(*id)) {
            self.tree.toggle_stack(id, self.area, self.gaps);
        }
    }

    /// Verifies invariants: every window is tiled xor floating, focus history
    /// holds exactly the workspace's windows, special states point at members.
    pub fn check(&self) -> Result<(), String> {
        self.tree.check()?;
        let tiled: HashSet<WindowId> = self.tree.windows().into_iter().collect();
        let floating: HashSet<WindowId> = self.floating.iter().map(|f| f.id).collect();
        if self.floating.len() != floating.len() {
            return Err("window floating twice".into());
        }
        if let Some(both) = tiled.intersection(&floating).next() {
            return Err(format!("{both:?} both tiled and floating"));
        }
        let all: HashSet<WindowId> = tiled.union(&floating).copied().collect();
        let focus: HashSet<WindowId> = self.focus.iter().copied().collect();
        if focus != all || self.focus.len() != all.len() {
            return Err(format!("focus history {:?} != windows {all:?}", self.focus));
        }
        if !self.tiling && !tiled.is_empty() {
            return Err("tiled windows while tiling is off".into());
        }
        for special in [self.maximized, self.fullscreen].into_iter().flatten() {
            if !all.contains(&special) {
                return Err(format!("special state on missing window {special:?}"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Direction, Gaps, Rect, WindowId};
    use proptest::prelude::*;

    const AREA: Rect = Rect::new(0, 0, 1280, 720);
    fn w(n: u64) -> WindowId {
        WindowId(n)
    }
    fn ws() -> Workspace {
        Workspace::new(AREA, Gaps::default())
    }
    fn place(ws: &Workspace, id: u64) -> Placement {
        *ws.placements().iter().find(|p| p.id == w(id)).expect("placed")
    }
    /// 1 | [2 / 3]
    fn three() -> Workspace {
        let mut ws = ws();
        for i in 1..=3 {
            ws.add_window(w(i), false, None);
        }
        ws
    }

    #[test]
    fn new_window_is_focused() {
        let mut ws = ws();
        ws.add_window(w(1), false, None);
        ws.add_window(w(2), false, None);
        assert_eq!(ws.focused(), Some(w(2)));
        assert!(place(&ws, 2).focused);
        ws.check().unwrap();
    }

    #[test]
    fn close_focuses_previous() {
        let mut ws = three();
        ws.focus(w(1));
        ws.remove_window(w(1));
        assert_eq!(ws.focused(), Some(w(3)));
        ws.check().unwrap();
    }

    #[test]
    fn focus_right_picks_most_recent_in_column() {
        let mut ws = three();
        ws.focus(w(3));
        ws.focus(w(1));
        assert!(ws.focus_dir(Direction::Right));
        assert_eq!(ws.focused(), Some(w(3)));
        ws.focus(w(2));
        ws.focus(w(1));
        assert!(ws.focus_dir(Direction::Right));
        assert_eq!(ws.focused(), Some(w(2)));
    }

    #[test]
    fn focus_left_and_edges() {
        let mut ws = three();
        assert!(ws.focus_dir(Direction::Left));
        assert_eq!(ws.focused(), Some(w(1)));
        assert!(!ws.focus_dir(Direction::Up));
        assert!(!ws.focus_dir(Direction::Left));
        assert_eq!(ws.focused(), Some(w(1)));
        ws.focus(w(3));
        assert!(ws.focus_dir(Direction::Up));
        assert_eq!(ws.focused(), Some(w(2)));
    }

    #[test]
    fn float_and_unfloat_roundtrip() {
        let mut ws = ws();
        ws.add_window(w(1), false, None);
        ws.add_window(w(2), false, None);
        let tiled = place(&ws, 2).rect;
        ws.toggle_float();
        assert_eq!(place(&ws, 2).layer, Layer::Floating);
        assert_eq!(place(&ws, 1).rect, AREA);
        ws.toggle_float();
        assert_eq!(place(&ws, 2).layer, Layer::Tiled);
        assert_eq!(place(&ws, 2).rect, tiled);
        ws.check().unwrap();
    }

    #[test]
    fn toggle_tiling_off_keeps_positions() {
        let mut ws = three();
        let before: Vec<Rect> = (1..=3).map(|i| place(&ws, i).rect).collect();
        ws.toggle_tiling();
        assert!(!ws.tiling());
        for i in 1..=3 {
            assert_eq!(place(&ws, i).layer, Layer::Floating);
            assert_eq!(place(&ws, i).rect, before[i as usize - 1]);
        }
        ws.toggle_tiling();
        assert!(ws.tiling());
        assert!((1..=3).all(|i| place(&ws, i).layer == Layer::Tiled));
        ws.check().unwrap();
    }

    #[test]
    fn new_window_floats_when_tiling_off() {
        let mut ws = ws();
        ws.toggle_tiling();
        ws.add_window(w(1), false, Some((400, 300)));
        assert_eq!(place(&ws, 1).layer, Layer::Floating);
        assert_eq!(place(&ws, 1).rect, Rect::new(440, 210, 400, 300));
    }

    #[test]
    fn toggle_tiling_keeps_always_float() {
        let mut ws = ws();
        ws.add_window(w(1), false, None);
        ws.add_window(w(2), true, Some((300, 200)));
        assert_eq!(place(&ws, 2).layer, Layer::Floating);
        assert_eq!(place(&ws, 2).rect, Rect::new(490, 260, 300, 200));
        ws.toggle_tiling();
        ws.toggle_tiling();
        assert_eq!(place(&ws, 2).layer, Layer::Floating);
        assert_eq!(place(&ws, 1).layer, Layer::Tiled);
        ws.check().unwrap();
    }

    #[test]
    fn floating_without_hint_is_centred_at_60_percent() {
        let mut ws = ws();
        ws.add_window(w(1), true, None);
        assert_eq!(place(&ws, 1).rect, Rect::new(256, 144, 768, 432));
    }

    #[test]
    fn maximize_covers_area_above_tiles() {
        let mut ws = three();
        ws.toggle_maximize();
        let p = ws.placements();
        let last = p.last().unwrap();
        assert_eq!((last.id, last.rect, last.layer), (w(3), AREA, Layer::Maximized));
        ws.toggle_maximize();
        assert_eq!(place(&ws, 3).layer, Layer::Tiled);
    }

    #[test]
    fn focusing_another_window_unmaximizes() {
        let mut ws = three();
        ws.toggle_maximize();
        ws.focus(w(1));
        assert_eq!(place(&ws, 3).layer, Layer::Tiled);
    }

    #[test]
    fn close_maximized_clears_state() {
        let mut ws = three();
        ws.toggle_maximize();
        ws.remove_window(w(3));
        assert!(ws.placements().iter().all(|p| p.layer == Layer::Tiled));
        ws.check().unwrap();
    }

    #[test]
    fn fullscreen_covers_output() {
        let mut ws = three();
        let output = Rect::new(0, 0, 1280, 760);
        ws.set_output(output);
        ws.set_fullscreen(w(2), true);
        let last = *ws.placements().last().unwrap();
        assert_eq!(
            (last.id, last.rect, last.layer),
            (w(2), output, Layer::Fullscreen)
        );
        assert_eq!(ws.focused(), Some(w(2)));
        ws.set_fullscreen(w(2), false);
        assert_eq!(place(&ws, 2).layer, Layer::Tiled);
    }

    #[test]
    fn dialog_of_fullscreen_app_keeps_fullscreen() {
        let mut ws = three();
        ws.set_fullscreen(w(2), true);
        ws.add_window(w(9), true, Some((300, 200)));
        assert_eq!(place(&ws, 2).layer, Layer::Fullscreen);
        let p = ws.placements();
        assert_eq!(p.last().unwrap().id, w(9), "dialog above the fullscreen window");
        ws.add_window(w(10), false, None);
        assert_eq!(
            place(&ws, 2).layer,
            Layer::Tiled,
            "a new tiled window ends fullscreen"
        );
    }

    #[test]
    fn remove_fullscreen_window() {
        let mut ws = three();
        ws.set_fullscreen(w(2), true);
        ws.remove_window(w(2));
        assert!(ws.placements().iter().all(|p| p.layer == Layer::Tiled));
        ws.check().unwrap();
    }

    #[test]
    fn toggle_orientation_flips_focused_split() {
        let mut ws = three();
        ws.toggle_orientation();
        assert_eq!(place(&ws, 2).rect, Rect::new(644, 0, 314, 720));
    }

    #[test]
    fn focus_raises_floating() {
        let mut ws = ws();
        ws.add_window(w(1), true, None);
        ws.add_window(w(2), true, None);
        ws.focus(w(1));
        assert_eq!(ws.placements().last().unwrap().id, w(1));
    }

    #[derive(Debug, Clone)]
    enum Cmd {
        Add(bool),
        Remove(usize),
        Focus(usize),
        FocusDir(u8),
        Float,
        Tiling,
        Maximize,
        Fullscreen(usize, bool),
        Orientation,
        Stack,
        Move(u8),
        Drop(usize, i32, i32),
    }

    fn cmds() -> impl Strategy<Value = Vec<Cmd>> {
        prop::collection::vec(
            prop_oneof![
                any::<bool>().prop_map(Cmd::Add),
                (0usize..32).prop_map(Cmd::Remove),
                (0usize..32).prop_map(Cmd::Focus),
                (0u8..4).prop_map(Cmd::FocusDir),
                Just(Cmd::Float),
                Just(Cmd::Tiling),
                Just(Cmd::Maximize),
                ((0usize..32), any::<bool>()).prop_map(|(i, b)| Cmd::Fullscreen(i, b)),
                Just(Cmd::Orientation),
                Just(Cmd::Stack),
                ((0usize..32), (-20i32..1300), (-20i32..740)).prop_map(|(i, x, y)| Cmd::Drop(i, x, y)),
                (0u8..4).prop_map(Cmd::Move),
            ],
            0..60,
        )
    }

    pub(crate) fn dir(n: u8) -> Direction {
        [Direction::Left, Direction::Right, Direction::Up, Direction::Down][n as usize % 4]
    }

    proptest! {
        #[test]
        fn random_workspace_commands(cmds in cmds()) {
            let mut ws = ws();
            let mut next = 1;
            for c in cmds {
                let ids = ws.windows();
                let pick = |i: usize| ids[i % ids.len()];
                match c {
                    Cmd::Add(f) if ids.len() < 12 => { ws.add_window(w(next), f, None); next += 1; }
                    Cmd::Remove(i) if !ids.is_empty() => ws.remove_window(pick(i)),
                    Cmd::Focus(i) if !ids.is_empty() => ws.focus(pick(i)),
                    Cmd::FocusDir(d) => { ws.focus_dir(dir(d)); }
                    Cmd::Float => ws.toggle_float(),
                    Cmd::Tiling => ws.toggle_tiling(),
                    Cmd::Maximize => ws.toggle_maximize(),
                    Cmd::Fullscreen(i, on) if !ids.is_empty() => ws.set_fullscreen(pick(i), on),
                    Cmd::Orientation => ws.toggle_orientation(),
                    Cmd::Stack => ws.toggle_stack(),
                    Cmd::Drop(i, x, y) if !ids.is_empty() => {
                        if let Some(t) = ws.drop_target(pick(i), (x, y)) {
                            ws.drop_window(pick(i), t.kind);
                        }
                    }
                    Cmd::Move(d) => { ws.move_dir(dir(d)); }
                    _ => {}
                }
                if let Err(e) = ws.check() { panic!("{e}"); }
                prop_assert_eq!(ws.placements().len(), ws.windows().len());
            }
        }
    }

    #[test]
    fn move_dir_moves_tiles_and_floats() {
        let mut ws = three();
        ws.focus(w(1));
        assert_eq!(ws.move_dir(Direction::Right), crate::MoveOutcome::Moved);
        assert_eq!(ws.tree.describe(), "Col[2,1,3]");
        ws.add_window(w(4), true, Some((100, 100)));
        let r = place(&ws, 4).rect;
        ws.move_dir(Direction::Left);
        assert_eq!(place(&ws, 4).rect, Rect { x: r.x - 32, ..r });
        for _ in 0..100 {
            ws.move_dir(Direction::Up);
        }
        assert_eq!(place(&ws, 4).rect.y, 0, "clamped to the area");
    }

    #[test]
    fn set_floating_rect_recentres_dialog() {
        let mut ws = ws();
        ws.add_window(w(1), true, None);
        ws.center_floating(w(1), (300, 200));
        assert_eq!(place(&ws, 1).rect, Rect::new(490, 260, 300, 200));
        ws.add_window(w(2), false, None);
        ws.center_floating(w(2), (10, 10));
        assert_eq!(place(&ws, 2).layer, Layer::Tiled, "only floating windows move");
    }

    // ---- stacks ----------------------------------------------------------

    const BAR: i32 = crate::TAB_BAR_HEIGHT;

    /// 1 | [2 / S[3]]
    fn with_stack() -> Workspace {
        let mut ws = three();
        ws.toggle_stack();
        ws
    }

    #[test]
    fn super_s_makes_stack_of_one() {
        let ws = with_stack();
        assert_eq!(ws.describe(), "Row[1,Col[2,S[3]]]");
        assert_eq!(place(&ws, 3).rect, Rect::new(644, 364 + BAR, 636, 356 - BAR));
        let stacks = ws.stacks();
        assert_eq!(stacks.len(), 1);
        assert_eq!(stacks[0].bar, Rect::new(644, 364, 636, BAR));
        assert_eq!((stacks[0].windows.clone(), stacks[0].active), (vec![w(3)], 0));
        ws.check().unwrap();
    }

    #[test]
    fn new_window_joins_focused_stack() {
        let mut ws = with_stack();
        ws.add_window(w(4), false, None);
        assert_eq!(ws.describe(), "Row[1,Col[2,S[3,4]]]");
        assert_eq!(ws.focused(), Some(w(4)));
        assert_eq!(place(&ws, 3).layer, Layer::Hidden);
        assert_eq!(place(&ws, 4).layer, Layer::Tiled);
        assert_eq!(place(&ws, 4).rect, place(&ws, 3).rect);
    }

    #[test]
    fn move_into_stack_joins() {
        let mut ws = with_stack();
        ws.focus(w(2));
        ws.move_dir(Direction::Down);
        assert_eq!(ws.describe(), "Row[1,S[3,2]]");
        assert_eq!(
            place(&ws, 2).layer,
            Layer::Tiled,
            "moved window is the active tab"
        );
        assert_eq!(place(&ws, 3).layer, Layer::Hidden);
        ws.check().unwrap();
    }

    #[test]
    fn focus_cycles_tabs_then_leaves() {
        let mut ws = with_stack();
        ws.add_window(w(4), false, None);
        assert!(ws.focus_dir(Direction::Left));
        assert_eq!(ws.focused(), Some(w(3)), "first Left switches tab");
        assert_eq!(place(&ws, 3).layer, Layer::Tiled);
        assert!(ws.focus_dir(Direction::Left));
        assert_eq!(ws.focused(), Some(w(1)), "then focus leaves the stack");
        assert!(ws.focus_dir(Direction::Right));
        assert_eq!(ws.focused(), Some(w(3)), "back into the stack's active tab");
    }

    #[test]
    fn move_within_and_out_of_stack() {
        let mut ws = with_stack();
        ws.add_window(w(4), false, None);
        ws.move_dir(Direction::Left);
        assert_eq!(ws.describe(), "Row[1,Col[2,S[4,3]]]", "Left reorders tabs");
        ws.move_dir(Direction::Left);
        assert_eq!(
            ws.describe(),
            "Row[1,Col[2,Row[4,S[3]]]]",
            "at the first tab Left pops it out"
        );
        ws.check().unwrap();
        ws.focus(w(3));
        ws.move_dir(Direction::Up);
        assert_eq!(
            ws.describe(),
            "Row[1,Col[2,S[3],4]]",
            "a stack of one moves as a tile"
        );
        ws.check().unwrap();
    }

    #[test]
    fn close_active_tab() {
        let mut ws = with_stack();
        ws.add_window(w(4), false, None);
        ws.remove_window(w(4));
        assert_eq!(
            ws.describe(),
            "Row[1,Col[2,S[3]]]",
            "a stack of one stays a stack"
        );
        assert_eq!(place(&ws, 3).layer, Layer::Tiled);
        ws.remove_window(w(3));
        assert_eq!(ws.describe(), "Row[1,2]");
        ws.check().unwrap();
    }

    #[test]
    fn unstack_splits() {
        let mut ws = with_stack();
        ws.add_window(w(4), false, None);
        ws.toggle_stack();
        assert_eq!(ws.describe(), "Row[1,Col[2,Row[3,4]]]");
        assert!(ws.stacks().is_empty());
        ws.check().unwrap();
    }

    #[test]
    fn swap_tiled_and_floating_trade_places() {
        let mut ws = ws();
        ws.add_window(w(1), false, None);
        ws.add_window(w(2), false, None);
        ws.add_window(w(3), true, Some((300, 200)));
        let float_rect = place(&ws, 3).rect;
        ws.swap(w(3), w(1));
        assert_eq!(place(&ws, 3).layer, Layer::Tiled);
        assert_eq!(place(&ws, 3).rect, Rect::new(0, 0, 636, 720));
        assert_eq!(place(&ws, 1).layer, Layer::Floating);
        assert_eq!(place(&ws, 1).rect, float_rect);
        ws.swap(w(2), w(3));
        assert_eq!(ws.describe(), "Row[2,3]");
        ws.check().unwrap();
    }

    #[test]
    fn resize_focused_grows_tile() {
        let mut ws = ws();
        ws.add_window(w(1), false, None);
        ws.add_window(w(2), false, None);
        assert!(ws.resize_focused(Direction::Left, 32));
        assert_eq!(place(&ws, 2).rect, Rect::new(612, 0, 668, 720));
    }

    // ---- drag and drop -------------------------------------------------------

    #[test]
    fn drop_on_tile_centre_swaps() {
        let mut ws = three();
        let t = ws.drop_target(w(1), (962, 178)).unwrap();
        assert_eq!(t.kind, DropKind::Swap(w(2)));
        assert_eq!(t.preview, Rect::new(644, 0, 636, 356));
        ws.drop_window(w(1), t.kind);
        assert_eq!(ws.describe(), "Row[2,Col[1,3]]");
        assert_eq!(ws.focused(), Some(w(1)));
    }

    #[test]
    fn drop_near_edge_splits_that_side() {
        let mut ws = three();
        let t = ws.drop_target(w(1), (650, 540)).unwrap();
        assert_eq!(t.kind, DropKind::Beside(w(3), Direction::Left));
        assert_eq!(t.preview, Rect::new(644, 364, 318, 356));
        let t = ws.drop_target(w(1), (962, 5)).unwrap();
        assert_eq!(t.kind, DropKind::Beside(w(2), Direction::Up));
        assert_eq!(t.preview, Rect::new(644, 0, 636, 178));
        ws.drop_window(w(1), DropKind::Beside(w(3), Direction::Left));
        assert_eq!(ws.describe(), "Col[2,Row[1,3]]");
        ws.check().unwrap();
    }

    #[test]
    fn drop_on_tab_bar_joins_stack() {
        let mut ws = with_stack();
        let t = ws.drop_target(w(1), (900, 370)).unwrap();
        assert_eq!(t.kind, DropKind::JoinStack(w(3)));
        assert_eq!(t.preview, Rect::new(644, 364, 636, 356));
        ws.drop_window(w(1), t.kind);
        assert_eq!(ws.describe(), "Col[2,S[3,1]]");
        assert_eq!(place(&ws, 1).layer, Layer::Tiled);
        ws.check().unwrap();
    }

    #[test]
    fn drop_on_itself_or_outside_is_none() {
        let ws = three();
        assert_eq!(ws.drop_target(w(2), (962, 178)), None);
        assert_eq!(ws.drop_target(w(2), (-50, 100)), None);
    }

    #[test]
    fn floating_dropped_on_empty_workspace_tiles_at_root() {
        let mut ws = ws();
        ws.add_window(w(1), true, Some((300, 200)));
        let t = ws.drop_target(w(1), (10, 10)).unwrap();
        assert_eq!((t.kind, t.preview), (DropKind::Root, AREA));
        ws.drop_window(w(1), t.kind);
        assert_eq!(place(&ws, 1).layer, Layer::Tiled);
        assert_eq!(place(&ws, 1).rect, AREA);
        ws.check().unwrap();
    }

    #[test]
    fn no_drop_targets_when_tiling_off() {
        let mut ws = ws();
        ws.toggle_tiling();
        ws.add_window(w(1), false, None);
        assert_eq!(
            ws.drop_target(w(1), (0, 0)),
            None,
            "with tiling off, dragging just moves the window"
        );
        ws.drop_window(w(1), DropKind::Root);
        assert_eq!(place(&ws, 1).layer, Layer::Floating);
        ws.check().unwrap();
    }

    #[test]
    fn drop_in_a_gap_does_nothing() {
        let ws = three();
        assert_eq!(
            ws.drop_target(w(1), (640, 100)),
            None,
            "the gap between 1 and the column"
        );
        assert_eq!(ws.drop_target(w(2), (900, 360)), None, "the gap between 2 and 3");
    }
}
