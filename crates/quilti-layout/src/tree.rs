//! The split tree.
//!
//! An arena of nodes. Leaves hold windows; splits lay their children out in a
//! row or a column, each child taking a share (`weight`) of the split's length.
//! Invariants (see [`Tree::check`]): splits have at least two children, weights
//! are positive and sum to 1, parent links match, and each window appears once.

use crate::geometry::{Axis, Direction, Gaps, Rect};

/// A window as the layout knows it. The compositor maps these to real windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct NodeId(usize);

#[derive(Debug, Clone)]
pub(crate) enum Node {
    Split {
        axis: Axis,
        children: Vec<NodeId>,
        weights: Vec<f64>,
    },
    Leaf {
        window: WindowId,
    },
    /// Tabbed windows sharing one tile; only `active` is shown.
    Stack {
        windows: Vec<WindowId>,
        active: usize,
    },
}

#[derive(Debug, Clone)]
struct Slot {
    node: Node,
    parent: Option<NodeId>,
}

#[derive(Debug, Clone, Default)]
pub struct Tree {
    slots: Vec<Option<Slot>>,
    free: Vec<usize>,
    root: Option<NodeId>,
}

impl Tree {
    pub fn new() -> Tree {
        Tree::default()
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.leaf_of(id).is_some()
    }

    /// Windows in tree order (left-to-right, top-to-bottom).
    pub fn windows(&self) -> Vec<WindowId> {
        let mut out = Vec::new();
        if let Some(root) = self.root {
            self.collect_windows(root, &mut out);
        }
        out
    }

    fn collect_windows(&self, n: NodeId, out: &mut Vec<WindowId>) {
        match &self.slot(n).node {
            Node::Leaf { window } => out.push(*window),
            Node::Stack { windows, .. } => out.extend(windows.iter().copied()),
            Node::Split { children, .. } => {
                for c in children {
                    self.collect_windows(*c, out);
                }
            }
        }
    }

    // ---- arena helpers -------------------------------------------------

    fn slot(&self, n: NodeId) -> &Slot {
        self.slots[n.0].as_ref().expect("live node")
    }

    fn slot_mut(&mut self, n: NodeId) -> &mut Slot {
        self.slots[n.0].as_mut().expect("live node")
    }

    pub(crate) fn node(&self, n: NodeId) -> &Node {
        &self.slot(n).node
    }

    pub(crate) fn parent(&self, n: NodeId) -> Option<NodeId> {
        self.slot(n).parent
    }

    fn alloc(&mut self, node: Node, parent: Option<NodeId>) -> NodeId {
        let slot = Some(Slot { node, parent });
        match self.free.pop() {
            Some(i) => {
                self.slots[i] = slot;
                NodeId(i)
            }
            None => {
                self.slots.push(slot);
                NodeId(self.slots.len() - 1)
            }
        }
    }

    fn release(&mut self, n: NodeId) {
        self.slots[n.0] = None;
        self.free.push(n.0);
    }

    /// The tile node (leaf or stack) holding `id`.
    pub(crate) fn leaf_of(&self, id: WindowId) -> Option<NodeId> {
        self.slots.iter().enumerate().find_map(|(i, s)| match s {
            Some(Slot {
                node: Node::Leaf { window },
                ..
            }) if *window == id => Some(NodeId(i)),
            Some(Slot {
                node: Node::Stack { windows, .. },
                ..
            }) if windows.contains(&id) => Some(NodeId(i)),
            _ => None,
        })
    }

    pub(crate) fn index_in_parent(&self, n: NodeId) -> Option<(NodeId, usize)> {
        let p = self.parent(n)?;
        match &self.slot(p).node {
            Node::Split { children, .. } => children.iter().position(|c| *c == n).map(|i| (p, i)),
            Node::Leaf { .. } | Node::Stack { .. } => None,
        }
    }

    /// Puts `new` where `old` was (same parent slot and weight, or as root).
    fn replace(&mut self, old: NodeId, new: NodeId) {
        let parent = self.parent(old);
        self.slot_mut(new).parent = parent;
        match parent {
            None => self.root = Some(new),
            Some(p) => {
                if let Node::Split { children, .. } = &mut self.slot_mut(p).node {
                    for c in children.iter_mut() {
                        if *c == old {
                            *c = new;
                        }
                    }
                }
            }
        }
    }

    /// Wraps `node` in a new two-child split with `other`.
    pub(crate) fn wrap(&mut self, node: NodeId, other: NodeId, axis: Axis, other_first: bool) -> NodeId {
        let children = if other_first {
            vec![other, node]
        } else {
            vec![node, other]
        };
        let split = self.alloc(
            Node::Split {
                axis,
                children,
                weights: vec![0.5, 0.5],
            },
            None,
        );
        self.replace(node, split);
        self.slot_mut(node).parent = Some(split);
        self.slot_mut(other).parent = Some(split);
        split
    }

    /// Inserts `child` into `split` at `index`, giving it a 1/n share.
    pub(crate) fn insert_child(&mut self, split: NodeId, index: usize, child: NodeId) {
        self.slot_mut(child).parent = Some(split);
        if let Node::Split {
            children, weights, ..
        } = &mut self.slot_mut(split).node
        {
            let n = (children.len() + 1) as f64;
            for w in weights.iter_mut() {
                *w *= 1.0 - 1.0 / n;
            }
            let index = index.min(children.len());
            children.insert(index, child);
            weights.insert(index, 1.0 / n);
        }
    }

    /// Detaches `n` from its parent, collapsing a parent left with one child.
    /// `n` stays allocated (parentless) so it can be re-inserted elsewhere.
    pub(crate) fn detach(&mut self, n: NodeId) {
        if let Some(survivor) = self.detach_deferred(n) {
            self.merge_into_parent(survivor);
        }
    }

    /// Like [`Tree::detach`] but leaves the same-axis merge to the caller.
    /// Returns the node that replaced a collapsed parent, if any.
    fn detach_deferred(&mut self, n: NodeId) -> Option<NodeId> {
        let Some((p, idx)) = self.index_in_parent(n) else {
            if self.root == Some(n) {
                self.root = None;
            }
            return None;
        };
        self.slot_mut(n).parent = None;
        let remaining = if let Node::Split {
            children, weights, ..
        } = &mut self.slot_mut(p).node
        {
            children.remove(idx);
            weights.remove(idx);
            let sum: f64 = weights.iter().sum();
            for w in weights.iter_mut() {
                *w /= sum;
            }
            children.clone()
        } else {
            return None;
        };
        if remaining.len() == 1 {
            let only = remaining[0];
            self.replace(p, only);
            self.release(p);
            return Some(only);
        }
        None
    }

    fn is_live(&self, n: NodeId) -> bool {
        self.slots.get(n.0).is_some_and(Option::is_some)
    }

    /// Finishes a deferred detach once the tree is consistent again.
    fn settle(&mut self, survivor: Option<NodeId>) {
        if let Some(s) = survivor.filter(|s| self.is_live(*s)) {
            self.merge_into_parent(s);
        }
    }

    /// If `n` is a split running the same way as its parent split, splices its
    /// children into the parent (sharing `n`'s space) so tiles don't shrink by
    /// half at every nesting level.
    fn merge_into_parent(&mut self, n: NodeId) {
        let Some((gp, idx)) = self.index_in_parent(n) else {
            return;
        };
        let (Some(axis), Some(gp_axis)) = (self.split_axis(n), self.split_axis(gp)) else {
            return;
        };
        if axis != gp_axis {
            return;
        }
        let Node::Split {
            children: kids,
            weights: kid_weights,
            ..
        } = self.node(n).clone()
        else {
            return;
        };
        for k in &kids {
            self.slot_mut(*k).parent = Some(gp);
        }
        if let Node::Split {
            children, weights, ..
        } = &mut self.slot_mut(gp).node
        {
            let share = weights[idx];
            children.splice(idx..=idx, kids.iter().copied());
            weights.splice(idx..=idx, kid_weights.iter().map(|w| w * share));
        }
        self.release(n);
    }

    pub(crate) fn new_leaf(&mut self, window: WindowId) -> NodeId {
        self.alloc(Node::Leaf { window }, None)
    }

    // ---- public operations ----------------------------------------------

    /// Adds `new` following the Pop rule: split `target`'s tile along its longer
    /// side (side by side if wider than tall), new window after. Without a target
    /// the root is split by the shape of `area`.
    pub fn insert(&mut self, new: WindowId, target: Option<WindowId>, area: Rect, gaps: Gaps) {
        if self.contains(new) {
            return;
        }
        let leaf = self.new_leaf(new);
        let Some(root) = self.root else {
            self.root = Some(leaf);
            return;
        };
        let rects = self.arrange(area, gaps);
        let target = target.and_then(|t| {
            self.leaf_of(t)
                .zip(rects.iter().find(|(w, _)| *w == t).map(|(_, r)| *r))
        });
        if let Some((node, _)) = target
            && let Node::Stack { windows, active } = &mut self.slot_mut(node).node
        {
            // A new window opened from a stack becomes its newest tab.
            windows.push(new);
            *active = windows.len() - 1;
            self.release(leaf);
            return;
        }
        match target {
            Some((node, rect)) => {
                let axis = if rect.w > rect.h { Axis::Row } else { Axis::Column };
                self.wrap(node, leaf, axis, false);
            }
            None => {
                let shape = area.shrink(gaps.outer);
                let axis = if shape.w > shape.h {
                    Axis::Row
                } else {
                    Axis::Column
                };
                match &self.slot(root).node {
                    Node::Split {
                        axis: a, children, ..
                    } if *a == axis => {
                        let end = children.len();
                        self.insert_child(root, end, leaf);
                    }
                    _ => {
                        self.wrap(root, leaf, axis, false);
                    }
                }
            }
        }
    }

    /// Adds `new` next to `target` on the `dir` side.
    pub fn insert_beside(&mut self, new: WindowId, target: WindowId, dir: Direction) {
        if self.contains(new) {
            return;
        }
        let Some(t) = self.leaf_of(target) else { return };
        let leaf = self.new_leaf(new);
        match self.index_in_parent(t) {
            Some((p, idx)) if matches!(self.node(p), Node::Split { axis, .. } if *axis == dir.axis()) => {
                self.insert_child(p, if dir.forward() { idx + 1 } else { idx }, leaf);
            }
            _ => {
                self.wrap(t, leaf, dir.axis(), !dir.forward());
            }
        }
    }

    /// Removes a window. Returns false if it wasn't in the tree.
    pub fn remove(&mut self, id: WindowId) -> bool {
        let Some(leaf) = self.leaf_of(id) else {
            return false;
        };
        if let Node::Stack { windows, active } = &mut self.slot_mut(leaf).node
            && windows.len() > 1
        {
            let idx = windows.iter().position(|w| *w == id).unwrap_or(0);
            windows.remove(idx);
            if idx < *active || *active >= windows.len() {
                *active = active.saturating_sub(1);
            }
            return true;
        }
        self.detach(leaf);
        self.release(leaf);
        true
    }

    pub fn parent_axis(&self, id: WindowId) -> Option<Axis> {
        let p = self.parent(self.leaf_of(id)?)?;
        match self.node(p) {
            Node::Split { axis, .. } => Some(*axis),
            Node::Leaf { .. } | Node::Stack { .. } => None,
        }
    }

    /// Flips the orientation of the split containing `id`. False if it has none.
    pub fn flip_parent(&mut self, id: WindowId) -> bool {
        let Some(p) = self.leaf_of(id).and_then(|l| self.parent(l)) else {
            return false;
        };
        if let Node::Split { axis, .. } = &mut self.slot_mut(p).node {
            *axis = axis.flip();
            return true;
        }
        false
    }

    /// Computes every window's rectangle. Tiles never overlap; rounding leftovers
    /// go to the last child of each split so tiles exactly fill their split.
    pub fn arrange(&self, area: Rect, gaps: Gaps) -> Vec<(WindowId, Rect)> {
        let mut out = Vec::new();
        if let Some(root) = self.root {
            self.arrange_node(root, area.shrink(gaps.outer), gaps.inner, &mut out);
        }
        out
    }

    fn arrange_node(&self, n: NodeId, rect: Rect, inner: i32, out: &mut Vec<(WindowId, Rect)>) {
        match &self.slot(n).node {
            Node::Leaf { window } => out.push((*window, rect)),
            Node::Stack { windows, .. } => out.extend(windows.iter().map(|w| (*w, rect))),
            Node::Split {
                axis,
                children,
                weights,
            } => {
                for (c, r) in children
                    .iter()
                    .zip(split_child_rects(*axis, weights, rect, inner))
                {
                    self.arrange_node(*c, r, inner, out);
                }
            }
        }
    }

    /// Verifies the tree's invariants.
    pub fn check(&self) -> Result<(), String> {
        let mut seen_windows = std::collections::HashSet::new();
        let mut reachable = 0usize;
        if let Some(root) = self.root {
            if self.parent(root).is_some() {
                return Err("root has a parent".into());
            }
            let mut stack = vec![root];
            while let Some(n) = stack.pop() {
                reachable += 1;
                match self.node(n) {
                    Node::Leaf { window } => {
                        if !seen_windows.insert(*window) {
                            return Err(format!("window {window:?} appears twice"));
                        }
                    }
                    Node::Stack { windows, active } => {
                        if windows.is_empty() || *active >= windows.len() {
                            return Err(format!("bad stack {windows:?} active {active}"));
                        }
                        for window in windows {
                            if !seen_windows.insert(*window) {
                                return Err(format!("window {window:?} appears twice"));
                            }
                        }
                    }
                    Node::Split {
                        children, weights, ..
                    } => {
                        if children.len() < 2 {
                            return Err(format!("split {n:?} has {} children", children.len()));
                        }
                        if weights.len() != children.len() {
                            return Err("weights/children length mismatch".into());
                        }
                        let sum: f64 = weights.iter().sum();
                        if (sum - 1.0).abs() > 1e-6 || weights.iter().any(|w| *w <= 0.0) {
                            return Err(format!("bad weights {weights:?}"));
                        }
                        for c in children {
                            if self.parent(*c) != Some(n) {
                                return Err(format!("child {c:?} has wrong parent"));
                            }
                            stack.push(*c);
                        }
                    }
                }
            }
        }
        let live = self.slots.iter().filter(|s| s.is_some()).count();
        if live != reachable {
            return Err(format!("{} leaked nodes", live - reachable));
        }
        Ok(())
    }
}

/// Smallest tile size resizing allows, in logical px.
pub const MIN_TILE: i32 = 64;

/// The gap actually used by a split of `n` children over `len` px: gaps shrink
/// (down to 0) when the split is too small to give every tile a pixel.
fn effective_gap(len: i32, n: i32, inner: i32) -> i32 {
    inner.min(((len - n) / (n - 1).max(1)).max(0))
}

/// Rectangles of a split's children. Never 0 px (0 means "client decides" in
/// xdg-shell); rounding leftovers go to the last child.
fn split_child_rects(axis: Axis, weights: &[f64], rect: Rect, inner: i32) -> Vec<Rect> {
    let len = if axis == Axis::Row { rect.w } else { rect.h };
    let n = weights.len() as i32;
    let gap = effective_gap(len, n, inner);
    let avail = (len - gap * (n - 1)).max(0);
    let mut pos = 0;
    let mut out = Vec::with_capacity(weights.len());
    for (i, w) in weights.iter().enumerate() {
        let left_after = (n - 1 - i as i32) * (1 + gap);
        let size = if i + 1 == weights.len() {
            (len - pos).max(1)
        } else {
            // The epsilon keeps 1272 * (400/1272) from flooring to 399.
            ((avail as f64 * w + 1e-6).floor() as i32).clamp(1, (len - pos - left_after).max(1))
        };
        out.push(match axis {
            Axis::Row => Rect::new(rect.x + pos, rect.y, size, rect.h),
            Axis::Column => Rect::new(rect.x, rect.y + pos, rect.w, size),
        });
        pos += size + gap;
    }
    out
}

/// A draggable gap between two neighbouring children of a split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boundary {
    split: NodeId,
    index: usize,
    axis: Axis,
}

impl Boundary {
    /// `Row` for a vertical gap (drag left/right), `Column` for a horizontal one.
    pub fn axis(&self) -> Axis {
        self.axis
    }
}

impl Tree {
    /// Rectangle of every node, keyed by node.
    fn node_rects(&self, area: Rect, gaps: Gaps) -> std::collections::HashMap<NodeId, Rect> {
        fn go(t: &Tree, n: NodeId, r: Rect, inner: i32, out: &mut std::collections::HashMap<NodeId, Rect>) {
            out.insert(n, r);
            if let Node::Split {
                axis,
                children,
                weights,
            } = t.node(n)
            {
                for (c, cr) in children.iter().zip(split_child_rects(*axis, weights, r, inner)) {
                    go(t, *c, cr, inner, out);
                }
            }
        }
        let mut out = std::collections::HashMap::new();
        if let Some(root) = self.root {
            go(self, root, area.shrink(gaps.outer), gaps.inner, &mut out);
        }
        out
    }

    /// Nearest ancestor split along `dir`'s axis where `id`'s branch has a
    /// neighbour in `dir`: (split, our child index, neighbour index).
    fn neighbour_split(&self, id: WindowId, dir: Direction) -> Option<(NodeId, usize, usize)> {
        let mut child = self.leaf_of(id)?;
        while let Some((g, idx)) = self.index_in_parent(child) {
            if self.split_axis(g) == Some(dir.axis()) {
                let next = if dir.forward() {
                    idx.checked_add(1)
                } else {
                    idx.checked_sub(1)
                };
                if let Some(next) = next.filter(|n| *n < self.child_count(g)) {
                    return Some((g, idx, next));
                }
            }
            child = g;
        }
        None
    }

    /// Grows `id`'s edge in `dir` by `px` (negative shrinks), moving the nearest
    /// boundary on that side. Tiles never go below [`MIN_TILE`]. False if there is
    /// no boundary there or nothing changed.
    pub fn resize(&mut self, id: WindowId, dir: Direction, px: i32, area: Rect, gaps: Gaps) -> bool {
        let Some((g, a, b)) = self.neighbour_split(id, dir) else {
            return false;
        };
        let rects = self.node_rects(area, gaps);
        let Some(g_rect) = rects.get(&g).copied() else {
            return false;
        };
        let len = if dir.axis() == Axis::Row {
            g_rect.w
        } else {
            g_rect.h
        };
        let n = self.child_count(g) as i32;
        let avail = (len - effective_gap(len, n, gaps.inner) * (n - 1)) as f64;
        let Node::Split { weights, .. } = &mut self.slot_mut(g).node else {
            return false;
        };
        let (a_px, b_px) = (weights[a] * avail, weights[b] * avail);
        let min = MIN_TILE as f64;
        if a_px + b_px < 2.0 * min {
            return false;
        }
        let new_a = (a_px + px as f64).clamp(min, a_px + b_px - min);
        if (new_a - a_px).abs() < 0.5 {
            return false;
        }
        weights[a] = new_a / avail;
        weights[b] = (a_px + b_px - new_a) / avail;
        true
    }

    /// The gap under `point`, preferring the innermost split.
    pub fn boundary_at(&self, point: (i32, i32), area: Rect, gaps: Gaps) -> Option<Boundary> {
        const SLOP: i32 = 2;
        let rects = self.node_rects(area, gaps);
        let mut best: Option<(i64, Boundary)> = None;
        for (node, r) in &rects {
            let Node::Split { axis, children, .. } = self.node(*node) else {
                continue;
            };
            for i in 0..children.len().saturating_sub(1) {
                let (Some(a), Some(b)) = (rects.get(&children[i]), rects.get(&children[i + 1])) else {
                    continue;
                };
                let hit = match axis {
                    Axis::Row => {
                        point.0 >= a.right() - SLOP
                            && point.0 < b.x + SLOP
                            && point.1 >= r.y
                            && point.1 < r.bottom()
                    }
                    Axis::Column => {
                        point.1 >= a.bottom() - SLOP
                            && point.1 < b.y + SLOP
                            && point.0 >= r.x
                            && point.0 < r.right()
                    }
                };
                let size = r.w as i64 * r.h as i64;
                if hit && best.is_none_or(|(s, _)| size < s) {
                    best = Some((
                        size,
                        Boundary {
                            split: *node,
                            index: i,
                            axis: *axis,
                        },
                    ));
                }
            }
        }
        best.map(|(_, b)| b)
    }

    /// Moves a boundary so the gap is centred on `point` (clamped to [`MIN_TILE`]).
    pub fn drag_boundary(&mut self, b: Boundary, point: (i32, i32), area: Rect, gaps: Gaps) {
        if !self.is_live(b.split) || self.child_count(b.split) <= b.index + 1 {
            return;
        }
        let rects = self.node_rects(area, gaps);
        let (Some(c0), Some(c1)) = (
            self.child_at(b.split, b.index),
            self.child_at(b.split, b.index + 1),
        ) else {
            return;
        };
        let (Some(r0), Some(r1)) = (rects.get(&c0), rects.get(&c1)) else {
            return;
        };
        let (start, s0, s1, p) = match b.axis {
            Axis::Row => (r0.x, r0.w, r1.w, point.0),
            Axis::Column => (r0.y, r0.h, r1.h, point.1),
        };
        let gap = match b.axis {
            Axis::Row => r1.x - r0.right(),
            Axis::Column => r1.y - r0.bottom(),
        };
        let total = s0 + s1;
        if total < 2 * MIN_TILE {
            return;
        }
        let new0 = (p - start - gap / 2).clamp(MIN_TILE, total - MIN_TILE);
        if let Node::Split { weights, .. } = &mut self.slot_mut(b.split).node {
            let t = weights[b.index] + weights[b.index + 1];
            weights[b.index] = t * new0 as f64 / total as f64;
            weights[b.index + 1] = t - weights[b.index];
        }
    }

    /// Adds `new` as the active tab of the stack holding `member`.
    pub fn join_stack(&mut self, new: WindowId, member: WindowId) {
        if self.contains(new) {
            return;
        }
        if let Some(n) = self.leaf_of(member)
            && let Node::Stack { windows, active } = &mut self.slot_mut(n).node
        {
            windows.push(new);
            *active = windows.len() - 1;
        }
    }

    /// Renames window `old` to `new` in place (`new` must not be in the tree).
    pub fn rename(&mut self, old: WindowId, new: WindowId) {
        if self.contains(new) {
            return;
        }
        for slot in self.slots.iter_mut().flatten() {
            match &mut slot.node {
                Node::Leaf { window } if *window == old => *window = new,
                Node::Stack { windows, .. } => {
                    windows.iter_mut().filter(|w| **w == old).for_each(|w| *w = new)
                }
                _ => {}
            }
        }
    }

    /// Exchanges the places of two windows (tiles or tabs).
    pub fn swap_windows(&mut self, a: WindowId, b: WindowId) {
        if a == b || !self.contains(a) || !self.contains(b) {
            return;
        }
        for slot in self.slots.iter_mut().flatten() {
            let swap = |w: &mut WindowId| {
                if *w == a {
                    *w = b;
                } else if *w == b {
                    *w = a;
                }
            };
            match &mut slot.node {
                Node::Leaf { window } => swap(window),
                Node::Stack { windows, .. } => windows.iter_mut().for_each(swap),
                Node::Split { .. } => {}
            }
        }
    }
}

/// A tile as laid out: one window, or a stack of tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileRect {
    pub windows: Vec<WindowId>,
    pub active: usize,
    pub stacked: bool,
    pub rect: Rect,
}

impl Tree {
    /// Tiles (not windows) with their rectangles, in tree order.
    pub fn tiles(&self, area: Rect, gaps: Gaps) -> Vec<TileRect> {
        let rects = self.arrange(area, gaps);
        let mut out = Vec::new();
        let mut i = 0;
        let mut nodes = Vec::new();
        if let Some(root) = self.root {
            self.collect_tiles(root, &mut nodes);
        }
        for n in nodes {
            match self.node(n) {
                Node::Leaf { window } => {
                    out.push(TileRect {
                        windows: vec![*window],
                        active: 0,
                        stacked: false,
                        rect: rects[i].1,
                    });
                    i += 1;
                }
                Node::Stack { windows, active } => {
                    out.push(TileRect {
                        windows: windows.clone(),
                        active: *active,
                        stacked: true,
                        rect: rects[i].1,
                    });
                    i += windows.len();
                }
                Node::Split { .. } => {}
            }
        }
        out
    }

    fn collect_tiles(&self, n: NodeId, out: &mut Vec<NodeId>) {
        match self.node(n) {
            Node::Split { children, .. } => children.iter().for_each(|c| self.collect_tiles(*c, out)),
            _ => out.push(n),
        }
    }

    /// Super+S: a window becomes a stack of one; a stack is split back into tiles
    /// along its longer side.
    pub fn toggle_stack(&mut self, id: WindowId, area: Rect, gaps: Gaps) {
        let Some(node) = self.leaf_of(id) else { return };
        let rect = self
            .arrange(area, gaps)
            .into_iter()
            .find(|(w, _)| *w == id)
            .map(|(_, r)| r);
        match self.node(node).clone() {
            Node::Leaf { window } => {
                self.slot_mut(node).node = Node::Stack {
                    windows: vec![window],
                    active: 0,
                };
            }
            Node::Stack { windows, .. } if windows.len() == 1 => {
                self.slot_mut(node).node = Node::Leaf { window: windows[0] };
            }
            Node::Stack { windows, .. } => {
                let axis = match rect {
                    Some(r) if r.w <= r.h => Axis::Column,
                    _ => Axis::Row,
                };
                let n = windows.len();
                let leaves: Vec<NodeId> = windows.iter().map(|w| self.new_leaf(*w)).collect();
                self.slot_mut(node).node = Node::Split {
                    axis,
                    children: leaves.clone(),
                    weights: vec![1.0 / n as f64; n],
                };
                for l in leaves {
                    self.slot_mut(l).parent = Some(node);
                }
                self.merge_into_parent(node);
            }
            Node::Split { .. } => {}
        }
    }

    /// Makes `id` the visible tab of its stack.
    pub fn set_active(&mut self, id: WindowId) {
        if let Some(node) = self.leaf_of(id)
            && let Node::Stack { windows, active } = &mut self.slot_mut(node).node
            && let Some(i) = windows.iter().position(|w| *w == id)
        {
            *active = i;
        }
    }

    /// The neighbouring tab of `id` in its stack, if any.
    pub fn stack_step(&self, id: WindowId, forward: bool) -> Option<WindowId> {
        let node = self.leaf_of(id)?;
        let Node::Stack { windows, .. } = self.node(node) else {
            return None;
        };
        let i = windows.iter().position(|w| *w == id)?;
        let j = if forward {
            i.checked_add(1)?
        } else {
            i.checked_sub(1)?
        };
        windows.get(j).copied()
    }

    pub fn in_stack(&self, id: WindowId) -> bool {
        self.leaf_of(id)
            .is_some_and(|n| matches!(self.node(n), Node::Stack { .. }))
    }

    /// Takes `id` out of its multi-window stack and puts it beside the stack.
    fn pop_out_of_stack(&mut self, stack: NodeId, id: WindowId, dir: Direction) {
        if let Node::Stack { windows, active } = &mut self.slot_mut(stack).node {
            let idx = windows.iter().position(|w| *w == id).unwrap_or(0);
            windows.remove(idx);
            if idx < *active || *active >= windows.len() {
                *active = active.saturating_sub(1);
            }
        }
        let leaf = self.new_leaf(id);
        match self.index_in_parent(stack) {
            Some((p, idx)) if self.split_axis(p) == Some(dir.axis()) => {
                self.insert_child(p, if dir.forward() { idx + 1 } else { idx }, leaf);
            }
            _ => {
                self.wrap(stack, leaf, dir.axis(), !dir.forward());
            }
        }
    }
}

/// Result of moving a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveOutcome {
    Moved,
    /// Nothing in that direction (later: hand over to the next output).
    AtEdge,
}

impl Tree {
    /// Text form of the tree, e.g. `Row[1,Col[2,3]]`. For tests and debugging.
    pub fn describe(&self) -> String {
        fn go(t: &Tree, n: NodeId, out: &mut String) {
            match t.node(n) {
                Node::Leaf { window } => out.push_str(&window.0.to_string()),
                Node::Stack { windows, .. } => {
                    out.push_str("S[");
                    let ids: Vec<String> = windows.iter().map(|w| w.0.to_string()).collect();
                    out.push_str(&ids.join(","));
                    out.push(']');
                }
                Node::Split { axis, children, .. } => {
                    out.push_str(if *axis == Axis::Row { "Row[" } else { "Col[" });
                    for (i, c) in children.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                        }
                        go(t, *c, out);
                    }
                    out.push(']');
                }
            }
        }
        let mut out = String::new();
        if let Some(root) = self.root {
            go(self, root, &mut out);
        }
        out
    }

    fn split_axis(&self, n: NodeId) -> Option<Axis> {
        match self.node(n) {
            Node::Split { axis, .. } => Some(*axis),
            Node::Leaf { .. } | Node::Stack { .. } => None,
        }
    }

    fn child_at(&self, split: NodeId, i: usize) -> Option<NodeId> {
        match self.node(split) {
            Node::Split { children, .. } => children.get(i).copied(),
            Node::Leaf { .. } | Node::Stack { .. } => None,
        }
    }

    fn child_count(&self, split: NodeId) -> usize {
        match self.node(split) {
            Node::Split { children, .. } => children.len(),
            Node::Leaf { .. } | Node::Stack { .. } => 0,
        }
    }

    /// Moves a window one step in `dir`, the COSMIC way:
    /// swap with a neighbouring tile, enter a neighbouring split, step out into
    /// an ancestor split, or wrap the whole layout. See the phase 2 plan.
    pub fn move_window(&mut self, id: WindowId, dir: Direction) -> MoveOutcome {
        let Some(leaf) = self.leaf_of(id) else {
            return MoveOutcome::AtEdge;
        };
        if let Node::Stack { windows, .. } = self.node(leaf).clone()
            && windows.len() > 1
        {
            // Left/Right reorders tabs; past the last tab, or Up/Down, leaves the stack.
            if dir.axis() == Axis::Row
                && let Some(other) = self.stack_step(id, dir.forward())
            {
                if let Node::Stack { windows, active } = &mut self.slot_mut(leaf).node {
                    let (i, j) = (
                        windows.iter().position(|w| *w == id).unwrap_or(0),
                        windows.iter().position(|w| *w == other).unwrap_or(0),
                    );
                    windows.swap(i, j);
                    *active = j;
                }
                return MoveOutcome::Moved;
            }
            self.pop_out_of_stack(leaf, id, dir);
            return MoveOutcome::Moved;
        }
        let axis = dir.axis();

        // 1. Nearest ancestor split along `axis` where our branch has a neighbour.
        let mut child = leaf;
        let mut found = None;
        while let Some((g, idx)) = self.index_in_parent(child) {
            if self.split_axis(g) == Some(axis) {
                let next = if dir.forward() {
                    idx.checked_add(1)
                } else {
                    idx.checked_sub(1)
                };
                if let Some(next) = next.filter(|n| *n < self.child_count(g)) {
                    found = Some((g, child, idx, next));
                    break;
                }
            }
            child = g;
        }

        match found {
            Some((g, c, _, next)) if c == leaf => {
                let Some(neighbour) = self.child_at(g, next) else {
                    return MoveOutcome::AtEdge;
                };
                match self.split_axis(neighbour) {
                    // 2a. Neighbour is a tile: swap places (weights stay put).
                    None if matches!(self.node(neighbour), Node::Stack { .. })
                        && matches!(self.node(leaf), Node::Leaf { .. }) =>
                    {
                        // Moving a window onto a stack adds it as the active tab.
                        let survivor = self.detach_deferred(leaf);
                        self.release(leaf);
                        if let Node::Stack { windows, active } = &mut self.slot_mut(neighbour).node {
                            windows.push(id);
                            *active = windows.len() - 1;
                        }
                        self.settle(survivor);
                    }
                    None => {
                        if let Node::Split { children, .. } = &mut self.slot_mut(g).node {
                            let i = children.iter().position(|x| *x == leaf).unwrap_or(0);
                            children.swap(i, next);
                        }
                    }
                    // 2b. Neighbour is a split: move inside it.
                    Some(n_axis) => {
                        let survivor = self.detach_deferred(leaf);
                        // `neighbour` survives the detach: only our parent can collapse.
                        let len = self.child_count(neighbour);
                        let at = if n_axis == axis {
                            if dir.forward() { 0 } else { len }
                        } else {
                            len / 2
                        };
                        self.insert_child(neighbour, at, leaf);
                        self.settle(survivor);
                    }
                }
                MoveOutcome::Moved
            }
            // 3. Step out of our split into the ancestor, next to our branch.
            Some((g, c, idx, _)) => {
                let survivor = self.detach_deferred(leaf);
                // Detaching may collapse `c` into its last child, which keeps index `idx` in `g`.
                let _ = c;
                let at = if dir.forward() { idx + 1 } else { idx };
                self.insert_child(g, at, leaf);
                self.settle(survivor);
                MoveOutcome::Moved
            }
            None => {
                // 4. At the edge everywhere: wrap the rest of the layout if the
                // root runs the other way, so the window becomes a full-length bar.
                let Some(root) = self.root else {
                    return MoveOutcome::AtEdge;
                };
                match self.split_axis(root) {
                    Some(a) if a != axis => {
                        let survivor = self.detach_deferred(leaf);
                        let Some(rest) = self.root else {
                            self.root = Some(leaf);
                            return MoveOutcome::AtEdge;
                        };
                        self.wrap(rest, leaf, axis, !dir.forward());
                        self.settle(survivor);
                        MoveOutcome::Moved
                    }
                    _ => MoveOutcome::AtEdge,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Axis, Direction, Gaps, Rect};
    use proptest::prelude::*;

    const AREA: Rect = Rect::new(0, 0, 1280, 720);
    const G: Gaps = Gaps { outer: 0, inner: 8 };
    fn w(n: u64) -> WindowId {
        WindowId(n)
    }
    fn rects(t: &Tree) -> Vec<(u64, Rect)> {
        t.arrange(AREA, G).into_iter().map(|(id, r)| (id.0, r)).collect()
    }

    #[test]
    fn one_window_fills_area() {
        let mut t = Tree::new();
        t.insert(w(1), None, AREA, G);
        assert_eq!(rects(&t), vec![(1, AREA)]);
        t.check().unwrap();
    }

    #[test]
    fn second_window_splits_wide_tile_side_by_side() {
        let mut t = Tree::new();
        t.insert(w(1), None, AREA, G);
        t.insert(w(2), Some(w(1)), AREA, G);
        assert_eq!(
            rects(&t),
            vec![(1, Rect::new(0, 0, 636, 720)), (2, Rect::new(644, 0, 636, 720))]
        );
        t.check().unwrap();
    }

    #[test]
    fn third_window_splits_tall_tile_top_bottom() {
        let mut t = Tree::new();
        t.insert(w(1), None, AREA, G);
        t.insert(w(2), Some(w(1)), AREA, G);
        t.insert(w(3), Some(w(2)), AREA, G);
        assert_eq!(
            rects(&t),
            vec![
                (1, Rect::new(0, 0, 636, 720)),
                (2, Rect::new(644, 0, 636, 356)),
                (3, Rect::new(644, 364, 636, 356)),
            ]
        );
        t.check().unwrap();
    }

    #[test]
    fn close_gives_space_to_sibling() {
        let mut t = Tree::new();
        t.insert(w(1), None, AREA, G);
        t.insert(w(2), Some(w(1)), AREA, G);
        t.insert(w(3), Some(w(2)), AREA, G);
        assert!(t.remove(w(3)));
        assert_eq!(
            rects(&t),
            vec![(1, Rect::new(0, 0, 636, 720)), (2, Rect::new(644, 0, 636, 720))]
        );
        t.check().unwrap();
        assert!(t.remove(w(1)));
        assert_eq!(rects(&t), vec![(2, AREA)]);
        assert!(t.remove(w(2)));
        assert!(t.is_empty());
        assert!(!t.remove(w(2)));
        t.check().unwrap();
    }

    #[test]
    fn closing_middle_of_three_way_split_renormalises() {
        let mut t = Tree::new();
        t.insert(w(1), None, AREA, G);
        t.insert(w(2), Some(w(1)), AREA, G);
        t.insert_beside(w(4), w(2), Direction::Right);
        assert_eq!(t.windows(), vec![w(1), w(2), w(4)]);
        t.remove(w(2));
        t.check().unwrap();
        let r = rects(&t);
        assert_eq!(r[0].1.w, 636);
        assert_eq!(r[1].1.w, 636);
    }

    #[test]
    fn outer_gap_shrinks_area() {
        let mut t = Tree::new();
        t.insert(w(1), None, AREA, G);
        assert_eq!(
            t.arrange(AREA, Gaps { outer: 10, inner: 8 }),
            vec![(w(1), Rect::new(10, 10, 1260, 700))]
        );
    }

    #[test]
    fn flip_parent_turns_row_into_column() {
        let mut t = Tree::new();
        t.insert(w(1), None, AREA, G);
        assert!(!t.flip_parent(w(1)));
        t.insert(w(2), Some(w(1)), AREA, G);
        assert_eq!(t.parent_axis(w(1)), Some(Axis::Row));
        assert!(t.flip_parent(w(1)));
        assert_eq!(t.parent_axis(w(2)), Some(Axis::Column));
        assert_eq!(
            rects(&t),
            vec![(1, Rect::new(0, 0, 1280, 356)), (2, Rect::new(0, 364, 1280, 356))]
        );
    }

    #[derive(Debug, Clone)]
    enum Op {
        Insert(usize),
        Remove(usize),
    }

    fn ops() -> impl Strategy<Value = Vec<Op>> {
        prop::collection::vec(
            prop_oneof![
                (0usize..64).prop_map(Op::Insert),
                (0usize..64).prop_map(Op::Remove)
            ],
            0..40,
        )
    }

    pub(crate) fn assert_tiling_sane(t: &Tree, area: Rect) {
        t.check().unwrap();
        let r = t.arrange(area, G);
        for (i, (_, a)) in r.iter().enumerate() {
            assert!(a.w >= 1 && a.h >= 1, "degenerate tile {a:?}");
            assert!(
                a.x >= area.x && a.y >= area.y && a.right() <= area.right() && a.bottom() <= area.bottom()
            );
            for (_, b) in &r[i + 1..] {
                assert!(!a.intersects(*b), "{a:?} overlaps {b:?}");
            }
        }
        // Every tile edge either touches the area's edge or faces another tile
        // exactly one gap away: no unused strips.
        for (_, a) in &r {
            // Gaps may shrink (down to 0) in splits too small for them.
            let near = |d: i32| (0..=G.inner).contains(&d);
            let right_ok = a.right() == area.right()
                || r.iter()
                    .any(|(_, b)| near(b.x - a.right()) && b.y < a.bottom() && a.y < b.bottom());
            let bottom_ok = a.bottom() == area.bottom()
                || r.iter()
                    .any(|(_, b)| near(b.y - a.bottom()) && b.x < a.right() && a.x < b.right());
            assert!(right_ok && bottom_ok, "tile {a:?} leaves a hole");
        }
    }

    proptest! {
        #[test]
        fn random_insert_remove_keeps_invariants(ops in ops()) {
            let mut t = Tree::new();
            let mut next = 1u64;
            for op in ops {
                let ws = t.windows();
                match op {
                    Op::Insert(i) if ws.len() < 12 => {
                        let target = if ws.is_empty() { None } else { Some(ws[i % ws.len()]) };
                        t.insert(w(next), target, AREA, G);
                        next += 1;
                    }
                    Op::Remove(i) if !ws.is_empty() => {
                        prop_assert!(t.remove(ws[i % ws.len()]));
                    }
                    _ => {}
                }
                assert_tiling_sane(&t, AREA);
            }
        }
    }

    fn build(spec: &[(u64, Option<(u64, Direction)>)]) -> Tree {
        let mut t = Tree::new();
        for (id, beside) in spec {
            match beside {
                None => t.insert(w(*id), None, AREA, G),
                Some((target, dir)) => t.insert_beside(w(*id), w(*target), *dir),
            }
        }
        t.check().unwrap();
        t
    }
    use Direction::*;

    #[test]
    fn describe_shows_structure() {
        let t = build(&[(1, None), (2, Some((1, Right))), (3, Some((2, Down)))]);
        assert_eq!(t.describe(), "Row[1,Col[2,3]]");
    }

    #[test]
    fn move_right_swaps_in_row() {
        let mut t = build(&[(1, None), (2, Some((1, Right)))]);
        assert_eq!(t.move_window(w(1), Right), MoveOutcome::Moved);
        assert_eq!(t.describe(), "Row[2,1]");
    }

    #[test]
    fn move_left_at_edge_is_noop() {
        let mut t = build(&[(1, None), (2, Some((1, Right)))]);
        assert_eq!(t.move_window(w(1), Left), MoveOutcome::AtEdge);
        assert_eq!(t.describe(), "Row[1,2]");
        let mut single = build(&[(1, None)]);
        assert_eq!(single.move_window(w(1), Up), MoveOutcome::AtEdge);
    }

    #[test]
    fn move_right_into_neighbouring_column() {
        let mut t = build(&[(1, None), (2, Some((1, Right))), (3, Some((2, Down)))]);
        assert_eq!(t.move_window(w(1), Right), MoveOutcome::Moved);
        assert_eq!(t.describe(), "Col[2,1,3]");
        t.check().unwrap();
    }

    #[test]
    fn move_right_from_column_into_parent_row() {
        let mut t = build(&[(1, None), (3, Some((1, Right))), (2, Some((1, Down)))]);
        assert_eq!(t.describe(), "Row[Col[1,2],3]");
        assert_eq!(t.move_window(w(2), Right), MoveOutcome::Moved);
        assert_eq!(t.describe(), "Row[1,2,3]");
        t.check().unwrap();
    }

    #[test]
    fn move_right_wraps_column_root() {
        let mut t = build(&[(1, None), (2, Some((1, Down)))]);
        assert_eq!(t.move_window(w(2), Right), MoveOutcome::Moved);
        assert_eq!(t.describe(), "Row[1,2]");
    }

    #[test]
    fn move_up_out_of_row_makes_top_bar() {
        let mut t = build(&[(1, None), (3, Some((1, Right))), (2, Some((1, Down)))]);
        assert_eq!(t.move_window(w(1), Up), MoveOutcome::Moved);
        assert_eq!(t.describe(), "Col[1,Row[2,3]]");
    }

    #[test]
    fn move_down_in_column_swaps() {
        let mut t = build(&[(1, None), (2, Some((1, Down)))]);
        assert_eq!(t.move_window(w(1), Down), MoveOutcome::Moved);
        assert_eq!(t.describe(), "Col[2,1]");
    }

    #[test]
    fn collapsed_split_merges_into_same_axis_parent() {
        // Regression (proptest seed): nested same-axis splits halved tiles down to 0 px.
        let mut t = Tree::new();
        for i in 1..=9 {
            let target = t.windows().last().copied();
            t.insert(w(i), target, AREA, G);
        }
        for (pick, d) in [(13usize, 1usize), (2, 3), (0, 1), (5, 1)] {
            let ws = t.windows();
            t.move_window(ws[pick % ws.len()], [Left, Right, Up, Down][d]);
            assert_tiling_sane(&t, AREA);
        }
        let mut t = build(&[(1, None), (2, Some((1, Down))), (3, Some((2, Right)))]);
        assert_eq!(t.describe(), "Col[1,Row[2,3]]");
        t.flip_parent(w(2)); // Col[1,Col[2,3]]
        t.remove(w(1)); // must not leave Col[Col[2,3]] nesting behind
        assert_eq!(t.describe(), "Col[2,3]");
        let mut t = build(&[
            (1, None),
            (2, Some((1, Right))),
            (3, Some((2, Down))),
            (4, Some((3, Right))),
        ]);
        assert_eq!(t.describe(), "Row[1,Col[2,Row[3,4]]]");
        t.remove(w(2)); // Col collapses into Row[3,4] inside Row → flattened
        assert_eq!(t.describe(), "Row[1,3,4]");
        let r = rects(&t);
        // One flat row: 1 keeps half the weight, 3 and 4 share the other half.
        assert_eq!((r[0].1.w, r[1].1.w, r[2].1.w), (632, 316, 316));
    }

    proptest! {
        #[test]
        fn random_moves_keep_invariants(
            n in 1u64..10,
            moves in prop::collection::vec((0usize..16, 0u8..4), 0..40),
        ) {
            let mut t = Tree::new();
            for i in 1..=n {
                let target = t.windows().last().copied();
                t.insert(w(i), target, AREA, G);
            }
            for (pick, d) in moves {
                let ws = t.windows();
                let dir = [Left, Right, Up, Down][d as usize];
                t.move_window(ws[pick % ws.len()], dir);
                assert_tiling_sane(&t, AREA);
                prop_assert_eq!(t.windows().len(), n as usize);
            }
        }
    }

    // ---- resize ------------------------------------------------------------

    #[test]
    fn grow_right_moves_boundary() {
        let mut t = build(&[(1, None), (2, Some((1, Right)))]);
        assert!(t.resize(w(1), Right, 32, AREA, G));
        let r = rects(&t);
        assert_eq!((r[0].1.w, r[1].1.w), (668, 604));
        assert!(
            t.resize(w(2), Left, 32, AREA, G),
            "growing 2 leftwards moves the same boundary back"
        );
        let r = rects(&t);
        assert_eq!((r[0].1.w, r[1].1.w), (636, 636));
    }

    #[test]
    fn shrink_clamps_at_min() {
        let mut t = build(&[(1, None), (2, Some((1, Right)))]);
        assert!(t.resize(w(1), Right, -5000, AREA, G));
        assert_eq!(rects(&t)[0].1.w, MIN_TILE);
        assert!(t.resize(w(1), Right, 5000, AREA, G));
        assert_eq!(rects(&t)[1].1.w, MIN_TILE);
    }

    #[test]
    fn resize_at_screen_edge_is_noop() {
        let mut t = build(&[(1, None), (2, Some((1, Right)))]);
        assert!(!t.resize(w(1), Left, 32, AREA, G));
        assert!(!t.resize(w(1), Up, 32, AREA, G));
    }

    #[test]
    fn resize_uses_nearest_matching_split() {
        // Row[1, Col[2,3]]: growing 3 Left moves the Row boundary.
        let mut t = build(&[(1, None), (2, Some((1, Right))), (3, Some((2, Down)))]);
        assert!(t.resize(w(3), Left, 36, AREA, G));
        let r = rects(&t);
        assert_eq!((r[0].1.w, r[1].1.x, r[2].1.x), (600, 608, 608));
    }

    #[test]
    fn boundary_hit_in_gap_and_drag() {
        let mut t = build(&[(1, None), (2, Some((1, Right))), (3, Some((2, Down)))]);
        assert!(
            t.boundary_at((640, 100), AREA, G).is_some(),
            "gap between 1 and the column"
        );
        assert!(
            t.boundary_at((900, 360), AREA, G).is_some(),
            "gap between 2 and 3"
        );
        assert!(t.boundary_at((300, 300), AREA, G).is_none(), "inside a tile");
        let b = t.boundary_at((640, 100), AREA, G).unwrap();
        assert_eq!(b.axis(), Axis::Row);
        t.drag_boundary(b, (404, 100), AREA, G);
        let r = rects(&t);
        assert_eq!((r[0].1.w, r[1].1.x), (400, 408));
        t.check().unwrap();
    }

    #[test]
    fn swap_windows_swaps_positions() {
        let mut t = build(&[(1, None), (2, Some((1, Right))), (3, Some((2, Down)))]);
        t.swap_windows(w(1), w(3));
        assert_eq!(t.describe(), "Row[3,Col[2,1]]");
        t.check().unwrap();
    }
}
