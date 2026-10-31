use serde::{Deserialize, Serialize};

/// Local evidence is opt-in; a nonce change starts an atomic index rebuild.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HistoryEvidenceConfig {
    pub enabled: bool,
    pub reindex_nonce: u64,
}
