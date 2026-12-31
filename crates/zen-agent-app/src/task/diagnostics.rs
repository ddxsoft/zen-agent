use std::collections::{BTreeMap, BTreeSet};

use zen_agent_domain::{
    ChannelPromptEvidenceRecordedPayload, DraftFollowUpResumeCreatedPayload,
    ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleReasonCode,
    LocalExecutableSourceSnapshot, RuntimeEventKind, RuntimeEventRecord, ToolSpec,
};
use zen_agent_ports::ToolRegistryConflict;

use crate::mcp::diagnostics::{
    build_mcp_runtime_diagnostics_snapshot, build_mcp_runtime_diagnostics_snapshot_from_input,
    McpRuntimeDiagnosticsInput,
};
use crate::task::{
    snapshot::{
        ApprovalRequestSnapshot, BackgroundJobSnapshot, ExecutableSourceDiagnosticsSnapshot,
        TaskDiagnosticsSnapshot, TaskEventDeltaSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
        ToolDiagnosticsEntrySnapshot, ToolDiagnosticsSnapshot, ToolRegistryConflictSnapshot,
    },
    workflow::visible_tools::{VisibleToolDecision, VisibleToolResolution, VISIBLE},
};
use crate::{ChannelPromptEvidenceSnapshot, DraftFollowUpResumeSnapshot};

// Only the diagnostic copies are changed. The approval screen and transcript
// continue to read the complete records through their own queries.
pub(crate) fn redact_diagnostic_payloads(
    task: Option<&mut TaskRuntimeSnapshot>,
    approval: Option<&mut ApprovalRequestSnapshot>,
    jobs: &mut [BackgroundJobSnapshot],
) {
    if let Some(task) = task {
        task.input_text = "[redacted]".to_owned();
    }
    for job in jobs {
        job.payload_json = "{}".to_owned();
        job.output_json = None;
    }
    if let Some(approval) = approval {
        // Scoped reason codes and a server-produced tool name are safe.
        // The operator-facing action can contain arbitrary prompt or query text.
        approval.requested_action = match approval.sandbox_approval.take() {
            Some(protocol) => {
                let action = protocol.execution_summary.safe_action;
                if action
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                {
                    action
                } else {
                    "[redacted]".to_owned()
                }
            }
            None => {
                approval.reason.clear();
                "[redacted]".to_owned()
            }
        };
        approval.operator_explanation = None;
        approval.resolution_note = None;
        approval.safety_context = None;
        approval.approval_pattern_key = None;
        approval.cwd_relative = None;
    }
}

pub(crate) fn build_task_diagnostics_snapshot(
    mut task: TaskRuntimeSnapshot,
    mut latest_approval: Option<ApprovalRequestSnapshot>,
    mut background_jobs: Vec<BackgroundJobSnapshot>,
    mut tool_calls: Vec<ToolCallSnapshot>,
    mut task_events: Vec<TaskEventDeltaSnapshot>,
    session_runtime_events: &[RuntimeEventRecord],
) -> TaskDiagnosticsSnapshot {
    redact_diagnostic_payloads(
        Some(&mut task),
        latest_approval.as_mut(),
        &mut background_jobs,
    );
    for call in &mut tool_calls {
        call.output_json = None;
    }
    for event in &mut task_events {
        if event.event_kind == zen_agent_domain::TaskEventKind::TaskCreated.as_str() {
            event.payload_json = r#"{"input_text":"[redacted]"}"#.to_owned();
        }
    }
    let channel_prompt_evidence =
        latest_channel_prompt_evidence(session_runtime_events, Some(&task.task_id));
    let draft_follow_up_resume =
        latest_draft_follow_up_resume(session_runtime_events, Some(&task.task_id));
    let latest_failure_chain = build_task_latest_failure_chain(&task, &tool_calls);
    let latest_stuck_reason =
        build_latest_stuck_reason(latest_approval.as_ref(), Some(&task), None);

    TaskDiagnosticsSnapshot {
        task,
        latest_approval,
        background_jobs,
        tool_calls,
        task_events,
        channel_prompt_evidence,
        draft_follow_up_resume,
        latest_failure_chain,
        latest_stuck_reason,
        latest_recovery_path: None,
        latest_replay_rebuild_source: None,
    }
}

pub(crate) fn latest_channel_prompt_evidence(
    events: &[RuntimeEventRecord],
    task_id: Option<&str>,
) -> Option<ChannelPromptEvidenceSnapshot> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ChannelPromptEvidenceRecorded {
            return None;
        }
        let payload: ChannelPromptEvidenceRecordedPayload =
            serde_json::from_str(&event.payload_json).ok()?;
        if task_id.is_some_and(|expected| payload.task_id != expected) {
            return None;
        }
        Some(ChannelPromptEvidenceSnapshot {
            task_id: payload.task_id,
            channel_trace_id: payload.channel_trace_id,
            adapter_id: payload.adapter_id,
            channel_kind: payload.channel_kind,
            risk_class: payload.risk_class,
            external_message_id: payload.external_message_id,
            external_thread_id: payload.external_thread_id,
            external_user_id: payload.external_user_id,
            identity_binding_id: payload.identity_binding_id,
            thread_binding_id: payload.thread_binding_id,
            binding_state: payload.binding_state,
            attachment_skipped_reason: payload.attachment_skipped_reason,
            ingress_diagnostic_id: payload.ingress_diagnostic_id,
            source_ingress_event_id: payload.source_ingress_event_id,
            delivery_target: payload.delivery_target,
        })
    })
}

pub(crate) fn latest_draft_follow_up_resume(
    events: &[RuntimeEventRecord],
    draft_task_id: Option<&str>,
) -> Option<DraftFollowUpResumeSnapshot> {
    events
        .iter()
        .rev()
        .find_map(|event| match event.event_kind {
            RuntimeEventKind::DraftFollowUpResumeCreated => {
                let payload: DraftFollowUpResumeCreatedPayload =
                    serde_json::from_str(&event.payload_json).ok()?;
                if draft_task_id.is_some_and(|expected| payload.draft_task_id != expected) {
                    return None;
                }
                Some(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: payload.follow_up_task_id,
                    goal_id: payload.goal_id,
                    source_session_id: payload.source_session_id,
                    draft_task_id: payload.draft_task_id,
                    status: "DRAFT_CREATED".to_owned(),
                    autonomy_decision_kind: payload.autonomy_decision_kind,
                    blocked_reason: String::new(),
                    delegation_scope_id: payload.delegation_scope_id.unwrap_or_default(),
                    channel_adapter_id: payload.channel_adapter_id.unwrap_or_default(),
                    external_thread_id: payload.external_thread_id.unwrap_or_default(),
                    source_channel_message_id: payload
                        .source_channel_message_id
                        .unwrap_or_default(),
                    trigger_evidence: payload.trigger_evidence,
                })
            }
            _ => None,
        })
}

fn build_task_latest_failure_chain(
    task: &TaskRuntimeSnapshot,
    tool_calls: &[ToolCallSnapshot],
) -> Option<String> {
    tool_calls
        .iter()
        .rev()
        .find(|call| call.lifecycle_state == "FAILED")
        .map(|call| {
            format!(
                "latest_failure_chain: latest tool: {} outcome=FAILED",
                call.tool_name
            )
        })
        .or_else(|| {
            (task.lifecycle_state == "FAILED")
                .then(|| "latest_failure_chain: task_state=FAILED".to_owned())
        })
}

pub(crate) fn build_latest_stuck_reason(
    latest_approval: Option<&ApprovalRequestSnapshot>,
    latest_task: Option<&TaskRuntimeSnapshot>,
    latest_background_job: Option<&BackgroundJobSnapshot>,
) -> Option<String> {
    if let Some(approval) = latest_approval.filter(|approval| approval.approval_state == "PENDING")
    {
        return Some(format!(
            "latest_stuck_reason: waiting_approval approval_state={}",
            approval.approval_state
        ));
    }
    if let Some(job) = latest_background_job
        .filter(|job| matches!(job.lifecycle_state.as_str(), "SCHEDULED" | "RUNNING"))
    {
        return Some(format!(
            "latest_stuck_reason: background_job job_state={}",
            job.lifecycle_state
        ));
    }
    latest_task.and_then(|task| match task.lifecycle_state.as_str() {
        "CANCELED" => Some("latest_stuck_reason: task_state=CANCELED".to_owned()),
        _ => None,
    })
}

#[cfg(test)]
pub(crate) fn build_tool_diagnostics_snapshot(
    registered_tools: Vec<ToolSpec>,
    visible_resolution: VisibleToolResolution,
    conflicts: Vec<ToolRegistryConflict>,
) -> ToolDiagnosticsSnapshot {
    build_tool_diagnostics_snapshot_with_runtime_evidence(
        registered_tools,
        visible_resolution,
        conflicts,
        McpRuntimeDiagnosticsInput::default(),
        Vec::new(),
        Vec::new(),
    )
}

pub(crate) fn build_tool_diagnostics_snapshot_with_runtime_evidence(
    registered_tools: Vec<ToolSpec>,
    visible_resolution: VisibleToolResolution,
    conflicts: Vec<ToolRegistryConflict>,
    mut mcp_evidence: McpRuntimeDiagnosticsInput,
    executable_sources: Vec<LocalExecutableSourceSnapshot>,
    executable_lifecycle_evidence: Vec<ExecutableSourceLifecycleEvidence>,
) -> ToolDiagnosticsSnapshot {
    let decisions = visible_resolution
        .decisions
        .into_iter()
        .map(|decision| (decision.tool_name.clone(), decision))
        .collect::<BTreeMap<_, _>>();
    let visible_names = visible_resolution
        .visible_tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<BTreeSet<_>>();
    let toolsets = registered_tools
        .iter()
        .map(|tool| tool.toolset.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    mcp_evidence.registered_tools = registered_tools.clone();
    mcp_evidence.conflicts = conflicts.clone();
    let mcp_runtime = build_mcp_runtime_diagnostics_snapshot_from_input(mcp_evidence)
        .or_else(|| build_mcp_runtime_diagnostics_snapshot(&registered_tools, &conflicts));

    let tools = registered_tools
        .into_iter()
        .map(|tool| {
            let tool_name = tool.name.clone();
            let decision =
                decisions
                    .get(&tool_name)
                    .cloned()
                    .unwrap_or_else(|| VisibleToolDecision {
                        tool_name: tool_name.clone(),
                        reason_code: VISIBLE.to_owned(),
                        reason: "tool is model-visible".to_owned(),
                    });
            ToolDiagnosticsEntrySnapshot {
                name: tool_name.clone(),
                description: tool.description,
                source: tool.source.as_str().to_owned(),
                category: tool.category.as_str().to_owned(),
                scope: tool.scope.as_str().to_owned(),
                permission_level: tool.permission_level.as_str().to_owned(),
                toolset: tool.toolset,
                required_sandbox_capabilities: tool.required_sandbox_capabilities,
                requires_approval_hint: tool.requires_approval_hint,
                availability: tool.availability.as_str().to_owned(),
                is_high_frequency: tool.is_high_frequency,
                max_result_bytes: tool.max_result_bytes.map(|value| value as u32),
                default_compaction_rule: tool.default_compaction_rule,
                concurrency_safe: tool.concurrency_safe,
                model_visible: visible_names.contains(&tool_name),
                visibility_reason_code: decision.reason_code,
                visibility_reason: decision.reason,
            }
        })
        .collect::<Vec<_>>();
    let executable_source_diagnostics = build_executable_source_diagnostics_snapshots(
        executable_sources,
        &conflicts,
        executable_lifecycle_evidence,
    );
    let conflict_snapshots = conflicts
        .clone()
        .into_iter()
        .map(|conflict| ToolRegistryConflictSnapshot {
            tool_name: conflict.tool_name,
            source_names: conflict.source_names,
            reason: conflict.reason,
        })
        .collect::<Vec<_>>();

    ToolDiagnosticsSnapshot {
        registered_tool_count: tools.len() as u32,
        visible_tool_count: visible_names.len() as u32,
        conflict_count: conflict_snapshots.len() as u32,
        toolsets,
        tools,
        conflicts: conflict_snapshots,
        executable_sources: executable_source_diagnostics,
        mcp_runtime,
    }
}

pub(crate) fn build_executable_source_diagnostics_snapshots(
    sources: Vec<LocalExecutableSourceSnapshot>,
    conflicts: &[ToolRegistryConflict],
    lifecycle_evidence: Vec<ExecutableSourceLifecycleEvidence>,
) -> Vec<ExecutableSourceDiagnosticsSnapshot> {
    let lifecycle_by_source = lifecycle_evidence
        .into_iter()
        .map(|evidence| {
            (
                (evidence.source_kind.clone(), evidence.source_id.clone()),
                evidence,
            )
        })
        .collect::<BTreeMap<_, _>>();
    sources
        .into_iter()
        .map(|source| {
            let source_kind = source.source_kind.as_str().to_owned();
            let source_id = source.source_id.clone();
            let lifecycle = lifecycle_by_source.get(&(source_kind.clone(), source_id.clone()));
            let recoverable = lifecycle
                .map(|evidence| {
                    evidence.reason_code
                        == ExecutableSourceLifecycleReasonCode::RuntimeDegraded.as_str()
                })
                .unwrap_or(false);
            let normalized_tool_names = source
                .tools
                .iter()
                .map(|tool| tool.normalized_tool_name.clone())
                .collect::<Vec<_>>();
            let conflict_tool_names = conflicts
                .iter()
                .filter(|conflict| normalized_tool_names.contains(&conflict.tool_name))
                .map(|conflict| conflict.tool_name.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let conflict_source_names = conflicts
                .iter()
                .filter(|conflict| normalized_tool_names.contains(&conflict.tool_name))
                .flat_map(|conflict| conflict.source_names.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let required_env_names = source
                .tools
                .iter()
                .flat_map(|tool| tool.required_env_names.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let required_config_keys = source
                .tools
                .iter()
                .flat_map(|tool| tool.required_config_keys.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let latest_runtime = source
                .tools
                .iter()
                .find_map(|tool| tool.runtime_resolution.as_ref());

            ExecutableSourceDiagnosticsSnapshot {
                source_kind,
                source_id,
                source_version: source.source_version,
                display_name: source.display_name,
                enabled: source.enabled,
                state: source.state.as_str().to_owned(),
                reason_code: source.reason_code.as_str().to_owned(),
                trust_policy_ref: source.trust_policy_ref,
                required_sandbox_capabilities: source.required_sandbox_capabilities,
                requires_approval_count: source.requires_approval_count as u32,
                tool_count: source.tool_count as u32,
                normalized_tool_names,
                required_env_names,
                required_config_keys,
                conflict_tool_names,
                conflict_source_names,
                lifecycle_state: lifecycle.map(|evidence| evidence.next_state.clone()),
                latest_lifecycle_reason_code: lifecycle
                    .map(|evidence| evidence.reason_code.clone()),
                latest_lifecycle_reason: lifecycle.map(|evidence| evidence.reason.clone()),
                recoverable,
                rollback_posture: lifecycle
                    .map(|evidence| evidence.rollback_posture.clone())
                    .unwrap_or_else(|| "none".to_owned()),
                latest_runtime_kind: latest_runtime
                    .map(|runtime| runtime.runtime_kind.as_str().to_owned()),
                latest_runtime_source: latest_runtime
                    .map(|runtime| runtime.source.as_str().to_owned()),
                latest_runtime_state: latest_runtime
                    .map(|runtime| runtime.state.as_str().to_owned()),
                latest_runtime_version: latest_runtime
                    .and_then(|runtime| runtime.resolved_version.clone()),
                latest_runtime_path_label: latest_runtime
                    .and_then(|runtime| runtime.path_label.clone()),
                latest_runtime_reason_code: latest_runtime
                    .map(|runtime| runtime.reason_code.as_str().to_owned()),
                next_action: lifecycle
                    .and_then(|evidence| evidence.next_action.clone())
                    .or(source.next_action),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use zen_agent_domain::{
        ToolCategory, ToolInputSchema, ToolPermissionLevel, ToolScope, ToolSpec,
    };
    use zen_agent_ports::ToolRegistryConflict;

    use crate::task::workflow::visible_tools::{
        resolve_visible_tools, VisibleToolResolverContext, FILTERED_SCOPE, VISIBLE,
    };

    use super::build_tool_diagnostics_snapshot;

    fn tool(name: &str) -> ToolSpec {
        ToolSpec::native(
            name,
            "Test tool",
            ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
        )
    }

    #[test]
    fn tool_diagnostics_projects_registered_visible_and_filtered_tools() {
        let registered = vec![
            tool("native.echo").with_toolset("core"),
            tool("native.internal").with_scope(ToolScope::InternalOnly),
        ];
        let resolution =
            resolve_visible_tools(registered.clone(), VisibleToolResolverContext::default());

        let snapshot = build_tool_diagnostics_snapshot(registered, resolution, Vec::new());

        assert_eq!(snapshot.registered_tool_count, 2);
        assert_eq!(snapshot.visible_tool_count, 1);
        assert_eq!(snapshot.conflict_count, 0);
        assert_eq!(snapshot.mcp_runtime, None);
        assert_eq!(snapshot.toolsets, vec!["core"]);
        assert_eq!(snapshot.tools[0].name, "native.echo");
        assert_eq!(snapshot.tools[0].visibility_reason_code, VISIBLE);
        assert!(snapshot.tools[0].model_visible);
        assert_eq!(snapshot.tools[1].name, "native.internal");
        assert_eq!(snapshot.tools[1].visibility_reason_code, FILTERED_SCOPE);
        assert!(!snapshot.tools[1].model_visible);
    }

    #[test]
    fn tool_diagnostics_projects_metadata_and_conflicts() {
        let registered = vec![tool("native.fs.read")
            .with_category(ToolCategory::Filesystem)
            .with_permission_level(ToolPermissionLevel::Read)
            .with_toolset("filesystem")
            .with_required_sandbox_capabilities(vec!["workspace_read".to_owned()])
            .with_requires_approval_hint(false)];
        let resolution = resolve_visible_tools(
            registered.clone(),
            VisibleToolResolverContext {
                sandbox_capabilities: vec!["workspace_read".to_owned()],
                ..VisibleToolResolverContext::default()
            },
        );
        let conflicts = vec![ToolRegistryConflict {
            tool_name: "native.echo".to_owned(),
            source_names: vec!["static_native".to_owned(), "legacy".to_owned()],
            reason: "duplicate tool name".to_owned(),
        }];

        let snapshot = build_tool_diagnostics_snapshot(registered, resolution, conflicts);

        assert_eq!(snapshot.conflict_count, 1);
        assert_eq!(snapshot.conflicts[0].tool_name, "native.echo");
        let fs = &snapshot.tools[0];
        assert_eq!(fs.category, "filesystem");
        assert_eq!(fs.permission_level, "read");
        assert_eq!(fs.toolset, "filesystem");
        assert_eq!(fs.required_sandbox_capabilities, vec!["workspace_read"]);
        assert_eq!(fs.source, "static_builtin");
        assert_eq!(fs.availability, "available");
    }

    #[test]
    fn tool_diagnostics_projects_mcp_runtime_summary() {
        let registered = vec![
            tool("mcp.docs.search_docs").with_backend(zen_agent_domain::ToolBackend::McpStdio)
        ];
        let resolution = resolve_visible_tools(
            registered.clone(),
            VisibleToolResolverContext {
                sandbox_capabilities: vec!["mcp_stdio".to_owned()],
                ..VisibleToolResolverContext::default()
            },
        );

        let snapshot = build_tool_diagnostics_snapshot(registered, resolution, Vec::new());

        let mcp = snapshot.mcp_runtime.expect("mcp diagnostics");
        assert_eq!(mcp.configured_server_count, 1);
        assert_eq!(mcp.active_connection_count, 1);
        assert_eq!(mcp.servers[0].server_id, "docs");
        assert_eq!(mcp.servers[0].tool_count, 1);
    }
}
