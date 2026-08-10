//! Compatibility metadata for migrating the historical root command surface.
//!
//! M1 defines metadata only. Warning emission and removal behavior belong to M3.

mod manifest;
mod normalize;
mod warning;

pub use manifest::{
    CommandMigration, LegacyCommandMapping, MigrationDisposition, COMMAND_MIGRATIONS,
};
pub use normalize::{normalize, NormalizedCommand};
pub use warning::DeprecationNotice;
