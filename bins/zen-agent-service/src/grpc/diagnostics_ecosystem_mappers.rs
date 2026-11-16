#[allow(unused_imports)]
use super::*;

pub(super) fn map_task_snapshot(task: zen_agent_app::TaskRuntimeSnapshot) -> TaskSnapshot {
    TaskSnapshot {
        task_id: task.task_id,
        session_id: task.session_id,
        lifecycle_state: task.lifecycle_state,
        workspace_id: task.workspace_id,
        input_text: task.input_text,
        task_event_count: task.task_event_count as u64,
        last_event_type: task.last_event_type.unwrap_or_default(),
        latest_approval_request_id: task.latest_approval_request_id.unwrap_or_default(),
        latest_approval_request_state: task.latest_approval_request_state.unwrap_or_default(),
        latest_background_job_id: task.latest_background_job_id.unwrap_or_default(),
        latest_background_job_state: task.latest_background_job_state.unwrap_or_default(),
    }
}

pub(super) fn map_task_graph_child_diagnostics_snapshot(
    child: zen_agent_app::TaskGraphChildDiagnosticsSnapshot,
) -> TaskGraphChildDiagnosticsSnapshot {
    TaskGraphChildDiagnosticsSnapshot {
        task_id: child.task_id,
        lifecycle_state: child.lifecycle_state,
        relationship_kind: child.relationship_kind,
        propagation_policy: child.propagation_policy,
        operator_reason: child.operator_reason,
        progress_state: child.progress_state,
    }
}

pub(super) fn map_task_graph_diagnostics_snapshot(
    graph: zen_agent_app::TaskGraphDiagnosticsSnapshot,
) -> TaskGraphDiagnosticsSnapshot {
    TaskGraphDiagnosticsSnapshot {
        root_task_id: graph.root_task_id,
        inspected_task_id: graph.inspected_task_id,
        parent_task_id: graph.parent_task_id.unwrap_or_default(),
        graph_depth: graph.graph_depth,
        child_count: graph.child_count as u64,
        running_child_count: graph.running_child_count as u64,
        completed_child_count: graph.completed_child_count as u64,
        failed_child_count: graph.failed_child_count as u64,
        canceled_child_count: graph.canceled_child_count as u64,
        waiting_approval_child_count: graph.waiting_approval_child_count as u64,
        progress_state: graph.progress_state,
        parent_propagation_state: graph.parent_propagation_state,
        resume_readiness: graph.resume_readiness,
        latest_child_failure: graph.latest_child_failure.unwrap_or_default(),
        latest_child_approval: graph.latest_child_approval.unwrap_or_default(),
        children: graph
            .children
            .into_iter()
            .map(map_task_graph_child_diagnostics_snapshot)
            .collect(),
        redaction_marker: graph.redaction_marker,
    }
}

pub(super) fn map_task_graph_resume_projection_snapshot(
    projection: zen_agent_app::TaskGraphResumeProjectionSnapshot,
) -> TaskGraphResumeProjectionSnapshot {
    TaskGraphResumeProjectionSnapshot {
        parent_task_id: projection.parent_task_id,
        progress_state: projection.progress_state,
        completed_child_count: projection.completed_child_count as u64,
        failed_child_count: projection.failed_child_count as u64,
        canceled_child_count: projection.canceled_child_count as u64,
        child_completion_summary: projection.child_completion_summary,
        child_failure_summary: projection.child_failure_summary,
        bounded_output_summary: projection.bounded_output_summary,
        redaction_marker: projection.redaction_marker,
    }
}

pub(super) fn map_delegated_task_scope_snapshot(
    scope: zen_agent_domain::DelegatedTaskScope,
) -> ProtoDelegatedTaskScopeSnapshot {
    ProtoDelegatedTaskScopeSnapshot {
        workspace_id: scope.workspace_id,
        session_id: scope.session_id.0.to_string(),
        goal: scope.goal,
        input_summary: scope.input_summary,
        allowed_toolsets: scope.allowed_toolsets,
        denied_toolsets: scope.denied_toolsets,
        allowed_tools: scope.allowed_tools,
        sandbox_capabilities: scope.sandbox_capabilities,
        budget_cap_units: scope.budget_cap_units,
        approval_posture: scope.approval_posture,
        skill_attachment_policy: scope.skill_attachment_policy,
        memory_context_policy: scope.memory_context_policy,
        operator_reason: scope.operator_reason,
        redaction_marker: scope.redaction_marker,
    }
}

pub(super) fn map_delegated_task_plan_snapshot(
    plan: zen_agent_app::DelegatedTaskPlanSnapshot,
) -> ProtoDelegatedTaskPlanSnapshot {
    ProtoDelegatedTaskPlanSnapshot {
        plan_id: plan.plan_id,
        parent_task_id: plan.parent_task_id,
        state: plan.state,
        scope: Some(map_delegated_task_scope_snapshot(plan.scope)),
        propagation_policy: plan.propagation_policy,
        review_reason: plan.review_reason,
        child_task_id: plan.child_task_id.unwrap_or_default(),
        redaction_marker: plan.redaction_marker,
    }
}

pub(super) fn map_session_snapshot(session: zen_agent_app::SessionRuntimeSnapshot) -> GetSessionReply {
    GetSessionReply {
        session_id: session.session_id,
        lifecycle_state: session.lifecycle_state,
        workspace_id: session.workspace_id,
        runtime_event_count: session.runtime_event_count as u64,
        last_event_type: session.last_event_type.unwrap_or_default(),
        latest_task_id: session.latest_task_id.unwrap_or_default(),
        latest_task_lifecycle_state: session.latest_task_lifecycle_state.unwrap_or_default(),
        latest_approval_request_id: session.latest_approval_request_id.unwrap_or_default(),
        latest_approval_request_state: session.latest_approval_request_state.unwrap_or_default(),
        latest_background_job_id: session.latest_background_job_id.unwrap_or_default(),
        latest_background_job_state: session.latest_background_job_state.unwrap_or_default(),
        authorization_root: session.authorization_root.to_string_lossy().to_string(),
        working_directory: session.working_directory.to_string_lossy().to_string(),
    }
}

pub(super) fn map_channel_identity_binding_snapshot(
    binding: zen_agent_app::ChannelIdentityBindingSnapshot,
) -> zen_agent_proto::control::ChannelIdentityBindingSnapshot {
    zen_agent_proto::control::ChannelIdentityBindingSnapshot {
        identity_binding_id: binding.identity_binding_id,
        adapter_id: binding.adapter_id,
        external_user_id: binding.external_user_id,
        state: binding.state,
        workspace_id: binding.workspace_id,
    }
}

pub(super) fn map_channel_thread_binding_snapshot(
    binding: zen_agent_app::ChannelThreadBindingSnapshot,
) -> zen_agent_proto::control::ChannelThreadBindingSnapshot {
    zen_agent_proto::control::ChannelThreadBindingSnapshot {
        thread_binding_id: binding.thread_binding_id,
        adapter_id: binding.adapter_id,
        external_thread_id: binding.external_thread_id,
        session_id: binding.session_id,
        state: binding.state,
    }
}
pub(super) fn map_channel_pairing_snapshot(
    snapshot: zen_agent_app::ChannelPairingSnapshot,
) -> zen_agent_proto::control::ChannelPairingChallengeSnapshot {
    zen_agent_proto::control::ChannelPairingChallengeSnapshot {
        pairing_challenge_id: snapshot.pairing_challenge_id,
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        external_user_summary: snapshot.external_user_summary,
        external_thread_summary: snapshot.external_thread_summary,
        state: snapshot.state,
        attempt_count: snapshot.attempt_count,
        max_attempts: snapshot.max_attempts,
        expires_at: snapshot.expires_at,
        created_at: snapshot.created_at,
        consumed_at: snapshot.consumed_at,
        binding_decision_id: snapshot.binding_decision_id,
        egress_event_id: snapshot.egress_event_id,
        delivery_attempt_id: snapshot.delivery_attempt_id,
        disposition: snapshot.disposition,
        reason_code: snapshot.reason_code,
        response_queue_failed: snapshot.response_queue_failed,
    }
}

pub(super) fn map_channel_trace_snapshot(
    snapshot: zen_agent_app::ChannelTraceSnapshot,
) -> zen_agent_proto::control::ChannelTraceSnapshot {
    zen_agent_proto::control::ChannelTraceSnapshot {
        trace_state: snapshot.trace_state,
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        ingress_disposition: snapshot.ingress_disposition,
        binding_decision_kind: snapshot.binding_decision_kind,
        binding_reason_summary: snapshot.binding_reason_summary,
        session_id_summary: snapshot.session_id_summary,
        task_id_summary: snapshot.task_id_summary,
        command_outcome: snapshot.command_outcome,
        pairing_outcome: snapshot.pairing_outcome,
        egress_event_id: snapshot.egress_event_id,
        delivery_attempt_id: snapshot.delivery_attempt_id,
        delivery_state: snapshot.delivery_state,
        governance_reason_code: snapshot.governance_reason_code,
        provider_message_id_summary: snapshot.provider_message_id_summary,
        adapter_payload_hash: snapshot.adapter_payload_hash,
        created_at: snapshot.created_at,
        ingress_recorded_at: snapshot.ingress_recorded_at,
        binding_decided_at: snapshot.binding_decided_at,
        egress_created_at: snapshot.egress_created_at,
        delivery_updated_at: snapshot.delivery_updated_at,
    }
}

pub(super) fn map_channel_trace_list_item_snapshot(
    snapshot: zen_agent_app::ChannelTraceListItemSnapshot,
) -> zen_agent_proto::control::ChannelTraceListItemSnapshot {
    zen_agent_proto::control::ChannelTraceListItemSnapshot {
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        ingress_disposition: snapshot.ingress_disposition,
        delivery_state: snapshot.delivery_state,
        created_at: snapshot.created_at,
        updated_at: snapshot.updated_at,
    }
}
pub(super) fn map_channel_snapshot(channel: zen_agent_app::ChannelSnapshot) -> ProtoChannelSnapshot {
    ProtoChannelSnapshot {
        adapter_id: channel.adapter_id,
        kind: channel.kind,
        state: channel.state,
        risk_class: channel.risk_class,
        capabilities: channel.capabilities,
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }
}

pub(super) fn map_channel_binding_decision_snapshot(
    decision: zen_agent_app::ChannelBindingDecisionSnapshot,
) -> ChannelBindingDecisionSnapshot {
    ChannelBindingDecisionSnapshot {
        binding_decision_id: decision.binding_decision_id,
        adapter_id: decision.adapter_id,
        external_user_id: decision.external_user_id,
        external_thread_id: decision.external_thread_id,
        decision_kind: decision.decision_kind,
        reason: decision.reason,
        operator_id: decision.operator_id,
        created_at: decision.created_at,
        channel_trace_id: None,
    }
}

pub(super) fn map_channel_ingress_diagnostic_snapshot(
    diagnostic: zen_agent_app::ChannelIngressDiagnosticSnapshot,
) -> ChannelIngressDiagnosticSnapshot {
    ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: diagnostic.ingress_diagnostic_id,
        adapter_id: diagnostic.adapter_id,
        external_message_id: diagnostic.external_message_id,
        external_thread_id: diagnostic.external_thread_id,
        external_user_id: diagnostic.external_user_id,
        binding_state: diagnostic.binding_state,
        duplicate_reason: diagnostic.duplicate_reason.unwrap_or_default(),
        out_of_order_reason: diagnostic.out_of_order_reason.unwrap_or_default(),
        attachment_skipped_reason: diagnostic.attachment_skipped_reason.unwrap_or_default(),
        payload_hash: diagnostic.payload_hash,
        cursor: diagnostic.cursor,
        received_at: diagnostic.received_at,
        normalized_at: diagnostic.normalized_at,
        binding_decision_id: diagnostic.binding_decision_id.unwrap_or_default(),
        channel_trace_id: diagnostic.channel_trace_id,
    }
}

pub(super) fn map_channel_prompt_evidence_snapshot(
    snapshot: zen_agent_app::ChannelPromptEvidenceSnapshot,
) -> ChannelPromptEvidenceSnapshot {
    ChannelPromptEvidenceSnapshot {
        task_id: snapshot.task_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        risk_class: snapshot.risk_class,
        external_message_id: snapshot.external_message_id,
        external_thread_id: snapshot.external_thread_id,
        external_user_id: snapshot.external_user_id,
        identity_binding_id: snapshot.identity_binding_id.unwrap_or_default(),
        thread_binding_id: snapshot.thread_binding_id.unwrap_or_default(),
        binding_state: snapshot.binding_state,
        attachment_skipped_reason: snapshot.attachment_skipped_reason.unwrap_or_default(),
        ingress_diagnostic_id: snapshot.ingress_diagnostic_id.unwrap_or_default(),
        source_ingress_event_id: snapshot.source_ingress_event_id.unwrap_or_default(),
        delivery_target: snapshot.delivery_target.unwrap_or_default(),
    }
}

pub(super) fn map_draft_follow_up_resume_snapshot(
    snapshot: zen_agent_app::DraftFollowUpResumeSnapshot,
) -> DraftFollowUpResumeSnapshot {
    DraftFollowUpResumeSnapshot {
        follow_up_task_id: snapshot.follow_up_task_id,
        goal_id: snapshot.goal_id,
        source_session_id: snapshot.source_session_id,
        draft_task_id: snapshot.draft_task_id,
        status: snapshot.status,
        autonomy_decision_kind: snapshot.autonomy_decision_kind,
        blocked_reason: snapshot.blocked_reason,
        delegation_scope_id: snapshot.delegation_scope_id,
        channel_adapter_id: snapshot.channel_adapter_id,
        external_thread_id: snapshot.external_thread_id,
        source_channel_message_id: snapshot.source_channel_message_id,
        trigger_evidence: snapshot.trigger_evidence,
    }
}

pub(super) fn map_stewardship_goal_snapshot(
    goal: zen_agent_app::StewardshipGoalSnapshot,
) -> ProtoStewardshipGoalSnapshot {
    ProtoStewardshipGoalSnapshot {
        goal_id: goal.goal_id,
        workspace_id: goal.workspace_id,
        title: goal.title,
        success_criteria: goal.success_criteria,
        stewardship_scope: goal.stewardship_scope,
        state: goal.state,
        close_reason: goal.close_reason,
        created_at: goal.created_at,
        updated_at: goal.updated_at,
    }
}

pub(super) fn map_follow_up_snapshot(
    follow_up: zen_agent_app::FollowUpTaskSnapshot,
) -> ProtoFollowUpTaskSnapshot {
    ProtoFollowUpTaskSnapshot {
        follow_up_task_id: follow_up.follow_up_task_id,
        goal_id: follow_up.goal_id,
        session_id: follow_up.session_id,
        action_summary: follow_up.action_summary,
        state: follow_up.state,
        ready_reason: follow_up.ready_reason,
        cancel_reason: follow_up.cancel_reason,
        created_at: follow_up.created_at,
        updated_at: follow_up.updated_at,
    }
}

pub(super) fn map_watch_trigger_snapshot(
    trigger: zen_agent_app::WatchTriggerSnapshot,
) -> ProtoWatchTriggerSnapshot {
    ProtoWatchTriggerSnapshot {
        watch_trigger_id: trigger.watch_trigger_id,
        goal_id: trigger.goal_id,
        follow_up_task_id: trigger.follow_up_task_id,
        kind: trigger.kind,
        state: trigger.state,
        due_at: trigger.due_at.unwrap_or_default(),
        channel_adapter_id: trigger.channel_adapter_id,
        external_thread_id: trigger.external_thread_id,
        task_id: trigger.task_id.unwrap_or_default(),
        fire_reason: trigger.fire_reason,
        cancel_reason: trigger.cancel_reason,
        created_at: trigger.created_at,
        updated_at: trigger.updated_at,
        origin_schedule_intent_id: trigger.origin_schedule_intent_id.unwrap_or_default(),
        recurrence_summary: trigger.recurrence_summary,
        timezone: trigger.timezone,
        next_due_at: trigger.next_due_at.unwrap_or_default(),
        last_fired_at: trigger.last_fired_at.unwrap_or_default(),
        run_count: trigger.run_count,
        failure_count: trigger.failure_count,
        scheduler_gate_policy: trigger.scheduler_gate_policy,
        scheduler_gate_reason: trigger.scheduler_gate_reason.unwrap_or_default(),
        pause_reason: trigger.pause_reason,
        degraded_reason: trigger.degraded_reason,
    }
}

pub(super) fn map_schedule_intent_snapshot(
    intent: zen_agent_app::ScheduleIntentSnapshot,
) -> ProtoScheduleIntentSnapshot {
    ProtoScheduleIntentSnapshot {
        schedule_intent_id: intent.schedule_intent_id,
        workspace_id: intent.workspace_id,
        goal_id: intent.goal_id,
        goal_proposal: intent.goal_proposal,
        action_summary: intent.action_summary,
        recurrence_kind: intent.recurrence_kind,
        recurrence_summary: intent.recurrence_summary,
        timezone: intent.timezone,
        next_due_at: intent.next_due_at,
        target_action: intent.target_action,
        target_channel_id: intent.target_channel_id,
        allowed_tools: intent.allowed_tools,
        required_autonomy_level: intent.required_autonomy_level,
        source_text: intent.source_text,
        prompt_guard_verdict: intent.prompt_guard_verdict,
        state: intent.state,
        review_state: intent.review_state,
        review_note: intent.review_note,
        blocked_reason: intent.blocked_reason,
        cancel_reason: intent.cancel_reason,
        watch_trigger_created: intent.watch_trigger_created,
        created_at: intent.created_at,
        updated_at: intent.updated_at,
    }
}

pub(super) fn map_schedule_run_preview_snapshot(
    preview: zen_agent_app::ScheduleRunPreviewSnapshot,
) -> ProtoScheduleRunPreviewSnapshot {
    ProtoScheduleRunPreviewSnapshot {
        schedule_intent_id: preview.schedule_intent_id,
        watch_trigger_id: preview.watch_trigger_id.unwrap_or_default(),
        workspace_id: preview.workspace_id,
        goal_id: preview.goal_id,
        action_summary: preview.action_summary,
        recurrence_summary: preview.recurrence_summary,
        timezone: preview.timezone,
        next_due_at: preview.next_due_at,
        upcoming_due_at: preview.upcoming_due_at,
        scheduler_gate_policy: preview.scheduler_gate_policy,
        scheduler_gate_reason: preview.scheduler_gate_reason.unwrap_or_default(),
        missed_run_policy: preview.missed_run_policy,
        missed_run_outcome: preview.missed_run_outcome,
        retry_policy: preview.retry_policy,
        retry_posture: preview.retry_posture,
        reason_code: preview.reason_code,
        blocked_reason: preview.blocked_reason,
        degraded_reason: preview.degraded_reason,
        side_effects: preview.side_effects,
        redaction_marker: preview.redaction_marker,
    }
}

pub(super) fn map_scheduled_automation_run_snapshot(
    run: zen_agent_app::ScheduledAutomationRunSnapshot,
) -> ProtoScheduledAutomationRunSnapshot {
    ProtoScheduledAutomationRunSnapshot {
        scheduled_automation_run_id: run.scheduled_automation_run_id,
        workspace_id: run.workspace_id,
        goal_id: run.goal_id,
        follow_up_task_id: run.follow_up_task_id,
        watch_trigger_id: run.watch_trigger_id,
        origin_schedule_intent_id: run.origin_schedule_intent_id,
        trigger_run_count: run.trigger_run_count,
        kind: run.kind,
        state: run.state,
        dedupe_key: run.dedupe_key,
        action_summary: run.action_summary,
        autonomy_level: run.autonomy_level,
        autonomy_decision_kind: run.autonomy_decision_kind,
        scheduler_gate_policy: run.scheduler_gate_policy,
        scheduler_gate_reason: run.scheduler_gate_reason,
        prompt_guard_verdict: run.prompt_guard_verdict,
        approval_request_id: run.approval_request_id,
        delivery_attempt_id: run.delivery_attempt_id,
        tool_call_id: run.tool_call_id,
        draft_task_id: run.draft_task_id,
        audit_event_id: run.audit_event_id,
        blocked_reason: run.blocked_reason,
        degraded_reason: run.degraded_reason,
        created_at: run.created_at,
        updated_at: run.updated_at,
        graph_evidence_pointer: run.graph_evidence_pointer,
    }
}

pub(super) fn map_goal_memory_link_snapshot(
    link: zen_agent_app::GoalMemoryLinkSnapshot,
) -> ProtoGoalMemoryLinkSnapshot {
    ProtoGoalMemoryLinkSnapshot {
        goal_memory_link_id: link.goal_memory_link_id,
        goal_id: link.goal_id,
        kind: link.kind,
        source_id: link.source_id,
        source_description: link.source_description,
        created_at: link.created_at,
    }
}

pub(super) fn map_aggregated_diagnostics_snapshot(
    snapshot: zen_agent_app::AggregatedDiagnosticsSnapshot,
) -> ProtoAggregatedDiagnosticsSnapshot {
    ProtoAggregatedDiagnosticsSnapshot {
        scope_kind: snapshot.scope_kind,
        session_id: snapshot.session_id.unwrap_or_default(),
        goal_id: snapshot.goal_id.unwrap_or_default(),
        channel_adapter_id: snapshot.channel_adapter_id.unwrap_or_default(),
        active_goal_id: snapshot.active_goal_id.unwrap_or_default(),
        latest_task_id: snapshot.latest_task_id.unwrap_or_default(),
        latest_channel_adapter_id: snapshot.latest_channel_adapter_id.unwrap_or_default(),
        latest_channel_thread_id: snapshot.latest_channel_thread_id.unwrap_or_default(),
        latest_channel_message_id: snapshot.latest_channel_message_id.unwrap_or_default(),
        latest_channel_delivery_state: snapshot.latest_channel_delivery_state.unwrap_or_default(),
        latest_autonomy_decision_kind: snapshot.latest_autonomy_decision_kind.unwrap_or_default(),
        latest_draft_status: snapshot.latest_draft_status.unwrap_or_default(),
        latest_draft_task_id: snapshot.latest_draft_task_id.unwrap_or_default(),
        follow_up_count: snapshot.follow_up_count,
        ready_follow_up_count: snapshot.ready_follow_up_count,
        watch_trigger_count: snapshot.watch_trigger_count,
        goal_memory_link_count: snapshot.goal_memory_link_count,
        memory_evidence_chunk_count: snapshot.memory_evidence_chunk_count,
        memory_evidence_pending_review_count: snapshot.memory_evidence_pending_review_count,
        latest_memory_evidence_chunk_id: snapshot
            .latest_memory_evidence_chunk_id
            .unwrap_or_default(),
        latest_memory_evidence_source_kind: snapshot
            .latest_memory_evidence_source_kind
            .unwrap_or_default(),
        latest_memory_evidence_lifecycle_state: snapshot
            .latest_memory_evidence_lifecycle_state
            .unwrap_or_default(),
        memory_evidence_degraded_reason: snapshot
            .memory_evidence_degraded_reason
            .unwrap_or_default(),
        learning_intent_count: snapshot.learning_intent_count,
        pending_learning_intent_count: snapshot.pending_learning_intent_count,
        latest_learning_intent_kind: snapshot.latest_learning_intent_kind.unwrap_or_default(),
        latest_learning_intent_state: snapshot.latest_learning_intent_state.unwrap_or_default(),
        latest_learning_route_target: snapshot.latest_learning_route_target.unwrap_or_default(),
        learning_degraded_reason: snapshot.learning_degraded_reason.unwrap_or_default(),
        latest_prompt_guard_verdict: snapshot.latest_prompt_guard_verdict.unwrap_or_default(),
        latest_prompt_guard_reason_code: snapshot
            .latest_prompt_guard_reason_code
            .unwrap_or_default(),
        latest_tool_compaction_rule_id: snapshot.latest_tool_compaction_rule_id.unwrap_or_default(),
        latest_tool_compaction_original_bytes: snapshot
            .latest_tool_compaction_original_bytes
            .unwrap_or_default(),
        latest_tool_compaction_compacted_bytes: snapshot
            .latest_tool_compaction_compacted_bytes
            .unwrap_or_default(),
        latest_tool_compaction_reason: snapshot.latest_tool_compaction_reason.unwrap_or_default(),
        tool_compaction_degraded_reason: snapshot
            .tool_compaction_degraded_reason
            .unwrap_or_default(),
        tool_registered_count: snapshot.tool_registered_count,
        tool_visible_count: snapshot.tool_visible_count,
        tool_conflict_count: snapshot.tool_conflict_count,
        toolsets: snapshot.toolsets,
        schedule_intent_count: snapshot.schedule_intent_count,
        pending_schedule_intent_count: snapshot.pending_schedule_intent_count,
        latest_schedule_intent_id: snapshot.latest_schedule_intent_id.unwrap_or_default(),
        latest_schedule_intent_state: snapshot.latest_schedule_intent_state.unwrap_or_default(),
        latest_schedule_next_due_at: snapshot.latest_schedule_next_due_at.unwrap_or_default(),
        schedule_intent_degraded_reason: snapshot
            .schedule_intent_degraded_reason
            .unwrap_or_default(),
        recurring_trigger_count: snapshot.recurring_trigger_count,
        due_recurring_trigger_count: snapshot.due_recurring_trigger_count,
        latest_recurring_trigger_id: snapshot.latest_recurring_trigger_id.unwrap_or_default(),
        latest_recurring_next_due_at: snapshot.latest_recurring_next_due_at.unwrap_or_default(),
        latest_recurring_last_fired_at: snapshot.latest_recurring_last_fired_at.unwrap_or_default(),
        latest_scheduler_gate_policy: snapshot.latest_scheduler_gate_policy.unwrap_or_default(),
        latest_scheduler_gate_reason: snapshot.latest_scheduler_gate_reason.unwrap_or_default(),
        recurring_trigger_degraded_reason: snapshot
            .recurring_trigger_degraded_reason
            .unwrap_or_default(),
        scheduled_automation_run_count: snapshot.scheduled_automation_run_count,
        latest_scheduled_automation_run_id: snapshot
            .latest_scheduled_automation_run_id
            .unwrap_or_default(),
        latest_scheduled_automation_state: snapshot
            .latest_scheduled_automation_state
            .unwrap_or_default(),
        latest_scheduled_automation_kind: snapshot
            .latest_scheduled_automation_kind
            .unwrap_or_default(),
        latest_scheduled_automation_autonomy_decision_kind: snapshot
            .latest_scheduled_automation_autonomy_decision_kind
            .unwrap_or_default(),
        latest_scheduled_automation_delivery_attempt_id: snapshot
            .latest_scheduled_automation_delivery_attempt_id
            .unwrap_or_default(),
        latest_scheduled_automation_tool_call_id: snapshot
            .latest_scheduled_automation_tool_call_id
            .unwrap_or_default(),
        latest_scheduled_automation_approval_request_id: snapshot
            .latest_scheduled_automation_approval_request_id
            .unwrap_or_default(),
        scheduled_automation_degraded_reason: snapshot
            .scheduled_automation_degraded_reason
            .unwrap_or_default(),
        degraded_sections: snapshot.degraded_sections,
        goal_memory_links: snapshot
            .goal_memory_links
            .into_iter()
            .map(map_goal_memory_link_snapshot)
            .collect(),
    }
}

pub(super) fn map_reduction_metrics_rollup(
    rollup: DomainReductionMetricsRollup,
) -> ProtoReductionMetricsRollup {
    let key = rollup.comparability_key;
    ProtoReductionMetricsRollup {
        workspace_id: key.workspace_id,
        policy_digest: key.policy_digest,
        policy_source: map_context_policy_source(key.policy_source).to_owned(),
        provider: key.provider,
        model: key.model,
        effective_max_context_units: key.effective_max_context_units,
        invocation_kind: key.invocation_kind.as_str().to_owned(),
        sample_schema_revision: key.sample_schema_revision,
        window_start_unix_secs: rollup.window.start_unix_secs,
        window_end_unix_secs: rollup.window.end_unix_secs,
        eligible_invocation_count: rollup.eligible_invocation_count,
        apply_success_count: rollup.apply_success_count,
        noop_count: rollup.noop_count,
        context_exhausted_count: rollup.context_exhausted_count,
        compaction_disabled_count: rollup.compaction_disabled_count,
        replay_baseline_skip_count: rollup.replay_baseline_skip_count,
        degraded_reason_nonzero_count: rollup.degraded_reason_nonzero_count,
        effective_units_ratio_p95_x100: rollup.effective_units_ratio_p95_x100,
        insufficient_data: rollup.insufficient_data,
        insufficient_data_reason: rollup.insufficient_data_reason,
        llm_attempt_count: rollup.llm_attempt_count,
        llm_breaker_open_count: rollup.llm_breaker_open_count,
        llm_validation_failure_count: rollup.llm_validation_failure_count,
        llm_provider_timeout_count: rollup.llm_provider_timeout_count,
    }
}

pub(super) fn proto_reduction_metrics_rollup_key_to_domain(
    key: ReductionMetricsRollupKey,
) -> Result<zen_agent_domain::ReductionMetricsComparabilityKey, tonic::Status> {
    if key.workspace_id.trim().is_empty() {
        return Err(tonic::Status::invalid_argument(
            "key workspace_id is required",
        ));
    }
    if key.provider.trim().is_empty() {
        return Err(tonic::Status::invalid_argument("provider is required"));
    }
    if key.model.trim().is_empty() {
        return Err(tonic::Status::invalid_argument("model is required"));
    }
    if key.effective_max_context_units == 0 {
        return Err(tonic::Status::invalid_argument(
            "effective_max_context_units is required",
        ));
    }
    Ok(zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: key.workspace_id,
        policy_digest: key.policy_digest,
        policy_source: parse_context_policy_source(&key.policy_source)?,
        provider: key.provider,
        model: key.model,
        effective_max_context_units: key.effective_max_context_units,
        invocation_kind: parse_reduction_invocation_kind(&key.invocation_kind)?,
        sample_schema_revision: key.sample_schema_revision,
    })
}

pub(super) fn map_canary_promotion_record(
    record: zen_agent_domain::CanaryPromotionRecord,
) -> CanaryPromotionRecordSnapshot {
    CanaryPromotionRecordSnapshot {
        record_id: record.record_id,
        workspace_id: record.workspace_id,
        baseline_policy_digest: record.baseline_policy_digest,
        canary_policy_digest: record.canary_policy_digest,
        baseline_policy_source: map_context_policy_source(record.baseline_policy_source).to_owned(),
        canary_policy_source: map_context_policy_source(record.canary_policy_source).to_owned(),
        provider: record.provider,
        model: record.model,
        effective_max_context_units: record.effective_max_context_units,
        invocation_kind: record.invocation_kind.as_str().to_owned(),
        sample_schema_revision: record.sample_schema_revision,
        baseline_window_start_unix_secs: record.baseline_window.start_unix_secs,
        baseline_window_end_unix_secs: record.baseline_window.end_unix_secs,
        canary_window_start_unix_secs: record.canary_window.start_unix_secs,
        canary_window_end_unix_secs: record.canary_window.end_unix_secs,
        baseline_eligible_invocation_count: record.baseline_eligible_invocation_count,
        canary_eligible_invocation_count: record.canary_eligible_invocation_count,
        baseline_context_exhausted_rate_bps: record.baseline_context_exhausted_rate_bps,
        canary_context_exhausted_rate_bps: record.canary_context_exhausted_rate_bps,
        baseline_compaction_disabled_rate_bps: record.baseline_compaction_disabled_rate_bps,
        canary_compaction_disabled_rate_bps: record.canary_compaction_disabled_rate_bps,
        baseline_replay_baseline_skip_rate_bps: record.baseline_replay_baseline_skip_rate_bps,
        canary_replay_baseline_skip_rate_bps: record.canary_replay_baseline_skip_rate_bps,
        baseline_llm_attempt_count: record.baseline_llm_attempt_count,
        canary_llm_attempt_count: record.canary_llm_attempt_count,
        baseline_llm_breaker_open_count: record.baseline_llm_breaker_open_count,
        canary_llm_breaker_open_count: record.canary_llm_breaker_open_count,
        baseline_llm_validation_failure_count: record.baseline_llm_validation_failure_count,
        canary_llm_validation_failure_count: record.canary_llm_validation_failure_count,
        baseline_llm_provider_timeout_count: record.baseline_llm_provider_timeout_count,
        canary_llm_provider_timeout_count: record.canary_llm_provider_timeout_count,
        baseline_pressure_p95_x100: record.baseline_pressure_p95_x100,
        canary_pressure_p95_x100: record.canary_pressure_p95_x100,
        pressure_improvement_x100: record.pressure_improvement_x100,
        degraded_reason_nonzero: record.degraded_reason_nonzero,
        slo_verdict: map_canary_slo_verdict(record.slo_verdict).to_owned(),
        insufficient_data_reason: record.insufficient_data_reason,
        rollback_owner: record.rollback_owner,
        operator_note: record.operator_note,
        recorded_at_unix_secs: record.recorded_at_unix_secs,
    }
}

pub(super) fn parse_canary_promotion_intent(
    value: &str,
) -> Result<zen_agent_domain::CanaryPromotionAssessmentIntent, tonic::Status> {
    match value {
        "ASSESS" | "assess" => Ok(zen_agent_domain::CanaryPromotionAssessmentIntent::Assess),
        "STOPPED" | "stopped" => Ok(zen_agent_domain::CanaryPromotionAssessmentIntent::Stopped),
        _ => Err(tonic::Status::invalid_argument(
            "intent must be ASSESS or STOPPED",
        )),
    }
}

pub(super) fn map_canary_slo_verdict(verdict: zen_agent_domain::CanarySloVerdict) -> &'static str {
    match verdict {
        zen_agent_domain::CanarySloVerdict::InsufficientData => "insufficient_data",
        zen_agent_domain::CanarySloVerdict::Pass => "pass",
        zen_agent_domain::CanarySloVerdict::Fail => "fail",
        zen_agent_domain::CanarySloVerdict::Stopped => "stopped",
    }
}

pub(super) fn map_context_policy_source(source: ContextPolicySource) -> &'static str {
    match source {
        ContextPolicySource::WorkspaceOverride => "workspace_override",
        ContextPolicySource::ProviderMetadata => "provider_metadata",
        ContextPolicySource::ReleaseDefault => "release_default",
        ContextPolicySource::Degraded => "degraded",
    }
}

pub(super) fn parse_context_policy_source(value: &str) -> Result<ContextPolicySource, tonic::Status> {
    match value {
        "workspace_override" => Ok(ContextPolicySource::WorkspaceOverride),
        "provider_metadata" => Ok(ContextPolicySource::ProviderMetadata),
        "release_default" => Ok(ContextPolicySource::ReleaseDefault),
        "degraded" => Ok(ContextPolicySource::Degraded),
        _ => Err(tonic::Status::invalid_argument("unsupported policy_source")),
    }
}

pub(super) fn parse_reduction_invocation_kind(
    value: &str,
) -> Result<zen_agent_domain::ReductionInvocationKind, tonic::Status> {
    match value {
        "submit_prompt" => Ok(zen_agent_domain::ReductionInvocationKind::SubmitPrompt),
        "tool_loop_recheck" => Ok(zen_agent_domain::ReductionInvocationKind::ToolLoopRecheck),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported invocation_kind",
        )),
    }
}

pub(super) fn map_readiness_snapshot(snapshot: zen_agent_app::ReadinessSnapshot) -> ProtoReadinessSnapshot {
    ProtoReadinessSnapshot {
        snapshot_id: snapshot.snapshot_id,
        generated_at: snapshot.generated_at,
        workspace_id: snapshot.workspace_id,
        session_id: snapshot.session_id,
        overall_state: snapshot.overall_state,
        checks: snapshot
            .checks
            .into_iter()
            .map(map_readiness_check_snapshot)
            .collect(),
        summary: Some(map_readiness_summary_snapshot(snapshot.summary)),
        next_actions: snapshot.next_actions,
        side_effects: snapshot.side_effects,
    }
}

pub(super) fn map_readiness_check_snapshot(
    check: zen_agent_app::ReadinessCheckSnapshot,
) -> ProtoReadinessCheckSnapshot {
    ProtoReadinessCheckSnapshot {
        check_id: check.check_id,
        category: check.category,
        state: check.state,
        reason_code: check.reason_code,
        message: check.message,
        evidence_json: check.evidence_json,
        next_action: check.next_action,
    }
}

pub(super) fn map_readiness_summary_snapshot(
    summary: zen_agent_app::ReadinessSummarySnapshot,
) -> ProtoReadinessSummarySnapshot {
    ProtoReadinessSummarySnapshot {
        ready_count: summary.ready_count,
        warning_count: summary.warning_count,
        blocked_count: summary.blocked_count,
    }
}

pub(super) fn mcp_trust_invalid(reason_code: &'static str) -> tonic::Status {
    tonic::Status::invalid_argument(reason_code)
}

pub(super) fn map_external_source_trust_policy_snapshot(
    policy: &ExternalSourceTrustPolicy,
) -> ProtoExternalSourceTrustPolicySnapshot {
    let snapshot = zen_agent_app::build_external_source_trust_policy_snapshot(policy);
    ProtoExternalSourceTrustPolicySnapshot {
        source_kind: snapshot.source_kind,
        source_id: snapshot.source_id,
        allowed_credential_scopes: snapshot.allowed_credential_scopes,
        allowed_tool_permission_levels: snapshot.allowed_tool_permission_levels,
        allowed_transports: snapshot.allowed_transports,
        allow_network_egress: snapshot.allow_network_egress,
        allow_local_process: snapshot.allow_local_process,
        secret_injection_mode: snapshot.secret_injection_mode,
        diagnostics_visibility: snapshot.diagnostics_visibility,
        approval_requirement_override: snapshot.approval_requirement_override,
        redaction_policy_ref: snapshot.redaction_policy_ref,
        readiness_state: snapshot.readiness_state,
    }
}

pub(super) fn map_autonomy_level_snapshot(
    level: zen_agent_app::AutonomyLevelSnapshot,
) -> ProtoAutonomyLevelSnapshot {
    ProtoAutonomyLevelSnapshot {
        workspace_id: level.workspace_id,
        level: level.level,
    }
}

pub(super) fn map_delegation_scope_snapshot(
    scope: zen_agent_app::DelegationScopeSnapshot,
) -> ProtoDelegationScopeSnapshot {
    ProtoDelegationScopeSnapshot {
        delegation_scope_id: scope.delegation_scope_id,
        workspace_id: scope.workspace_id,
        goal_id: scope.goal_id,
        autonomy_level: scope.autonomy_level,
        allowed_actions: scope.allowed_actions,
        allowed_tools: scope.allowed_tools,
        allowed_channels: scope.allowed_channels,
        state: scope.state,
        grant_reason: scope.grant_reason,
        revoke_reason: scope.revoke_reason,
    }
}

pub(super) fn map_autonomy_decision_snapshot(
    decision: zen_agent_app::AutonomyDecisionSnapshot,
) -> ProtoAutonomyDecisionSnapshot {
    ProtoAutonomyDecisionSnapshot {
        decision_kind: decision.decision_kind,
        action_kind: decision.action_kind,
        reason: decision.reason,
    }
}

pub(super) fn map_autonomy_audit_event_snapshot(
    event: zen_agent_app::AutonomyAuditEventSnapshot,
) -> ProtoAutonomyAuditEventSnapshot {
    ProtoAutonomyAuditEventSnapshot {
        autonomy_audit_event_id: event.autonomy_audit_event_id,
        event_kind: event.event_kind,
        decision_kind: event.decision_kind,
        action_kind: event.action_kind,
        reason: event.reason,
        evidence: event.evidence,
        workspace_id: event.workspace_id,
        delegation_scope_id: event.delegation_scope_id,
    }
}

pub fn map_context_control_evidence_v2(
    evidence: &zen_agent_domain::ContextControlEvidenceWireV2,
) -> ContextControlEvidenceV2Snapshot {
    ContextControlEvidenceV2Snapshot {
        schema_revision: u32::from(evidence.schema_revision),
        budget: evidence
            .budget
            .as_ref()
            .map(|section| BudgetEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                estimator_revision: u32::from(section.estimator_revision.unwrap_or_default()),
                provider_window_units: section.provider_window_units.unwrap_or_default(),
                output_reserve_units: section.output_reserve_units.unwrap_or_default(),
                protocol_overhead_units: section.protocol_overhead_units.unwrap_or_default(),
                hard_input_limit_units: section.hard_input_limit_units.unwrap_or_default(),
                raw_estimated_input_units: section.raw_estimated_input_units.unwrap_or_default(),
                effective_estimated_input_units: section
                    .effective_estimated_input_units
                    .unwrap_or_default(),
                pressure_state: section.pressure_state.clone().unwrap_or_default(),
                degraded_reason: map_context_reason(
                    section.degraded_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::ContextBudgetDegraded,
                ),
                final_guard_evaluation: section.final_guard_evaluation.clone().unwrap_or_default(),
                final_guard_state: section.final_guard_state.clone().unwrap_or_default(),
                final_guard_reason: map_context_reason(
                    section.final_guard_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FinalGuard,
                ),
                provider_call_allowed: section.provider_call_allowed,
            }),
        assembly: evidence
            .assembly
            .as_ref()
            .map(|section| AssemblyEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                request_source: section.request_source.clone().unwrap_or_default(),
                policy_source: section.policy_source.clone().unwrap_or_default(),
                normalization_reason: map_context_reason(
                    section.normalization_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::ContextPlanningNormalization,
                ),
                candidate_count: section.candidate_count.unwrap_or_default(),
                decision_count: section.decision_count.unwrap_or_default(),
                selected_candidate_count: section.selected_candidate_count.unwrap_or_default(),
                dropped_candidate_count: section.dropped_candidate_count.unwrap_or_default(),
                estimated_input_units: section.estimated_input_units.unwrap_or_default(),
                rendered_input_units: section.rendered_input_units.unwrap_or_default(),
                estimate_drift_units: section.estimate_drift_units.unwrap_or_default(),
                requires_reduction: section.requires_reduction.unwrap_or_default(),
                planning_latency_micros: section.planning_latency_micros.unwrap_or_default(),
                decision_reason_counts: section
                    .decision_reason_counts
                    .iter()
                    .map(|value| ContextEvidenceReasonCountSnapshot {
                        reason: map_context_reason(
                            value.reason.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::ContextDecision,
                        ),
                        count: value.count.unwrap_or_default(),
                    })
                    .collect(),
            }),
        reduction: evidence
            .reduction
            .as_ref()
            .map(|section| ReductionEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                invocation: section.invocation.clone().unwrap_or_default(),
                apply_mode: section.apply_mode.clone().unwrap_or_default(),
                effective_units_before: section.effective_units_before.unwrap_or_default(),
                effective_units_after: section.effective_units_after.unwrap_or_default(),
                applied_stages: section.applied_stages.clone(),
                skipped_reasons: map_context_reason_values(
                    &section.skipped_reasons,
                    zen_agent_domain::ContextEvidenceReasonCategory::ReductionSkip,
                ),
                degraded_reasons: map_context_reason_values(
                    &section.degraded_reasons,
                    zen_agent_domain::ContextEvidenceReasonCategory::ReductionDegraded,
                ),
                stage_remeasure_count: section.stage_remeasure_count.unwrap_or_default(),
                final_estimated_input_units: section
                    .final_estimated_input_units
                    .unwrap_or_default(),
                final_guard_evaluation: section.final_guard_evaluation.clone().unwrap_or_default(),
                final_guard_state: section.final_guard_state.clone().unwrap_or_default(),
                final_guard_reason: map_context_reason(
                    section.final_guard_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FinalGuard,
                ),
                provider_call_allowed: section.provider_call_allowed,
            }),
        frontier: evidence
            .frontier
            .as_ref()
            .map(|section| FrontierEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                configured_mode: section.configured_mode.clone().unwrap_or_default(),
                effective_mode: section.effective_mode.clone().unwrap_or_default(),
                policy_source: section.policy_source.clone().unwrap_or_default(),
                resolution_reason: map_context_reason(
                    section.resolution_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FrontierRuntime,
                ),
                selection: section.selection.clone().unwrap_or_default(),
                skip_reason: map_context_reason(
                    section.skip_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FrontierSkip,
                ),
                terminal_reason: map_context_reason(
                    section.terminal_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FrontierTerminal,
                ),
                source_sequence_start: section.source_sequence_start,
                source_sequence_end: section.source_sequence_end,
                checkpoint_id: section.checkpoint_id.clone().unwrap_or_default(),
                projection_through_sequence_no: section.projection_through_sequence_no,
                cas_count: u32::from(section.cas_count.unwrap_or_default()),
                cas_outcome: section.cas_outcome.clone().unwrap_or_default(),
                final_guard_required: section.final_guard_required.unwrap_or_default(),
                semantic_fold: section.semantic_fold.as_ref().map(|semantic| {
                    SemanticFoldEvidenceV2Snapshot {
                        evaluation: semantic_enum_label(
                            semantic.evaluation.as_deref(),
                            &["evaluated", "not_evaluated"],
                        ),
                        mode: semantic_enum_label(
                            semantic.mode.as_deref(),
                            &["disabled", "canary"],
                        ),
                        attempt_state: map_context_reason(
                            semantic.attempt_state.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::SemanticAttempt,
                        ),
                        fallback_reason: map_context_reason(
                            semantic.fallback_reason.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::SemanticFallback,
                        ),
                        outbound_digest_sha256: semantic
                            .outbound_digest_sha256
                            .as_deref()
                            .filter(|digest| {
                                digest.len() == 64
                                    && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                            })
                            .map(str::to_ascii_lowercase)
                            .unwrap_or_default(),
                        outbound_policy_decision: semantic_enum_label(
                            semantic.outbound_policy_decision.as_deref(),
                            &["allow", "deny"],
                        ),
                        outbound_policy_revision: u32::from(
                            semantic.outbound_policy_revision.unwrap_or_default(),
                        ),
                        outbound_data_classes: semantic
                            .outbound_data_classes
                            .iter()
                            .map(|value| {
                                semantic_enum_label(
                                    Some(value),
                                    &["shareable_fact", "durable_reference"],
                                )
                            })
                            .collect(),
                        summary_bytes: semantic.summary_bytes,
                        summary_units: semantic.summary_units,
                        input_tokens: semantic.input_tokens,
                        output_tokens: semantic.output_tokens,
                        total_tokens: semantic.total_tokens,
                        estimated_cost_micros: semantic.estimated_cost_micros,
                        cost_state: map_context_reason(
                            semantic.cost_state.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::SemanticCost,
                        ),
                        latency_micros: semantic.latency_micros,
                    }
                }),
            }),
        recall: evidence
            .recall
            .as_ref()
            .map(|section| RecallEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                score_revision: u32::from(section.score_revision.unwrap_or_default()),
                configured_mode: section.configured_mode.clone().unwrap_or_default(),
                production_path: section.production_path.clone().unwrap_or_default(),
                runtime_reason: map_context_reason(
                    section.runtime_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::RecallRuntime,
                ),
                channel_count: section.channel_count.unwrap_or_default(),
                raw_hit_count: section.raw_hit_count.unwrap_or_default(),
                unique_identity_count: section.unique_identity_count.unwrap_or_default(),
                merged_candidate_count: section.merged_candidate_count.unwrap_or_default(),
                scored_count: section.scored_count.unwrap_or_default(),
                post_gate_count: section.post_gate_count.unwrap_or_default(),
                selected_count: section.selected_count.unwrap_or_default(),
                reason_counts: section
                    .reason_counts
                    .iter()
                    .map(|value| ContextEvidenceReasonCountSnapshot {
                        reason: map_context_reason(
                            value.reason.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::RecallDecision,
                        ),
                        count: value.count.unwrap_or_default(),
                    })
                    .collect(),
            }),
        calibration: evidence
            .calibration
            .as_ref()
            .map(|section| CalibrationEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                evaluation: section.evaluation.clone().unwrap_or_default(),
                state: section.state.clone().unwrap_or_default(),
                provider_id: section.provider_id.clone().unwrap_or_default(),
                model_id: section.model_id.clone().unwrap_or_default(),
                estimator_revision: u32::from(section.estimator_revision.unwrap_or_default()),
                policy_revision: u32::from(section.policy_revision.unwrap_or_default()),
                configured_mode: section.configured_mode.clone().unwrap_or_default(),
                production_path: section.production_path.clone().unwrap_or_default(),
                runtime_reason: map_context_reason(
                    section.runtime_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::CalibrationRuntime,
                ),
                estimate_reason: map_context_reason(
                    section.estimate_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::CalibrationEstimate,
                ),
                invalid_reason: map_context_reason(
                    section.invalid_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::CalibrationInvalid,
                ),
                raw_estimated_input_units: section.raw_estimated_input_units.unwrap_or_default(),
                effective_estimated_input_units: section
                    .effective_estimated_input_units
                    .unwrap_or_default(),
                effective_ratio_millis: section.effective_ratio_millis,
                canary_bucket: section.canary_bucket.map(u32::from),
            }),
    }
}

pub(super) fn semantic_enum_label(value: Option<&str>, allowed: &[&str]) -> String {
    value
        .filter(|value| allowed.contains(value))
        .unwrap_or("unknown")
        .to_owned()
}

pub(super) fn map_context_reason(
    value: Option<&str>,
    category: zen_agent_domain::ContextEvidenceReasonCategory,
) -> String {
    value
        .map(|value| {
            zen_agent_domain::WireReason::parse(category, value)
                .canonical_name()
                .to_owned()
        })
        .unwrap_or_default()
}

pub(super) fn map_context_reason_values(
    values: &[String],
    category: zen_agent_domain::ContextEvidenceReasonCategory,
) -> Vec<String> {
    values
        .iter()
        .map(|value| map_context_reason(Some(value), category))
        .collect()
}

pub(super) fn map_budget_usage_snapshot(budget: zen_agent_app::BudgetUsageAppSnapshot) -> BudgetUsageSnapshot {
    BudgetUsageSnapshot {
        session_id: budget.session_id,
        consumed_tool_units: budget.consumed_tool_units,
        max_tool_units: budget.max_tool_units,
    }
}

pub(super) fn map_memory_recall_citation_snapshot(
    citation: MemoryRecallCitationPayload,
) -> MemoryRecallCitationSnapshot {
    MemoryRecallCitationSnapshot {
        memory_id: citation.memory_id,
        scope: citation.scope,
        score: citation.score,
        reason: citation.reason,
        matched_terms: citation.matched_terms,
        title: citation.title,
        updated_at: citation.updated_at,
        degraded_reason: citation.degraded_reason,
    }
}

pub(super) fn map_memory_importance_snapshot(record: MemoryImportanceRecord) -> ProtoMemoryImportanceSnapshot {
    ProtoMemoryImportanceSnapshot {
        workspace_id: record.workspace_id,
        memory_id: record.memory_id.0.to_string(),
        tag: record.tag.as_str().to_owned(),
        signal: record.signal.as_str().to_owned(),
        source: record.source.as_str().to_owned(),
        review_state: record.review_state.as_str().to_owned(),
        operator_note: record.operator_note.unwrap_or_default(),
        updated_at: record.updated_at.to_string(),
    }
}

pub(super) fn parse_memory_importance_tag(value: &str) -> Result<MemoryImportanceTag, tonic::Status> {
    match value.trim().to_ascii_lowercase().as_str() {
        "high" => Ok(MemoryImportanceTag::High),
        "medium" => Ok(MemoryImportanceTag::Medium),
        "low" => Ok(MemoryImportanceTag::Low),
        _ => Err(tonic::Status::invalid_argument(
            "tag must be one of high, medium, low",
        )),
    }
}

pub(super) fn memory_importance_signal_for_tag(tag: MemoryImportanceTag) -> MemoryImportanceSignal {
    match tag {
        MemoryImportanceTag::High => MemoryImportanceSignal::ExplicitUserEdict,
        MemoryImportanceTag::Medium => MemoryImportanceSignal::RepeatedToolFailure,
        MemoryImportanceTag::Low => MemoryImportanceSignal::StableWorkspaceDecision,
    }
}

pub(super) fn map_memory_deposition_diagnostics_snapshot(
    snapshot: zen_agent_app::MemoryDepositionDiagnosticsSnapshot,
) -> ProtoMemoryDepositionDiagnosticsSnapshot {
    ProtoMemoryDepositionDiagnosticsSnapshot {
        policy_enabled: snapshot.policy_enabled,
        archivist_mode: snapshot.archivist_mode,
        archivist_trigger: snapshot.archivist_trigger,
        archivist_preset: snapshot.archivist_preset,
        threshold_opt_in_effective: snapshot.threshold_opt_in_effective,
        threshold_turn_count: snapshot.threshold_turn_count,
        threshold_tool_call_count: snapshot.threshold_tool_call_count,
        threshold_context_pressure_basis_points: snapshot.threshold_context_pressure_basis_points,
        latest_threshold_outcome: snapshot.latest_threshold_outcome,
        latest_run_trigger: snapshot.latest_run_trigger,
        latest_run_source_sequence_start: snapshot.latest_run_source_sequence_start,
        latest_run_source_sequence_end: snapshot.latest_run_source_sequence_end,
        proposed_count: snapshot.proposed_count,
        skipped_count: snapshot.skipped_count,
        accepted_count: snapshot.accepted_count,
        degraded_count: snapshot.degraded_count,
        duplicate_count: snapshot.duplicate_count,
        latest_candidate_kind: snapshot.latest_candidate_kind,
        latest_candidate_state: snapshot.latest_candidate_state,
        latest_skip_reason: snapshot.latest_skip_reason,
        latest_degraded_reason: snapshot.latest_degraded_reason,
        latest_confidence_label: snapshot.latest_confidence_label,
        accepted_write_count: snapshot.accepted_write_count,
        accepted_write_sanitization_posture: snapshot.accepted_write_sanitization_posture,
        confidence_vs_recall_score_note: snapshot.confidence_vs_recall_score_note,
        hygiene: Some(ProtoMemoryDepositionHygieneSnapshot {
            run_retention_limit: snapshot.hygiene.run_retention_limit,
            candidate_retention_limit: snapshot.hygiene.candidate_retention_limit,
            duplicate_window: snapshot.hygiene.duplicate_window,
            observed_run_count: snapshot.hygiene.observed_run_count,
            observed_candidate_count: snapshot.hygiene.observed_candidate_count,
            duplicate_count: snapshot.hygiene.duplicate_count,
            latest_duplicate_reason: snapshot.hygiene.latest_duplicate_reason,
            accepted_count: snapshot.hygiene.accepted_count,
            accepted_sanitized_count: snapshot.hygiene.accepted_sanitized_count,
            zero_accepted_run_streak: snapshot.hygiene.zero_accepted_run_streak,
            misconfiguration_hints: snapshot.hygiene.misconfiguration_hints,
            degraded_reason: snapshot.hygiene.degraded_reason,
        }),
        diagnostics_degraded_reason: snapshot.diagnostics_degraded_reason,
    }
}

pub(super) fn map_memory_recall_tool_diagnostics_snapshot(
    snapshot: zen_agent_app::MemoryRecallToolDiagnosticsSnapshot,
) -> ProtoMemoryRecallToolDiagnosticsSnapshot {
    ProtoMemoryRecallToolDiagnosticsSnapshot {
        state: snapshot.state,
        reason: snapshot.reason,
        citation_count: snapshot.citation_count,
        summary: snapshot.summary,
        rendered_chars: snapshot.rendered_chars as u64,
        diagnostics_degraded_reason: snapshot.diagnostics_degraded_reason,
        adapter_path: snapshot.adapter_path,
        candidate_count: snapshot.candidate_count,
        scored_count: snapshot.scored_count,
        post_min_score_count: snapshot.post_min_score_count,
        selected_count: snapshot.selected_count,
        zero_match_bucket: snapshot.zero_match_bucket,
        degraded_reason: snapshot.degraded_reason,
        top_result_breakdown: snapshot.top_result_breakdown,
    }
}

pub(super) fn map_profile_fact_snapshot(fact: zen_agent_app::ProfileFactSnapshot) -> ProtoProfileFactSnapshot {
    ProtoProfileFactSnapshot {
        profile_fact_id: fact.profile_fact_id,
        profile_key: fact.profile_key,
        workspace_id: fact.workspace_id.unwrap_or_default(),
        kind: fact.kind,
        scope: fact.scope,
        state: fact.state,
        value: fact.value,
        explanation: fact.explanation,
        confidence: fact.confidence as u32,
        stable_evidence_count: fact.stable_evidence_count,
        source_experience_ids: fact.source_experience_ids,
        disabled_reason: fact.disabled_reason.unwrap_or_default(),
    }
}

pub(super) fn map_skill_candidate_snapshot(
    candidate: zen_agent_app::SkillCandidateSnapshot,
) -> ProtoSkillCandidateSnapshot {
    ProtoSkillCandidateSnapshot {
        skill_candidate_id: candidate.skill_candidate_id,
        dedupe_key: candidate.dedupe_key,
        title: candidate.title,
        rationale: candidate.rationale,
        proposed_blocks: candidate
            .proposed_blocks
            .into_iter()
            .map(|block| SkillCandidateContentBlock {
                title: block.title,
                content: block.content,
            })
            .collect(),
        source_links: candidate
            .source_links
            .into_iter()
            .map(|source| ProtoSkillCandidateSource {
                source_kind: source.source_kind,
                source_id: source.source_id,
            })
            .collect(),
        risk_label: candidate.risk_label,
        state: candidate.state,
        confidence: candidate.confidence as u32,
        review_decision: candidate.review_decision.unwrap_or_default(),
    }
}

pub(super) fn map_learning_intent_snapshot(
    intent: zen_agent_app::LearningIntentSnapshot,
) -> ProtoLearningIntentSnapshot {
    ProtoLearningIntentSnapshot {
        learning_intent_id: intent.learning_intent_id,
        workspace_id: intent.workspace_id,
        kind: intent.kind,
        proposed_content: intent.proposed_content,
        confidence: intent.confidence as u32,
        risk_label: intent.risk_label,
        dedupe_key: intent.dedupe_key,
        review_state: intent.review_state,
        source_session_id: intent.source_session_id.unwrap_or_default(),
        source_task_id: intent.source_task_id.unwrap_or_default(),
        source_goal_id: intent.source_goal_id.unwrap_or_default(),
        source_links: intent
            .source_links
            .into_iter()
            .map(|source| ProtoLearningIntentSourceSnapshot {
                source_kind: source.source_kind,
                source_id: source.source_id,
            })
            .collect(),
        route_result: intent
            .route_result
            .map(|route| ProtoLearningIntentRouteResultSnapshot {
                target: route.target,
                target_id: route.target_id.unwrap_or_default(),
                status: route.status,
                degraded_reason: route.degraded_reason.unwrap_or_default(),
            }),
    }
}

pub(super) fn map_skill_registry_entry_snapshot(
    entry: zen_agent_app::SkillRegistryEntrySnapshot,
) -> ProtoSkillRegistryEntrySnapshot {
    ProtoSkillRegistryEntrySnapshot {
        skill_registry_entry_id: entry.skill_registry_entry_id,
        stable_name: entry.stable_name,
        display_name: entry.display_name,
        description: entry.description,
        state: entry.state,
        active_version_id: entry.active_version_id.unwrap_or_default(),
        source_candidate_id: entry.source_candidate_id.unwrap_or_default(),
        versions: entry
            .versions
            .into_iter()
            .map(map_skill_version_snapshot)
            .collect(),
    }
}

pub(super) fn map_skill_version_snapshot(
    version: zen_agent_app::SkillVersionSnapshot,
) -> ProtoSkillVersionSnapshot {
    ProtoSkillVersionSnapshot {
        skill_version_id: version.skill_version_id,
        version: version.version,
        rollout_state: version.rollout_state,
        content_hash: version.content_hash,
        context_titles: version.context_titles,
        usage_count: version.usage_count,
        successful_usage_count: version.successful_usage_count,
        failed_usage_count: version.failed_usage_count,
        operator_correction_count: version.operator_correction_count,
        latest_outcome: version.latest_outcome.unwrap_or_default(),
        source_candidate_id: version.source_candidate_id.unwrap_or_default(),
        filesystem_provenance_kind: version.filesystem_provenance_kind.unwrap_or_default(),
        filesystem_package_name: version.filesystem_package_name.unwrap_or_default(),
        filesystem_package_version: version.filesystem_package_version.unwrap_or_default(),
        filesystem_package_path: version.filesystem_package_path.unwrap_or_default(),
        filesystem_operator_note: version.filesystem_operator_note.unwrap_or_default(),
    }
}

pub(super) fn map_skill_package_export_snapshot(
    export: zen_agent_app::SkillPackageExportSnapshot,
) -> ProtoSkillPackageExportSnapshot {
    ProtoSkillPackageExportSnapshot {
        skill_registry_entry_id: export.skill_registry_entry_id,
        skill_version_id: export.skill_version_id,
        stable_name: export.stable_name,
        package_dir: export.package_dir,
        skill_md_relative_path: export.skill_md_relative_path,
        content_hash: export.content_hash,
        operator_note: export.operator_note,
        overwritten: export.overwritten,
    }
}

pub(super) fn map_approval_snapshot(
    approval: zen_agent_app::ApprovalRequestSnapshot,
) -> ApprovalRequestSnapshot {
    let protocol = approval.sandbox_approval.as_ref();
    ApprovalRequestSnapshot {
        approval_request_id: approval.approval_request_id,
        task_id: approval.task_id,
        approval_state: approval.approval_state,
        requested_action: approval.requested_action,
        reason: approval.reason,
        resolution_note: approval.resolution_note.unwrap_or_default(),
        command: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.command.clone()),
        path: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.path.clone()),
        workspace_root: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.workspace_root.clone()),
        authorization_root: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.authorization_root.clone()),
        working_directory: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.working_directory.clone()),
        sandbox_profile_name: approval
            .safety_context
            .as_ref()
            .map(|context| context.sandbox_profile_name.clone())
            .unwrap_or_default(),
        estimated_tool_units: approval
            .safety_context
            .as_ref()
            .map(|context| context.estimated_tool_units)
            .unwrap_or_default(),
        risk_reason: approval
            .safety_context
            .as_ref()
            .map(|context| context.risk_reason.clone())
            .unwrap_or_default(),
        pattern_key: approval.approval_pattern_key.unwrap_or_default(),
        operator_explanation: approval.operator_explanation.unwrap_or_default(),
        remembered_decision_state: approval.remembered_decision_state,
        execution_summary: protocol
            .map(|value| map_typed_approval_summary(&value.execution_summary, value)),
        reusable_scope_summary: protocol.and_then(|value| {
            value
                .reusable_scope_summary
                .as_ref()
                .map(|summary| map_typed_approval_summary(summary, value))
        }),
        legal_scopes: protocol
            .map(|value| {
                value
                    .legal_scopes
                    .iter()
                    .copied()
                    .map(approval_scope_to_proto)
                    .collect()
            })
            .unwrap_or_default(),
        requested_scope: protocol
            .map(|value| approval_scope_to_proto(value.requested_scope))
            .unwrap_or(ApprovalScopeValue::Unspecified as i32),
        effective_scope: protocol
            .and_then(|value| value.effective_scope)
            .map(approval_scope_to_proto)
            .unwrap_or(ApprovalScopeValue::Unspecified as i32),
        origin: protocol
            .map(|value| value.origin.as_str().to_owned())
            .unwrap_or_default(),
        sandbox_readiness: None,
    }
}

pub(super) fn map_typed_approval_summary(
    summary: &zen_agent_domain::RedactedApprovalSummary,
    protocol: &zen_agent_app::SandboxApprovalProtocolSnapshot,
) -> zen_agent_proto::control::TypedApprovalSummarySnapshot {
    let arguments = serde_json::from_str::<serde_json::Value>(&summary.argument_shape_json)
        .unwrap_or(serde_json::Value::Null);
    let workspace_id = arguments
        .get("workspace_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mounts = serde_json::from_str::<serde_json::Value>(&summary.mount_summary_json)
        .ok()
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|mount| {
            Some(zen_agent_proto::control::ApprovalMountSnapshot {
                target: mount.get("target")?.as_str()?.to_owned(),
                access: mount.get("access")?.as_str()?.to_owned(),
            })
        })
        .collect();
    let network_mode = serde_json::from_str::<serde_json::Value>(&summary.network_summary_json)
        .ok()
        .and_then(|value| {
            value
                .get("mode")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "unknown".to_owned());
    let resources = serde_json::from_str::<serde_json::Value>(&summary.resource_summary_json)
        .unwrap_or(serde_json::Value::Null);
    let resource_ceilings =
        resources.is_object().then(
            || zen_agent_proto::control::ApprovalResourceCeilingsSnapshot {
                memory_bytes: resources
                    .get("memory_bytes")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default(),
                cpu_millis: resources
                    .get("cpu_millis")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default()
                    .min(u64::from(u32::MAX)) as u32,
                process_count: resources
                    .get("pids")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default()
                    .min(u64::from(u32::MAX)) as u32,
                timeout_millis: resources
                    .get("wall_clock_ms")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default(),
            },
        );
    let environment_policy =
        serde_json::from_str::<serde_json::Value>(&summary.environment_names_json)
            .ok()
            .and_then(|value| {
                let variables = value.get("variable_names")?.as_array()?;
                let secrets = value.get("secret_references")?.as_array()?;
                if !variables
                    .iter()
                    .chain(secrets)
                    .all(serde_json::Value::is_string)
                {
                    return None;
                }
                use sha2::Digest;
                Some(
                    zen_agent_proto::control::ApprovalEnvironmentPolicySnapshot {
                        name: if variables.is_empty() && secrets.is_empty() {
                            "empty"
                        } else {
                            "names_only"
                        }
                        .to_owned(),
                        digest: format!(
                            "sha256:{:x}",
                            sha2::Sha256::digest(summary.environment_names_json.as_bytes())
                        ),
                    },
                )
            });
    let operation_family = if arguments.get("process_operation").and_then(serde_json::Value::as_str)
        == Some("session_container_program") {
        "session_container_program"
    } else if summary.safe_action.contains("output")
        || protocol.risks.iter().any(|risk| risk.contains("write"))
    {
        "write"
    } else {
        "process"
    };

    zen_agent_proto::control::TypedApprovalSummarySnapshot {
        safe_action: summary.safe_action.clone(),
        target: "bound sandbox operation".to_owned(),
        workspace_id,
        operation_family: operation_family.to_owned(),
        risks: protocol.risks.clone(),
        policy_revision: protocol.policy_revision.clone(),
        backend: protocol.backend.as_str().to_owned(),
        bounded_attestation: protocol.bounded_attestation.clone(),
        resource_identity_changed: false,
        mounts,
        network_mode,
        environment_policy,
        resource_ceilings,
        expires_at: arguments.get("grant_expires_at").and_then(serde_json::Value::as_str)
            .unwrap_or(&protocol.expires_at).to_owned(),
        execution_state: protocol.execution_state.clone(),
        breaker_state: "unknown".to_owned(),
    }
}

#[cfg(test)]
mod approval_protocol_projection_tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn scoped_snapshot_maps_dual_summaries_without_raw_environment_or_host_paths() {
        let execution = zen_agent_domain::RedactedApprovalSummary::new(
            "native.shell.run",
            r#"{"execution_plan_digest":"sha256:bounded","workspace_id":"workspace-1"}"#,
            r#"[{"access":"read_write","source":{"path":"C:\\secret"},"target":"/workspace"}]"#,
            r#"{"mode":"none"}"#,
            r#"{"cpu_millis":100,"memory_bytes":1024,"pids":1,"wall_clock_ms":1000}"#,
            r#"{"secret_references":["TOKEN"],"variable_names":["SECRET_VALUE"]}"#,
        )
        .unwrap();
        let reusable = execution.clone();
        let mapped = map_approval_snapshot(zen_agent_app::ApprovalRequestSnapshot {
            approval_request_id: "approval-1".to_owned(),
            task_id: "task-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            requested_action: String::new(),
            reason: "approval.required".to_owned(),
            resolution_note: None,
            safety_context: None,
            approval_pattern_key: None,
            operator_explanation: None,
            remembered_decision_state: "SCOPED_AUTHORITY".to_owned(),
            sandbox_approval: Some(zen_agent_app::SandboxApprovalProtocolSnapshot {
                execution_summary: execution,
                reusable_scope_summary: Some(reusable),
                legal_scopes: BTreeSet::from([
                    zen_agent_domain::ApprovalScope::Once,
                    zen_agent_domain::ApprovalScope::Session,
                ]),
                requested_scope: zen_agent_domain::ApprovalScope::Once,
                effective_scope: None,
                origin: zen_agent_domain::ExecutionOrigin::LocalInteractive,
                risks: vec!["process_execute".to_owned()],
                policy_revision: "policy-v1".to_owned(),
                backend: zen_agent_domain::BackendKind::Docker,
                bounded_attestation: "sha256:bounded".to_owned(),
                expires_at: "2030-01-01T00:00:00Z".to_owned(),
                execution_state: "pending".to_owned(),
            }),
        });

        assert!(mapped.execution_summary.is_some());
        assert!(mapped.reusable_scope_summary.is_some());
        assert_eq!(mapped.requested_action, "");
        assert_eq!(mapped.legal_scopes.len(), 2);
        let environment = mapped
            .execution_summary
            .as_ref()
            .and_then(|summary| summary.environment_policy.as_ref())
            .expect("bounded environment policy");
        assert_eq!(environment.name, "names_only");
        assert!(environment.digest.starts_with("sha256:"));
        let rendered = format!("{mapped:?}");
        assert!(!rendered.contains("SECRET_VALUE"));
        assert!(!rendered.contains("C:\\secret"));
    }

    #[test]
    fn legacy_approval_event_projection_discards_raw_action_note_and_paths() {
        let payload = serde_json::json!({
            "approval_request_id": "approval-1",
            "task_id": "task-1",
            "session_id": "session-1",
            "turn_id": "turn-1",
            "tool_call_id": "call-1",
            "approval_state": "PENDING",
            "requested_action": {"input_json": {"token": "secret="}},
            "command": "echo secret",
            "workspace_root": "C:\\private",
        })
        .to_string();
        let projected = redact_approval_event_payload("ApprovalRequired", &payload);
        assert!(projected.contains("legacy approval"));
        assert!(!projected.contains("input_json"));
        assert!(!projected.contains("secret="));
        assert!(!projected.contains("C:\\private"));
    }
}

pub(super) fn map_background_job_snapshot(job: zen_agent_app::BackgroundJobSnapshot) -> BackgroundJobSnapshot {
    BackgroundJobSnapshot {
        background_job_id: job.background_job_id,
        task_id: job.task_id,
        lifecycle_state: job.lifecycle_state,
        job_type: job.job_type,
        due_at: job.due_at,
        output_json: job.output_json.unwrap_or_default(),
    }
}

pub(super) fn map_memory_evidence_snapshot(
    chunk: zen_agent_app::MemoryEvidenceSnapshot,
) -> MemoryEvidenceChunkSnapshot {
    MemoryEvidenceChunkSnapshot {
        chunk_id: chunk.chunk_id,
        workspace_id: chunk.workspace_id,
        normalized_content: chunk.normalized_content,
        chunk_index: chunk.chunk_index,
        score: u32::from(chunk.score),
        lifecycle_state: chunk.lifecycle_state,
        review_state: chunk.review_state,
        provenance: Some(MemoryEvidenceProvenanceSnapshot {
            source_kind: chunk.source_kind,
            source_identity: chunk.source_identity,
            source_session_id: chunk.source_session_id.unwrap_or_default(),
            source_task_id: chunk.source_task_id.unwrap_or_default(),
            source_goal_id: chunk.source_goal_id.unwrap_or_default(),
        }),
    }
}

pub(super) fn map_memory_quality_snapshot(
    snapshot: zen_agent_domain::MemoryQualitySnapshot,
) -> ProtoMemoryQualitySnapshot {
    let recall_denominator = snapshot.turn_sample_count;
    let deposition_skipped_count = snapshot
        .deposition_proposed_count
        .saturating_sub(snapshot.deposition_accepted_write_count);

    ProtoMemoryQualitySnapshot {
        workspace_id: snapshot.workspace_id,
        active_memory_count: snapshot.committed_memory_count,
        archived_memory_count: 0,
        deposition_pending_count: snapshot
            .deposition_proposed_count
            .saturating_sub(snapshot.deposition_accepted_write_count),
        deposition_accepted_count: snapshot.deposition_accepted_write_count,
        deposition_skipped_count,
        deposition_rejected_count: 0,
        committed_importance_count: snapshot.committed_importance_tag_count,
        skipped_deposition_rate: Some(memory_quality_rate(
            deposition_skipped_count,
            snapshot.deposition_proposed_count,
        )),
        recall_zero_match_rate: Some(memory_quality_rate_from_fraction(
            snapshot.zero_match_bucket_rate.store_empty
                + snapshot.zero_match_bucket_rate.no_terms
                + snapshot.zero_match_bucket_rate.below_min_score
                + snapshot.zero_match_bucket_rate.budget_exhausted,
            recall_denominator,
        )),
        recall_degraded_rate: Some(memory_quality_rate_from_fraction(
            snapshot.recall_state_rate.degraded,
            recall_denominator,
        )),
        recall_keyword_fallback_rate: Some(memory_quality_rate_from_fraction(
            snapshot.adapter_path_rate.keyword_fallback,
            recall_denominator,
        )),
        recall_high_confidence_rate: Some(memory_quality_rate_from_fraction(
            snapshot.importance_coverage_rate,
            snapshot.committed_memory_count,
        )),
        zero_match_bucket_rates: vec![
            memory_quality_zero_match_bucket_rate(
                "store_empty",
                snapshot.zero_match_bucket_rate.store_empty,
                recall_denominator,
            ),
            memory_quality_zero_match_bucket_rate(
                "no_terms",
                snapshot.zero_match_bucket_rate.no_terms,
                recall_denominator,
            ),
            memory_quality_zero_match_bucket_rate(
                "below_min_score",
                snapshot.zero_match_bucket_rate.below_min_score,
                recall_denominator,
            ),
            memory_quality_zero_match_bucket_rate(
                "budget_exhausted",
                snapshot.zero_match_bucket_rate.budget_exhausted,
                recall_denominator,
            ),
        ],
        adapter_path_rates: vec![
            memory_quality_adapter_path_rate(
                "fts",
                snapshot.adapter_path_rate.fts,
                recall_denominator,
            ),
            memory_quality_adapter_path_rate(
                "keyword_fallback",
                snapshot.adapter_path_rate.keyword_fallback,
                recall_denominator,
            ),
        ],
        vector_candidate_readiness: snapshot.vector_candidate_readiness.as_str().to_owned(),
        advisory_notes: snapshot.advisory_notes,
        degraded_reason: snapshot.degraded_reason,
    }
}

pub(super) fn memory_quality_rate(numerator: u32, denominator: u32) -> MemoryQualityRateSnapshot {
    MemoryQualityRateSnapshot {
        numerator,
        denominator,
        basis_points: basis_points(numerator, denominator),
    }
}

pub(super) fn memory_quality_rate_from_fraction(value: f64, denominator: u32) -> MemoryQualityRateSnapshot {
    let numerator = ((value.clamp(0.0, 1.0) * denominator as f64).round() as u32).min(denominator);
    memory_quality_rate(numerator, denominator)
}

pub(super) fn memory_quality_zero_match_bucket_rate(
    bucket: &str,
    value: f64,
    denominator: u32,
) -> MemoryQualityZeroMatchBucketRateSnapshot {
    MemoryQualityZeroMatchBucketRateSnapshot {
        bucket: bucket.to_owned(),
        rate: Some(memory_quality_rate_from_fraction(value, denominator)),
    }
}

pub(super) fn memory_quality_adapter_path_rate(
    adapter_path: &str,
    value: f64,
    denominator: u32,
) -> MemoryQualityAdapterPathRateSnapshot {
    MemoryQualityAdapterPathRateSnapshot {
        adapter_path: adapter_path.to_owned(),
        rate: Some(memory_quality_rate_from_fraction(value, denominator)),
    }
}

pub(super) fn basis_points(numerator: u32, denominator: u32) -> u32 {
    if denominator == 0 {
        return 0;
    }
    (((numerator as u64) * 10_000) / denominator as u64) as u32
}

