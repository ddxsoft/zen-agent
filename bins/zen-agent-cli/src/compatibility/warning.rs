use super::{CommandMigration, MigrationDisposition};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeprecationNotice {
    pub code: &'static str,
    pub legacy_path: &'static str,
    pub canonical_path: &'static str,
    pub removal: &'static str,
}

impl DeprecationNotice {
    pub fn from_migration(row: &'static CommandMigration) -> Option<Self> {
        match row.disposition {
            MigrationDisposition::Canonical => None,
            MigrationDisposition::Deprecated(mapping) => Some(Self {
                code: mapping.warning_code,
                legacy_path: row.historical_path,
                canonical_path: mapping.replacement,
                removal: mapping.removal,
            }),
        }
    }

    pub fn render(self) -> String {
        format!(
            "warning[{}]: `zen {}` is deprecated; use `zen {}`; removal: {}",
            self.code, self.legacy_path, self.canonical_path, self.removal
        )
    }
}
