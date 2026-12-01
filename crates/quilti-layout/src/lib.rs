//! Pure tiling layout model for Quilti. No Wayland, no IO.
//!
//! The model mirrors Pop!_OS/COSMIC auto-tiling: a tree of splits whose leaves
//! are windows. A new window splits the focused tile in two along its longer
//! side; closing a window gives its space back to its siblings.

pub mod desktop;
pub mod geometry;
pub mod rules;
pub mod tree;
pub mod workspace;

pub use desktop::Desktop;
pub use geometry::{Axis, Direction, Gaps, Rect};
pub use rules::{FloatRules, WindowInfo, should_float};
pub use tree::{MoveOutcome, Tree, WindowId};
pub use workspace::{Layer, Placement, Workspace};
