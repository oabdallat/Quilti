//! Nine workspaces on one output (Super+1…9).

use crate::{Gaps, Rect, WindowId, Workspace};

pub const WORKSPACES: usize = 9;

#[derive(Debug, Clone)]
pub struct Desktop {
    workspaces: Vec<Workspace>,
    active: usize,
    previous: usize,
}

impl Desktop {
    pub fn new(area: Rect, gaps: Gaps) -> Desktop {
        Desktop {
            workspaces: (0..WORKSPACES).map(|_| Workspace::new(area, gaps)).collect(),
            active: 0,
            previous: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.workspaces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.workspaces.is_empty()
    }

    /// Index (0-based) of the visible workspace.
    pub fn active(&self) -> usize {
        self.active
    }

    pub fn workspace(&self, i: usize) -> &Workspace {
        &self.workspaces[i.min(WORKSPACES - 1)]
    }

    pub fn workspace_mut(&mut self, i: usize) -> &mut Workspace {
        &mut self.workspaces[i.min(WORKSPACES - 1)]
    }

    pub fn current(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.active]
    }

    pub fn current_ref(&self) -> &Workspace {
        &self.workspaces[self.active]
    }

    pub fn switch_to(&mut self, i: usize) {
        if i < WORKSPACES && i != self.active {
            self.previous = self.active;
            self.active = i;
        }
    }

    /// Super+0: back to the previously used workspace.
    pub fn switch_last(&mut self) {
        self.switch_to(self.previous);
    }

    pub fn switch_next(&mut self) {
        self.switch_to((self.active + 1).min(WORKSPACES - 1));
    }

    pub fn switch_prev(&mut self) {
        self.switch_to(self.active.saturating_sub(1));
    }

    /// Moves the focused window to workspace `i`, keeping it floating or tiled.
    /// Focus stays on the current workspace, like COSMIC. Returns the moved window.
    pub fn move_focused_to(&mut self, i: usize) -> Option<WindowId> {
        if i >= WORKSPACES || i == self.active {
            return None;
        }
        let ws = &mut self.workspaces[self.active];
        let id = ws.focused()?;
        let float = ws.is_floating(id);
        ws.remove_window(id);
        self.workspaces[i].add_window(id, float, None);
        Some(id)
    }

    pub fn move_focused_last(&mut self) -> Option<WindowId> {
        self.move_focused_to(self.previous)
    }

    pub fn move_focused_next(&mut self) -> Option<WindowId> {
        self.move_focused_to((self.active + 1).min(WORKSPACES - 1))
    }

    pub fn move_focused_prev(&mut self) -> Option<WindowId> {
        self.move_focused_to(self.active.saturating_sub(1))
    }

    pub fn workspace_of(&self, id: WindowId) -> Option<usize> {
        self.workspaces.iter().position(|ws| ws.contains(id))
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.workspace_of(id).is_some()
    }

    pub fn remove_window(&mut self, id: WindowId) {
        for ws in &mut self.workspaces {
            ws.remove_window(id);
        }
    }

    /// Windows on the visible workspace.
    pub fn visible_windows(&self) -> Vec<WindowId> {
        self.current_ref().windows()
    }

    pub fn set_area(&mut self, area: Rect) {
        self.workspaces.iter_mut().for_each(|ws| ws.set_area(area));
    }

    pub fn set_output(&mut self, output: Rect) {
        self.workspaces.iter_mut().for_each(|ws| ws.set_output(output));
    }

    pub fn set_gaps(&mut self, gaps: Gaps) {
        self.workspaces.iter_mut().for_each(|ws| ws.set_gaps(gaps));
    }

    pub fn check(&self) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        for (i, ws) in self.workspaces.iter().enumerate() {
            ws.check().map_err(|e| format!("workspace {i}: {e}"))?;
            for id in ws.windows() {
                if !seen.insert(id) {
                    return Err(format!("{id:?} on two workspaces"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Gaps, Layer, Rect, WindowId};
    use proptest::prelude::*;

    const AREA: Rect = Rect::new(0, 0, 1280, 720);
    fn w(n: u64) -> WindowId {
        WindowId(n)
    }
    fn desk() -> Desktop {
        Desktop::new(AREA, Gaps::default())
    }

    #[test]
    fn starts_on_first_of_nine() {
        let d = desk();
        assert_eq!(d.active(), 0);
        assert_eq!(d.len(), 9);
    }

    #[test]
    fn switch_and_back() {
        let mut d = desk();
        d.switch_to(3);
        assert_eq!(d.active(), 3);
        d.switch_last();
        assert_eq!(d.active(), 0);
        d.switch_last();
        assert_eq!(d.active(), 3);
        d.switch_to(42);
        assert_eq!(d.active(), 3, "out of range is ignored");
    }

    #[test]
    fn next_and_prev_are_clamped() {
        let mut d = desk();
        d.switch_prev();
        assert_eq!(d.active(), 0);
        d.switch_to(8);
        d.switch_next();
        assert_eq!(d.active(), 8);
        d.switch_prev();
        assert_eq!(d.active(), 7);
    }

    #[test]
    fn move_window_to_other_workspace() {
        let mut d = desk();
        d.current().add_window(w(1), false, None);
        d.current().add_window(w(2), false, None);
        assert_eq!(d.move_focused_to(2), Some(w(2)));
        assert_eq!(d.active(), 0, "focus stays on the current workspace (COSMIC)");
        assert_eq!(d.current_ref().focused(), Some(w(1)));
        assert_eq!(d.current_ref().placements()[0].rect, AREA);
        assert_eq!(d.workspace_of(w(2)), Some(2));
        assert_eq!(d.workspace(2).placements()[0].id, w(2));
        assert_eq!(d.visible_windows(), vec![w(1)]);
        d.switch_to(2);
        assert_eq!(d.visible_windows(), vec![w(2)]);
        d.check().unwrap();
    }

    #[test]
    fn moved_floating_window_stays_floating() {
        let mut d = desk();
        d.current().add_window(w(1), true, Some((300, 200)));
        d.move_focused_to(1);
        assert_eq!(d.workspace(1).placements()[0].layer, Layer::Floating);
    }

    #[test]
    fn move_to_same_workspace_is_noop() {
        let mut d = desk();
        d.current().add_window(w(1), false, None);
        assert_eq!(d.move_focused_to(0), None);
        assert_eq!(d.workspace_of(w(1)), Some(0));
    }

    #[test]
    fn remove_from_hidden_workspace() {
        let mut d = desk();
        d.current().add_window(w(1), false, None);
        d.move_focused_to(5);
        d.remove_window(w(1));
        assert_eq!(d.workspace_of(w(1)), None);
        d.check().unwrap();
    }

    #[test]
    fn tiling_toggle_is_per_workspace() {
        let mut d = desk();
        d.current().toggle_tiling();
        assert!(!d.workspace(0).tiling());
        assert!(d.workspace(1).tiling());
    }

    #[test]
    fn area_applies_to_all_workspaces() {
        let mut d = desk();
        let small = Rect::new(0, 30, 1280, 690);
        d.set_area(small);
        d.switch_to(4);
        d.current().add_window(w(1), false, None);
        assert_eq!(d.current_ref().placements()[0].rect, small);
    }

    proptest! {
        #[test]
        fn random_desktop_commands(cmds in prop::collection::vec((0u8..5, 0usize..9, any::<bool>()), 0..80)) {
            let mut d = desk();
            let mut next = 1;
            for (op, i, f) in cmds {
                match op {
                    0 => { d.current().add_window(w(next), f, None); next += 1; }
                    1 => d.switch_to(i),
                    2 => { d.move_focused_to(i); }
                    3 => if let Some(id) = d.current_ref().focused() { d.remove_window(id) },
                    _ => d.switch_last(),
                }
                if let Err(e) = d.check() { panic!("{e}"); }
            }
        }
    }
}
