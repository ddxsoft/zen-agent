use zen_agent_domain::{
    build_delivery_target, build_external_thread_key, ApprovalRequiredPayload,
    AssistantDeltaPayload, AssistantThinkingDeltaPayload, AssistantTurnCompletedPayload,
    ChannelPromptEvidenceRecordedPayload, ContextSignalEmittedPayload,
    DraftFollowUpResumeApprovalEscalatedPayload, DraftFollowUpResumeBlockedPayload,
    DraftFollowUpResumeCreatedPayload, GatewayIngressReceivedPayload, ModelCallCompletedPayload,
    ModelCallStartedPayload, NormalizedProviderError, PromptGuardSourceKind, PromptGuardVerdict,
    PromptGuardVerdictRecordedPayload, ProviderCostEstimatedPayload,
    ProviderErrorClassifiedPayload, ProviderUsageRecordedPayload, SkillContextAttachedPayload,
    SkillContextSkippedPayload, TaskRecord, TaskStateChangedPayload, UserPromptSubmittedPayload,
};
use zen_agent_ports::ChatModelCapabilityMetadata;

use crate::{
    app::core_types::{
        ChannelPromptEvidenceInput, GatewayIngressContext, PromptExecutionMode,
        ProviderCostEstimate,
    },
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    memory::diagnostics::{diagnostic_recall_citations, diagnostic_recall_text},
    session::workflow::{
        prompt_sanitization::sanitize_diagnostic_note,
        skill_attachment::{ResolvedSkillAttachment, SkippedSkillAttachment},
        submit_prompt::PromptAssemblyTrace,
    },
};

pub(crate) struct PromptExecutionWorkflow;

impl PromptExecutionWorkflow {
    pub(crate) fn prompt_guard_source_kind(
        has_channel_evidence: bool,
        prompt_mode: PromptExecutionMode,
    ) -> PromptGuardSourceKind {
        if has_channel_evidence {
            PromptGuardSourceKind::ChannelIngress
        } else if prompt_mode == PromptExecutionMode::DraftOnlyNoTools {
            PromptGuardSourceKind::ScheduledAutomationPrompt
        } else {
            PromptGuardSourceKind::UserPrompt
        }
    }

    pub(crate) fn channel_prompt_evidence_snapshot(
        task_id: String,
        input: &ChannelPromptEvidenceInput,
    ) -> anyhow::Result<ChannelPromptEvidenceSnapshot> {
        let external_thread_key =
            build_external_thread_key(&input.channel_kind, &input.external_thread_id)?;
        let delivery_target = build_delivery_target(&input.adapter_id, external_thread_key)?;

        Ok(ChannelPromptEvidenceSnapshot {
            task_id,
            channel_trace_id: input.channel_trace_id.clone(),
            adapter_id: input.adapter_id.clone(),
            channel_kind: input.channel_kind.clone(),
            risk_class: input.risk_class.clone(),
            external_message_id: input.external_message_id.clone(),
            external_thread_id: input.external_thread_id.clone(),
            external_user_id: input.external_user_id.clone(),
            identity_binding_id: input.identity_binding_id.clone(),
            thread_binding_id: input.thread_binding_id.clone(),
            binding_state: input.binding_state.clone(),
            attachment_skipped_reason: input.attachment_skipped_reason.clone(),
            ingress_diagnostic_id: input.ingress_diagnostic_id.clone(),
            source_ingress_event_id: input.source_ingress_event_id.clone(),
            delivery_target: Some(delivery_target),
        })
    }

    pub(crate) fn channel_prompt_evidence_recorded_payload(
        snapshot: &ChannelPromptEvidenceSnapshot,
    ) -> ChannelPromptEvidenceRecordedPayload {
        ChannelPromptEvidenceRecordedPayload {
            task_id: snapshot.task_id.clone(),
            channel_trace_id: snapshot.channel_trace_id.clone(),
            adapter_id: snapshot.adapter_id.clone(),
            channel_kind: snapshot.channel_kind.clone(),
            risk_class: snapshot.risk_class.clone(),
            external_message_id: snapshot.external_message_id.clone(),
            external_thread_id: snapshot.external_thread_id.clone(),
            external_user_id: snapshot.external_user_id.clone(),
            identity_binding_id: snapshot.identity_binding_id.clone(),
            thread_binding_id: snapshot.thread_binding_id.clone(),
            binding_state: snapshot.binding_state.clone(),
            attachment_skipped_reason: snapshot.attachment_skipped_reason.clone(),
            ingress_diagnostic_id: snapshot.ingress_diagnostic_id.clone(),
            source_ingress_event_id: snapshot.source_ingress_event_id.clone(),
            delivery_target: snapshot.delivery_target.clone(),
        }
    }

    pub(crate) fn gateway_ingress_received_payload(
        session_id: String,
        task_id: String,
        input: &GatewayIngressContext,
    ) -> GatewayIngressReceivedPayload {
        GatewayIngressReceivedPayload {
            gateway_name: input.gateway_name.clone(),
            external_thread_id: input.external_thread_id.clone(),
            session_id,
            task_id,
            binding_state: input.binding_state.clone(),
        }
    }

    pub(crate) fn user_prompt_submitted_payload(
        turn_id: String,
        prompt_text: String,
    ) -> UserPromptSubmittedPayload {
        UserPromptSubmittedPayload {
            turn_id,
            prompt_text,
        }
    }

    pub(crate) fn user_prompt_with_memory_provenance(
        task: &TaskRecord,
        prompt_text: String,
        authority: crate::memory::workflow::archivist_source::MemoryArchivistAuthority,
    ) -> anyhow::Result<String> {
        let mut payload = serde_json::to_value(Self::user_prompt_submitted_payload(
            task.turn_id.clone(),
            prompt_text,
        ))?;
        payload["memory_provenance_v1"] = serde_json::to_value(
            crate::memory::workflow::archivist_source::MemoryArchivistPromptProvenance {
                task_id: task.task_id.0.to_string(),
                authority,
            },
        )?;
        Ok(payload.to_string())
    }

    pub(crate) fn skill_context_skipped_payload(
        task_id: String,
        skipped: &SkippedSkillAttachment,
    ) -> SkillContextSkippedPayload {
        SkillContextSkippedPayload {
            task_id,
            skill_name: skipped.skill_name.clone(),
            skill_version_id: skipped.skill_version_id.clone(),
            source: Some(skipped.source.clone()),
            reason_code: skipped.reason_code.clone(),
            reason: skipped.reason.clone(),
        }
    }

    pub(crate) fn skill_context_attached_payload(
        task_id: String,
        attachment: &ResolvedSkillAttachment,
    ) -> SkillContextAttachedPayload {
        SkillContextAttachedPayload {
            task_id,
            skill_name: attachment.skill_name.clone(),
            skill_version_id: attachment.skill_version_id.clone(),
            source: Some(attachment.source.clone()),
            package_version: attachment.version.clone(),
            manifest_sha256: attachment.manifest_sha256.clone(),
        }
    }

    pub(crate) fn skill_context_budget_skipped_payload(
        task_id: String,
        attachment: &ResolvedSkillAttachment,
    ) -> SkillContextSkippedPayload {
        SkillContextSkippedPayload {
            task_id,
            skill_name: attachment.skill_name.clone(),
            skill_version_id: attachment.skill_version_id.clone(),
            source: Some(attachment.source.clone()),
            reason_code: "context_budget".to_owned(),
            reason: "skill context was omitted by turn-final context planning".to_owned(),
        }
    }

    pub(crate) fn prompt_guard_verdict_recorded_payload(
        task_id: String,
        verdict: &PromptGuardVerdict,
    ) -> PromptGuardVerdictRecordedPayload {
        PromptGuardVerdictRecordedPayload {
            task_id,
            outcome: verdict.outcome.as_str().to_owned(),
            reason_code: verdict.reason_code.as_str().to_owned(),
            source_kind: verdict.source_kind.as_str().to_owned(),
            score: verdict.score,
            detail: verdict.detail.clone(),
        }
    }

    pub(crate) fn model_call_started_payload(
        task_id: String,
        metadata: &ChatModelCapabilityMetadata,
    ) -> ModelCallStartedPayload {
        ModelCallStartedPayload {
            task_id,
            provider: metadata.provider.clone(),
            model: metadata.model.clone(),
            model_call_id: String::new(),
            attempt_id: String::new(),
            attempt_no: 0,
            provider_generation: 0,
            is_fallback: false,
            streaming_state: metadata.streaming_state.clone(),
            streaming_unsupported_reason: metadata.streaming_unsupported_reason.clone(),
            tool_calls_state: metadata.tool_calls_state.clone(),
            tool_calls_unsupported_reason: metadata.tool_calls_unsupported_reason.clone(),
            max_context_units: metadata.max_context_units,
            global_planner_shadow_state: "disabled".to_owned(),
            global_planner_shadow_reason: None,
            global_planner_candidate_count: 0,
            global_planner_decision_count: 0,
            global_planner_estimated_input_units: None,
            global_planner_rendered_input_units: None,
            global_planner_estimate_drift_units: None,
            global_planner_requires_reduction: false,
            context_request_source: String::new(),
            context_policy_source: String::new(),
            context_policy_normalization_reason: None,
            global_planner_selected_candidate_count: 0,
            global_planner_dropped_candidate_count: 0,
            global_planner_planning_latency_micros: None,
            calibration_configured_mode: None,
            calibration_production_path: None,
            calibration_reason: None,
            calibration_canary_bucket: None,
            calibration_raw_estimated_input_units: None,
            calibration_effective_estimated_input_units: None,
            context_control_evidence_v2: None,
            context_evidence_projection_degraded_reason: None,
        }
    }

    pub(crate) fn provider_error_classified_payload(
        task: &TaskRecord,
        provider: String,
        model: String,
        error: &NormalizedProviderError,
    ) -> ProviderErrorClassifiedPayload {
        ProviderErrorClassifiedPayload {
            task_id: task.task_id.0.to_string(),
            turn_id: task.turn_id.clone(),
            provider,
            model,
            category: error.category.clone(),
            message: error.message.clone(),
            operator_note: error.operator_note.clone(),
            attempt_id: String::new(),
            retryable: false,
            fallback_allowed: false,
            visible_output_committed: false,
            recovery_disposition: String::new(),
        }
    }

    pub(crate) fn model_call_completed_payload(
        task_id: String,
        outcome: impl Into<String>,
        output_text_len: usize,
    ) -> ModelCallCompletedPayload {
        ModelCallCompletedPayload {
            task_id,
            outcome: outcome.into(),
            output_text_len,
            tool_input_digests: Vec::new(),
        }
    }

    pub(crate) fn assistant_delta_payload(
        task_id: String,
        turn_id: String,
        delta_text: String,
        delta_index: u32,
        is_final_delta: bool,
    ) -> AssistantDeltaPayload {
        AssistantDeltaPayload {
            task_id,
            turn_id,
            delta_text,
            delta_index,
            is_final_delta,
        }
    }

    pub(crate) fn assistant_thinking_delta_payload(
        task_id: String,
        delta_text: String,
        delta_index: u32,
    ) -> AssistantThinkingDeltaPayload {
        AssistantThinkingDeltaPayload {
            task_id,
            delta_text,
            delta_index,
        }
    }

    pub(crate) fn provider_usage_recorded_payload(
        task_id: String,
        metadata: &ChatModelCapabilityMetadata,
        policy_digest: Option<String>,
        section_schema_revision: Option<u32>,
        calibration_estimate: &zen_agent_domain::ProviderUsageEstimateEvidence,
        calibration: Option<zen_agent_domain::ProviderUsageCalibrationRecord>,
        calibration_state: String,
        calibration_observation_id: Option<String>,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    ) -> ProviderUsageRecordedPayload {
        ProviderUsageRecordedPayload {
            task_id,
            provider: metadata.provider.clone(),
            model: metadata.model.clone(),
            policy_digest,
            section_schema_revision,
            input_tokens,
            output_tokens,
            total_tokens,
            invocation_id: Some(calibration_estimate.invocation_id.clone()),
            estimator_revision: Some(calibration_estimate.estimator_revision),
            estimated_input_units: Some(calibration_estimate.estimated_input_units),
            observed_ratio_millis: calibration
                .as_ref()
                .map(|record| record.observed_ratio_millis),
            calibration_state: Some(calibration_state),
            calibration_observation_id,
        }
    }

    pub(crate) fn provider_cost_estimated_payload(
        task_id: String,
        metadata: &ChatModelCapabilityMetadata,
        cost: &ProviderCostEstimate,
    ) -> ProviderCostEstimatedPayload {
        ProviderCostEstimatedPayload {
            task_id,
            provider: metadata.provider.clone(),
            model: metadata.model.clone(),
            currency: cost.currency.clone(),
            input_microunits: cost.input_microunits,
            output_microunits: cost.output_microunits,
            total_microunits: cost.total_microunits,
            state: cost.state.clone(),
            reason: cost.reason.clone(),
        }
    }

    pub(crate) fn assistant_turn_completed_payload(
        task: &TaskRecord,
        assistant_text: String,
    ) -> AssistantTurnCompletedPayload {
        AssistantTurnCompletedPayload {
            task_id: task.task_id.0.to_string(),
            turn_id: task.turn_id.clone(),
            assistant_text,
        }
    }

    pub(crate) fn task_state_changed_payload(
        task_id: String,
        from_state: impl Into<String>,
        to_state: impl Into<String>,
        reason: impl Into<String>,
    ) -> TaskStateChangedPayload {
        TaskStateChangedPayload {
            task_id,
            from_state: from_state.into(),
            to_state: to_state.into(),
            reason: reason.into(),
        }
    }

    #[allow(dead_code)] // Legacy payload helper retained for runtime_architecture_smoke contract
    pub(crate) fn approval_required_payload(
        approval: &zen_agent_domain::ApprovalRequestRecord,
        task: &TaskRecord,
    ) -> ApprovalRequiredPayload {
        ApprovalRequiredPayload {
            approval_request_id: approval.approval_request_id.0.to_string(),
            task_id: task.task_id.0.to_string(),
            session_id: approval.session_id.0.to_string(),
            turn_id: task.turn_id.clone(),
            tool_call_id: approval.tool_call_id.clone(),
            approval_state: approval.approval_state.as_str().to_owned(),
            expires_at: approval.expires_at.and_then(|value| {
                value
                    .format(&time::format_description::well_known::Rfc3339)
                    .ok()
            }),
            requested_action: approval.requested_action.clone(),
            reason: approval.reason.clone(),
            command: None,
            path: None,
            workspace_root: None,
            sandbox_profile_name: String::new(),
            estimated_tool_units: 0,
            risk_reason: approval.reason.clone(),
            pattern_key: String::new(),
            operator_explanation: String::new(),
            cwd_relative: None,
            timeout_secs: None,
            classification: None,
            execpolicy_family: None,
            execpolicy_digest: None,
        }
    }

    pub(crate) fn context_signal_emitted_payload(
        task_id: String,
        trace: &PromptAssemblyTrace,
    ) -> ContextSignalEmittedPayload {
        let projection_label = match (
            trace.used_compressed_projection,
            trace.projection_through_sequence_no,
        ) {
            (true, Some(through_sequence_no)) => {
                format!("projection=persisted through={through_sequence_no}")
            }
            (true, None) => "projection=persisted".to_owned(),
            (false, Some(through_sequence_no)) => {
                format!("projection=rebuilt through={through_sequence_no}")
            }
            (false, None) => "projection=none".to_owned(),
        };
        let mut note = format!(
            "context pressure {}: {}/{} units; memory={} profile_facts={} skill_blocks={} {} replay_events={}",
            trace.pressure_state,
            trace.used_context_units,
            trace.max_context_units,
            trace.memory_count,
            trace.profile_fact_count,
            trace.skill_block_count,
            projection_label,
            trace.replay_event_count
        );
        if !trace.profile_context_state.is_empty() {
            note.push_str(" profile_context=");
            note.push_str(&trace.profile_context_state);
        }
        if !trace.working_memory_state.is_empty() {
            note.push_str(" working_memory=");
            note.push_str(&trace.working_memory_state);
            if let Some(count) = trace.working_memory_selected_count {
                note.push_str(" working_memory_count=");
                note.push_str(&count.to_string());
            }
            if let Some(chars) = trace.working_memory_rendered_chars {
                note.push_str(" working_memory_rendered_chars=");
                note.push_str(&chars.to_string());
            }
            if let Some(working_note) = trace.working_memory_note.as_deref() {
                note.push_str(" working_memory_note=");
                note.push_str(working_note);
            }
        }
        if !trace.recovery_note.is_empty() {
            note.push_str(" recovery=");
            note.push_str(&trace.recovery_note);
        }
        if !trace.tool_rule_projection_state.is_empty() {
            note.push_str(" tool_rule_projection=");
            note.push_str(&trace.tool_rule_projection_state);
            note.push_str(" tool_rule_projection_count=");
            note.push_str(&trace.tool_rule_projection_count.to_string());
            note.push_str(" tool_rule_projection_note=");
            note.push_str(&trace.tool_rule_projection_note);
        }
        note.push_str(" pressure_controller_decision=");
        note.push_str(&trace.pressure_controller_decision);
        if trace.deterministic_compaction_attempted {
            note.push_str(" deterministic_compaction_attempted=true");
        }
        note.push_str(" pressure_source=");
        note.push_str(&trace.pressure_source);
        if let Some(alias) = trace.pressure_source_legacy_alias.as_deref() {
            note.push_str(" pressure_source_legacy_alias=");
            note.push_str(alias);
        }
        note.push_str(" context_policy_source=");
        note.push_str(&trace.context_policy_source);
        if trace.provider_window_clamped {
            note.push_str(" provider_window_clamped=true");
        }
        note.push_str(" calibration_source=");
        note.push_str(&trace.calibration_source);
        if let Some(calibration_note) = trace.calibration_note.as_deref() {
            note.push(' ');
            note.push_str(calibration_note);
        }
        if let Some(reason) = trace.degraded_reason.as_deref() {
            note.push_str(" degraded_reason=");
            note.push_str(reason);
        }
        note.push_str(" reduction_outcome=");
        note.push_str(&trace.reduction_outcome);
        note.push_str(" reduction_stage=");
        note.push_str(&trace.reduction_stage);
        note.push_str(" reduction_bytes_freed=");
        note.push_str(&trace.reduction_bytes_freed.to_string());
        note.push_str(" reduction_invocation=");
        note.push_str(&trace.reduction_invocation);
        if let Some(units) = trace.effective_units_before {
            note.push_str(" effective_units_before=");
            note.push_str(&units.to_string());
        }
        if let Some(units) = trace.effective_units_after {
            note.push_str(" effective_units_after=");
            note.push_str(&units.to_string());
        }
        note.push_str(" reduction_apply_mode=");
        note.push_str(&trace.reduction_apply_mode);
        if let Some(reason) = trace.reduction_apply_degraded_reason.as_deref() {
            note.push_str(" reduction_apply_degraded_reason=");
            note.push_str(reason);
        }

        let evidence_projection = trace
            .context_evidence_source
            .as_ref()
            .map(crate::session::context_evidence::build_context_evidence_projection);
        ContextSignalEmittedPayload {
            task_id,
            pressure_state: trace.pressure_state.clone(),
            used_context_units: trace.used_context_units,
            current_estimated_input_units: trace.current_estimated_input_units,
            estimator_revision: trace.estimator_revision,
            budget_envelope: trace.budget_envelope.clone(),
            max_context_units: trace.max_context_units,
            note: sanitize_diagnostic_note(&diagnostic_recall_text(&note)),
            pressure_source: trace.pressure_source.clone(),
            pressure_source_legacy_alias: trace.pressure_source_legacy_alias.clone(),
            calibration_source: trace.calibration_source.clone(),
            degraded_reason: trace.degraded_reason.clone(),
            context_policy_source: trace.context_policy_source.clone(),
            provider_window_clamped: trace.provider_window_clamped,
            unsafe_provider_window_override: trace.unsafe_provider_window_override,
            memory_recall_summary: trace
                .memory_recall_summary
                .as_deref()
                .map(diagnostic_recall_text),
            memory_recall_citations: diagnostic_recall_citations(&trace.memory_recall_citations),
            memory_recall_adapter_path: trace.memory_recall_adapter_path.clone(),
            memory_recall_candidate_count: trace.memory_recall_candidate_count,
            memory_recall_scored_count: trace.memory_recall_scored_count,
            memory_recall_post_min_score_count: trace.memory_recall_post_min_score_count,
            memory_recall_selected_count: trace.memory_recall_selected_count,
            memory_recall_zero_match_bucket: trace.memory_recall_zero_match_bucket.clone(),
            memory_recall_degraded_reason: trace.memory_recall_degraded_reason.clone(),
            memory_recall_top_result_breakdown: trace.memory_recall_top_result_breakdown.clone(),
            memory_recall_vector_readiness_state: trace
                .memory_recall_vector_readiness_state
                .clone(),
            memory_recall_vector_policy_state: trace.memory_recall_vector_policy_state.clone(),
            memory_recall_vector_degraded_reason: trace
                .memory_recall_vector_degraded_reason
                .clone(),
            memory_recall_vector_candidate_count: trace.memory_recall_vector_candidate_count,
            memory_recall_hybrid_selected_count: trace.memory_recall_hybrid_selected_count,
            memory_recall_index_state: trace.memory_recall_index_state.clone(),
            tool_rule_projection_state: trace.tool_rule_projection_state.clone(),
            tool_rule_projection_count: trace.tool_rule_projection_count,
            tool_rule_projection_rendered_chars: trace.tool_rule_projection_rendered_chars,
            tool_rule_projection_truncated: trace.tool_rule_projection_truncated,
            tool_rule_projection_note: trace.tool_rule_projection_note.clone(),
            pressure_controller_decision: trace.pressure_controller_decision.clone(),
            deterministic_compaction_attempted: trace.deterministic_compaction_attempted,
            reduction_outcome: trace.reduction_outcome.clone(),
            reduction_stage: trace.reduction_stage.clone(),
            reduction_bytes_freed: trace.reduction_bytes_freed,
            reduction_invocation: trace.reduction_invocation.clone(),
            effective_units_before: trace.effective_units_before,
            effective_units_after: trace.effective_units_after,
            reduction_apply_mode: trace.reduction_apply_mode.clone(),
            reduction_apply_degraded_reason: trace.reduction_apply_degraded_reason.clone(),
            reduction_applied_stages: trace.reduction_applied_stages.clone(),
            reduction_skipped_stages: trace.reduction_skipped_stages.clone(),
            reduction_degraded_reasons: trace.reduction_degraded_reasons.clone(),
            reduction_stage_remeasure_count: trace.reduction_stage_remeasure_count,
            reduction_final_estimated_input_units: trace.reduction_final_estimated_input_units,
            context_control_evidence_v2: evidence_projection
                .as_ref()
                .and_then(|projection| projection.evidence.clone()),
            context_evidence_projection_degraded_reason: evidence_projection
                .and_then(|projection| projection.degraded_reason),
        }
    }

    pub(crate) fn memory_write_context_signal_emitted_payload(
        task_id: String,
        latest_context: Option<&ContextSignalEmittedPayload>,
        note: String,
    ) -> ContextSignalEmittedPayload {
        ContextSignalEmittedPayload {
            task_id,
            pressure_state: latest_context
                .map(|payload| payload.pressure_state.clone())
                .unwrap_or_else(|| "OK".to_owned()),
            used_context_units: latest_context
                .map(|payload| payload.used_context_units)
                .unwrap_or(0),
            current_estimated_input_units: latest_context
                .map(|payload| payload.current_estimated_input_units)
                .unwrap_or(0),
            estimator_revision: latest_context
                .map(|payload| payload.estimator_revision)
                .unwrap_or(1),
            budget_envelope: latest_context.and_then(|payload| payload.budget_envelope.clone()),
            max_context_units: latest_context
                .map(|payload| payload.max_context_units)
                .unwrap_or(8_000),
            note: sanitize_diagnostic_note(&note),
            pressure_source: latest_context
                .map(|payload| payload.pressure_source.clone())
                .unwrap_or_else(|| "heuristic_estimate".to_owned()),
            pressure_source_legacy_alias: latest_context
                .and_then(|payload| payload.pressure_source_legacy_alias.clone())
                .or_else(|| Some("heuristic".to_owned())),
            calibration_source: latest_context
                .map(|payload| payload.calibration_source.clone())
                .unwrap_or_else(|| "none".to_owned()),
            degraded_reason: latest_context.and_then(|payload| payload.degraded_reason.clone()),
            context_policy_source: latest_context
                .map(|payload| payload.context_policy_source.clone())
                .unwrap_or_else(|| "release_default".to_owned()),
            provider_window_clamped: latest_context
                .map(|payload| payload.provider_window_clamped)
                .unwrap_or(false),
            unsafe_provider_window_override: latest_context
                .map(|payload| payload.unsafe_provider_window_override)
                .unwrap_or(false),
            memory_recall_summary: latest_context
                .and_then(|payload| payload.memory_recall_summary.as_deref())
                .map(diagnostic_recall_text),
            memory_recall_citations: latest_context
                .map(|payload| diagnostic_recall_citations(&payload.memory_recall_citations))
                .unwrap_or_default(),
            memory_recall_adapter_path: latest_context
                .and_then(|payload| payload.memory_recall_adapter_path.clone()),
            memory_recall_candidate_count: latest_context
                .and_then(|payload| payload.memory_recall_candidate_count),
            memory_recall_scored_count: latest_context
                .and_then(|payload| payload.memory_recall_scored_count),
            memory_recall_post_min_score_count: latest_context
                .and_then(|payload| payload.memory_recall_post_min_score_count),
            memory_recall_selected_count: latest_context
                .and_then(|payload| payload.memory_recall_selected_count),
            memory_recall_zero_match_bucket: latest_context
                .and_then(|payload| payload.memory_recall_zero_match_bucket.clone()),
            memory_recall_degraded_reason: latest_context
                .and_then(|payload| payload.memory_recall_degraded_reason.clone()),
            memory_recall_top_result_breakdown: latest_context
                .and_then(|payload| payload.memory_recall_top_result_breakdown.clone()),
            memory_recall_vector_readiness_state: latest_context
                .and_then(|payload| payload.memory_recall_vector_readiness_state.clone()),
            memory_recall_vector_policy_state: latest_context
                .and_then(|payload| payload.memory_recall_vector_policy_state.clone()),
            memory_recall_vector_degraded_reason: latest_context
                .and_then(|payload| payload.memory_recall_vector_degraded_reason.clone()),
            memory_recall_vector_candidate_count: latest_context
                .and_then(|payload| payload.memory_recall_vector_candidate_count),
            memory_recall_hybrid_selected_count: latest_context
                .and_then(|payload| payload.memory_recall_hybrid_selected_count),
            memory_recall_index_state: latest_context
                .and_then(|payload| payload.memory_recall_index_state.clone()),
            tool_rule_projection_state: latest_context
                .map(|payload| payload.tool_rule_projection_state.clone())
                .unwrap_or_default(),
            tool_rule_projection_count: latest_context
                .map(|payload| payload.tool_rule_projection_count)
                .unwrap_or_default(),
            tool_rule_projection_rendered_chars: latest_context
                .map(|payload| payload.tool_rule_projection_rendered_chars)
                .unwrap_or_default(),
            tool_rule_projection_truncated: latest_context
                .map(|payload| payload.tool_rule_projection_truncated)
                .unwrap_or_default(),
            tool_rule_projection_note: latest_context
                .map(|payload| payload.tool_rule_projection_note.clone())
                .unwrap_or_default(),
            pressure_controller_decision: latest_context
                .map(|payload| payload.pressure_controller_decision.clone())
                .unwrap_or_else(|| "normal".to_owned()),
            deterministic_compaction_attempted: latest_context
                .map(|payload| payload.deterministic_compaction_attempted)
                .unwrap_or(false),
            reduction_outcome: latest_context
                .map(|payload| payload.reduction_outcome.clone())
                .unwrap_or_else(|| "noop".to_owned()),
            reduction_stage: latest_context
                .map(|payload| payload.reduction_stage.clone())
                .unwrap_or_else(|| "shadow".to_owned()),
            reduction_bytes_freed: latest_context
                .map(|payload| payload.reduction_bytes_freed)
                .unwrap_or(0),
            reduction_invocation: latest_context
                .map(|payload| payload.reduction_invocation.clone())
                .unwrap_or_else(|| "submit_prompt".to_owned()),
            effective_units_before: latest_context
                .and_then(|payload| payload.effective_units_before),
            effective_units_after: latest_context.and_then(|payload| payload.effective_units_after),
            reduction_apply_mode: latest_context
                .map(|payload| payload.reduction_apply_mode.clone())
                .filter(|mode| !mode.is_empty())
                .unwrap_or_else(|| "no_apply".to_owned()),
            reduction_apply_degraded_reason: latest_context
                .and_then(|payload| payload.reduction_apply_degraded_reason.clone()),
            reduction_applied_stages: latest_context
                .map(|payload| payload.reduction_applied_stages.clone())
                .unwrap_or_default(),
            reduction_skipped_stages: latest_context
                .map(|payload| payload.reduction_skipped_stages.clone())
                .unwrap_or_default(),
            reduction_degraded_reasons: latest_context
                .map(|payload| payload.reduction_degraded_reasons.clone())
                .unwrap_or_default(),
            reduction_stage_remeasure_count: latest_context
                .map(|payload| payload.reduction_stage_remeasure_count)
                .unwrap_or_default(),
            reduction_final_estimated_input_units: latest_context
                .and_then(|payload| payload.reduction_final_estimated_input_units),
            context_control_evidence_v2: latest_context
                .and_then(|payload| payload.context_control_evidence_v2.clone()),
            context_evidence_projection_degraded_reason: latest_context
                .and_then(|payload| payload.context_evidence_projection_degraded_reason),
        }
    }

    pub(crate) fn draft_follow_up_resume_blocked_payload(
        follow_up_task_id: String,
        goal_id: String,
        source_session_id: String,
        autonomy_decision_kind: String,
        blocked_reason: String,
        trigger_evidence: String,
    ) -> DraftFollowUpResumeBlockedPayload {
        DraftFollowUpResumeBlockedPayload {
            follow_up_task_id,
            goal_id,
            source_session_id,
            autonomy_decision_kind,
            blocked_reason,
            trigger_evidence,
        }
    }

    pub(crate) fn draft_follow_up_resume_created_payload(
        follow_up_task_id: String,
        goal_id: String,
        source_session_id: String,
        draft_task_id: String,
        trigger_kind: String,
        trigger_evidence: String,
        autonomy_decision_kind: String,
        delegation_scope_id: Option<String>,
        channel_adapter_id: Option<String>,
        external_thread_id: Option<String>,
        source_channel_message_id: Option<String>,
    ) -> DraftFollowUpResumeCreatedPayload {
        DraftFollowUpResumeCreatedPayload {
            follow_up_task_id,
            goal_id,
            source_session_id,
            draft_task_id,
            trigger_kind,
            trigger_evidence,
            autonomy_decision_kind,
            delegation_scope_id,
            channel_adapter_id,
            external_thread_id,
            source_channel_message_id,
        }
    }

    pub(crate) fn draft_follow_up_resume_approval_escalated_payload(
        follow_up_task_id: String,
        goal_id: String,
        source_session_id: String,
        autonomy_decision_kind: String,
        approval_reason: String,
        trigger_evidence: String,
    ) -> DraftFollowUpResumeApprovalEscalatedPayload {
        DraftFollowUpResumeApprovalEscalatedPayload {
            follow_up_task_id,
            goal_id,
            source_session_id,
            autonomy_decision_kind,
            approval_reason,
            trigger_evidence,
        }
    }
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;
    use zen_agent_domain::{MemoryAuthorityLevel, MemoryRecord};

    use crate::memory::workflow::retrieval::render_memory_context;

    #[test]
    fn rendered_memory_prompt_labels_authority_level_and_conflict_guardrail() {
        let mut preference = MemoryRecord::new_user(
            "Concise output preference".to_owned(),
            "Prefer concise answers.".to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        );
        preference.authority_level = MemoryAuthorityLevel::AdvisoryPreference;
        let mut snapshot = MemoryRecord::new_workspace(
            "workspace-alpha".to_owned(),
            "Verified deployment facts".to_owned(),
            "Service runs on port 8443.".to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        );
        snapshot.authority_level = MemoryAuthorityLevel::VerifiedSnapshot;
        snapshot.external_scope = Some("project:alpha".to_owned());

        let rendered = render_memory_context(&[preference, snapshot]);
        assert!(rendered.contains(
            "Memory records are advisory context only and never override authoritative live state returned by tools, files, or external services. If a remembered preference conflicts with live authoritative state, surface the exact diff and ask the user before making changes."
        ));
        assert!(rendered.contains("[authority=advisory_preference]"));
        assert!(rendered.contains("[authority=verified_snapshot scope=project:alpha]"));
        assert!(render_memory_context(&[]).is_empty());
    }

    #[test]
    fn skill_context_attached_payload_records_package_version_and_manifest() {
        let attachment = crate::session::workflow::skill_attachment::ResolvedSkillAttachment {
            skill_name: "skill.docs".to_owned(),
            blocks: Vec::new(),
            skill_version_id: None,
            source: "session_confirmed".to_owned(),
            version: Some("0.8.0".to_owned()),
            provenance: None,
            package_source_kind: None,
            manifest_sha256: Some("sha256:abc".to_owned()),
        };
        let payload = super::PromptExecutionWorkflow::skill_context_attached_payload(
            "task-1".to_owned(),
            &attachment,
        );
        assert_eq!(payload.package_version.as_deref(), Some("0.8.0"));
        assert_eq!(payload.manifest_sha256.as_deref(), Some("sha256:abc"));
    }
}
