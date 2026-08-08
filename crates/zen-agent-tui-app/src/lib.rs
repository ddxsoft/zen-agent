#![forbid(unsafe_code)]

//! Chat-first TUI application core.
//!
//! v0.18.1 M1 only establishes terminal lifecycle and the explicit preview
//! bootstrap. State, reducers, effects, and the fair event loop arrive in
//! later milestones.

pub mod preview;
pub mod terminal;

pub use preview::{run_preview, PreviewConfig, PreviewEventMode};
