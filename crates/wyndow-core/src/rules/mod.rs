//! Window rules: what matches a window, and what to run on it.

pub mod matcher;

pub use matcher::{Matcher, Pattern, WindowFacts, WindowRule, matching_commands};
