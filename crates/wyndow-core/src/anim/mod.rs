//! Motion: curves, springs, timelines, and which changes animate.

pub mod curve;
pub mod job;
pub mod plan;
pub mod spring;
pub mod timeline;

pub use job::{AnimJob, Kind, Pose};
pub use timeline::{Motion, Timeline};
