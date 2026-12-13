//! Durable program-run ledger vocabulary, recovery linkage, and input validation.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::{
    canonical_bytes, domain_digest, CanonicalJsonValue, ProgramOutcome, ProgramSubcommandClass,
    SecurityDigest,
};

const PROGRAM_RUN_ARGV_DOMAIN_V1: &str = "zen-agent/program-run-argv/v1";
const MAX_INTENT_ID_BYTES: usize = 128;
const MAX_IDEMPOTENCY_KEY_BYTES: usize = 128;

/// Lifecycle state persisted for one managed program run in `program_runs_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ProgramRunState {
    Started,
    Finished,
}

impl ProgramRunState {
    pub fn parse_canonical(value: &str) -> Result<Self> {
        match value {
            "STARTED" => Ok(Self::Started),
            "FINISHED" => Ok(Self::Finished),
            _ => bail!("unknown ProgramRunState value"),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Started => "STARTED",
            Self::Finished => "FINISHED",
        }
    }
}

/// Structured cross-system link synthesized for a managed program run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramRunLink {
    pub schema_version: String,
    pub intent_id: String,
    pub zen_session_id: String,
    pub workspace_ref: String,
    pub fields: BTreeMap<String, serde_json::Value>,
    pub last_observation: String,
    pub next_read: Option<String>,
    pub unresolved_fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_recovery_run_id: Option<String>,
}

/// One persisted `program_runs_v1` ledger row, mirroring all nineteen columns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRunRecord {
    pub run_id: String,
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub program_id: String,
    pub registry_digest: SecurityDigest,
    pub subcommand: String,
    pub classification: ProgramSubcommandClass,
    pub argv_json: String,
    pub argv_digest: SecurityDigest,
    pub intent_id: String,
    pub recovery_of: Option<String>,
    pub state: ProgramRunState,
    pub outcome: Option<ProgramOutcome>,
    pub exit_code: Option<i32>,
    pub elapsed_ms: Option<u64>,
    pub link_json: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// Validates a caller-supplied intent identifier before it enters the run ledger.
pub fn validate_intent_id(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > MAX_INTENT_ID_BYTES {
        bail!("intent_id must contain 1..={MAX_INTENT_ID_BYTES} bytes");
    }
    if !value.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-')
    }) {
        bail!("intent_id must only contain [A-Za-z0-9._:-]");
    }
    Ok(())
}

/// Validates an explicitly supplied idempotency key before it is passed to a program.
pub fn validate_idempotency_key(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > MAX_IDEMPOTENCY_KEY_BYTES {
        bail!("idempotency_key must contain 1..={MAX_IDEMPOTENCY_KEY_BYTES} bytes");
    }
    if value.trim() != value {
        bail!("idempotency_key must not have leading or trailing whitespace");
    }
    if value
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        bail!("idempotency_key must not contain whitespace or control characters");
    }
    Ok(())
}

/// Computes the stable `sha256:` digest of the canonical JSON argv array.
pub fn canonical_argv_digest(argv: &[String]) -> SecurityDigest {
    let canonical = canonical_bytes(&CanonicalJsonValue::Array(
        argv.iter()
            .cloned()
            .map(CanonicalJsonValue::String)
            .collect(),
    ))
    .expect("argv values always canonicalize");
    domain_digest(PROGRAM_RUN_ARGV_DOMAIN_V1, &canonical)
        .expect("canonical argv is a non-empty bounded digest payload")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProgramOutcome, RuntimeEventKind};

    #[test]
    fn intent_id_and_idempotency_key_validation_and_argv_digest() {
        assert!(validate_intent_id("intent_31:shot-3.v1").is_ok());
        assert!(validate_intent_id("").is_err());
        assert!(validate_intent_id("bad space").is_err());
        assert!(validate_intent_id(&"a".repeat(129)).is_err());

        assert!(validate_idempotency_key("idem-key-001").is_ok());
        assert!(validate_idempotency_key("   ").is_err());
        assert!(validate_idempotency_key("bad\nline").is_err());

        let d1 = canonical_argv_digest(&["--json".into(), "shot".into(), "generate".into()]);
        let d2 = canonical_argv_digest(&["--json".into(), "shot".into(), "generate".into()]);
        let d3 = canonical_argv_digest(&["--json".into(), "shot".into(), "status".into()]);
        assert_eq!(d1, d2);
        assert_ne!(d1, d3);
        assert!(d1.as_str().starts_with("sha256:"));
    }

    #[test]
    fn program_run_state_link_and_new_events_roundtrip() {
        assert_eq!(ProgramRunState::Started.as_str(), "STARTED");
        assert_eq!(
            ProgramRunState::parse_canonical("FINISHED").unwrap(),
            ProgramRunState::Finished
        );
        let link = ProgramRunLink {
            schema_version: "animation.zen.link/v1".to_owned(),
            intent_id: "intent_31".to_owned(),
            zen_session_id: "session_8".to_owned(),
            workspace_ref: "workspace_qinxin".to_owned(),
            fields: BTreeMap::from([("pipelineId".to_owned(), serde_json::json!("pipe_12"))]),
            last_observation: ProgramOutcome::OutcomeUnknown.as_str().to_owned(),
            next_read: Some("pipeline reconcile".to_owned()),
            unresolved_fields: vec!["operationId".to_owned()],
            last_recovery_run_id: None,
        };
        let encoded = serde_json::to_string(&link).unwrap();
        let decoded: ProgramRunLink = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, link);
        assert_eq!(RuntimeEventKind::ProgramRunProgress.as_str(), "ProgramRunProgress");
        assert_eq!(RuntimeEventKind::ProgramRunUnknown.as_str(), "ProgramRunUnknown");
        assert_eq!(
            RuntimeEventKind::ProgramReconcileRequired.as_str(),
            "ProgramReconcileRequired"
        );
        assert_eq!(RuntimeEventKind::ProgramRunRecovered.as_str(), "ProgramRunRecovered");
    }
}
