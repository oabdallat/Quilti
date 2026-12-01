//! Several outputs (monitors), each with its own nine workspaces.
//!
//! Hot-plug policy: when an output goes away, every window on it moves to the
//! same-numbered workspace of the first remaining output (tiled windows become
//! new tiles, floating ones stay floating) and remembers its home output. When
//! that output comes back, its windows return to it. With no output left the
//! windows are parked and come back on the next output that appears.

use std::collections::HashMap;

use crate::{Desktop, Direction, Gaps, MoveOutcome, Rect, WindowId};

#[derive(Debug, Clone)]
struct Screen {
    name: String,
    /// The output's full rectangle (global coordinates).
    rect: Rect,
    desktop: Desktop,
}

#[derive(Debug, Clone)]
pub struct Screens {
    screens: Vec<Screen>,
    active: usize,
    gaps: Gaps,
    /// Home output of windows that were moved off an unplugged output.
    home: HashMap<WindowId, String>,
    /// Windows while no output exists (also new windows opened then, e.g. by
    /// autostart before the first monitor is lit).
    parked: Desktop,
}

/// Nominal size for the parked desktop: windows get a sane configure.
const PARKED_AREA: Rect = Rect {
    x: 0,
    y: 0,
    w: 1280,
    h: 720,
};

impl Screens {
    pub fn new(gaps: Gaps) -> Screens {
        Screens {
            screens: Vec::new(),
            active: 0,
            gaps,
            home: HashMap::new(),
            parked: Desktop::new(PARKED_AREA, gaps),
        }
    }

    pub fn outputs(&self) -> impl Iterator<Item = &str> {
        self.screens.iter().map(|s| s.name.as_str())
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.screens.iter().position(|s| s.name == name)
    }

    /// A new (or returning) output. Windows whose home it is come back to it,
    /// and parked windows land on it.
    pub fn add_output(&mut self, name: &str, rect: Rect) {
        if self.index(name).is_some() {
            self.set_output_rect(name, rect);
            return;
        }
        let mut desktop = Desktop::new(rect, self.gaps);
        desktop.set_output(rect);
        self.screens.push(Screen {
            name: name.to_string(),
            rect,
            desktop,
        });
        let new = self.screens.len() - 1;
        if self.screens.len() == 1 {
            self.active = 0;
        }
        let parked = std::mem::replace(&mut self.parked, Desktop::new(PARKED_AREA, self.gaps));
        for w in 0..parked.len() {
            let ws = parked.workspace(w);
            for id in ws.windows() {
                self.screens[new]
                    .desktop
                    .workspace_mut(w)
                    .add_window(id, ws.is_floating(id), None);
                if self.home.get(&id).is_some_and(|h| h == name) {
                    self.home.remove(&id);
                }
            }
        }
        if parked.active() != 0 {
            self.screens[new].desktop.switch_to(parked.active());
        }
        let returning: Vec<WindowId> = self
            .home
            .iter()
            .filter(|(_, h)| *h == name)
            .map(|(id, _)| *id)
            .collect();
        // Oldest focus first, so the most recently used window ends up focused.
        let mut moves = Vec::new();
        for (i, s) in self.screens.iter().enumerate().filter(|(i, _)| *i != new) {
            for w in 0..s.desktop.len() {
                let ws = s.desktop.workspace(w);
                for id in ws.windows() {
                    if returning.contains(&id) {
                        moves.push((i, w, id, ws.is_floating(id)));
                    }
                }
            }
        }
        for (i, w, id, float) in moves {
            self.screens[i].desktop.workspace_mut(w).remove_window(id);
            self.screens[new]
                .desktop
                .workspace_mut(w)
                .add_window(id, float, None);
            self.home.remove(&id);
        }
    }

    /// An output went away; its windows move (see the module docs).
    pub fn remove_output(&mut self, name: &str) {
        let Some(i) = self.index(name) else { return };
        let gone = self.screens.remove(i);
        if self.active >= i && self.active > 0 {
            self.active -= 1;
        }
        if self.active >= self.screens.len() {
            self.active = 0;
        }
        for w in 0..gone.desktop.len() {
            let ws = gone.desktop.workspace(w);
            for id in ws.windows() {
                let float = ws.is_floating(id);
                self.home.entry(id).or_insert_with(|| name.to_string());
                let target = match self.screens.first_mut() {
                    Some(target) => &mut target.desktop,
                    None => &mut self.parked,
                };
                target.workspace_mut(w).add_window(id, float, None);
            }
        }
    }

    /// The usable area (output minus bars) of `name`.
    pub fn set_area(&mut self, name: &str, area: Rect) {
        if let Some(i) = self.index(name) {
            self.screens[i].desktop.set_area(area);
        }
    }

    /// The full rectangle of `name` (fullscreen size; neighbour search).
    pub fn set_output_rect(&mut self, name: &str, rect: Rect) {
        if let Some(i) = self.index(name) {
            self.screens[i].rect = rect;
            self.screens[i].desktop.set_output(rect);
        }
    }

    pub fn output_rect(&self, name: &str) -> Option<Rect> {
        self.index(name).map(|i| self.screens[i].rect)
    }

    pub fn set_gaps(&mut self, gaps: Gaps) {
        self.gaps = gaps;
        self.screens.iter_mut().for_each(|s| s.desktop.set_gaps(gaps));
    }

    pub fn active_output(&self) -> Option<&str> {
        self.screens.get(self.active).map(|s| s.name.as_str())
    }

    pub fn focus_output(&mut self, name: &str) {
        if let Some(i) = self.index(name) {
            self.active = i;
        }
    }

    /// The focused output's desktop (the parked one while there is no output).
    pub fn active_desktop(&self) -> &Desktop {
        self.screens.get(self.active).map_or(&self.parked, |s| &s.desktop)
    }

    pub fn active_desktop_mut(&mut self) -> &mut Desktop {
        match self.screens.get_mut(self.active) {
            Some(s) => &mut s.desktop,
            None => &mut self.parked,
        }
    }

    /// Every output's name, full rectangle and desktop.
    pub fn iter(&self) -> impl Iterator<Item = (&str, Rect, &Desktop)> {
        self.screens.iter().map(|s| (s.name.as_str(), s.rect, &s.desktop))
    }

    /// The desktop holding `id`, parked included.
    pub fn desktop_of_mut(&mut self, id: WindowId) -> Option<&mut Desktop> {
        if self.parked.contains(id) {
            return Some(&mut self.parked);
        }
        self.screens
            .iter_mut()
            .find(|s| s.desktop.contains(id))
            .map(|s| &mut s.desktop)
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.parked.contains(id) || self.screens.iter().any(|s| s.desktop.contains(id))
    }

    pub fn desktop(&self, name: &str) -> Option<&Desktop> {
        self.index(name).map(|i| &self.screens[i].desktop)
    }

    pub fn desktop_mut(&mut self, name: &str) -> Option<&mut Desktop> {
        self.index(name).map(|i| &mut self.screens[i].desktop)
    }

    /// The output a window is on (any workspace).
    pub fn output_of(&self, id: WindowId) -> Option<&str> {
        self.screens
            .iter()
            .find(|s| s.desktop.contains(id))
            .map(|s| s.name.as_str())
    }

    /// Where a migrated window belongs; `None` once it is home.
    pub fn home_of(&self, id: WindowId) -> Option<&str> {
        self.home.get(&id).map(String::as_str)
    }

    pub fn is_parked(&self, id: WindowId) -> bool {
        self.parked.contains(id)
    }

    pub fn remove_window(&mut self, id: WindowId) {
        for s in &mut self.screens {
            s.desktop.remove_window(id);
        }
        self.home.remove(&id);
        self.parked.remove_window(id);
    }

    /// The nearest output beyond the active one's edge in `dir`, overlapping it
    /// on the other axis.
    fn neighbour(&self, dir: Direction) -> Option<usize> {
        let a = self.screens.get(self.active)?.rect;
        self.screens
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.active)
            .filter_map(|(i, s)| {
                let b = s.rect;
                let overlap_x = b.x < a.right() && a.x < b.right();
                let overlap_y = b.y < a.bottom() && a.y < b.bottom();
                let dist = match dir {
                    Direction::Left if overlap_y && b.right() <= a.x => a.x - b.right(),
                    Direction::Right if overlap_y && b.x >= a.right() => b.x - a.right(),
                    Direction::Up if overlap_x && b.bottom() <= a.y => a.y - b.bottom(),
                    Direction::Down if overlap_x && b.y >= a.bottom() => b.y - a.bottom(),
                    _ => return None,
                };
                Some((dist, i))
            })
            .min()
            .map(|(_, i)| i)
    }

    /// Focus in `dir`; past the workspace's edge, focus the neighbouring output.
    pub fn focus_dir(&mut self, dir: Direction) -> bool {
        if self.active_desktop_mut().current().focus_dir(dir) {
            return true;
        }
        match self.neighbour(dir) {
            Some(i) => {
                self.active = i;
                true
            }
            None => false,
        }
    }

    /// Move in `dir`; at the workspace's edge the window goes to the
    /// neighbouring output's visible workspace and focus follows it.
    pub fn move_dir(&mut self, dir: Direction) -> MoveOutcome {
        if self.screens.is_empty() {
            return self.parked.current().move_dir(dir);
        }
        let ws = self.active_desktop_mut().current();
        let Some(id) = ws.focused() else {
            return MoveOutcome::AtEdge;
        };
        let float = ws.is_floating(id);
        if float || ws.move_dir(dir) == MoveOutcome::Moved {
            // Floating windows step within their workspace (handled there).
            return MoveOutcome::Moved;
        }
        let Some(target) = self.neighbour(dir) else {
            return MoveOutcome::AtEdge;
        };
        self.screens[self.active].desktop.current().remove_window(id);
        self.screens[target].desktop.current().add_window(id, false, None);
        self.home.remove(&id);
        self.active = target;
        MoveOutcome::Moved
    }

    pub fn check(&self) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        for s in &self.screens {
            s.desktop.check().map_err(|e| format!("{}: {e}", s.name))?;
            for w in 0..s.desktop.len() {
                for id in s.desktop.workspace(w).windows() {
                    if !seen.insert(id) {
                        return Err(format!("{id:?} on two outputs"));
                    }
                }
            }
        }
        self.parked.check().map_err(|e| format!("parked: {e}"))?;
        for w in 0..self.parked.len() {
            for id in self.parked.workspace(w).windows() {
                if !seen.insert(id) {
                    return Err(format!("{id:?} parked and shown"));
                }
            }
        }
        if !self.screens.is_empty() && self.active >= self.screens.len() {
            return Err("active output out of range".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn w(n: u64) -> WindowId {
        WindowId(n)
    }

    const LEFT: Rect = Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };
    const RIGHT: Rect = Rect {
        x: 1920,
        y: 0,
        w: 1280,
        h: 1024,
    };

    fn two() -> Screens {
        let mut s = Screens::new(Gaps { outer: 0, inner: 8 });
        s.add_output("eDP-1", LEFT);
        s.add_output("HDMI-A-1", RIGHT);
        s
    }

    fn add(s: &mut Screens, out: &str, ws: usize, id: u64, float: bool) {
        s.desktop_mut(out)
            .unwrap()
            .workspace_mut(ws)
            .add_window(w(id), float, None);
    }

    #[test]
    fn second_output_has_own_workspaces() {
        let mut s = two();
        add(&mut s, "eDP-1", 0, 1, false);
        add(&mut s, "HDMI-A-1", 0, 2, false);
        assert_eq!(s.desktop("eDP-1").unwrap().workspace(0).windows(), vec![w(1)]);
        assert_eq!(s.desktop("HDMI-A-1").unwrap().workspace(0).windows(), vec![w(2)]);
        assert_eq!(s.active_output(), Some("eDP-1"));
        let tile = s.desktop("HDMI-A-1").unwrap().workspace(0).placements()[0].rect;
        assert_eq!(tile, RIGHT, "a lone tile fills its own output");
    }

    #[test]
    fn unplug_moves_windows_same_number() {
        let mut s = two();
        add(&mut s, "HDMI-A-1", 2, 5, false);
        add(&mut s, "HDMI-A-1", 2, 6, true);
        s.remove_output("HDMI-A-1");
        let ws = s.desktop("eDP-1").unwrap().workspace(2);
        assert!(ws.contains(w(5)) && ws.contains(w(6)));
        assert!(!ws.is_floating(w(5)) && ws.is_floating(w(6)), "kinds kept");
        assert_eq!(s.home_of(w(5)), Some("HDMI-A-1"));
        s.check().unwrap();
    }

    #[test]
    fn replug_returns_windows() {
        let mut s = two();
        add(&mut s, "HDMI-A-1", 3, 7, false);
        add(&mut s, "eDP-1", 3, 8, false);
        s.remove_output("HDMI-A-1");
        s.add_output("HDMI-A-1", RIGHT);
        assert_eq!(s.desktop("HDMI-A-1").unwrap().workspace(3).windows(), vec![w(7)]);
        assert_eq!(s.desktop("eDP-1").unwrap().workspace(3).windows(), vec![w(8)]);
        assert_eq!(s.home_of(w(7)), None);
        s.check().unwrap();
    }

    #[test]
    fn unplug_last_parks_then_restores() {
        let mut s = Screens::new(Gaps::default());
        s.add_output("eDP-1", LEFT);
        add(&mut s, "eDP-1", 4, 9, true);
        s.remove_output("eDP-1");
        assert!(s.is_parked(w(9)));
        assert_eq!(s.active_output(), None);
        assert!(!s.focus_dir(Direction::Left), "no panic without outputs");
        s.add_output("DP-2", LEFT);
        let ws = s.desktop("DP-2").unwrap().workspace(4);
        assert!(ws.contains(w(9)) && ws.is_floating(w(9)));
        assert!(!s.is_parked(w(9)));
        s.check().unwrap();
    }

    #[test]
    fn window_opened_before_any_output_appears_on_first() {
        let mut s = Screens::new(Gaps::default());
        s.active_desktop_mut().current().add_window(w(3), false, None);
        s.add_output("eDP-1", LEFT);
        assert_eq!(s.output_of(w(3)), Some("eDP-1"));
        s.check().unwrap();
    }

    #[test]
    fn focus_crosses_output_at_edge() {
        let mut s = two();
        add(&mut s, "eDP-1", 0, 1, false);
        add(&mut s, "HDMI-A-1", 0, 2, false);
        assert!(s.focus_dir(Direction::Right));
        assert_eq!(s.active_output(), Some("HDMI-A-1"));
        assert!(!s.focus_dir(Direction::Right), "nothing further right");
        assert!(s.focus_dir(Direction::Left));
        assert_eq!(s.active_output(), Some("eDP-1"));
    }

    #[test]
    fn move_crosses_output_at_edge() {
        let mut s = two();
        add(&mut s, "eDP-1", 0, 1, false);
        add(&mut s, "HDMI-A-1", 0, 2, false);
        assert_eq!(s.move_dir(Direction::Right), MoveOutcome::Moved);
        assert_eq!(s.output_of(w(1)), Some("HDMI-A-1"));
        assert_eq!(s.active_output(), Some("HDMI-A-1"), "focus follows the window");
        assert_eq!(s.active_desktop().current_ref().focused(), Some(w(1)));
        s.check().unwrap();
    }

    proptest! {
        #[test]
        fn random_hotplug(cmds in prop::collection::vec((0u8..7, 0usize..9, 0usize..3, any::<bool>()), 0..80)) {
            let names = ["A", "B", "C"];
            let rects = [LEFT, RIGHT, Rect { x: 0, y: 1080, w: 1920, h: 1080 }];
            let mut s = Screens::new(Gaps::default());
            let mut next = 1;
            for (op, ws, o, f) in cmds {
                match op {
                    0 => s.add_output(names[o], rects[o]),
                    1 => s.remove_output(names[o]),
                    2 => {
                        s.active_desktop_mut().workspace_mut(ws).add_window(w(next), f, None);
                        next += 1;
                    }
                    3 => { s.focus_dir(if f { Direction::Right } else { Direction::Down }); }
                    4 => { s.move_dir(if f { Direction::Left } else { Direction::Up }); }
                    5 => s.remove_window(w((ws + 1) as u64)),
                    _ => s.focus_output(names[o]),
                }
                if let Err(e) = s.check() { panic!("{e}"); }
            }
        }
    }
}
