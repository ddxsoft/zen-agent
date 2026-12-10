//! RuntimeArchitecture boundary adapters.
//!
//! This module is the home for thin trait-adapter implementations that connect
//! bounded app services to RuntimeArchitecture. Keep workflow logic in owner
//! services or domain workflow modules, not in these boundary adapters.

pub(super) use super::RuntimeArchitecture;

pub(crate) mod channel;
pub(crate) mod diagnostics;
pub(crate) mod extensions;
pub(crate) mod interaction;
pub(crate) mod model;
pub(crate) mod session;
pub(crate) mod stewardship;
pub(crate) mod stewardship_handoff;
pub(crate) mod task;
pub(crate) mod tool;
