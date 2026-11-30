//! From a workspace's structure to window rects.

mod geom;
pub mod strip;
mod tiling;
pub mod tree;

pub use geom::Gaps;
pub use strip::{Strip, StripPosition, Visibility};
pub use tiling::{Slot, Tiling};
pub use tree::{NodeId, Position, Rects, Tree, WindowId, neighbour};
