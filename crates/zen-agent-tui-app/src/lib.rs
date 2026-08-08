#![forbid(unsafe_code)]

//! Chat-first TUI application core.
//!
//! v0.18.1 M1 establishes terminal lifecycle and the explicit preview
//! bootstrap. M2 adds independently testable application state contracts;
//! typed effects now carry mandatory identity and scope. Reducers and the fair
//! event loop arrive in later tasks.

pub mod app;
pub mod effect;
pub mod preview;
pub mod terminal;

pub use preview::{run_preview, PreviewConfig, PreviewEventMode};
