//! Durable program-run ledger vocabulary, recovery linkage, and input validation.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::{
    canonical_bytes, domain_digest, CanonicalJsonValue, ExecutionOrigin, ProgramOutcome,
    ProgramSubcommandClass, RiskClass, SecurityDigest,
};

const PROGRAM_RUN_ARGV_DOMAIN_V1: &str = "zen-agent/program-run-argv/v1";
const MAX_INTENT_ID_BYTES: usize = 128;
const MAX_IDEMPOTENCY_KEY_BYTES: usize = 128;
/// Upper bound for the write-only `repeat_reason` text, in bytes (matching the
/// `native.program.run` input schema). A reason is operator-facing prose, never
/// a payload carrier.
pub const MAX_REPEAT_REASON_BYTES: usize = 256;

/// Lifecycle state persisted for one managed program run in `program_runs_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ProgramRunState {
    Started,
    Running,
    Finished,
}

impl ProgramRunState {
    pub fn parse_canonical(value: &str) -> Result<Self> {
        match value {
            "STARTED" => Ok(Self::Started),
            "RUNNING" => Ok(Self::Running),
            "FINISHED" => Ok(Self::Finished),
            _ => bail!("unknown ProgramRunState value"),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Started => "STARTED",
            Self::Running => "RUNNING",
            Self::Finished => "FINISHED",
        }
    }

    /// Reports whether the run is still owned by a live process and may still
    /// be promoted (`STARTED -> RUNNING`) or closed (`-> FINISHED`).
    pub const fn is_live(self) -> bool {
        matches!(self, Self::Started | Self::Running)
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

/// One persisted `program_runs_v1` ledger row, mirroring all twenty-one columns.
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
    #[serde(default)]
    pub handle_id: Option<String>,
    #[serde(default)]
    pub artifact_refs_json: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// One captured output stream of a managed program run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramOutputStream {
    Stdout,
    Stderr,
}

impl ProgramOutputStream {
    pub fn parse_canonical(value: &str) -> Result<Self> {
        match value {
            "stdout" => Ok(Self::Stdout),
            "stderr" => Ok(Self::Stderr),
            _ => bail!("unknown ProgramOutputStream value"),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }
}

/// Bounded reference to the redacted on-disk artifacts of one program run
/// (v0.30.2 spec §3.2). Display paths are logical, never absolute host paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramOutputArtifacts {
    pub artifact_id: String,
    pub stdout_path: String,
    pub stderr_path: String,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub redacted_secret_count: u64,
    pub artifact_truncated: bool,
}

impl ProgramOutputArtifacts {
    /// Returns the logical display path for one stream.
    pub fn path_for(&self, stream: ProgramOutputStream) -> &str {
        match stream {
            ProgramOutputStream::Stdout => &self.stdout_path,
            ProgramOutputStream::Stderr => &self.stderr_path,
        }
    }

    /// Returns the captured byte count for one stream.
    pub fn bytes_for(&self, stream: ProgramOutputStream) -> u64 {
        match stream {
            ProgramOutputStream::Stdout => self.stdout_bytes,
            ProgramOutputStream::Stderr => self.stderr_bytes,
        }
    }
}

/// One bounded UTF-8-safe slice of a persisted program output stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramOutputSlice {
    pub artifact_id: String,
    pub stream: ProgramOutputStream,
    pub offset_bytes: u64,
    pub next_offset_bytes: u64,
    pub total_bytes: u64,
    pub truncated: bool,
    pub content: String,
}

/// Maximum byte length accepted for a `grep_pattern` output filter.
pub const MAX_PROGRAM_OUTPUT_GREP_PATTERN_BYTES: usize = 256;

/// Active `v0.28.0` `trusted_session` grant resolved by the service runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedSessionProgramGrant {
    pub trust_id: String,
    pub workspace_id: String,
    pub session_id: String,
    pub runtime_epoch: String,
    pub trust_policy_revision: String,
    pub trusted_workspace: bool,
    pub local_operator_confirmed: bool,
    pub revoked: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: time::OffsetDateTime,
}

impl TrustedSessionProgramGrant {
    /// Reports whether this grant covers the supplied workspace/session pair.
    pub fn covers_target(&self, workspace_id: &str, session_id: &str) -> bool {
        self.workspace_id == workspace_id && self.session_id == session_id
    }
}

/// Enforces the `v0.28.0` G2 eligibility gate for a `trusted_session`
/// auto-approval (spec §4). Any unmet invariant fails closed.
pub fn validate_fixed_program_trusted_session_eligibility(
    grant: &TrustedSessionProgramGrant,
    origin: ExecutionOrigin,
    program_trusted_session_eligible: bool,
    risk_classes: &std::collections::BTreeSet<RiskClass>,
    current_runtime_epoch: &str,
    current_trust_policy_revision: &str,
    now: time::OffsetDateTime,
) -> Result<()> {
    if !grant.trusted_workspace {
        bail!("trusted_session grant requires a trusted_workspace profile");
    }
    if !grant.local_operator_confirmed {
        bail!("trusted_session grant requires local operator confirmation");
    }
    if grant.revoked {
        bail!("trusted_session grant is revoked");
    }
    if now >= grant.expires_at {
        bail!("trusted_session grant is expired");
    }
    if grant.runtime_epoch != current_runtime_epoch {
        bail!("trusted_session grant runtime_epoch is stale");
    }
    if grant.trust_policy_revision != current_trust_policy_revision {
        bail!("trusted_session grant trust_policy_revision is stale");
    }
    if origin != ExecutionOrigin::LocalInteractive {
        bail!("trusted_session grants apply to local_interactive origin only");
    }
    if !program_trusted_session_eligible {
        bail!("program is not trusted_session_eligible");
    }
    let expected = std::collections::BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
    if risk_classes != &expected {
        bail!("trusted_session reads require exactly {{Read, ProcessExecute}} risk classes");
    }
    Ok(())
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
    if value.starts_with('-') {
        bail!("idempotency_key must not start with '-'");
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
    use std::collections::BTreeSet;

    fn test_digest(fill: char) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
    }

    fn full_link() -> ProgramRunLink {
        ProgramRunLink {
            schema_version: "animation.zen.link/v1".to_owned(),
            intent_id: "intent_31".to_owned(),
            zen_session_id: "session_8".to_owned(),
            workspace_ref: "workspace_qinxin".to_owned(),
            fields: BTreeMap::from([("pipelineId".to_owned(), serde_json::json!("pipe_12"))]),
            last_observation: ProgramOutcome::OutcomeUnknown.as_str().to_owned(),
            next_read: Some("pipeline reconcile".to_owned()),
            unresolved_fields: vec!["operationId".to_owned()],
            last_recovery_run_id: Some("run_43".to_owned()),
        }
    }

    #[test]
    fn intent_id_and_idempotency_key_validation_and_argv_digest() {
        assert!(validate_intent_id("intent_31:shot-3.v1").is_ok());
        assert!(validate_intent_id("").is_err());
        assert!(validate_intent_id("bad space").is_err());
        assert!(validate_intent_id(&"a".repeat(129)).is_err());

        assert!(validate_idempotency_key("idem-key-001").is_ok());
        assert!(validate_idempotency_key("   ").is_err());
        assert!(validate_idempotency_key("bad\nline").is_err());
        // A leading `-` would be parsed as a flag by the child CLI, so keys that
        // look like flags (e.g. a leaked `--token=...`) must never be forwarded.
        assert!(validate_idempotency_key("-k").is_err());
        assert!(validate_idempotency_key("--token=leak").is_err());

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
        assert_eq!(
            RuntimeEventKind::ProgramRunProgress.as_str(),
            "program.run.progress"
        );
        assert_eq!(
            RuntimeEventKind::ProgramRunUnknown.as_str(),
            "program.run.unknown"
        );
        assert_eq!(
            RuntimeEventKind::ProgramReconcileRequired.as_str(),
            "program.reconcile.required"
        );
        assert_eq!(
            RuntimeEventKind::ProgramRunRecovered.as_str(),
            "program.run.recovered"
        );
    }

    #[test]
    fn program_run_link_serializes_exact_camel_case_keys_and_omits_recovery_until_backfill() {
        const CAMEL_KEYS: [&str; 9] = [
            "schemaVersion",
            "intentId",
            "zenSessionId",
            "workspaceRef",
            "fields",
            "lastObservation",
            "nextRead",
            "unresolvedFields",
            "lastRecoveryRunId",
        ];
        const SNAKE_KEYS: [&str; 8] = [
            "schema_version",
            "intent_id",
            "zen_session_id",
            "workspace_ref",
            "last_observation",
            "next_read",
            "unresolved_fields",
            "last_recovery_run_id",
        ];

        // Fully populated link (post-recovery): every camelCase key is present...
        let populated = serde_json::to_value(full_link()).unwrap();
        let object = populated.as_object().unwrap();
        for key in CAMEL_KEYS {
            assert!(object.contains_key(key), "missing camelCase key `{key}`");
        }
        assert_eq!(
            populated["lastRecoveryRunId"],
            serde_json::json!("run_43"),
            "lastRecoveryRunId must carry the recovery run id"
        );
        // ...and no snake_case duplicate leaks into the wire shape.
        for key in SNAKE_KEYS {
            assert!(
                !object.contains_key(key),
                "snake_case key `{key}` must not be serialized"
            );
        }

        // Pre-recovery link: the key is absent (spec §4.1 "absent before recovery").
        let mut fresh = full_link();
        fresh.last_recovery_run_id = None;
        let fresh_value = serde_json::to_value(&fresh).unwrap();
        assert!(
            !fresh_value.as_object().unwrap().contains_key("lastRecoveryRunId"),
            "lastRecoveryRunId must be absent before recovery backfill"
        );
        let decoded: ProgramRunLink = serde_json::from_value(fresh_value).unwrap();
        assert_eq!(decoded, fresh);
    }

    #[test]
    fn running_state_artifact_ref_and_trusted_session_eligibility_enforce_boundaries() {
        use crate::{ExecutionOrigin, RiskClass};
        use time::OffsetDateTime;

        assert_eq!(ProgramRunState::Running.as_str(), "RUNNING");
        assert_eq!(
            ProgramRunState::parse_canonical("RUNNING").unwrap(),
            ProgramRunState::Running
        );
        assert_eq!(
            RuntimeEventKind::ApprovalTrustAutoApproved.as_str(),
            "approval.trust.auto_approved"
        );

        let artifacts = ProgramOutputArtifacts {
            artifact_id: "run_01".to_owned(),
            stdout_path: "program-outputs/run_01.stdout".to_owned(),
            stderr_path: "program-outputs/run_01.stderr".to_owned(),
            stdout_bytes: 512_000,
            stderr_bytes: 128,
            redacted_secret_count: 1,
            artifact_truncated: false,
        };
        let encoded = serde_json::to_string(&artifacts).unwrap();
        let decoded: ProgramOutputArtifacts = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, artifacts);

        let grant = TrustedSessionProgramGrant {
            trust_id: "trust_01".to_owned(),
            workspace_id: "ws-1".to_owned(),
            session_id: "sess-1".to_owned(),
            runtime_epoch: "epoch-1".to_owned(),
            trust_policy_revision: "rev-1".to_owned(),
            trusted_workspace: true,
            local_operator_confirmed: true,
            revoked: false,
            expires_at: OffsetDateTime::now_utc() + time::Duration::minutes(15),
        };
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-1",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_ok());

        // Write / ACP / non-eligible / revoked / expired / epoch mismatch MUST fail closed.
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([RiskClass::ProcessExecute, RiskClass::WorkspaceWrite]),
            "epoch-1",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        // A read widened with any additional risk class is not a trusted read.
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([
                RiskClass::Read,
                RiskClass::ProcessExecute,
                RiskClass::Network,
            ]),
            "epoch-1",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::Acp,
            true,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-1",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            false,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-1",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        // Revoked, expired (including the exact expiry instant), stale epoch or
        // policy revision, untrusted workspace, and unconfirmed operator all fail
        // closed: the gate is the only thing standing between a read and no prompt.
        let mut revoked = grant.clone();
        revoked.revoked = true;
        assert!(validate_fixed_program_trusted_session_eligibility(
            &revoked,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-1",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        let expires_at = grant.expires_at;
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-1",
            "rev-1",
            expires_at,
        )
        .is_err());
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-2",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-1",
            "rev-2",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        let mut untrusted = grant.clone();
        untrusted.trusted_workspace = false;
        assert!(validate_fixed_program_trusted_session_eligibility(
            &untrusted,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-1",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        let mut unconfirmed = grant.clone();
        unconfirmed.local_operator_confirmed = false;
        assert!(validate_fixed_program_trusted_session_eligibility(
            &unconfirmed,
            ExecutionOrigin::LocalInteractive,
            true,
            &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "epoch-1",
            "rev-1",
            OffsetDateTime::now_utc(),
        )
        .is_err());
        // A grant is only usable for the exact workspace/session pair it was
        // issued to.
        assert!(grant.covers_target("ws-1", "sess-1"));
        assert!(!grant.covers_target("ws-2", "sess-1"));
        assert!(!grant.covers_target("ws-1", "sess-2"));
    }

    #[test]
    fn trusted_session_grant_expiry_is_exclusive_at_the_exact_instant() {
        use crate::{ExecutionOrigin, RiskClass};
        use time::{Duration, OffsetDateTime};

        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("fixed instant");
        let grant = TrustedSessionProgramGrant {
            trust_id: "trust_boundary".to_owned(),
            workspace_id: "ws-1".to_owned(),
            session_id: "sess-1".to_owned(),
            runtime_epoch: "epoch-1".to_owned(),
            trust_policy_revision: "rev-1".to_owned(),
            trusted_workspace: true,
            local_operator_confirmed: true,
            revoked: false,
            expires_at: now,
        };
        let risks = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
        // The instant before expiry is valid; expiry is exclusive, including the
        // exact `now == expires_at` boundary.
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &risks,
            "epoch-1",
            "rev-1",
            now - Duration::nanoseconds(1),
        )
        .is_ok());
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &risks,
            "epoch-1",
            "rev-1",
            now,
        )
        .is_err());
        assert!(validate_fixed_program_trusted_session_eligibility(
            &grant,
            ExecutionOrigin::LocalInteractive,
            true,
            &risks,
            "epoch-1",
            "rev-1",
            now + Duration::seconds(1),
        )
        .is_err());
    }

    #[test]
    fn trusted_session_approval_binding_roundtrips_via_persistence_json() {
        let binding = crate::TrustedSessionApprovalBinding {
            trust_id: "trust_01".to_owned(),
            trust_policy_revision: "rev-1".to_owned(),
            runtime_epoch: "epoch-1".to_owned(),
            program_registry_digest: test_digest('a'),
            executable_sha256: test_digest('b'),
            run_approval_digest: test_digest('c'),
        };
        assert!(binding.validate().is_ok());
        let encoded = binding.to_persistence_json().unwrap();
        let decoded =
            crate::TrustedSessionApprovalBinding::from_persistence_json(&encoded).unwrap();
        assert_eq!(decoded, binding);
        assert!(
            crate::TrustedSessionApprovalBinding::from_persistence_json("{}").is_err(),
            "a partial trust binding must never deserialize"
        );
    }

    #[test]
    fn program_run_record_serde_covers_all_twenty_one_program_runs_v1_columns() {
        let record = ProgramRunRecord {
            run_id: "run_42".to_owned(),
            workspace_id: "workspace_qinxin".to_owned(),
            session_id: "session_8".to_owned(),
            task_id: "task_7".to_owned(),
            program_id: "anim".to_owned(),
            registry_digest: test_digest('a'),
            subcommand: "shot generate".to_owned(),
            classification: ProgramSubcommandClass::Write,
            argv_json: "[\"--json\",\"shot\",\"generate\"]".to_owned(),
            argv_digest: test_digest('b'),
            intent_id: "intent_31".to_owned(),
            recovery_of: Some("run_41".to_owned()),
            state: ProgramRunState::Finished,
            outcome: Some(ProgramOutcome::OutcomeUnknown),
            exit_code: Some(7),
            elapsed_ms: Some(1_234),
            link_json: Some("{\"schemaVersion\":\"animation.zen.link/v1\"}".to_owned()),
            handle_id: Some("handle_01".to_owned()),
            artifact_refs_json: Some("{\"artifact_id\":\"run_42\"}".to_owned()),
            started_at: "2026-12-14T00:00:00Z".to_owned(),
            finished_at: Some("2026-12-14T00:00:01Z".to_owned()),
        };

        let value = serde_json::to_value(&record).unwrap();
        let expected: BTreeSet<&str> = [
            "run_id",
            "workspace_id",
            "session_id",
            "task_id",
            "program_id",
            "registry_digest",
            "subcommand",
            "classification",
            "argv_json",
            "argv_digest",
            "intent_id",
            "recovery_of",
            "state",
            "outcome",
            "exit_code",
            "elapsed_ms",
            "link_json",
            "handle_id",
            "artifact_refs_json",
            "started_at",
            "finished_at",
        ]
        .into_iter()
        .collect();
        let actual: BTreeSet<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            actual, expected,
            "ProgramRunRecord serde keys must equal the program_runs_v1 DDL columns"
        );
        assert_eq!(expected.len(), 21);

        let decoded: ProgramRunRecord = serde_json::from_value(value).unwrap();
        assert_eq!(decoded, record);
    }
}
