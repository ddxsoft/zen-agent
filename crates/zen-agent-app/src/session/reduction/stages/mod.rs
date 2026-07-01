//! Stage implementations are introduced incrementally.
//!
//! M1 only establishes module boundaries and legacy-preserved parity.

pub(crate) mod deterministic_autocompact;
pub(crate) mod microcompact;
pub(crate) mod tool_projection_reload;
pub(crate) mod transcript_llm_autocompact;
