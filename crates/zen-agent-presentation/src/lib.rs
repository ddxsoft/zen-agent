//! Shared semantic presentation model for CLI/TUI.
//!
//! M3 delivers model, identity, redaction, and unknown-safe projection only.
//! Domain projectors and adapters arrive in M4.

pub mod approval;
pub mod chat;
pub mod diagnostics;
pub mod identity;
pub mod model;
pub mod operator_channels;
pub mod operator_mcp;
pub mod operator_skills;
pub mod project;
pub mod redact;
pub mod status;
pub mod task;
pub mod tool;

pub use approval::*;
pub use chat::*;
pub use diagnostics::*;
pub use identity::*;
pub use model::*;
pub use operator_channels::*;
pub use operator_mcp::*;
pub use operator_skills::*;
pub use project::*;
pub use redact::*;
pub use status::*;
pub use task::*;
pub use tool::*;
