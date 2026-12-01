//! Pointer grabs: dragging tiles by their title bar, moving and resizing
//! floating windows, and dragging the gap between tiles.

use quilti_layout::{Boundary, Rect, WindowId};
use smithay::{
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
        GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab, PointerInnerHandle,
        RelativeMotionEvent,
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel, wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point},
};

use crate::state::Quilti;

#[derive(Debug, Clone, Copy)]
pub enum GrabKind {
    /// Drag a tile by its title bar / tab onto another tile (with a drop preview).
    TileDrag { id: WindowId },
    /// Move a floating window.
    MoveFloat { id: WindowId, start: Rect },
    /// Resize a floating window from the given edges.
    ResizeFloat {
        id: WindowId,
        start: Rect,
        edges: xdg_toplevel::ResizeEdge,
    },
    /// Drag the gap between two tiles.
    Boundary(Boundary),
}

pub struct QuiltiGrab {
    pub start_data: GrabStartData<Quilti>,
    pub kind: GrabKind,
    pub last: Point<f64, Logical>,
}

impl QuiltiGrab {
    pub fn new(kind: GrabKind, button: u32, location: Point<f64, Logical>) -> QuiltiGrab {
        QuiltiGrab {
            start_data: GrabStartData {
                focus: None,
                button,
                location,
            },
            kind,
            last: location,
        }
    }
}

fn pt(p: Point<f64, Logical>) -> (i32, i32) {
    (p.x.round() as i32, p.y.round() as i32)
}

impl Quilti {
    fn grab_motion(&mut self, kind: GrabKind, origin: Point<f64, Logical>, at: Point<f64, Logical>) {
        let (dx, dy) = ((at.x - origin.x).round() as i32, (at.y - origin.y).round() as i32);
        match kind {
            GrabKind::TileDrag { id } => {
                self.drop_preview = self.ws_ref().drop_target(id, pt(at)).map(|t| t.preview);
            }
            GrabKind::MoveFloat { id, start } => {
                self.ws().set_floating_rect(
                    id,
                    Rect {
                        x: start.x + dx,
                        y: start.y + dy,
                        ..start
                    },
                );
                self.apply_layout();
            }
            GrabKind::ResizeFloat { id, start, edges } => {
                use xdg_toplevel::ResizeEdge as E;
                let mut r = start;
                let min = 64;
                if matches!(edges, E::Left | E::TopLeft | E::BottomLeft) {
                    let w = (start.w - dx).max(min);
                    r.x = start.x + start.w - w;
                    r.w = w;
                }
                if matches!(edges, E::Right | E::TopRight | E::BottomRight) {
                    r.w = (start.w + dx).max(min);
                }
                if matches!(edges, E::Top | E::TopLeft | E::TopRight) {
                    let h = (start.h - dy).max(min);
                    r.y = start.y + start.h - h;
                    r.h = h;
                }
                if matches!(edges, E::Bottom | E::BottomLeft | E::BottomRight) {
                    r.h = (start.h + dy).max(min);
                }
                self.ws().set_floating_rect(id, r);
                self.apply_layout();
            }
            GrabKind::Boundary(b) => {
                self.ws().drag_boundary(b, pt(at));
                self.apply_layout();
            }
        }
    }

    fn grab_end(&mut self, kind: GrabKind, at: Point<f64, Logical>) {
        if let GrabKind::TileDrag { id } = kind {
            if let Some(target) = self.ws_ref().drop_target(id, pt(at)) {
                self.ws().drop_window(id, target.kind);
            }
            self.drop_preview = None;
        }
        self.apply_layout();
    }
}

impl PointerGrab<Quilti> for QuiltiGrab {
    fn motion(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        // No client gets pointer focus while we drag.
        handle.motion(data, None, event);
        self.last = event.location;
        data.grab_motion(self.kind, self.start_data.location, event.location);
    }

    fn relative_motion(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, None, event);
    }

    fn button(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if handle.current_pressed().is_empty() {
            handle.unset_grab(self, data, event.serial, event.time, true);
        }
    }

    fn axis(&mut self, data: &mut Quilti, handle: &mut PointerInnerHandle<'_, Quilti>, details: AxisFrame) {
        handle.axis(data, details)
    }

    fn frame(&mut self, data: &mut Quilti, handle: &mut PointerInnerHandle<'_, Quilti>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event)
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event)
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event)
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event)
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event)
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event)
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event)
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut Quilti,
        handle: &mut PointerInnerHandle<'_, Quilti>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event)
    }

    fn start_data(&self) -> &GrabStartData<Quilti> {
        &self.start_data
    }

    /// The grab is over (button released, or cancelled): finish the action.
    fn unset(&mut self, data: &mut Quilti) {
        data.grab_end(self.kind, self.last);
    }
}
