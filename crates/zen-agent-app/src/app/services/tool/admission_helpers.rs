use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_adapters::build_mcp_mutation_preview;
use zen_agent_domain::{
    McpApprovalBinding, McpApprovalBindingInput, McpServerId, McpToolRiskClass, ModelMessage,
    RuntimeEventKind, ToolCallCompletedPayload, ToolCallLifecycleState, ToolCallRecord,
    ToolCallRequestedPayload, ToolPermissionLevel, ToolRuntimeOutcome, ToolSource, ToolSpec,
    WorkspaceId,
};

use crate::{
    app::core_types::{
        RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
        TaskTransitionRecommendation, ToolCallExecutionOutcome,
    },
    autonomy::workflow::audit::{
        extract_mcp_mutation_scope_summary, mcp_mutation_risk_class, McpMutationAuditInput,
    },
    task::workflow::tool_calls::{tool_event_output_projection, ParsedToolPrompt},
};

use super::container_dispatcher::outcome::registered_tool_call_id;
use super::ToolService;

impl ToolService {
    pub(crate) async fn skip_duplicate_shell_request(
        &self,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        sequence_start: i64,
        previous: &ToolCallRecord,
    ) -> Result<ToolCallExecutionOutcome> {
        let provider_tool_call_id = tool_prompt.provider_tool_call_id.clone();
        let now = OffsetDateTime::now_utc();
        let mut stored = self
            .deps
            .tool_calls
            .create_tool_call(ToolCallRecord {
                tool_call_id: registered_tool_call_id(provider_tool_call_id.as_deref()),
                task_id: executing_task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: tool_prompt.requested_tool_name,
                input_json: tool_prompt.input_json,
                lifecycle_state: ToolCallLifecycleState::Requested,
                output_json: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let mut next_sequence_no = sequence_start;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    tool_call_id: stored.tool_call_id.0.to_string(),
                    task_id: executing_task.task_id.0.to_string(),
                    turn_id: executing_task.turn_id.clone(),
                    tool_name: stored.tool_name.clone(),
                })?,
            )
            .await?;

        let previous_result = previous
            .output_json
            .as_deref()
            .and_then(|output| serde_json::from_str::<serde_json::Value>(output).ok());
        let output_json = serde_json::json!({
            "status": "not_executed",
            "reason_code": "shell.duplicate_successful_command",
            "previous_tool_call_id": previous.tool_call_id.0.to_string(),
            "previous_result": previous_result,
            "next_step": "Use the previous result to answer. If a fresh run is required, call native.shell.run with a nonempty repeat_reason; it will require approval again."
        })
        .to_string();
        stored.lifecycle_state = ToolCallLifecycleState::Denied;
        stored.output_json = Some(output_json.clone());
        stored.updated_at = OffsetDateTime::now_utc();
        let stored = self.deps.tool_calls.update_tool_call(stored).await?;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: stored.tool_call_id.0.to_string(),
                    task_id: executing_task.task_id.0.to_string(),
                    turn_id: executing_task.turn_id.clone(),
                    tool_name: stored.tool_name.clone(),
                    outcome: ToolRuntimeOutcome::Rejected.as_str().to_owned(),
                    output_projection_json: Some(tool_event_output_projection(&output_json)),
                    output_json: output_json.clone(),
                })?,
            )
            .await?;
        Ok(ToolCallExecutionOutcome::Completed(
            RegisteredToolCallAppOutcome::Executed(RegisteredToolExecutionOutcome {
                task: executing_task.clone(),
                tool_result_message: ModelMessage::tool(
                    provider_tool_call_id.unwrap_or_else(|| stored.tool_call_id.0.to_string()),
                    Some(stored.tool_name),
                    output_json,
                ),
                next_sequence_no,
                pending_task_transitions: vec![
                    self.mark_tool_requested_without_runtime_event(executing_task)
                ],
                recommended_task_transition: Some(
                    TaskTransitionRecommendation::tool_execution_finished(),
                ),
                is_unknown_or_invisible_reject: false,
            }),
        ))
    }

    pub(crate) async fn resolve_mcp_mutation_grant(
        &self,
        normalized_tool_name: &str,
        input_json: &str,
    ) -> Result<(bool, Option<String>, Option<McpToolRiskClass>)> {
        let Some(store) = self.deps.mcp_tool_grants.as_deref() else {
            return Ok((false, Some("mcp.tool.grant_missing".to_owned()), None));
        };
        let (server_id, _) = parse_normalized_mcp_tool_name(normalized_tool_name)?;
        let server_id = McpServerId::new(server_id)?;
        let Some(grant) = store
            .get_mcp_tool_grant(&server_id, normalized_tool_name)
            .await?
        else {
            return Ok((false, Some("mcp.tool.grant_missing".to_owned()), None));
        };
        if !matches!(
            grant.risk_class(),
            McpToolRiskClass::WriteWorkspace | McpToolRiskClass::VcsMutation
        ) || grant.approval_mode() != Some("single_use")
            || grant.policy_revision().is_none()
            || grant.sandbox_profile().is_none()
            || grant.workspace_scope().is_none()
            || grant.network_scope().is_none()
        {
            return Ok((
                false,
                Some("mcp.tool.grant_invalid".to_owned()),
                Some(grant.risk_class()),
            ));
        }
        if grant
            .max_input_bytes()
            .is_some_and(|limit| input_json.len() > limit)
        {
            return Ok((
                false,
                Some("mcp.tool.input_too_large".to_owned()),
                Some(grant.risk_class()),
            ));
        }
        if let Some(expires_at) = grant.expires_at() {
            let expires_at =
                OffsetDateTime::parse(expires_at, &time::format_description::well_known::Rfc3339)?;
            if expires_at <= OffsetDateTime::now_utc() {
                return Ok((
                    false,
                    Some("mcp.tool.grant_expired".to_owned()),
                    Some(grant.risk_class()),
                ));
            }
        }
        Ok((true, None, Some(grant.risk_class())))
    }
}

pub(crate) struct McpMutationApprovalMetadata {
    pub(crate) input_json: String,
    pub(crate) binding_digest: String,
    pub(crate) preview_summary_json: String,
    pub(crate) input_digest: String,
    pub(crate) expires_at: String,
}

#[derive(Debug, Clone)]
pub(crate) struct McpMutationExecutionAuditContext {
    pub(crate) approval_request_id: String,
    pub(crate) approval_binding_digest: String,
    pub(crate) preview_summary_json: String,
    pub(crate) input_digest: String,
    pub(crate) rollback_hint: Option<String>,
}

pub(crate) fn is_mcp_mutation_tool(tool: &ToolSpec) -> bool {
    tool.source == ToolSource::Mcp && tool.permission_level != ToolPermissionLevel::Read
}

pub(crate) fn enrich_mcp_mutation_audit_context(
    mut context: McpMutationExecutionAuditContext,
    input_json: &str,
) -> Result<McpMutationExecutionAuditContext> {
    if let Some(digest) = serde_json::from_str::<serde_json::Value>(input_json)
        .ok()
        .and_then(|value| {
            value
                .get("mcp_preview")
                .and_then(|item| item.get("input_digest"))
                .and_then(|item| item.as_str())
                .map(str::to_owned)
        })
    {
        context.input_digest = digest;
    }
    let sanitized = redact_mcp_mutation_input(input_json)?;
    let preview = build_mcp_mutation_preview(&serde_json::to_string(&sanitized)?)?;
    context.preview_summary_json = preview.summary_json;
    context.rollback_hint = preview.rollback_hint;
    Ok(context)
}

pub(crate) fn build_mcp_mutation_audit_input(
    tool_spec: &ToolSpec,
    tool_name: &str,
    audit: &McpMutationExecutionAuditContext,
) -> Result<McpMutationAuditInput> {
    Ok(McpMutationAuditInput {
        approval_request_id: Some(audit.approval_request_id.clone()),
        approval_binding_digest: audit.approval_binding_digest.clone(),
        risk_class: mcp_mutation_risk_class(tool_spec.permission_level.clone()).to_owned(),
        scope_summary: extract_mcp_mutation_scope_summary(&audit.preview_summary_json),
        result_category: String::new(),
        rollback_hint: audit.rollback_hint.clone(),
        normalized_tool_name: tool_name.to_owned(),
        server_id: None,
        input_digest: if audit.input_digest.is_empty() {
            None
        } else {
            Some(audit.input_digest.clone())
        },
        reason_code: None,
        message: None,
        original_bytes: None,
        returned_bytes: None,
        truncated: None,
    })
}

pub(crate) fn mcp_mutation_reason_code(error: &str) -> &str {
    error
        .split_whitespace()
        .find(|token| token.starts_with("mcp.tool."))
        .unwrap_or("tool_failed")
}

pub(crate) fn build_mcp_mutation_approval_metadata(
    workspace_id: &str,
    normalized_tool_name: &str,
    input_json: &str,
) -> Result<McpMutationApprovalMetadata> {
    let sanitized_input = redact_mcp_mutation_input(input_json)?;
    let sanitized_input_json = serde_json::to_string(&sanitized_input)?;
    let preview = build_mcp_mutation_preview(&sanitized_input_json)?;
    let mut execution_input = match sanitized_input {
        serde_json::Value::Object(map) => map,
        _ => return Err(anyhow!("mcp.tool.preview_insufficient")),
    };
    execution_input.insert(
        "mcp_preview".to_owned(),
        serde_json::json!({ "input_digest": preview.input_digest }),
    );
    let input_json = serde_json::to_string(&serde_json::Value::Object(execution_input))?;
    let (server_id, raw_tool_name) = parse_normalized_mcp_tool_name(normalized_tool_name)?;
    let expires_at = OffsetDateTime::now_utc() + time::Duration::minutes(15);
    let binding = McpApprovalBinding::new(McpApprovalBindingInput {
        workspace_id: WorkspaceId(workspace_id.to_owned()),
        server_id: McpServerId::new(server_id)?,
        raw_tool_name,
        canonical_input_digest: preview.input_digest.clone(),
        grant_revision: stable_digest("mcp.mutation.grant.v0.9.2-m3"),
        policy_revision: "static-personal-policy:v0.9.2-m3".to_owned(),
        config_digest: stable_digest("mcp.mutation.config.v0.9.2-m3"),
        catalog_snapshot_digest: stable_digest("mcp.mutation.catalog.v0.9.2-m3"),
        trust_digest: stable_digest("mcp.mutation.trust.v0.9.2-m3"),
        descriptor_digest: stable_digest(normalized_tool_name),
        expires_at,
    })?;
    Ok(McpMutationApprovalMetadata {
        input_json,
        binding_digest: binding.digest().as_str().to_owned(),
        preview_summary_json: preview.summary_json,
        input_digest: preview.input_digest,
        expires_at: format_timestamp_rfc3339(expires_at),
    })
}

pub(crate) fn parse_normalized_mcp_tool_name(tool_name: &str) -> Result<(String, String)> {
    let without_prefix = tool_name
        .strip_prefix("mcp.")
        .ok_or_else(|| anyhow!("malformed MCP tool name: {tool_name}"))?;
    let (server_id, raw_tool_name) = without_prefix
        .split_once('.')
        .ok_or_else(|| anyhow!("malformed MCP tool name: {tool_name}"))?;
    Ok((server_id.to_owned(), raw_tool_name.to_owned()))
}

pub(crate) fn stable_digest(value: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(value.as_bytes()))
}

pub(crate) fn format_timestamp_rfc3339(value: OffsetDateTime) -> String {
    value
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| value.unix_timestamp().to_string())
}

pub(crate) fn redact_mcp_mutation_input(input_json: &str) -> Result<serde_json::Value> {
    let value: serde_json::Value =
        serde_json::from_str(input_json).map_err(|_| anyhow!("mcp.tool.preview_insufficient"))?;
    Ok(redact_secret_like_fields(value))
}

pub(crate) fn redact_secret_like_fields(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .filter_map(|(key, value)| {
                    if is_secret_like_key(&key) {
                        None
                    } else {
                        Some((key, redact_secret_like_fields(value)))
                    }
                })
                .collect(),
        ),
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.into_iter().map(redact_secret_like_fields).collect())
        }
        other => other,
    }
}

pub(crate) fn is_secret_like_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["token", "secret", "password", "authorization", "raw_body"]
        .iter()
        .any(|needle| key.contains(needle))
}

pub(crate) fn find_successful_shell_duplicate<'a>(
    previous_calls: &'a [ToolCallRecord],
    input_json: &str,
) -> Option<&'a ToolCallRecord> {
    let input = serde_json::from_str::<serde_json::Value>(input_json).ok()?;
    let command = input.get("command")?.as_str()?;
    let workspace_files = input
        .get("workspace_files")
        .and_then(serde_json::Value::as_str);
    let normalized_cwd = normalized_shell_cwd(&input)?;
    previous_calls.iter().rev().find(|call| {
        call.tool_name == "native.shell.run"
            && call.lifecycle_state == ToolCallLifecycleState::Succeeded
            && serde_json::from_str::<serde_json::Value>(&call.input_json)
                .ok()
                .is_some_and(|previous_input| {
                    previous_input
                        .get("command")
                        .and_then(serde_json::Value::as_str)
                        == Some(command)
                        && previous_input
                            .get("workspace_files")
                            .and_then(serde_json::Value::as_str)
                            == workspace_files
                        && normalized_shell_cwd(&previous_input).as_deref()
                            == Some(normalized_cwd.as_str())
                })
            && call
                .output_json
                .as_deref()
                .and_then(|output| serde_json::from_str::<serde_json::Value>(output).ok())
                .is_some_and(|output| {
                    output.get("exit_code").and_then(serde_json::Value::as_i64) == Some(0)
                        && output.get("timed_out").and_then(serde_json::Value::as_bool)
                            == Some(false)
                        && output.get("interrupted").and_then(serde_json::Value::as_bool)
                            != Some(true)
                        && output
                            .get("stdout_truncated")
                            .and_then(serde_json::Value::as_bool)
                            == Some(false)
                        && output
                            .get("stderr_truncated")
                            .and_then(serde_json::Value::as_bool)
                            == Some(false)
                })
    })
}

fn normalized_shell_cwd(input: &serde_json::Value) -> Option<String> {
    match input.get("cwd_relative").and_then(serde_json::Value::as_str) {
        None => Some(".".to_owned()),
        Some(raw) => zen_agent_domain::normalize_cwd_relative(Some(raw)).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{SessionId, TaskId, ToolCallId};

    fn shell_call(input_json: &str, output_json: &str) -> ToolCallRecord {
        let now = OffsetDateTime::now_utc();
        ToolCallRecord {
            tool_call_id: ToolCallId(Uuid::new_v4()),
            task_id: TaskId(Uuid::new_v4()),
            session_id: SessionId(Uuid::new_v4()),
            tool_name: "native.shell.run".to_owned(),
            input_json: input_json.to_owned(),
            lifecycle_state: ToolCallLifecycleState::Succeeded,
            output_json: Some(output_json.to_owned()),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn find_successful_shell_duplicate_ignores_interrupted_exit_zero() {
        let input = r#"{"command":"echo ok"}"#;
        let interrupted_zero = shell_call(
            input,
            r#"{"exit_code":0,"timed_out":false,"interrupted":true,"stdout_truncated":false,"stderr_truncated":false}"#,
        );
        assert!(
            find_successful_shell_duplicate(&[interrupted_zero], input).is_none(),
            "gracefully interrupted shell exiting 0 must not be treated as a duplicate success"
        );
        let clean_zero = shell_call(
            input,
            r#"{"exit_code":0,"timed_out":false,"interrupted":false,"stdout_truncated":false,"stderr_truncated":false}"#,
        );
        assert!(find_successful_shell_duplicate(&[clean_zero], input).is_some());
        let legacy_zero = shell_call(
            input,
            r#"{"exit_code":0,"timed_out":false,"stdout_truncated":false,"stderr_truncated":false}"#,
        );
        assert!(find_successful_shell_duplicate(&[legacy_zero], input).is_some());
    }
}
