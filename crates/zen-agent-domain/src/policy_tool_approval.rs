//! Persisted replay input and consume command for non-process policy tool approvals.

use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Result};
use time::OffsetDateTime;

use crate::ScopedApprovalRequestId;

/// Reason code that marks a scoped request as a single-use policy-tool approval.
pub const POLICY_TOOL_ONCE_REASON_CODE: &str = "policy_tool_once";
pub const MAX_POLICY_TOOL_INPUT_BYTES: usize = 1024 * 1024;
pub const MAX_POLICY_TOOL_BINDING_BYTES: usize = 64 * 1024;

/// Server-sealed input needed to rebuild one non-process tool execution after a
/// restart. The ToolCall record may cross-check these values but is never an
/// authorization input source. This type intentionally has no `Debug`
/// implementation so the raw input cannot reach projections, logs, or audit
/// plaintext.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyToolReplayInput {
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub completion_mode: String,
    pub input_json: String,
    pub provider_tool_call_id: Option<String>,
    pub web_binding_json: Option<String>,
    pub mcp_binding_json: Option<String>,
}

impl PolicyToolReplayInput {
    pub fn validate(&self) -> Result<()> {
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
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct ConsumePolicyToolCommand {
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
