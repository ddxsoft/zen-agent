//! Persisted replay input and consume command for non-process policy tool approvals.

use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Result};
use time::OffsetDateTime;

use crate::ScopedApprovalRequestId;

/// Reason code that marks a scoped request as a single-use policy-tool approval.
pub const POLICY_TOOL_ONCE_REASON_CODE: &str = "policy_tool_once";
pub const POLICY_TOOL_SESSION_REASON_CODE: &str = "policy_tool_session_program";
pub const MAX_POLICY_TOOL_INPUT_BYTES: usize = 1024 * 1024;
pub const MAX_POLICY_TOOL_BINDING_BYTES: usize = 64 * 1024;
pub const MAX_POLICY_TOOL_ESTIMATED_UNITS: u32 = 100_000;

/// Server-sealed input needed to rebuild one non-process tool execution after a
/// restart: the exact input plus the policy facts that produced it. The
/// ToolCall record may cross-check these values but is never an authorization
/// input source. This type intentionally has no `Debug` implementation so the
/// raw input cannot reach projections, logs, or audit plaintext.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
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
    pub policy_decision: Option<crate::PolicyDecision>,
}

impl PolicyToolReplayInput {
    /// Derive the route only from server-sealed target input and policy facts.
    pub fn approval_route(&self, tool_name: &str) -> Result<(crate::ApproverRoute, Option<crate::ProjectId>)> {
        let Some(decision) = &self.policy_decision else {
            return Ok((crate::ApproverRoute::SelfApproval, None));
        };
        if decision.approval_mode != Some(crate::ToolApprovalMode::ApproveMaintainer) {
            return Ok((crate::ApproverRoute::SelfApproval, None));
        }
        anyhow::ensure!(decision.tool_name == tool_name
            && decision.risk_class == Some(crate::ToolRiskClass::SensitiveShared),
            "approval.route_policy_invalid");
        let input: serde_json::Value = serde_json::from_str(&self.input_json)?;
        let project = match tool_name {
            "workspace.publish_document" => {
                let seal = input.get("__zen_workspace_binding")
                    .ok_or_else(|| anyhow::anyhow!("approval.route_target_unsealed"))?;
                let arguments = input.get("arguments")
                    .ok_or_else(|| anyhow::anyhow!("approval.route_target_unsealed"))?;
                anyhow::ensure!(seal.get("tool").and_then(serde_json::Value::as_str) == Some(tool_name)
                    && seal.get("artifact_id").is_some()
                    && seal.get("artifact_id") == arguments.get("artifact_id"),
                    "approval.route_target_unsealed");
                Some(serde_json::from_value::<crate::ProjectId>(arguments.get("project_id")
                    .cloned().ok_or_else(|| anyhow::anyhow!("approval.route_project_required"))?)?)
            }
            "repository.publish_branch" => {
                let candidate: crate::RepositoryPublishCandidate = serde_json::from_value(
                    input.get("__zen_repository_binding").cloned()
                        .ok_or_else(|| anyhow::anyhow!("approval.route_target_unsealed"))?)?;
                candidate.binding.project_id
            }
            _ => None,
        }.ok_or_else(|| anyhow::anyhow!("approval.route_project_required"))?;
        Ok((crate::ApproverRoute::ProjectMaintainer, Some(project)))
    }

    /// Only sealed R2 input may carry reusable private-container authority.
    pub fn session_program_configuration(&self) -> Result<Option<crate::SecurityDigest>> {
        let Some(decision) = &self.policy_decision else { return Ok(None) };
        if decision.risk_class != Some(crate::ToolRiskClass::ExecuteProcess)
            || decision.approval_mode != Some(crate::ToolApprovalMode::ApproveSession)
        {
            return Ok(None);
        }
        let input: serde_json::Value = serde_json::from_str(&self.input_json)?;
        let Some(digest) = input.get("__zen_session_binding").and_then(serde_json::Value::as_str)
        else { return Ok(None) };
        anyhow::ensure!(input.get("arguments").is_some(), "approval.session_binding_invalid");
        Ok(Some(crate::SecurityDigest::parse(&format!("sha256:{digest}"))?))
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
        Ok(())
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
    let configuration = binding.session_program_configuration()?
        .ok_or_else(|| anyhow::anyhow!("approval.session_program.r2_required"))?;
    anyhow::ensure!(record.reason_codes.contains(POLICY_TOOL_SESSION_REASON_CODE)
        && !record.reason_codes.contains(POLICY_TOOL_ONCE_REASON_CODE),
        "approval.session_program.reason_invalid");
    let grant = crate::GrantScope::from_persistence_json(
        record.candidate_grant_scope_json.as_deref()
            .ok_or_else(|| anyhow::anyhow!("approval.session_program.candidate_missing"))?,
        record.created_at, ttl_policy,
    )?;
    let coverage = grant.coverage_request();
    anyhow::ensure!(coverage.process_operation == Some(crate::ProcessOperationKind::SessionContainerProgram)
        && coverage.process_contract_digest.as_ref() == Some(&configuration)
        && coverage.workspace_id == binding.workspace_id
        && coverage.allowed_tool_family == session_program_family(&record.tool_name)
        && binding.policy_decision.as_ref().is_some_and(|decision|
            decision.tool_name == record.tool_name
                && decision.policy_revision.as_deref() == Some(record.policy_revision.as_str())),
        "approval.session_program.binding_mismatch");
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
