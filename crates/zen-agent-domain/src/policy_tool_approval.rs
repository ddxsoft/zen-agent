//! Persisted replay input, structured continuation, and consume command for
//! policy-tool and scoped-process approvals.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{
    domain_digest, ApprovalScope, ApproverRoute, BackendKind, ExecutionOrigin, ProjectId,
    RepositoryPublishCandidate, RiskClass, ScopedApprovalRequestId, ScopedApprovalRequestRecord,
    SecurityDigest, SessionId, TaskId, UserId,
};

/// Reason code that marks a scoped request as a single-use policy-tool approval.
pub const POLICY_TOOL_ONCE_REASON_CODE: &str = "policy_tool_once";
pub const POLICY_TOOL_SESSION_REASON_CODE: &str = "policy_tool_session_program";
pub const MAX_POLICY_TOOL_INPUT_BYTES: usize = 1024 * 1024;
pub const MAX_POLICY_TOOL_BINDING_BYTES: usize = 64 * 1024;
pub const MAX_POLICY_TOOL_ESTIMATED_UNITS: u32 = 100_000;
pub const MAX_SCOPED_CONTINUATION_BYTES: usize = 2 * 1024 * 1024;

/// Reserved legacy envelope keys that untrusted callers must never supply in
/// raw tool input. Server-sealed continuation metadata lives exclusively in
/// typed `SealedToolBinding` and `StructuredApprovalContinuation`.
pub const RESERVED_APPROVAL_INPUT_KEYS: &[&str] = &[
    "__zen_session_binding",
    "__zen_workspace_binding",
    "__zen_repository_binding",
    "__zen_continuation",
    "mcp_preview",
];

/// Rejects any JSON object (at root or nested) carrying a reserved legacy
/// approval binding key so untrusted input cannot spoof sealed server state.
pub fn reject_reserved_approval_input_keys(input_json: &str) -> Result<()> {
    let value: serde_json::Value = serde_json::from_str(input_json)?;
    if contains_reserved_key(&value) {
        bail!("approval.session_reserved_input");
    }
    Ok(())
}

fn contains_reserved_key(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => map.iter().any(|(key, val)| {
            RESERVED_APPROVAL_INPUT_KEYS.contains(&key.as_str()) || contains_reserved_key(val)
        }),
        serde_json::Value::Array(items) => items.iter().any(contains_reserved_key),
        _ => false,
    }
}

/// Computes a deterministic SHA-256 digest over canonicalized JSON (object keys
/// sorted lexicographically at every depth).
pub fn canonical_json_digest(input_json: &str) -> Result<SecurityDigest> {
    let value: serde_json::Value = serde_json::from_str(input_json)?;
    let canonical = canonicalize_json_value(value);
    let bytes = serde_json::to_vec(&canonical)?;
    domain_digest("zen-agent/approval-canonical-input/v1", &bytes)
}

fn canonicalize_json_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> = map
                .into_iter()
                .map(|(k, v)| (k, canonicalize_json_value(v)))
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut sorted = serde_json::Map::with_capacity(entries.len());
            for (k, v) in entries {
                sorted.insert(k, v);
            }
            serde_json::Value::Object(sorted)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(canonicalize_json_value).collect())
        }
        other => other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContinuationFencingState {
    Pending,
    Approved,
    Consumed,
    Executing,
    Ambiguous,
    Canceled,
    Orphaned,
    Stale,
}

/// Typed server-sealed tool-specific continuation binding, replacing legacy
/// magic JSON keys previously embedded in raw `input_json`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SealedToolBinding {
    SessionProgram {
        config_digest: String,
    },
    WorkspaceArtifact {
        owner_id: String,
        session_id: String,
        task_id: String,
        tool: String,
        artifact_id: String,
        sha256: String,
        size: u64,
    },
    RepositoryPublish {
        candidate: Box<RepositoryPublishCandidate>,
    },
}

impl std::fmt::Debug for SealedToolBinding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SessionProgram { .. } => formatter.write_str("SealedToolBinding::SessionProgram([REDACTED])"),
            Self::WorkspaceArtifact { tool, artifact_id, .. } => formatter
                .debug_struct("SealedToolBinding::WorkspaceArtifact")
                .field("tool", tool)
                .field("artifact_id", artifact_id)
                .finish(),
            Self::RepositoryPublish { .. } => {
                formatter.write_str("SealedToolBinding::RepositoryPublish([REDACTED])")
            }
        }
    }
}

/// Server-authoritative structured continuation binding persisted alongside
/// approval requests. Server admission unconditionally overwrites any
/// caller-supplied values from verified session, task, actor, and policy facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructuredApprovalContinuation {
    pub schema_revision: u16,
    pub owner_id: UserId,
    pub tenant_project_id: Option<ProjectId>,
    pub workspace_id: String,
    pub session_id: SessionId,
    pub task_id: TaskId,
    pub turn_id: String,
    pub tool_call_id: String,
    pub origin: ExecutionOrigin,
    pub tool_name: String,
    pub canonical_input_digest: SecurityDigest,
    pub tool_descriptor_digest: SecurityDigest,
    pub execution_plan_digest: SecurityDigest,
    pub risk_classes: BTreeSet<RiskClass>,
    pub sandbox_profile_name: String,
    pub backend: BackendKind,
    pub requested_scope: ApprovalScope,
    pub legal_scopes: BTreeSet<ApprovalScope>,
    pub approver_route: ApproverRoute,
    pub target_project_id: Option<ProjectId>,
    pub policy_revision: String,
    pub expires_at: OffsetDateTime,
    pub expected_breaker_epoch: u64,
    pub fencing_state: ContinuationFencingState,
}

impl StructuredApprovalContinuation {
    fn validate_input_digest(&self, raw_input_json: &str) -> Result<()> {
        let recomputed = canonical_json_digest(raw_input_json)?;
        if self.canonical_input_digest != recomputed {
            match self.tool_name.as_str() {
                "native.web.search" | "native.web.fetch" => bail!("web.approval_changed"),
                _ => bail!("approval.continuation.input_digest_mismatch"),
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema_revision == 1, "approval.continuation.schema_invalid");
        ensure!(
            !self.workspace_id.is_empty()
                && self.workspace_id.len() <= 256
                && self.workspace_id.trim() == self.workspace_id
                && !self.workspace_id.chars().any(char::is_control),
            "approval.continuation.workspace_invalid"
        );
        ensure!(
            !self.turn_id.is_empty()
                && self.turn_id.len() <= 1024
                && !self.turn_id.chars().any(char::is_control),
            "approval.continuation.turn_invalid"
        );
        ensure!(
            !self.tool_call_id.is_empty()
                && self.tool_call_id.len() <= 1024
                && !self.tool_call_id.chars().any(char::is_control),
            "approval.continuation.tool_call_invalid"
        );
        ensure!(
            !self.tool_name.is_empty()
                && self.tool_name.len() <= 128
                && !self.tool_name.chars().any(char::is_control),
            "approval.continuation.tool_name_invalid"
        );
        ensure!(
            !self.sandbox_profile_name.is_empty()
                && self.sandbox_profile_name.len() <= 128
                && !self.sandbox_profile_name.chars().any(char::is_control),
            "approval.continuation.sandbox_profile_invalid"
        );
        ensure!(
            !self.policy_revision.is_empty()
                && self.policy_revision.len() <= 1024
                && !self.policy_revision.chars().any(char::is_control),
            "approval.continuation.policy_revision_invalid"
        );
        ensure!(
            !self.risk_classes.is_empty() && !self.legal_scopes.is_empty(),
            "approval.continuation.semantics_empty"
        );
        ensure!(
            !self.risk_classes.contains(&RiskClass::CredentialAccess),
            "approval.credential_access_denied"
        );
        ensure!(
            !self.risk_classes.contains(&RiskClass::HostElevation),
            "sandbox.host_elevation.unavailable_v0200"
        );
        ensure!(
            self.legal_scopes.contains(&self.requested_scope),
            "approval.continuation.scope_illegal"
        );
        if self.approver_route == ApproverRoute::ProjectMaintainer {
            ensure!(
                self.target_project_id.is_some()
                    && self.requested_scope == ApprovalScope::Once
                    && self.legal_scopes == BTreeSet::from([ApprovalScope::Once]),
                "approval.route_binding_invalid"
            );
        } else {
            ensure!(
                self.target_project_id.is_none(),
                "approval.route_binding_invalid"
            );
        }
        Ok(())
    }

    pub fn validate_against_request(
        &self,
        record: &ScopedApprovalRequestRecord,
        raw_input_json: &str,
    ) -> Result<()> {
        self.validate()?;
        self.validate_input_digest(raw_input_json)?;
        ensure!(
            self.session_id == record.session_id
                && self.task_id == record.task_id
                && self.turn_id == record.turn_id
                && self.tool_call_id == record.tool_call_id
                && self.origin == record.origin
                && self.tool_name == record.tool_name
                && self.tool_descriptor_digest == record.tool_descriptor_digest
                && self.execution_plan_digest == record.execution_plan_digest
                && self.risk_classes == record.risk_classes
                && self.backend == record.backend
                && self.requested_scope == record.requested_scope
                && self.legal_scopes == record.legal_scopes
                && self.approver_route == record.approver_route
                && self.target_project_id == record.target_project_id
                && self.policy_revision == record.policy_revision,
            "approval.continuation.request_binding_mismatch"
        );
        Ok(())
    }
}

/// Ephemeral staging rebuild metadata persisted for crash recovery of
/// `opaque_shell` continuations. On restart, recovery either re-verifies the
/// existing staging directory or rebuilds it from `authorization_root` and
/// verifies that `expected_tree_digest` and `expected_executable_digest` still
/// match byte-for-byte; any drift fails closed and cancels the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EphemeralStagingSpec {
    pub staging_dir_path: PathBuf,
    pub authorization_root: PathBuf,
    pub workspace_files: Option<String>,
    pub expected_tree_digest: SecurityDigest,
    pub expected_executable_digest: SecurityDigest,
}

impl EphemeralStagingSpec {
    pub fn validate(&self) -> Result<()> {
        validate_absolute_path("staging dir", &self.staging_dir_path)?;
        validate_absolute_path("authorization root", &self.authorization_root)?;
        Ok(())
    }
}

/// Durable server-private continuation for scoped process approvals (replacing
/// the legacy in-memory `ScopedApprovalHandoff.pending` map). Deliberately has
/// no `Debug` implementation exposing raw inputs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedScopedContinuation {
    pub schema_revision: u16,
    pub continuation: StructuredApprovalContinuation,
    pub execution_plan_json: String,
    pub exec_request_json: String,
    pub input_json: String,
    pub completion_mode: String,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub reusable_coverage_json: Option<String>,
    pub ephemeral_staging: Option<EphemeralStagingSpec>,
    pub ingress_origin: ExecutionOrigin,
    pub ingress_allows_reusable: bool,
}

impl std::fmt::Debug for PersistedScopedContinuation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PersistedScopedContinuation")
            .field("schema_revision", &self.schema_revision)
            .field("continuation", &self.continuation)
            .field("completion_mode", &self.completion_mode)
            .field("sandbox_profile_name", &self.sandbox_profile_name)
            .field("estimated_tool_units", &self.estimated_tool_units)
            .field("has_reusable_coverage", &self.reusable_coverage_json.is_some())
            .field("has_ephemeral_staging", &self.ephemeral_staging.is_some())
            .finish()
    }
}

impl PersistedScopedContinuation {
    pub fn to_persistence_json(&self) -> Result<String> {
        self.validate()?;
        let json = serde_json::to_string(self)?;
        ensure!(
            json.len() <= MAX_SCOPED_CONTINUATION_BYTES,
            "approval.continuation.too_large"
        );
        Ok(json)
    }

    pub fn from_persistence_json(json: &str) -> Result<Self> {
        ensure!(
            json.len() <= MAX_SCOPED_CONTINUATION_BYTES,
            "approval.continuation.too_large"
        );
        let parsed: Self = serde_json::from_str(json)?;
        parsed.validate()?;
        Ok(parsed)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema_revision == 1, "approval.continuation.schema_invalid");
        self.continuation.validate()?;
        ensure!(
            self.input_json.len() <= MAX_POLICY_TOOL_INPUT_BYTES
                && serde_json::from_str::<serde_json::Value>(&self.input_json).is_ok(),
            "approval.continuation.input_invalid"
        );
        self.continuation.validate_input_digest(&self.input_json)?;
        ensure!(
            self.estimated_tool_units <= MAX_POLICY_TOOL_ESTIMATED_UNITS,
            "approval.continuation.estimated_units_invalid"
        );
        ensure!(
            !self.completion_mode.is_empty()
                && self.completion_mode.len() <= 64
                && !self.completion_mode.chars().any(char::is_control),
            "approval.continuation.completion_mode_invalid"
        );
        ensure!(
            self.sandbox_profile_name == self.continuation.sandbox_profile_name,
            "approval.continuation.sandbox_profile_mismatch"
        );
        ensure!(
            self.ingress_origin == self.continuation.origin,
            "approval.continuation.origin_mismatch"
        );
        if let Some(staging) = &self.ephemeral_staging {
            staging.validate()?;
        }
        Ok(())
    }
}

/// Server-sealed input needed to rebuild one non-process tool execution after a
/// restart: the exact raw input plus server-derived policy facts, typed sealed
/// bindings, and structured continuation. The ToolCall record may cross-check
/// these values but is never an authorization input source. This type
/// intentionally has no `Debug` implementation so the raw input cannot reach
/// projections, logs, or audit plaintext.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyToolReplayInput {
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub completion_mode: String,
    pub input_json: String,
    pub provider_tool_call_id: Option<String>,
    pub web_binding_json: Option<String>,
    pub mcp_binding_json: Option<String>,
    pub mcp_approval_binding_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_grant_binding_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_mutation_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_network_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_risk_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_grant_expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_decision: Option<crate::PolicyDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_binding: Option<SealedToolBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<StructuredApprovalContinuation>,
}

impl PolicyToolReplayInput {
    /// Unconditionally constructs and overwrites server-authoritative
    /// continuation and typed sealed bindings from trusted server facts. Any
    /// pre-populated untrusted binding is overwritten; any magic key smuggled
    /// in raw `input_json` is rejected fail-closed.
    #[allow(clippy::too_many_arguments)]
    pub fn seal_server_continuation(
        &mut self,
        owner_id: UserId,
        tenant_project_id: Option<ProjectId>,
        session_id: SessionId,
        task_id: TaskId,
        turn_id: &str,
        tool_call_id: &str,
        origin: ExecutionOrigin,
        tool_name: &str,
        tool_descriptor_digest: SecurityDigest,
        execution_plan_digest: SecurityDigest,
        risk_classes: BTreeSet<RiskClass>,
        backend: BackendKind,
        requested_scope: ApprovalScope,
        legal_scopes: BTreeSet<ApprovalScope>,
        approver_route: ApproverRoute,
        target_project_id: Option<ProjectId>,
        policy_revision: &str,
        expires_at: OffsetDateTime,
        expected_breaker_epoch: u64,
        sealed_binding: Option<SealedToolBinding>,
    ) -> Result<()> {
        reject_reserved_approval_input_keys(&self.input_json)?;
        let canonical_input_digest = canonical_json_digest(&self.input_json)?;
        let continuation = StructuredApprovalContinuation {
            schema_revision: 1,
            owner_id,
            tenant_project_id,
            workspace_id: self.workspace_id.clone(),
            session_id,
            task_id,
            turn_id: turn_id.to_owned(),
            tool_call_id: tool_call_id.to_owned(),
            origin,
            tool_name: tool_name.to_owned(),
            canonical_input_digest,
            tool_descriptor_digest,
            execution_plan_digest,
            risk_classes,
            sandbox_profile_name: self.sandbox_profile_name.clone(),
            backend,
            requested_scope,
            legal_scopes,
            approver_route,
            target_project_id,
            policy_revision: policy_revision.to_owned(),
            expires_at,
            expected_breaker_epoch,
            fencing_state: ContinuationFencingState::Pending,
        };
        continuation.validate()?;
        self.sealed_binding = sealed_binding;
        self.continuation = Some(continuation);
        self.validate()?;
        Ok(())
    }

    /// Derive the route only from server-sealed typed binding and policy facts.
    pub fn approval_route(
        &self,
        tool_name: &str,
    ) -> Result<(crate::ApproverRoute, Option<crate::ProjectId>)> {
        let Some(decision) = &self.policy_decision else {
            return Ok((crate::ApproverRoute::SelfApproval, None));
        };
        if decision.approval_mode != Some(crate::ToolApprovalMode::ApproveMaintainer) {
            return Ok((crate::ApproverRoute::SelfApproval, None));
        }
        ensure!(
            decision.tool_name == tool_name
                && decision.risk_class == Some(crate::ToolRiskClass::SensitiveShared),
            "approval.route_policy_invalid"
        );
        let input: serde_json::Value = serde_json::from_str(&self.input_json)?;
        let project = match (tool_name, &self.sealed_binding) {
            (
                "workspace.publish_document",
                Some(SealedToolBinding::WorkspaceArtifact {
                    tool, artifact_id, ..
                }),
            ) => {
                ensure!(
                    tool == tool_name
                        && input.get("artifact_id").and_then(serde_json::Value::as_str)
                            == Some(artifact_id.as_str()),
                    "approval.route_target_unsealed"
                );
                Some(serde_json::from_value::<crate::ProjectId>(
                    input
                        .get("project_id")
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("approval.route_project_required"))?,
                )?)
            }
            ("workspace.publish_document", _) => {
                bail!("approval.route_target_unsealed");
            }
            (
                "repository.publish_branch",
                Some(SealedToolBinding::RepositoryPublish { candidate }),
            ) => {
                ensure!(
                    input.get("candidate_id").and_then(serde_json::Value::as_str)
                        == Some(candidate.candidate_id.as_str()),
                    "approval.route_target_unsealed"
                );
                candidate.binding.project_id
            }
            ("repository.publish_branch", _) => {
                bail!("approval.route_target_unsealed");
            }
            _ => None,
        }
        .ok_or_else(|| anyhow::anyhow!("approval.route_project_required"))?;
        Ok((crate::ApproverRoute::ProjectMaintainer, Some(project)))
    }

    /// Only typed server-sealed R2 input may carry reusable private-container authority.
    pub fn session_program_configuration(&self) -> Result<Option<crate::SecurityDigest>> {
        let Some(decision) = &self.policy_decision else {
            return Ok(None);
        };
        if decision.risk_class != Some(crate::ToolRiskClass::ExecuteProcess)
            || decision.approval_mode != Some(crate::ToolApprovalMode::ApproveSession)
        {
            return Ok(None);
        }
        let Some(SealedToolBinding::SessionProgram { config_digest }) = &self.sealed_binding
        else {
            return Ok(None);
        };
        Ok(Some(crate::SecurityDigest::parse(&format!(
            "sha256:{config_digest}"
        ))?))
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(decision) = &self.policy_decision {
            if decision.outcome != crate::PolicyDecisionOutcome::RequireApproval
                || decision.risk_class.is_none()
                || decision.approval_mode.is_none()
                || !decision.policy_revision.as_deref().is_some_and(|revision| {
                    revision.strip_prefix("sha256:").is_some_and(|digest| {
                        digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                })
                || decision.sandbox_profile_name != self.sandbox_profile_name
                || decision.estimated_tool_units != self.estimated_tool_units
            {
                bail!("approval.policy_tool.policy_facts_invalid");
            }
        }
        if self.workspace_id.is_empty()
            || self.workspace_id.len() > 256
            || self.workspace_id.trim() != self.workspace_id
            || self.workspace_id.chars().any(char::is_control)
        {
            bail!("policy tool replay workspace identity is invalid");
        }
        validate_absolute_path("authorization root", &self.authorization_root)?;
        validate_absolute_path("working directory", &self.working_directory)?;
        if !self.working_directory.starts_with(&self.authorization_root) {
            bail!("policy tool replay working directory escapes the authorization root");
        }
        if self.sandbox_profile_name.is_empty()
            || self.sandbox_profile_name.len() > 128
            || self.sandbox_profile_name.trim() != self.sandbox_profile_name
            || self.sandbox_profile_name.chars().any(char::is_control)
        {
            bail!("policy tool replay sandbox profile name is invalid");
        }
        if self.estimated_tool_units > MAX_POLICY_TOOL_ESTIMATED_UNITS {
            bail!("policy tool replay estimated units exceed the ceiling");
        }
        if !matches!(
            self.completion_mode.as_str(),
            "tool_prompt" | "model_turn_loop"
        ) {
            bail!("policy tool replay completion mode is invalid");
        }
        if self.input_json.len() > MAX_POLICY_TOOL_INPUT_BYTES
            || serde_json::from_str::<serde_json::Value>(&self.input_json).is_err()
        {
            bail!("policy tool replay input is not bounded valid JSON");
        }
        reject_reserved_approval_input_keys(&self.input_json)?;
        for (label, binding) in [
            ("web", self.web_binding_json.as_deref()),
            ("mcp", self.mcp_binding_json.as_deref()),
        ] {
            if binding.is_some_and(|binding| binding.len() > MAX_POLICY_TOOL_BINDING_BYTES) {
                bail!("policy tool replay {label} binding exceeds its size ceiling");
            }
        }
        if let Some(provider_tool_call_id) = &self.provider_tool_call_id {
            if provider_tool_call_id.is_empty()
                || provider_tool_call_id.len() > 256
                || provider_tool_call_id.chars().any(char::is_control)
            {
                bail!("policy tool replay provider tool call identity is invalid");
            }
        }
        if let Some(digest) = &self.mcp_approval_binding_digest {
            if digest.is_empty() || digest.len() > 256 || digest.chars().any(char::is_control) {
                bail!("policy tool replay MCP approval binding digest is invalid");
            }
        }
        if let Some(digest) = &self.mcp_grant_binding_digest {
            crate::SecurityDigest::parse(digest.clone())
                .map_err(|_| anyhow::anyhow!("policy tool replay MCP grant binding digest is invalid"))?;
            if self.mcp_approval_binding_digest.is_none() {
                bail!("policy tool replay MCP approval binding digest is required");
            }
            match self.sandbox_profile_name.as_str() {
                "WORKSPACE_WRITE" => {
                    if self.mcp_network_scope.is_some() {
                        bail!("policy tool replay WORKSPACE_WRITE must not declare mcp_network_scope");
                    }
                    if self
                        .mcp_risk_class
                        .as_deref()
                        .is_some_and(|risk| risk != "write_workspace")
                    {
                        bail!("policy tool replay WORKSPACE_WRITE mcp_risk_class is invalid");
                    }
                    let Some(scope) = self.mcp_mutation_scope.as_deref() else {
                        bail!("policy tool replay MCP mutation scope is required");
                    };
                    if crate::normalize_mcp_mutation_scope(scope).ok().as_deref() != Some(scope) {
                        bail!("policy tool replay MCP mutation scope is invalid");
                    }
                }
                "EXTERNAL_MUTATION" => {
                    if self.mcp_mutation_scope.is_some() {
                        bail!("policy tool replay EXTERNAL_MUTATION must not declare mcp_mutation_scope");
                    }
                    let Some(origin) = self.mcp_network_scope.as_deref() else {
                        bail!("policy tool replay MCP network scope is required");
                    };
                    if crate::normalize_mcp_network_scope(origin, true)
                        .ok()
                        .as_deref()
                        != Some(origin)
                    {
                        bail!("policy tool replay MCP network scope is invalid");
                    }
                    if !matches!(
                        self.mcp_risk_class.as_deref(),
                        Some("write_external" | "vcs_mutation")
                    ) {
                        bail!("policy tool replay EXTERNAL_MUTATION mcp_risk_class is invalid");
                    }
                }
                _ => {
                    bail!("policy tool replay MCP grant requires WORKSPACE_WRITE or EXTERNAL_MUTATION sandbox profile");
                }
            }
            let Some(expires_at) = self.mcp_grant_expires_at.as_deref() else {
                bail!("policy tool replay MCP grant expiry is required");
            };
            if OffsetDateTime::parse(
                expires_at,
                &time::format_description::well_known::Rfc3339,
            )
            .is_err()
            {
                bail!("policy tool replay MCP grant expiry is invalid");
            }
        } else if self.mcp_mutation_scope.is_some()
            || self.mcp_network_scope.is_some()
            || self.mcp_risk_class.is_some()
            || self.mcp_grant_expires_at.is_some()
        {
            bail!("policy tool replay MCP grant binding digest is required");
        }
        if let Some(continuation) = &self.continuation {
            continuation.validate()?;
            continuation.validate_input_digest(&self.input_json)?;
            ensure!(
                continuation.workspace_id == self.workspace_id
                    && continuation.sandbox_profile_name == self.sandbox_profile_name,
                "approval.continuation.binding_mismatch"
            );
        }
        Ok(())
    }

    pub fn canonical_replay_digest(&self) -> Result<SecurityDigest> {
        let input_digest = canonical_json_digest(&self.input_json)?;
        let payload = serde_json::json!({
            "workspace_id": self.workspace_id,
            "sandbox_profile_name": self.sandbox_profile_name,
            "input_digest": input_digest.as_str(),
            "mcp_grant_binding_digest": self.mcp_grant_binding_digest,
            "mcp_approval_binding_digest": self.mcp_approval_binding_digest,
            "mcp_mutation_scope": self.mcp_mutation_scope,
            "mcp_network_scope": self.mcp_network_scope,
            "mcp_risk_class": self.mcp_risk_class,
        });
        let bytes = serde_json::to_vec(&payload)?;
        domain_digest("zen-agent/policy-tool-replay/v1", &bytes)
    }
}

/// The family is server-derived. A stdio approval covers one server/config;
/// other programs retain their exact registered executable descriptor.
pub fn session_program_family(tool_name: &str) -> String {
    if let Some(rest) = tool_name.strip_prefix("mcp.") {
        if let Some((server, _)) = rest.split_once('.') {
            return format!("mcp.{server}");
        }
    }
    tool_name.to_owned()
}

pub fn validate_session_program_request(
    record: &crate::ScopedApprovalRequestRecord,
    binding: &PolicyToolReplayInput,
    ttl_policy: &crate::ApprovalTtlPolicy,
) -> Result<crate::GrantCoverageRequest> {
    let configuration = binding
        .session_program_configuration()?
        .ok_or_else(|| anyhow::anyhow!("approval.session_program.r2_required"))?;
    ensure!(
        record.reason_codes.contains(POLICY_TOOL_SESSION_REASON_CODE)
            && !record.reason_codes.contains(POLICY_TOOL_ONCE_REASON_CODE),
        "approval.session_program.reason_invalid"
    );
    let grant = crate::GrantScope::from_persistence_json(
        record
            .candidate_grant_scope_json
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("approval.session_program.candidate_missing"))?,
        record.created_at,
        ttl_policy,
    )?;
    let coverage = grant.coverage_request();
    ensure!(
        coverage.process_operation == Some(crate::ProcessOperationKind::SessionContainerProgram)
            && coverage.process_contract_digest.as_ref() == Some(&configuration)
            && coverage.workspace_id == binding.workspace_id
            && coverage.allowed_tool_family == session_program_family(&record.tool_name)
            && binding.policy_decision.as_ref().is_some_and(|decision| {
                decision.tool_name == record.tool_name
                    && decision.policy_revision.as_deref() == Some(record.policy_revision.as_str())
            }),
        "approval.session_program.binding_mismatch"
    );
    Ok(coverage)
}

#[derive(Debug, Clone)]
pub struct ConsumePolicyToolCommand {
    pub trusted_actor: Option<crate::ActorContext>,
    pub request_id: ScopedApprovalRequestId,
    pub expected_updated_at: OffsetDateTime,
    pub expected_breaker_epoch: u64,
    pub now: OffsetDateTime,
}

fn validate_absolute_path(label: &str, value: &Path) -> Result<()> {
    if value.to_str().is_none() || !value.is_absolute() {
        bail!("policy tool replay {label} must be an absolute UTF-8 path");
    }
    if value
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        bail!("policy tool replay {label} must not contain parent traversal");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_replay_input(sandbox_profile_name: &str) -> PolicyToolReplayInput {
        let root = std::env::temp_dir().join("zen-agent-replay-test");
        let digest = format!("sha256:{}", "a".repeat(64));
        PolicyToolReplayInput {
            workspace_id: "ws-1".to_owned(),
            authorization_root: root.clone(),
            working_directory: root,
            sandbox_profile_name: sandbox_profile_name.to_owned(),
            estimated_tool_units: 1,
            completion_mode: "model_turn_loop".to_owned(),
            input_json: r#"{"title":"hi"}"#.to_owned(),
            provider_tool_call_id: None,
            web_binding_json: None,
            mcp_binding_json: None,
            mcp_approval_binding_digest: Some("approval-digest-1".to_owned()),
            mcp_grant_binding_digest: Some(digest),
            mcp_mutation_scope: None,
            mcp_network_scope: None,
            mcp_risk_class: None,
            mcp_grant_expires_at: Some("2099-01-01T00:00:00Z".to_owned()),
            policy_decision: None,
            sealed_binding: None,
            continuation: None,
        }
    }

    #[test]
    fn policy_tool_replay_input_validates_external_mutation_xor_rules() {
        let mut remote = base_replay_input("EXTERNAL_MUTATION");
        remote.mcp_network_scope = Some("https://mcp.example.com".to_owned());
        remote.mcp_risk_class = Some("write_external".to_owned());
        remote.validate().expect("valid EXTERNAL_MUTATION replay");

        let mut vcs = remote.clone();
        vcs.mcp_risk_class = Some("vcs_mutation".to_owned());
        vcs.validate().expect("valid vcs_mutation replay");

        // Changing mcp_network_scope or mcp_risk_class changes canonical replay digest.
        let digest_a = remote.canonical_replay_digest().expect("digest a");
        let mut changed_scope = remote.clone();
        changed_scope.mcp_network_scope = Some("https://other.example.com".to_owned());
        assert_ne!(
            digest_a,
            changed_scope.canonical_replay_digest().expect("digest b")
        );
        assert_ne!(digest_a, vcs.canonical_replay_digest().expect("digest vcs"));

        // EXTERNAL_MUTATION with mcp_mutation_scope must fail.
        let mut with_workspace = remote.clone();
        with_workspace.mcp_mutation_scope = Some("docs/out".to_owned());
        assert!(with_workspace.validate().is_err());

        // EXTERNAL_MUTATION missing mcp_network_scope must fail.
        let mut missing_net = remote.clone();
        missing_net.mcp_network_scope = None;
        assert!(missing_net.validate().is_err());

        // EXTERNAL_MUTATION with write_workspace risk class must fail.
        let mut wrong_risk = remote.clone();
        wrong_risk.mcp_risk_class = Some("write_workspace".to_owned());
        assert!(wrong_risk.validate().is_err());

        // WORKSPACE_WRITE with mcp_network_scope must fail.
        let mut workspace = base_replay_input("WORKSPACE_WRITE");
        workspace.mcp_mutation_scope = Some("docs/out".to_owned());
        workspace.validate().expect("valid WORKSPACE_WRITE replay");
        workspace.mcp_network_scope = Some("https://mcp.example.com".to_owned());
        assert!(workspace.validate().is_err());
    }
}
