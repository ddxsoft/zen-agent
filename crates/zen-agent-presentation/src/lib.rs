//! Shared semantic presentation model for CLI/TUI.
//!
//! M3 delivers model, identity, redaction, and unknown-safe projection only.
//! Domain projectors and adapters arrive in M4.

pub mod identity;
pub mod model;
pub mod project;
pub mod redact;

pub use identity::*;
pub use model::*;
pub use project::*;
pub use redact::*;
