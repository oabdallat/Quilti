//! Pure tiling layout model for Quilti. No Wayland, no IO.
//!
//! The model mirrors Pop!_OS/COSMIC auto-tiling: a tree of splits whose leaves
//! are windows. A new window splits the focused tile in two along its longer
//! side; closing a window gives its space back to its siblings.

/// Height of a stack's tab bar (and of server-side title bars), in logical px.
pub const TAB_BAR_HEIGHT: i32 = 28;

pub mod desktop;
pub mod geometry;
pub mod rules;
pub mod screens;
pub mod tree;
pub mod workspace;

pub use desktop::Desktop;
pub use geometry::{Axis, Direction, Gaps, Rect};
pub use rules::{FloatRules, WindowInfo, should_float};
pub use screens::Screens;
pub use tree::{Boundary, MIN_TILE, MoveOutcome, TileRect, Tree, WindowId};
pub use workspace::{DropKind, DropTarget, Layer, Placement, StackInfo, Workspace};
