#![forbid(unsafe_code)]

//! Chat-first TUI application core.
//!
//! v0.18.1 M1 establishes terminal lifecycle and the explicit preview
//! bootstrap. M2 adds independently testable application state contracts;
//! typed effects now carry mandatory identity and scope. M3 adds bounded
//! runtime ingress before wiring the fair event loop.

pub mod app;
pub mod effect;
pub mod preview;
pub mod runtime;
pub mod terminal;

pub use preview::{run_preview, PreviewConfig, PreviewEventMode};
