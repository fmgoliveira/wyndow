//! From a workspace's structure to window rects.

mod geom;
pub mod tree;

pub use geom::Gaps;
pub use tree::{NodeId, Position, Rects, Tree, WindowId, neighbour};
