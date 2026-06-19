//! RuntimeArchitecture boundary adapters.
//!
//! This module is the home for thin trait-adapter implementations that connect
//! bounded app services to RuntimeArchitecture. Keep workflow logic in owner
//! services or domain workflow modules, not in these boundary adapters.

pub(crate) mod channel;
