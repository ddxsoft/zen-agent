//! Declarative domain vocabulary for fixed managed local programs.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::{ExecutionOrigin, SecurityDigest};

/// Safety classification declared for a fixed program's subcommand prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramSubcommandClass {
    Read,
    Write,
}

impl ProgramSubcommandClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

/// Push wakeup mode for a managed background handle that reached a terminal
/// state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramAsyncWakeupMode {
    #[default]
    NotifyOnly,
    AutoResume,
}

impl ProgramAsyncWakeupMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotifyOnly => "notify_only",
            Self::AutoResume => "auto_resume",
        }
    }
}

/// Resource granularity for managed-program write serialization.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramWriteLockScope {
    #[default]
    Program,
    ArgKey,
}

impl ProgramWriteLockScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Program => "program",
            Self::ArgKey => "arg_key",
        }
    }
}

/// Default per-session cap on automatically resumed turns.
pub const DEFAULT_MAX_AUTO_RESUME_PER_SESSION: u32 = 4;
/// Hard ceiling for `max_auto_resume_per_session`.
pub const MAX_AUTO_RESUME_PER_SESSION: u32 = 16;
/// Default concurrent write ceiling (program scope).
pub const DEFAULT_MAX_CONCURRENT_WRITES: u32 = 1;
/// Hard ceiling for `max_concurrent_writes`.
pub const MAX_CONCURRENT_WRITES: u32 = 4;

const fn default_max_auto_resume_per_session() -> u32 {
    DEFAULT_MAX_AUTO_RESUME_PER_SESSION
}

const fn default_max_concurrent_writes() -> u32 {
    DEFAULT_MAX_CONCURRENT_WRITES
}

/// Declarative mapping from Zen runtime trace identifiers to child env vars.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramTraceEnvSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_of: Option<String>,
}

fn default_pending_link_dir() -> String {
    DEFAULT_PENDING_LINK_DIR.to_owned()
}

fn default_active_link_dir() -> String {
    DEFAULT_ACTIVE_LINK_DIR.to_owned()
}

fn default_action_id_domain() -> String {
    DEFAULT_ACTION_ID_DOMAIN.to_owned()
}

/// Default directory for pending pre-confirm action links.
pub const DEFAULT_PENDING_LINK_DIR: &str = "pending-action-links";
/// Default directory for activated pre-confirm action links.
pub const DEFAULT_ACTIVE_LINK_DIR: &str = "action-links";
/// Default action-id hash domain for the generic pre-confirm link engine.
pub const DEFAULT_ACTION_ID_DOMAIN: &str = "zen-agent/pre-confirm-action/v1";

/// Declarative pre-confirmation action-link engine contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreConfirmLinkSpec {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_selector_env: Option<String>,
    #[serde(default = "default_pending_link_dir")]
    pub pending_dir: String,
    #[serde(default = "default_active_link_dir")]
    pub active_dir: String,
    #[serde(default = "default_action_id_domain")]
    pub action_id_domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_file: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub string_env_fields: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub u64_env_fields: BTreeMap<String, String>,
}

impl Default for PreConfirmLinkSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            schema_version: None,
            run_selector_env: None,
            pending_dir: default_pending_link_dir(),
            active_dir: default_active_link_dir(),
            action_id_domain: default_action_id_domain(),
            context_file: None,
            string_env_fields: BTreeMap::new(),
            u64_env_fields: BTreeMap::new(),
        }
    }
}

/// Canonical normalized execution outcome across fixed managed programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramOutcome {
    Succeeded,
    Invalid,
    AuthDenied,
    NotFound,
    Conflict,
    Blocked,
    ServiceUnavailable,
    OutcomeUnknown,
    LocalTimeout,
    ApprovalRequired,
    Interrupted,
    Failed,
}

impl ProgramOutcome {
    pub fn parse_canonical(value: &str) -> Result<Self> {
        match value {
            "succeeded" => Ok(Self::Succeeded),
            "invalid" => Ok(Self::Invalid),
            "auth_denied" => Ok(Self::AuthDenied),
            "not_found" => Ok(Self::NotFound),
            "conflict" => Ok(Self::Conflict),
            "blocked" => Ok(Self::Blocked),
            "service_unavailable" => Ok(Self::ServiceUnavailable),
            "outcome_unknown" => Ok(Self::OutcomeUnknown),
            "local_timeout" => Ok(Self::LocalTimeout),
            "approval_required" => Ok(Self::ApprovalRequired),
            "interrupted" => Ok(Self::Interrupted),
            "failed" => Ok(Self::Failed),
            _ => bail!("unknown ProgramOutcome value"),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Invalid => "invalid",
            Self::AuthDenied => "auth_denied",
            Self::NotFound => "not_found",
            Self::Conflict => "conflict",
            Self::Blocked => "blocked",
            Self::ServiceUnavailable => "service_unavailable",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::LocalTimeout => "local_timeout",
            Self::ApprovalRequired => "approval_required",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
        }
    }
}

/// Output parsing mode declared by a fixed program's result contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramEnvelopeMode {
    #[default]
    Raw,
    JsonEnvelope,
}

/// JSON Pointer and schema-version expectations for a fixed program's stdout payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramContractSpec {
    #[serde(default)]
    pub envelope_mode: ProgramEnvelopeMode,
    #[serde(default)]
    pub schema_version_pointer: Option<String>,
    #[serde(default)]
    pub expected_schema_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_schema_version: Option<String>,
    #[serde(default)]
    pub status_pointer: Option<String>,
    #[serde(default)]
    pub data_pointer: Option<String>,
    #[serde(default)]
    pub blocker_pointer: Option<String>,
    #[serde(default)]
    pub error_pointer: Option<String>,
    #[serde(default)]
    pub next_actions_pointer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unresolved_count_pointer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_code_pointer: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_blocker_codes: Vec<String>,
}

/// Validated registration of one managed fixed program from declarative configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRegistration {
    pub id: String,
    pub display_name: String,
    pub executable: String,
    pub executable_sha256: SecurityDigest,
    pub cwd_relative: String,
    pub allowed_origins: Vec<ExecutionOrigin>,
    #[serde(default)]
    pub config_dir: Option<String>,
    pub timeout_secs: u64,
    pub max_output_bytes: u64,
    pub max_stdin_bytes: u64,
    pub max_file_size_bytes: u64,
    #[serde(default)]
    pub prepend_args: Vec<String>,
    #[serde(default)]
    pub denied_flags: Vec<String>,
    #[serde(default)]
    pub pass_env_allowlist: Vec<String>,
    #[serde(default)]
    pub network: Vec<String>,
    #[serde(default = "default_read_session_grant_allowed")]
    pub read_session_grant_allowed: bool,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub secret_env: BTreeMap<String, String>,
    pub subcommands: BTreeMap<String, ProgramSubcommandClass>,
    #[serde(default)]
    pub contract: ProgramContractSpec,
    #[serde(default)]
    pub exit_codes: BTreeMap<i32, ProgramOutcome>,
    #[serde(default)]
    pub reconcile_subcommand: Option<String>,
    #[serde(default)]
    pub recovery_subcommands: Vec<String>,
    #[serde(default)]
    pub supports_idempotency_key: bool,
    #[serde(default)]
    pub link_schema_version: Option<String>,
    #[serde(default)]
    pub link_fields: BTreeMap<String, String>,
    /// v0.30.2: permits `wait_secs` promotion to a managed background handle.
    #[serde(default)]
    pub async_allowed: bool,
    /// v0.30.2: default `wait_secs` used when the caller omits one.
    #[serde(default)]
    pub default_wait_secs: Option<u64>,
    /// v0.30.2: permits redacted large-output offload + `output_read`.
    #[serde(default)]
    pub offload_large_output: bool,
    /// v0.30.2: inline output budget before offload kicks in (default 32 KiB).
    #[serde(default = "default_output_inline_budget_bytes")]
    pub output_inline_budget_bytes: u64,
    /// v0.30.2: artifact size ceiling per stream (default 16 MiB).
    #[serde(default = "default_program_output_offload_max_bytes")]
    pub program_output_offload_max_bytes: u64,
    /// v0.30.2: opt-in for the `v0.28.0` `trusted_session` G2 read gate.
    #[serde(default)]
    pub trusted_session_eligible: bool,
    /// v0.30.4: push wakeup mode for finished background handles.
    #[serde(default)]
    pub async_wakeup: ProgramAsyncWakeupMode,
    /// v0.30.4: per-session cap on automatically resumed wakeup turns.
    #[serde(default = "default_max_auto_resume_per_session")]
    pub max_auto_resume_per_session: u32,
    /// v0.30.4: write lock granularity.
    #[serde(default)]
    pub write_lock_scope: ProgramWriteLockScope,
    /// v0.30.4: model argv flags carrying the resource key under `arg_key` scope.
    #[serde(default)]
    pub write_lock_arg_flags: Vec<String>,
    /// v0.30.4: concurrent write ceiling under `arg_key` scope.
    #[serde(default = "default_max_concurrent_writes")]
    pub max_concurrent_writes: u32,
    /// v0.30.4: declarative trace env injection.
    #[serde(default)]
    pub trace_env: ProgramTraceEnvSpec,
    /// v0.30.4: effective declarative pre-confirm action-link spec (including
    /// the legacy preset expansion performed by the config loader).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_confirm_link: Option<PreConfirmLinkSpec>,
}

impl ProgramRegistration {
    /// Returns the effective enabled pre-confirm link spec, if any.
    pub fn effective_pre_confirm_link(&self) -> Option<&PreConfirmLinkSpec> {
        self.pre_confirm_link.as_ref().filter(|spec| spec.enabled)
    }
}

/// Default inline output budget before redacted offload (32 KiB).
pub const DEFAULT_PROGRAM_OUTPUT_INLINE_BUDGET_BYTES: u64 = 32 * 1024;
/// Default per-stream artifact ceiling for redacted offload (16 MiB).
pub const DEFAULT_PROGRAM_OUTPUT_OFFLOAD_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Capture ceiling for generic `native.shell.run` redacted offload (4 MiB).
pub const SHELL_OFFLOAD_OUTPUT_MAX_BYTES: u64 = 4 * 1024 * 1024;

const fn default_output_inline_budget_bytes() -> u64 {
    DEFAULT_PROGRAM_OUTPUT_INLINE_BUDGET_BYTES
}

const fn default_program_output_offload_max_bytes() -> u64 {
    DEFAULT_PROGRAM_OUTPUT_OFFLOAD_MAX_BYTES
}

const fn default_read_session_grant_allowed() -> bool {
    true
}

/// Non-fatal diagnostic or validation failure recorded while loading `programs.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRegistryDiagnostic {
    pub program_id: Option<String>,
    pub reason_code: String,
    pub message: String,
}

/// Snapshot of registered managed programs and any load-time diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRegistrySnapshot {
    pub registry_digest: SecurityDigest,
    pub programs: BTreeMap<String, ProgramRegistration>,
    pub diagnostics: Vec<ProgramRegistryDiagnostic>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProcessOperationKind;

    #[test]
    fn fixed_program_security_enum_and_outcome_roundtrip() {
        assert_eq!(ProcessOperationKind::FixedProgram.as_str(), "fixed_program");
        assert_eq!(
            ProcessOperationKind::parse_canonical("fixed_program").unwrap(),
            ProcessOperationKind::FixedProgram
        );
        for outcome in [
            ProgramOutcome::Succeeded,
            ProgramOutcome::Invalid,
            ProgramOutcome::AuthDenied,
            ProgramOutcome::NotFound,
            ProgramOutcome::Conflict,
            ProgramOutcome::Blocked,
            ProgramOutcome::ServiceUnavailable,
            ProgramOutcome::OutcomeUnknown,
            ProgramOutcome::LocalTimeout,
            ProgramOutcome::ApprovalRequired,
            ProgramOutcome::Interrupted,
            ProgramOutcome::Failed,
        ] {
            assert_eq!(
                ProgramOutcome::parse_canonical(outcome.as_str()).unwrap(),
                outcome
            );
        }
        assert!(ProgramOutcome::parse_canonical("ok").is_err());
        assert_eq!(ProgramSubcommandClass::Read.as_str(), "read");
        assert_eq!(ProgramSubcommandClass::Write.as_str(), "write");
        let serialized = serde_json::to_string(&ProgramSubcommandClass::Read).unwrap();
        assert_eq!(serialized, "\"read\"");
        let deserialized: ProgramSubcommandClass = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized, ProgramSubcommandClass::Read);
    }

    fn full_registration(digest: &SecurityDigest) -> ProgramRegistration {
        ProgramRegistration {
            id: "anim".to_owned(),
            display_name: "Animation CLI".to_owned(),
            executable: "C:/tools/anim.exe".to_owned(),
            executable_sha256: digest.clone(),
            cwd_relative: ".".to_owned(),
            allowed_origins: vec![ExecutionOrigin::LocalInteractive, ExecutionOrigin::Acp],
            config_dir: Some("C:/Users/demo/.animation-agent".to_owned()),
            timeout_secs: 60,
            max_output_bytes: 256 * 1024,
            max_stdin_bytes: 0,
            max_file_size_bytes: 512 * 1024 * 1024,
            prepend_args: vec!["--output".to_owned(), "json".to_owned()],
            denied_flags: vec!["--yes".to_owned()],
            pass_env_allowlist: vec!["HOME".to_owned()],
            network: vec![],
            read_session_grant_allowed: true,
            env: BTreeMap::from([("ANIMATION_CLI_MODE".to_owned(), "agent".to_owned())]),
            secret_env: BTreeMap::from([(
                "ANIMATION_CLI_TOKEN".to_owned(),
                "animation.token".to_owned(),
            )]),
            subcommands: BTreeMap::from([
                ("doctor".to_owned(), ProgramSubcommandClass::Read),
                ("pipeline run".to_owned(), ProgramSubcommandClass::Write),
            ]),
            contract: ProgramContractSpec {
                envelope_mode: ProgramEnvelopeMode::JsonEnvelope,
                schema_version_pointer: Some("/schemaVersion".to_owned()),
                expected_schema_prefix: Some("1.".to_owned()),
                expected_schema_version: None,
                status_pointer: Some("/status".to_owned()),
                data_pointer: Some("/data".to_owned()),
                blocker_pointer: Some("/blocker".to_owned()),
                error_pointer: Some("/error".to_owned()),
                next_actions_pointer: Some("/nextActions".to_owned()),
                unresolved_count_pointer: None,
                blocker_code_pointer: None,
                stop_blocker_codes: Vec::new(),
            },
            exit_codes: BTreeMap::from([(0, ProgramOutcome::Succeeded), (7, ProgramOutcome::ServiceUnavailable)]),
            reconcile_subcommand: Some("pipeline reconcile".to_owned()),
            recovery_subcommands: vec![
                "pipeline reconcile".to_owned(),
                "pipeline resume".to_owned(),
            ],
            supports_idempotency_key: false,
            link_schema_version: Some("animation.zen.link/v1".to_owned()),
            link_fields: BTreeMap::from([(
                "pipelineId".to_owned(),
                "/data/pipelineId".to_owned(),
            )]),
            async_allowed: true,
            default_wait_secs: Some(30),
            offload_large_output: true,
            output_inline_budget_bytes: DEFAULT_PROGRAM_OUTPUT_INLINE_BUDGET_BYTES,
            program_output_offload_max_bytes: DEFAULT_PROGRAM_OUTPUT_OFFLOAD_MAX_BYTES,
            trusted_session_eligible: true,
            async_wakeup: ProgramAsyncWakeupMode::NotifyOnly,
            max_auto_resume_per_session: DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
            write_lock_scope: ProgramWriteLockScope::Program,
            write_lock_arg_flags: Vec::new(),
            max_concurrent_writes: DEFAULT_MAX_CONCURRENT_WRITES,
            trace_env: ProgramTraceEnvSpec::default(),
            pre_confirm_link: None,
        }
    }

    #[test]
    fn program_registry_snapshot_roundtrips_via_serde() {
        let digest = SecurityDigest::parse(
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        )
        .unwrap();
        let registration = full_registration(&digest);
        let snapshot = ProgramRegistrySnapshot {
            registry_digest: digest,
            programs: BTreeMap::from([("anim".to_owned(), registration)]),
            diagnostics: vec![ProgramRegistryDiagnostic {
                program_id: Some("broken".to_owned()),
                reason_code: "program.invalid_config".to_owned(),
                message: "missing sha256".to_owned(),
            }],
        };

        let json = serde_json::to_string(&snapshot).unwrap();
        let decoded: ProgramRegistrySnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, snapshot);
    }

    #[test]
    fn program_registration_deserializes_legacy_json_without_v0301_fields() {
        let digest = SecurityDigest::parse(
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        )
        .unwrap();
        let full = full_registration(&digest);
        let mut legacy = serde_json::to_value(&full).unwrap();
        let object = legacy.as_object_mut().unwrap();
        for key in [
            "reconcile_subcommand",
            "recovery_subcommands",
            "supports_idempotency_key",
            "link_schema_version",
            "link_fields",
        ] {
            assert!(
                object.remove(key).is_some(),
                "fixture must serialize `{key}` before removal"
            );
        }

        let decoded: ProgramRegistration = serde_json::from_value(legacy)
            .expect("v0.30.0 ProgramRegistration JSON without the five new keys must load");
        assert_eq!(decoded.reconcile_subcommand, None);
        assert!(decoded.recovery_subcommands.is_empty());
        assert!(!decoded.supports_idempotency_key);
        assert_eq!(decoded.link_schema_version, None);
        assert!(decoded.link_fields.is_empty());
        // Everything else round-trips unchanged.
        let mut expected = full;
        expected.reconcile_subcommand = None;
        expected.recovery_subcommands.clear();
        expected.supports_idempotency_key = false;
        expected.link_schema_version = None;
        expected.link_fields.clear();
        assert_eq!(decoded, expected);
    }
}
