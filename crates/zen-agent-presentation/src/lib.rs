//! Shared semantic presentation model for CLI/TUI.
//!
//! M3 delivers model, identity, redaction, and unknown-safe projection only.
//! Domain projectors and adapters arrive in M4.

pub mod identity;
pub mod diagnostics;
pub mod approval;
pub mod model;
pub mod project;
pub mod redact;
pub mod status;
pub mod task;
pub mod tool;

pub use identity::*;
pub use diagnostics::*;
pub use approval::*;
pub use model::*;
pub use project::*;
pub use redact::*;
pub use status::*;
pub use task::*;
pub use tool::*;
