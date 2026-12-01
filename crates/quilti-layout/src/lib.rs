//! Pure tiling layout model for Quilti. No Wayland, no IO.
//!
//! The model mirrors Pop!_OS/COSMIC auto-tiling: a tree of splits whose leaves
//! are windows. A new window splits the focused tile in two along its longer
//! side; closing a window gives its space back to its siblings.

pub mod geometry;
pub mod tree;

pub use geometry::{Axis, Direction, Gaps, Rect};
pub use tree::{Tree, WindowId};
