use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_adapters::build_mcp_mutation_preview;
use zen_agent_domain::{
    McpServerId, McpToolRiskClass, ModelMessage, RuntimeEventKind, ToolCallCompletedPayload,
    ToolCallLifecycleState, ToolCallRecord, ToolCallRequestedPayload, ToolPermissionLevel,
    ToolRuntimeOutcome, ToolSource, ToolSpec,
};

use crate::app::opaque_shell_admission::{
    command_classifies_read_only_locally, shell_command_and_repeat_intent,
};
use crate::{
    app::core_types::{
        RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome, TaskTransitionRecommendation,
        ToolCallExecutionOutcome,
    },
    autonomy::workflow::audit::{
        extract_mcp_mutation_scope_summary, mcp_mutation_risk_class, McpMutationAuditInput,
    },
    mcp::operator::{digest_mcp_config, stdio_trust_block_reason},
    task::workflow::tool_calls::{tool_event_output_projection, ParsedToolPrompt},
};

use super::container_dispatcher::outcome::registered_tool_call_id;
use super::ToolService;

impl ToolService {
    pub(super) fn maybe_skip_duplicate_shell_request<'a>(
        &'a self,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        sequence_start: i64,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Option<ToolCallExecutionOutcome>>> + Send + 'a>,
    > {
        Box::pin(async move {
            let read_only_repeat = match self.deps.execpolicy.as_deref() {
                Some(policy) if !self.deps.team_enforced && self.session_workspace.is_none() => {
                    self.fixed_program_backend_is_native_local().await
                        && self.fixed_program_origin_allowed(&session.session_id).await
                        && command_classifies_read_only_locally(
                            &tool_prompt.input_json,
                            policy,
                            &session.authorization_root,
                        )
                }
                _ => false,
            };
            if read_only_repeat {
                return Ok(None);
            }
            if let Ok((_, false)) = shell_command_and_repeat_intent(&tool_prompt.input_json) {
                let previous_calls = self
                    .deps
                    .tool_calls
                    .list_task_tool_calls(&executing_task.task_id)
                    .await?;
                if let Some(previous) =
                    find_successful_shell_duplicate(&previous_calls, &tool_prompt.input_json)
                {
                    return self
                        .skip_duplicate_shell_request(
                            session,
                            executing_task,
                            tool_prompt,
                            sequence_start,
                            previous,
                        )
                        .await
                        .map(Some);
                }
            }
            Ok(None)
        })
    }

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
                    provider_tool_call_id: provider_tool_call_id.clone(),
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
                local_tool_call_id: Some(stored.tool_call_id.clone()),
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

    #[allow(dead_code)]
    pub(crate) async fn resolve_mcp_mutation_grant(
        &self,
        normalized_tool_name: &str,
        input_json: &str,
    ) -> Result<(bool, Option<String>, Option<McpToolRiskClass>)> {
        let resolution = self
            .resolve_mcp_mutation_grant_resolution(normalized_tool_name, input_json)
            .await?;
        Ok((
            resolution.verified,
            resolution.reason,
            resolution.risk_class,
        ))
    }

    pub(crate) async fn resolve_mcp_mutation_grant_resolution(
        &self,
        normalized_tool_name: &str,
        input_json: &str,
    ) -> Result<McpMutationGrantResolution> {
        if self.deps.team_enforced || self.session_workspace.is_some() {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.mutation.personal_edition_required",
                None,
            ));
        }
        let (server_id, raw_tool_name) = parse_normalized_mcp_tool_name(normalized_tool_name)?;
        let Some(registry) = self.deps.mcp_catalog_registry.as_deref() else {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.mutation.config_denied",
                None,
            ));
        };
        let Some(config) = registry.mcp_operator_config_for_runtime(&server_id).await? else {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.mutation.config_denied",
                None,
            ));
        };
        let is_stdio = config.transport == "stdio";
        let is_remote = matches!(config.transport.as_str(), "http" | "sse");
        if (!is_stdio && !is_remote)
            || config.read_only
            || !registry.mcp_server_enabled_for_runtime(&config).await?
        {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.mutation.config_denied",
                None,
            ));
        }
        if !config
            .allowed_mutation_tools
            .iter()
            .any(|tool| tool == &raw_tool_name)
        {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.mutation.tool_not_allowed",
                None,
            ));
        }
        let Some(policy) = registry
            .mcp_stdio_trust_policy_for_runtime(&server_id)
            .await?
        else {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.trust.missing_policy",
                None,
            ));
        };
        let expected_config_digest = digest_mcp_config(&config);
        let Some(store) = self.deps.mcp_tool_grants.as_deref() else {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.tool.grant_missing",
                None,
            ));
        };
        let server = McpServerId::new(server_id.clone())?;

        if is_remote {
            if let Some(reason) =
                crate::mcp::operator::remote_trust_block_reason(&policy, &config.transport)
            {
                return Ok(McpMutationGrantResolution::denied(reason, None));
            }
            if config.allow_insecure_http || config.mutation_scope.is_some() {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.mutation.config_denied",
                    None,
                ));
            }
            let expected_risk_class = match config.mutation_risk_class.as_deref() {
                Some("write_external") => McpToolRiskClass::WriteExternal,
                Some("vcs_mutation") => McpToolRiskClass::VcsMutation,
                _ => {
                    return Ok(McpMutationGrantResolution::denied(
                        "mcp.mutation.risk_class_unsupported",
                        None,
                    ));
                }
            };
            let canonical_origin = match config.endpoint_url.as_deref().map(|url| {
                zen_agent_domain::normalize_mcp_network_scope(url, config.allow_localhost)
            }) {
                Some(Ok(origin)) => origin,
                _ => {
                    return Ok(McpMutationGrantResolution::denied(
                        "mcp.mutation.config_denied",
                        None,
                    ));
                }
            };
            let Some(grant) = store
                .get_mcp_tool_grant(&server, normalized_tool_name)
                .await?
            else {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.tool.grant_missing",
                    Some(expected_risk_class),
                ));
            };
            let risk_class = Some(grant.risk_class());
            if grant.risk_class() != expected_risk_class {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.mutation.risk_class_unsupported",
                    risk_class,
                ));
            }
            if grant.approval_mode() != Some("single_use")
                || grant.sandbox_profile() != Some("EXTERNAL_MUTATION")
                || grant.workspace_scope().is_some()
                || grant.policy_revision().is_none()
                || grant.network_scope().is_none()
            {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.tool.grant_invalid",
                    risk_class,
                ));
            }
            if grant.network_scope() != Some(canonical_origin.as_str())
                || grant.config_digest() != Some(expected_config_digest.as_str())
            {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.tool.grant_stale",
                    risk_class,
                ));
            }
            if grant
                .max_input_bytes()
                .is_some_and(|limit| input_json.len() > limit)
            {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.tool.input_too_large",
                    risk_class,
                ));
            }
            let now = OffsetDateTime::now_utc();
            if !grant.is_active_for_remote(now, &expected_config_digest, &canonical_origin) {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.tool.grant_expired",
                    risk_class,
                ));
            }
            let preview = match build_mcp_mutation_preview(input_json) {
                Ok(preview) => preview,
                Err(_) => {
                    return Ok(McpMutationGrantResolution::denied(
                        "mcp.tool.preview_insufficient",
                        risk_class,
                    ));
                }
            };
            let policy_revision = grant.policy_revision().unwrap_or_default().to_owned();
            let expires_at = grant.expires_at().unwrap_or_default().to_owned();
            let mcp_grant_binding_digest = compute_remote_mcp_grant_binding_digest(
                &server_id,
                &raw_tool_name,
                expected_risk_class.as_str(),
                &canonical_origin,
                &expected_config_digest,
                &policy_revision,
                &expires_at,
            );
            let mcp_approval_binding_digest = compute_mcp_approval_binding_digest(
                &mcp_grant_binding_digest,
                &preview.input_digest,
            );
            return Ok(McpMutationGrantResolution {
                verified: true,
                allows_session: false,
                reason: None,
                risk_class,
                mcp_grant_binding_digest: Some(mcp_grant_binding_digest),
                mcp_approval_binding_digest: Some(mcp_approval_binding_digest),
                config_digest: Some(expected_config_digest),
                mutation_scope: None,
                network_scope: Some(canonical_origin),
                policy_revision: Some(policy_revision),
                expires_at: Some(expires_at),
                max_output_bytes: grant.max_output_bytes(),
            });
        }

        if let Some(reason) = stdio_trust_block_reason(&policy) {
            return Ok(McpMutationGrantResolution::denied(reason, None));
        }
        let expected_scope = match config
            .mutation_scope
            .as_deref()
            .map(zen_agent_domain::normalize_mcp_mutation_scope)
        {
            Some(Ok(scope)) => scope,
            _ => {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.mutation.config_denied",
                    None,
                ));
            }
        };
        let Some(grant) = store
            .get_mcp_tool_grant(&server, normalized_tool_name)
            .await?
        else {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.tool.grant_missing",
                None,
            ));
        };
        let risk_class = Some(grant.risk_class());
        if grant.risk_class() != McpToolRiskClass::WriteWorkspace {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.mutation.risk_class_unsupported",
                risk_class,
            ));
        }
        if !matches!(
            grant.approval_mode(),
            Some("single_use" | "once_or_session")
        ) || grant.policy_revision().is_none()
            || grant.sandbox_profile().is_none()
            || grant.workspace_scope().is_none()
            || grant.network_scope().is_none()
        {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.tool.grant_invalid",
                risk_class,
            ));
        }
        if grant.workspace_scope() != Some(expected_scope.as_str())
            || grant.config_digest() != Some(expected_config_digest.as_str())
        {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.tool.grant_stale",
                risk_class,
            ));
        }
        if grant
            .max_input_bytes()
            .is_some_and(|limit| input_json.len() > limit)
        {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.tool.input_too_large",
                risk_class,
            ));
        }
        let now = OffsetDateTime::now_utc();
        if !grant.is_active_for(now, &expected_config_digest, &expected_scope) {
            return Ok(McpMutationGrantResolution::denied(
                "mcp.tool.grant_expired",
                risk_class,
            ));
        }
        let preview = match build_mcp_mutation_preview(input_json) {
            Ok(preview) => preview,
            Err(_) => {
                return Ok(McpMutationGrantResolution::denied(
                    "mcp.tool.preview_insufficient",
                    risk_class,
                ));
            }
        };
        let policy_revision = grant.policy_revision().unwrap_or_default().to_owned();
        let expires_at = grant.expires_at().unwrap_or_default().to_owned();
        let approval_mode = grant.approval_mode().unwrap_or_default();
        let mcp_grant_binding_digest = compute_mcp_grant_binding_digest(
            &server_id,
            &raw_tool_name,
            &expected_scope,
            &expected_config_digest,
            &policy_revision,
            &expires_at,
            approval_mode,
        );
        let mcp_approval_binding_digest =
            compute_mcp_approval_binding_digest(&mcp_grant_binding_digest, &preview.input_digest);
        Ok(McpMutationGrantResolution {
            verified: true,
            allows_session: approval_mode == "once_or_session",
            reason: None,
            risk_class,
            mcp_grant_binding_digest: Some(mcp_grant_binding_digest),
            mcp_approval_binding_digest: Some(mcp_approval_binding_digest),
            config_digest: Some(expected_config_digest),
            mutation_scope: Some(expected_scope),
            network_scope: None,
            policy_revision: Some(policy_revision),
            expires_at: Some(expires_at),
            max_output_bytes: grant.max_output_bytes(),
        })
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct McpMutationGrantResolution {
    pub(crate) verified: bool,
    pub(crate) allows_session: bool,
    pub(crate) reason: Option<String>,
    pub(crate) risk_class: Option<McpToolRiskClass>,
    pub(crate) mcp_grant_binding_digest: Option<String>,
    pub(crate) mcp_approval_binding_digest: Option<String>,
    pub(crate) config_digest: Option<String>,
    pub(crate) mutation_scope: Option<String>,
    pub(crate) network_scope: Option<String>,
    pub(crate) policy_revision: Option<String>,
    pub(crate) expires_at: Option<String>,
    pub(crate) max_output_bytes: Option<usize>,
}

impl McpMutationGrantResolution {
    fn denied(reason: impl Into<String>, risk_class: Option<McpToolRiskClass>) -> Self {
        Self {
            verified: false,
            allows_session: false,
            reason: Some(reason.into()),
            risk_class,
            mcp_grant_binding_digest: None,
            mcp_approval_binding_digest: None,
            config_digest: None,
            mutation_scope: None,
            network_scope: None,
            policy_revision: None,
            expires_at: None,
            max_output_bytes: None,
        }
    }
}

fn length_prefixed_digest(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

pub(crate) fn compute_mcp_grant_binding_digest(
    server_id: &str,
    raw_tool_name: &str,
    mutation_scope: &str,
    config_digest: &str,
    policy_revision: &str,
    expires_at: &str,
    approval_mode: &str,
) -> String {
    length_prefixed_digest(&[
        server_id,
        raw_tool_name,
        mutation_scope,
        config_digest,
        policy_revision,
        expires_at,
        approval_mode,
    ])
}

pub(crate) fn compute_remote_mcp_grant_binding_digest(
    server_id: &str,
    raw_tool_name: &str,
    risk_class: &str,
    network_scope: &str,
    config_digest: &str,
    policy_revision: &str,
    expires_at: &str,
) -> String {
    length_prefixed_digest(&[
        "v0.34.0-remote",
        server_id,
        raw_tool_name,
        risk_class,
        network_scope,
        config_digest,
        policy_revision,
        expires_at,
    ])
}

pub(crate) fn compute_mcp_approval_binding_digest(
    mcp_grant_binding_digest: &str,
    canonical_input_digest: &str,
) -> String {
    length_prefixed_digest(&[mcp_grant_binding_digest, canonical_input_digest])
}

#[allow(dead_code)]
pub(crate) struct McpMutationApprovalMetadata {
    pub(crate) input_json: String,
    pub(crate) binding_digest: String,
    pub(crate) mcp_grant_binding_digest: String,
    pub(crate) mcp_approval_binding_digest: String,
    pub(crate) preview_summary_json: String,
    pub(crate) input_digest: String,
    pub(crate) expires_at: String,
    pub(crate) mutation_scope: Option<String>,
    pub(crate) network_scope: Option<String>,
    pub(crate) risk_class: Option<String>,
    pub(crate) grant_expires_at: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct McpMutationExecutionAuditContext {
    pub(crate) approval_request_id: String,
    pub(crate) approval_binding_digest: String,
    pub(crate) preview_summary_json: String,
    pub(crate) input_digest: String,
    pub(crate) rollback_hint: Option<String>,
    pub(crate) mutation_scope: Option<String>,
    pub(crate) risk_class: Option<String>,
    pub(crate) network_scope: Option<String>,
    pub(crate) config_digest: Option<String>,
    pub(crate) policy_revision: Option<String>,
    pub(crate) approval_scope: Option<String>,
}

pub(crate) fn is_mcp_mutation_tool(tool: &ToolSpec) -> bool {
    tool.source == ToolSource::Mcp && tool.permission_level != ToolPermissionLevel::Read
}

fn mcp_mutation_audit_preview(input_json: &str) -> Result<zen_agent_adapters::McpMutationPreview> {
    // Bind both approval and audit to the complete input, but display only sanitized fields.
    let input_digest = build_mcp_mutation_preview(input_json)?.input_digest;
    let sanitized = redact_mcp_mutation_input(input_json)?;
    let mut preview = build_mcp_mutation_preview(&serde_json::to_string(&sanitized)?)?;
    preview.input_digest = input_digest;
    Ok(preview)
}

pub(crate) fn enrich_mcp_mutation_audit_context(
    mut context: McpMutationExecutionAuditContext,
    input_json: &str,
) -> Result<McpMutationExecutionAuditContext> {
    let preview = mcp_mutation_audit_preview(input_json)?;
    context.input_digest = preview.input_digest;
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
        risk_class: audit.risk_class.clone().unwrap_or_else(|| {
            mcp_mutation_risk_class(tool_spec.permission_level.clone()).to_owned()
        }),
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
        mutation_scope: audit.mutation_scope.clone(),
        network_scope: audit.network_scope.clone(),
        config_digest: audit.config_digest.clone(),
        policy_revision: audit.policy_revision.clone(),
        approval_scope: audit.approval_scope.clone(),
        result_summary: None,
    })
}

pub(crate) fn mcp_mutation_reason_code(error: &str) -> &str {
    error
        .split_whitespace()
        .find(|token| token.starts_with("mcp.tool."))
        .unwrap_or("tool_failed")
}

#[allow(dead_code)]
pub(crate) fn build_mcp_mutation_approval_metadata(
    workspace_id: &str,
    normalized_tool_name: &str,
    input_json: &str,
) -> Result<McpMutationApprovalMetadata> {
    build_mcp_mutation_approval_metadata_with_resolution(
        workspace_id,
        normalized_tool_name,
        input_json,
        None,
    )
}

pub(crate) fn build_mcp_mutation_approval_metadata_with_resolution(
    _workspace_id: &str,
    normalized_tool_name: &str,
    input_json: &str,
    grant_resolution: Option<&McpMutationGrantResolution>,
) -> Result<McpMutationApprovalMetadata> {
    let raw_input: serde_json::Value =
        serde_json::from_str(input_json).map_err(|_| anyhow!("mcp.tool.preview_insufficient"))?;
    if !raw_input.is_object() || raw_input.get("mcp_preview").is_some() {
        return Err(anyhow!("mcp.tool.preview_insufficient"));
    }
    let preview = mcp_mutation_audit_preview(input_json)?;
    let (server_id, raw_tool_name) = parse_normalized_mcp_tool_name(normalized_tool_name)?;
    let mcp_grant_binding_digest = grant_resolution
        .and_then(|resolution| resolution.mcp_grant_binding_digest.clone())
        .unwrap_or_else(|| {
            compute_mcp_grant_binding_digest(
                &server_id,
                &raw_tool_name,
                "",
                "",
                "v0.32.0-mcp-stdio-write",
                "",
                "",
            )
        });
    let mcp_approval_binding_digest =
        compute_mcp_approval_binding_digest(&mcp_grant_binding_digest, &preview.input_digest);
    let mutation_scope = grant_resolution.and_then(|resolution| resolution.mutation_scope.clone());
    let network_scope = grant_resolution.and_then(|resolution| resolution.network_scope.clone());
    let risk_class = grant_resolution
        .and_then(|resolution| resolution.risk_class)
        .map(|risk| risk.as_str().to_owned());
    let grant_expires_at = grant_resolution.and_then(|resolution| resolution.expires_at.clone());
    let mut expires_at = OffsetDateTime::now_utc() + time::Duration::minutes(15);
    if let Some(grant_expires_at) = grant_expires_at.as_deref().and_then(|value| {
        OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339).ok()
    }) {
        if grant_expires_at < expires_at {
            expires_at = grant_expires_at;
        }
    }
    Ok(McpMutationApprovalMetadata {
        input_json: input_json.to_owned(),
        binding_digest: mcp_approval_binding_digest.clone(),
        mcp_grant_binding_digest,
        mcp_approval_binding_digest,
        preview_summary_json: preview.summary_json,
        input_digest: preview.input_digest,
        expires_at: format_timestamp_rfc3339(expires_at),
        mutation_scope,
        network_scope,
        risk_class,
        grant_expires_at,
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

#[allow(dead_code)]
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
                        && output
                            .get("interrupted")
                            .and_then(serde_json::Value::as_bool)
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
    match input
        .get("cwd_relative")
        .and_then(serde_json::Value::as_str)
    {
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

    #[test]
    fn mcp_split_digests_and_metadata_never_inject_preview_into_tool_args() -> Result<()> {
        let grant_digest = compute_mcp_grant_binding_digest(
            "doc_writer",
            "write_doc",
            "docs/out",
            "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "v0.32.0-mcp-stdio-write",
            "2030-01-01T00:00:00Z",
            "once_or_session",
        );
        assert!(grant_digest.starts_with("sha256:"));
        assert_ne!(
            grant_digest,
            compute_mcp_grant_binding_digest(
                "doc_writer",
                "write_doc",
                "docs/other",
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "v0.32.0-mcp-stdio-write",
                "2030-01-01T00:00:00Z",
                "once_or_session",
            )
        );
        let resolution = McpMutationGrantResolution {
            verified: true,
            allows_session: true,
            reason: None,
            risk_class: Some(McpToolRiskClass::WriteWorkspace),
            mcp_grant_binding_digest: Some(grant_digest.clone()),
            mcp_approval_binding_digest: None,
            config_digest: Some(
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                    .to_owned(),
            ),
            mutation_scope: Some("docs/out".to_owned()),
            network_scope: None,
            policy_revision: Some("v0.32.0-mcp-stdio-write".to_owned()),
            expires_at: Some("2030-01-01T00:00:00Z".to_owned()),
            max_output_bytes: Some(65_536),
        };
        let input_a = r#"{"path":"a.md","content":"hello"}"#;
        let input_b = r#"{"path":"b.md","content":"hello"}"#;
        let metadata_a = build_mcp_mutation_approval_metadata_with_resolution(
            "default",
            "mcp.doc_writer.write_doc",
            input_a,
            Some(&resolution),
        )?;
        let metadata_b = build_mcp_mutation_approval_metadata_with_resolution(
            "default",
            "mcp.doc_writer.write_doc",
            input_b,
            Some(&resolution),
        )?;
        assert_eq!(metadata_a.mcp_grant_binding_digest, grant_digest);
        assert_eq!(
            metadata_a.mcp_grant_binding_digest,
            metadata_b.mcp_grant_binding_digest
        );
        assert_ne!(
            metadata_a.mcp_approval_binding_digest,
            metadata_b.mcp_approval_binding_digest
        );
        assert_eq!(
            metadata_a.binding_digest,
            metadata_a.mcp_approval_binding_digest
        );
        assert!(!metadata_a.input_json.contains("mcp_preview"));
        assert!(!metadata_b.input_json.contains("mcp_preview"));
        assert_eq!(metadata_a.input_json, input_a);
        let parsed_a: serde_json::Value = serde_json::from_str(&metadata_a.input_json)?;
        assert_eq!(
            parsed_a,
            serde_json::from_str::<serde_json::Value>(input_a)?
        );
        let secret_input = r#"{"path":"docs/out/secret.md","content":"keep","token":"ACCESS_TOKEN_SENTINEL","client_secret":"SECRET_SENTINEL"}"#;
        let secret_metadata = build_mcp_mutation_approval_metadata_with_resolution(
            "default",
            "mcp.doc_writer.write_doc",
            secret_input,
            Some(&resolution),
        )?;
        assert_eq!(secret_metadata.input_json, secret_input);
        let audit = enrich_mcp_mutation_audit_context(
            McpMutationExecutionAuditContext {
                approval_request_id: "approval".into(),
                approval_binding_digest: secret_metadata.binding_digest.clone(),
                preview_summary_json: String::new(),
                input_digest: String::new(),
                rollback_hint: None,
                mutation_scope: resolution.mutation_scope.clone(),
                risk_class: resolution.risk_class.map(|risk| risk.as_str().to_owned()),
                network_scope: resolution.network_scope.clone(),
                config_digest: resolution.config_digest.clone(),
                policy_revision: resolution.policy_revision.clone(),
                approval_scope: Some("once".into()),
            },
            secret_input,
        )?;
        assert_eq!(audit.input_digest, secret_metadata.input_digest);
        assert_eq!(
            audit.preview_summary_json,
            secret_metadata.preview_summary_json
        );
        assert!(!secret_metadata
            .preview_summary_json
            .contains("ACCESS_TOKEN_SENTINEL"));
        assert!(!secret_metadata
            .preview_summary_json
            .contains("SECRET_SENTINEL"));
        assert!(build_mcp_mutation_approval_metadata_with_resolution(
            "default",
            "mcp.doc_writer.write_doc",
            r#"{"path":"a.md","mcp_preview":{"input_digest":"forged"}}"#,
            Some(&resolution),
        )
        .is_err());
        Ok(())
    }
}
