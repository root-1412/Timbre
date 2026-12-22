//! Model catalog, recommendations, and preflight checks.

#[allow(clippy::module_inception)]
mod catalog;
pub use catalog::*;

pub mod preflight;
pub mod recommend;
