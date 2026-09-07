#![forbid(unsafe_code)]

//! Chat-first TUI application core.
//!
//! v0.18.1 M1 establishes terminal lifecycle and the explicit preview
//! bootstrap. M2 adds independently testable application state contracts;
//! typed effects now carry mandatory identity and scope. M3 adds bounded
//! runtime ingress, fair scheduling, typed effects, and the explicit preview
//! runtime bridge. M4 provides the responsive interactive chat shell through
//! that same bounded runtime ingress and draw loop.

pub mod app;
pub mod effect;
pub mod input;
pub mod layout;
pub mod preview;
pub mod render;
pub mod runtime;
pub mod scrollback;
pub mod terminal;
pub mod theme;
pub mod viewport;
pub mod views;
pub mod widgets;

pub use preview::{
    dispatch_preview_bootstrap, map_terminal_event, render_runtime_preview, run_preview,
    PreviewConfig, PreviewEventMode,
};
