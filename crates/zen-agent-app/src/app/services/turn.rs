use std::sync::Arc;

use anyhow::Result;
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    AssistantThinkingDeltaPayload, ContextSignalEmittedPayload, LlmCompactionBreakerPolicy,
    LlmCompactionPolicy, MemoryEvidenceChunk, MemoryEvidenceQuery, MemoryEvidenceRetrievalScope,
    MemoryRecallCitationPayload, MemoryRuntimeState, ModelCallStartedPayload,
    PromptGuardVerdictRecordedPayload, ProviderCostEstimatedPayload,
    ProviderErrorClassifiedPayload, ProviderUsageRecordedPayload,
    ReactiveRetryAttemptRecordedPayload, RuntimeEventKind, RuntimeEventRecord, SessionId,
    SessionRecord, StewardshipGoal, ToolCallCompletedPayload,
};
use zen_agent_ports::{
    ChatModelPort, ContextProjectionStorePort, ExtensionCatalogPort, MemoryEvidenceStorePort,
    MemoryStorePort, ProfileFactStorePort, PromptGuardPort, RuntimeEventStorePort,
    StewardshipStorePort,
};

use crate::app::{
    contracts::{
        ModelTurnGateway, PromptContextDiagnosticsReader, PromptContextSources,
        PromptGuardDiagnostics, ReadinessPromptContextReader, ReadinessProviderReader,
        RuntimeSideEffects, SessionProjectionDiagnosticsInput, SessionProviderToolDiagnosticsInput,
        SessionRuntimeEventDiagnosticsInput, ToolCompactionDiagnostics,
    },
    core_types::{PromptContextSourceData, PromptContextSourceRequest, ProviderCostEstimator},
};
use crate::mcp::diagnostics::build_mcp_tool_invoke_outcome_from_tool_output;
use crate::readiness::{
    snapshot::ReadinessCheckSnapshot,
    workflow::{
        build_llm_compaction_readiness_check, build_prompt_context_readiness_check,
        LlmCompactionReadinessInput, PromptContextReadinessInput, ProviderReadinessInput,
    },
};
use crate::session::diagnostics::{
    build_latest_compaction_checkpoint_diagnostics, build_llm_compaction_diagnostics,
    build_prompt_context_compression_readiness_evidence, latest_reactive_retry_attempt_payload,
    LatestCompactionCheckpointDiagnosticsSnapshot, LlmCompactionDiagnosticsSnapshot,
    PromptContextCompressionReadinessEvidence,
};
use crate::session::workflow::{
    replay::load_or_rebuild_session_prompt_context,
    skill_attachment::SkillAttachmentResolution,
    submit_prompt::{assemble_turn_messages_with_trace, CompressionPromptContext},
};
use crate::task::workflow::tool_calls::{
    latest_tool_outcome_projection, LatestToolOutcomeProjection,
};

#[derive(Clone)]
pub(crate) struct TurnServiceDeps {
    pub chat_model: Arc<dyn ChatModelPort>,
    #[allow(dead_code)]
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub memories: Arc<dyn MemoryStorePort>,
    pub memory_evidence: Arc<dyn MemoryEvidenceStorePort>,
    pub profiles: Arc<dyn ProfileFactStorePort>,
    #[allow(dead_code)]
    pub extension_catalog: Arc<dyn ExtensionCatalogPort>,
    pub extensions: Arc<super::extensions::ExtensionService>,
    pub tool: Arc<super::tool::ToolService>,
    pub stewardship: Arc<dyn StewardshipStorePort>,
    pub context_sources: Option<Arc<dyn PromptContextSources>>,
    #[allow(dead_code)]
    pub provider_cost_estimator: Option<ProviderCostEstimator>,
    pub llm_compaction_policy: LlmCompactionPolicy,
    #[allow(dead_code)]
    pub llm_compaction_breaker_policy: LlmCompactionBreakerPolicy,
    #[allow(dead_code)]
    pub side_effects: Option<Arc<dyn RuntimeSideEffects>>,
}

#[derive(Clone)]
pub(crate) struct PromptContextReadinessEstimateInput {
    pub session: Option<SessionRecord>,
    pub workspace_id: String,
    pub prompt_text: Option<String>,
    pub skill_resolution: SkillAttachmentResolution,
}

#[derive(Clone)]
pub(crate) struct TurnService {
    deps: TurnServiceDeps,
}

impl TurnService {
    pub(crate) fn new(deps: TurnServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "turn"
    }

    #[allow(dead_code)]
    pub(crate) async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> Result<PromptContextSourceData> {
        let Some(context_sources) = self.deps.context_sources.as_ref() else {
            return Ok(PromptContextSourceData::default());
        };

        context_sources.load(input).await
    }

    pub(crate) async fn inspect_llm_compaction_readiness_check(
        &self,
        session_id: Option<&SessionId>,
        provider_capable: bool,
    ) -> Result<ReadinessCheckSnapshot> {
        let diagnostics = if let Some(session_id) = session_id {
            build_llm_compaction_diagnostics(
                self.deps.context_projections.as_ref(),
                session_id,
                &self.deps.llm_compaction_policy,
            )
            .await?
        } else {
            LlmCompactionDiagnosticsSnapshot {
                policy_enabled: false,
                configured_mode: self.deps.llm_compaction_policy.mode.as_str().to_owned(),
                active_mode: "deterministic".to_owned(),
                breaker_state: "operator_disabled".to_owned(),
                breaker_reason: Some("operator_disabled".to_owned()),
                consecutive_failures: 0,
                latest_attempt_id: None,
                latest_attempt_layer: None,
                latest_attempt_state: None,
                latest_attempt_provider: None,
                latest_attempt_model: None,
                latest_attempt_input_units: None,
                latest_attempt_output_units: None,
                latest_attempt_fallback_reason: None,
                latest_attempt_validation_failure: None,
                latest_attempt_cost_micros: None,
                deterministic_fallback_available: true,
            }
        };

        Ok(build_llm_compaction_readiness_check(
            LlmCompactionReadinessInput {
                policy_enabled: diagnostics.policy_enabled,
                configured_mode: diagnostics.configured_mode,
                provider_capable,
                breaker_state: diagnostics.breaker_state,
                breaker_reason: diagnostics.breaker_reason,
                consecutive_failures: diagnostics.consecutive_failures,
                latest_attempt_state: diagnostics.latest_attempt_state,
                latest_fallback_reason: diagnostics.latest_attempt_fallback_reason,
                deterministic_fallback_available: diagnostics.deterministic_fallback_available,
            },
        ))
    }

    pub(crate) fn inspect_provider_readiness_input(
        &self,
        tool_prompt_requested: bool,
    ) -> (ProviderReadinessInput, bool) {
        let metadata = self.deps.chat_model.capability_metadata();
        let provider_capable = metadata.max_context_units.is_some_and(|units| units > 0);
        (
            ProviderReadinessInput {
                provider: metadata.provider,
                model: metadata.model,
                streaming_state: metadata.streaming_state,
                streaming_unsupported_reason: metadata.streaming_unsupported_reason,
                tool_calls_state: metadata.tool_calls_state,
                tool_calls_unsupported_reason: metadata.tool_calls_unsupported_reason,
                max_context_units: metadata.max_context_units,
                tool_prompt_requested,
            },
            provider_capable,
        )
    }

    pub(crate) fn inspect_prompt_context_readiness_check(
        &self,
        input: PromptContextReadinessInput,
    ) -> ReadinessCheckSnapshot {
        build_prompt_context_readiness_check(input)
    }

    pub(crate) async fn estimate_prompt_context_readiness_input(
        &self,
        input: PromptContextReadinessEstimateInput,
    ) -> Result<PromptContextReadinessInput> {
        let prompt_text = input.prompt_text.as_deref().unwrap_or_default();
        let session = input.session.as_ref();
        let (
            replay_events,
            compressed_block,
            used_compressed_projection,
            through_sequence_no,
            source_first,
            source_last,
            compression_reason,
            checkpoint_block,
            checkpoint_layer,
            checkpoint_source_range,
            latest_sequence_no,
            recovery_base_note,
        ) = if let Some(session) = session {
            let prompt_context = load_or_rebuild_session_prompt_context::<
                dyn RuntimeEventStorePort,
                dyn ContextProjectionStorePort,
            >(
                &session.session_id,
                &input.workspace_id,
                self.deps.runtime_events.as_ref(),
                self.deps.context_projections.as_ref(),
                &ContextCompressionPolicy::for_p4_m2(),
            )
            .await?;
            let used_compressed_projection = prompt_context.compressed_block.is_some();
            let replay_events = self
                .build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
                .await?;
            let recovery_note = build_readiness_recovery_note(
                &prompt_context,
                MemoryRuntimeState::Skipped.as_note_str(),
                0,
                "readiness_estimate",
                None,
            );
            (
                replay_events,
                prompt_context.compressed_block,
                used_compressed_projection,
                prompt_context.through_sequence_no,
                prompt_context.source_first_sequence_no,
                prompt_context.source_last_sequence_no,
                prompt_context.compression_reason,
                prompt_context.checkpoint_block,
                prompt_context.checkpoint_layer,
                prompt_context.checkpoint_source_range,
                Some(prompt_context.latest_sequence_no),
                recovery_note,
            )
        } else {
            (
                Vec::new(),
                None,
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                "projection=none memory_recall=skipped memory_recall_count=0 memory_recall_note=no_session".to_owned(),
            )
        };

        let memories = match session {
            Some(session) => self
                .deps
                .memories
                .list_context_memories_for_owner(
                    &session.owner_id,
                    &session.workspace_id,
                    Some(&session.session_id),
                    None,
                )
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let (profile_facts, profile_context_state, profile_context_note) = match session {
            Some(session) => match self
                .deps
                .profiles
                .list_active_profile_facts_for_context(&session.owner_id, &input.workspace_id, 16)
                .await
            {
                Ok(profile_facts) if profile_facts.is_empty() => (
                    profile_facts,
                    "skipped".to_owned(),
                    "no_profile_facts".to_owned(),
                ),
                Ok(profile_facts) => (profile_facts, "ok".to_owned(), "used".to_owned()),
                Err(_) => (
                    Vec::new(),
                    "degraded".to_owned(),
                    "fallback_without_profile".to_owned(),
                ),
            },
            None => (Vec::new(), "skipped".to_owned(), "no_session".to_owned()),
        };
        let skill_blocks = input
            .skill_resolution
            .attached
            .iter()
            .flat_map(|attachment| attachment.blocks.clone())
            .collect::<Vec<_>>();
        let visible_tools = self.deps.tool.list_visible_tools_for_model().await?;
        let skill_index = match session {
            Some(session) => {
                self.deps
                    .extensions
                    .load_skill_index_entries_with_tools_for_session(session, &visible_tools)
                    .await
            }
            None => {
                self.deps
                    .extensions
                    .load_skill_index_entries_with_tools(&visible_tools)
                    .await
            }
        };
        let memory_evidence_chunks = match session {
            Some(session) => self
                .retrieve_memory_evidence_for_prompt(session, 8)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let mut recovery_note = recovery_base_note;
        recovery_note.push_str(" profile_context=");
        recovery_note.push_str(&profile_context_state);
        recovery_note.push_str(" profile_facts=");
        recovery_note.push_str(&profile_facts.len().to_string());
        recovery_note.push_str(" profile_context_note=");
        recovery_note.push_str(&profile_context_note);

        let (_, mut trace) = assemble_turn_messages_with_trace(
            &input.workspace_id,
            &memories,
            &memory_evidence_chunks,
            &profile_facts,
            &skill_blocks,
            &skill_index,
            None,
            CompressionPromptContext {
                compressed_context: compressed_block.as_deref(),
                checkpoint_block: checkpoint_block.as_deref(),
                checkpoint_layer: checkpoint_layer.as_deref(),
                checkpoint_source_range,
            },
            &replay_events,
            prompt_text,
            used_compressed_projection,
            through_sequence_no,
            source_first,
            source_last,
            compression_reason.as_deref(),
            recovery_note,
        )?;
        trace.profile_context_state = profile_context_state.to_ascii_uppercase();
        let checkpoint_diagnostics = match session {
            Some(session) => build_latest_compaction_checkpoint_diagnostics(
                self.deps.context_projections.as_ref(),
                &session.session_id,
                latest_sequence_no,
            )
            .await
            .ok(),
            None => None,
        };
        let latest_retry_attempt = match session {
            Some(session) => self
                .deps
                .runtime_events
                .list_session_events(&session.session_id)
                .await
                .ok()
                .and_then(|events| latest_reactive_retry_attempt_payload(&events)),
            None => None,
        };
        let compression_evidence = self.inspect_prompt_context_compression_readiness_evidence(
            checkpoint_diagnostics.as_ref(),
            latest_retry_attempt.as_ref(),
            checkpoint_layer,
        );

        Ok(PromptContextReadinessInput {
            used_context_units: trace.used_context_units,
            max_context_units: trace.max_context_units,
            pressure_state: trace.pressure_state,
            memory_count: trace.memory_count,
            profile_fact_count: trace.profile_fact_count,
            skill_block_count: trace.skill_block_count,
            replay_event_count: trace.replay_event_count,
            used_compressed_projection: trace.used_compressed_projection,
            projection_through_sequence_no: trace.projection_through_sequence_no,
            profile_context_state: trace.profile_context_state,
            recovery_note: trace.recovery_note,
            compression_layer: compression_evidence.compression_layer,
            latest_checkpoint_id: compression_evidence.latest_checkpoint_id,
            checkpoint_gap: compression_evidence.checkpoint_gap,
            microcompact_available: compression_evidence.microcompact_available,
            reactive_retry_available: compression_evidence.reactive_retry_available,
            latest_retry_state: compression_evidence.latest_retry_state,
            input_units: trace.used_context_units,
            projected_output_units: trace
                .max_context_units
                .saturating_sub(trace.used_context_units),
        })
    }

    pub(crate) fn inspect_prompt_context_compression_readiness_evidence(
        &self,
        checkpoint: Option<&LatestCompactionCheckpointDiagnosticsSnapshot>,
        latest_retry: Option<&ReactiveRetryAttemptRecordedPayload>,
        fallback_checkpoint_layer: Option<String>,
    ) -> PromptContextCompressionReadinessEvidence {
        build_prompt_context_compression_readiness_evidence(
            checkpoint,
            latest_retry,
            fallback_checkpoint_layer,
        )
    }

    async fn build_replay_events_with_compacted_tool_outputs(
        &self,
        replay_events: &[RuntimeEventRecord],
    ) -> Result<Vec<RuntimeEventRecord>> {
        let mut effective_events = Vec::with_capacity(replay_events.len());
        for event in replay_events {
            if event.event_kind != RuntimeEventKind::ToolCallCompleted {
                effective_events.push(event.clone());
                continue;
            }

            let mut payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json)?;
            let Some(projection) = self
                .deps
                .context_projections
                .get_tool_output_projection(&payload.tool_call_id)
                .await?
            else {
                effective_events.push(event.clone());
                continue;
            };

            payload.output_json = projection.compacted_output_json;
            effective_events.push(RuntimeEventRecord {
                event_id: event.event_id.clone(),
                session_id: event.session_id.clone(),
                sequence_no: event.sequence_no,
                event_kind: event.event_kind.clone(),
                payload_json: serde_json::to_string(&payload)?,
                recorded_at: event.recorded_at,
            });
        }

        Ok(effective_events)
    }

    async fn active_goal_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<StewardshipGoal>> {
        let goals = self
            .deps
            .stewardship
            .list_goals(Some("ACTIVE"), 100)
            .await?;
        for goal in goals {
            let follow_ups = self
                .deps
                .stewardship
                .list_follow_ups_for_goal(&goal.goal_id, 100)
                .await?;
            if follow_ups
                .iter()
                .any(|follow_up| &follow_up.session_id == session_id)
            {
                return Ok(Some(goal));
            }
        }
        Ok(None)
    }

    async fn retrieve_memory_evidence_for_prompt(
        &self,
        session: &SessionRecord,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceChunk>> {
        let mut chunks = Vec::new();
        let active_goal = self.active_goal_for_session(&session.session_id).await?;
        if let Some(goal) = active_goal {
            self.append_memory_evidence_query_results(
                &mut chunks,
                MemoryEvidenceQuery {
                    workspace_id: session.workspace_id.clone(),
                    scope: MemoryEvidenceRetrievalScope::Goal,
                    goal_id: Some(goal.goal_id.0.to_string()),
                    session_id: None,
                    include_lifecycle_states: None,
                    include_review_states: None,
                    limit: limit as u32,
                },
                limit,
            )
            .await?;
            if chunks.len() < limit {
                let remaining = limit - chunks.len();
                self.append_memory_evidence_query_results(
                    &mut chunks,
                    MemoryEvidenceQuery {
                        workspace_id: session.workspace_id.clone(),
                        scope: MemoryEvidenceRetrievalScope::Session,
                        goal_id: None,
                        session_id: Some(session.session_id.clone()),
                        include_lifecycle_states: None,
                        include_review_states: None,
                        limit: remaining as u32,
                    },
                    limit,
                )
                .await?;
            }
            if chunks.len() < limit {
                let remaining = limit - chunks.len();
                self.append_memory_evidence_query_results(
                    &mut chunks,
                    MemoryEvidenceQuery {
                        workspace_id: session.workspace_id.clone(),
                        scope: MemoryEvidenceRetrievalScope::Workspace,
                        goal_id: None,
                        session_id: None,
                        include_lifecycle_states: None,
                        include_review_states: None,
                        limit: remaining as u32,
                    },
                    limit,
                )
                .await?;
            }
        } else {
            self.append_memory_evidence_query_results(
                &mut chunks,
                MemoryEvidenceQuery {
                    workspace_id: session.workspace_id.clone(),
                    scope: MemoryEvidenceRetrievalScope::Session,
                    goal_id: None,
                    session_id: Some(session.session_id.clone()),
                    include_lifecycle_states: None,
                    include_review_states: None,
                    limit: limit as u32,
                },
                limit,
            )
            .await?;
        }
        Ok(chunks)
    }

    async fn append_memory_evidence_query_results(
        &self,
        chunks: &mut Vec<MemoryEvidenceChunk>,
        query: MemoryEvidenceQuery,
        limit: usize,
    ) -> Result<()> {
        for chunk in self
            .deps
            .memory_evidence
            .list_memory_evidence(query)
            .await?
        {
            if chunks
                .iter()
                .any(|existing| existing.chunk_id == chunk.chunk_id)
            {
                continue;
            }
            chunks.push(chunk);
            if chunks.len() >= limit {
                break;
            }
        }
        Ok(())
    }

    fn inspect_prompt_guard_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> PromptGuardDiagnostics {
        events
            .iter()
            .rev()
            .find(|event| event.event_kind == RuntimeEventKind::PromptGuardVerdictRecorded)
            .and_then(|event| {
                serde_json::from_str::<PromptGuardVerdictRecordedPayload>(&event.payload_json).ok()
            })
            .map(|payload| PromptGuardDiagnostics {
                latest_verdict: Some(payload.outcome),
                latest_reason_code: Some(payload.reason_code),
                degraded_reason: None,
            })
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl PromptContextDiagnosticsReader for TurnService {
    async fn inspect_session_projection_diagnostics(
        &self,
        session_id: &SessionId,
        latest_runtime_sequence_no: Option<i64>,
        events: &[RuntimeEventRecord],
    ) -> Result<SessionProjectionDiagnosticsInput> {
        let latest_projection = self
            .deps
            .context_projections
            .get_latest_session_projection(session_id)
            .await?;
        let latest_checkpoint_diagnostics = build_latest_compaction_checkpoint_diagnostics(
            self.deps.context_projections.as_ref(),
            session_id,
            latest_runtime_sequence_no,
        )
        .await?;
        let latest_retry_attempt = latest_reactive_retry_attempt_payload(events);
        let llm_compaction_diagnostics = build_llm_compaction_diagnostics(
            self.deps.context_projections.as_ref(),
            session_id,
            &self.deps.llm_compaction_policy,
        )
        .await?;

        Ok(SessionProjectionDiagnosticsInput {
            latest_compression_summary: latest_projection.map(|projection| {
                format!(
                    "{} through={}",
                    projection.compression_reason, projection.through_sequence_no
                )
            }),
            latest_checkpoint_id: latest_checkpoint_diagnostics.checkpoint_id,
            latest_checkpoint_layer: latest_checkpoint_diagnostics.layer,
            latest_checkpoint_trigger_reason: latest_checkpoint_diagnostics.trigger_reason,
            latest_checkpoint_source_sequence_start: latest_checkpoint_diagnostics
                .source_sequence_start,
            latest_checkpoint_source_sequence_end: latest_checkpoint_diagnostics
                .source_sequence_end,
            latest_checkpoint_gap: latest_checkpoint_diagnostics.checkpoint_gap,
            microcompact_available: latest_checkpoint_diagnostics.microcompact_available,
            reactive_retry_available: latest_retry_attempt.is_some(),
            latest_retry_attempt_id: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.retry_attempt_id.clone()),
            latest_retry_state: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.result_state.clone()),
            latest_retry_trigger_error: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.trigger_error.clone()),
            latest_retry_input_units_before: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.input_units_before),
            latest_retry_input_units_after: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.input_units_after),
            llm_compaction_policy_enabled: llm_compaction_diagnostics.policy_enabled,
            llm_compaction_configured_mode: llm_compaction_diagnostics.configured_mode,
            llm_compaction_active_mode: llm_compaction_diagnostics.active_mode,
            llm_compaction_breaker_state: llm_compaction_diagnostics.breaker_state,
            llm_compaction_breaker_reason: llm_compaction_diagnostics.breaker_reason,
            llm_compaction_consecutive_failures: llm_compaction_diagnostics.consecutive_failures,
            latest_llm_compaction_attempt_id: llm_compaction_diagnostics.latest_attempt_id,
            latest_llm_compaction_attempt_layer: llm_compaction_diagnostics.latest_attempt_layer,
            latest_llm_compaction_attempt_state: llm_compaction_diagnostics.latest_attempt_state,
            latest_llm_compaction_provider: llm_compaction_diagnostics.latest_attempt_provider,
            latest_llm_compaction_model: llm_compaction_diagnostics.latest_attempt_model,
            latest_llm_compaction_input_units: llm_compaction_diagnostics
                .latest_attempt_input_units,
            latest_llm_compaction_output_units: llm_compaction_diagnostics
                .latest_attempt_output_units,
            latest_llm_compaction_fallback_reason: llm_compaction_diagnostics
                .latest_attempt_fallback_reason,
            latest_llm_compaction_validation_failure: llm_compaction_diagnostics
                .latest_attempt_validation_failure,
            latest_llm_compaction_cost_micros: llm_compaction_diagnostics
                .latest_attempt_cost_micros,
            llm_compaction_deterministic_fallback_available: llm_compaction_diagnostics
                .deterministic_fallback_available,
        })
    }

    async fn inspect_tool_compaction_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> Result<ToolCompactionDiagnostics> {
        let Some(latest_tool) = latest_tool_outcome_projection(events) else {
            return Ok(ToolCompactionDiagnostics::default());
        };
        let Some(projection) = self
            .deps
            .context_projections
            .get_tool_output_projection(&latest_tool.tool_call_id)
            .await?
        else {
            return Ok(ToolCompactionDiagnostics::default());
        };

        Ok(ToolCompactionDiagnostics {
            latest_rule_id: Some(projection.evidence.rule.as_str().to_owned()),
            latest_original_bytes: Some(projection.evidence.original_byte_count as u32),
            latest_compacted_bytes: Some(projection.evidence.compacted_byte_count as u32),
            latest_reason: projection.evidence.degraded_reason.clone(),
            degraded_reason: projection.evidence.degraded_reason,
        })
    }

    fn inspect_prompt_guard_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> PromptGuardDiagnostics {
        TurnService::inspect_prompt_guard_diagnostics(self, events)
    }

    fn inspect_session_runtime_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> SessionRuntimeEventDiagnosticsInput {
        let latest_context = latest_context_payload(events);
        let memory_recall_state = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "memory_recall="))
            .map(|value| value.to_ascii_uppercase());
        let memory_recall_count = latest_context
            .as_ref()
            .and_then(|payload| {
                parse_note_token(&payload.note, "memory_recall_count=")
                    .or_else(|| parse_note_token(&payload.note, "memory="))
            })
            .and_then(|value| value.parse::<u32>().ok());
        let latest_memory_recall_summary = latest_context
            .as_ref()
            .and_then(|payload| {
                payload.memory_recall_summary.clone().or_else(|| {
                    parse_note_token(&payload.note, "memory_recall_summary=").map(str::to_owned)
                })
            })
            .map(|summary| sanitize_diagnostic_note(&summary));
        let memory_recall_citations = latest_context
            .as_ref()
            .map(|payload| sanitize_memory_recall_citations(&payload.memory_recall_citations))
            .unwrap_or_default();
        let profile_context_state = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "profile_context="))
            .map(|value| value.to_ascii_uppercase());
        let profile_context_count = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "profile_facts="))
            .and_then(|value| value.parse::<u32>().ok());
        let working_memory_state = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "working_memory="))
            .map(str::to_owned);
        let working_memory_selected_count = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "working_memory_count="))
            .and_then(|value| value.parse::<u32>().ok());
        let working_memory_rendered_chars = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "working_memory_rendered_chars="))
            .and_then(|value| value.parse::<u32>().ok());
        let working_memory_note = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "working_memory_note="))
            .map(str::to_owned);
        let memory_write_state = events
            .iter()
            .rev()
            .filter(|event| event.event_kind == RuntimeEventKind::ContextSignalEmitted)
            .filter_map(|event| {
                serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()
            })
            .find_map(|payload| {
                parse_note_token(&payload.note, "memory_write=")
                    .map(|value| value.to_ascii_uppercase())
            });
        let recovery_projection_state = latest_context
            .as_ref()
            .and_then(|payload| parse_projection_state(&payload.note));

        SessionRuntimeEventDiagnosticsInput {
            latest_streaming_event_type: events
                .last()
                .map(|event| event.event_kind.as_str().to_owned()),
            latest_thinking_delta_count: thinking_delta_count(events),
            latest_thinking_event_summary: thinking_event_summary(events),
            latest_provider_usage_summary: provider_usage_summary(events),
            latest_provider_cost_summary: provider_cost_summary(events),
            latest_context_pressure_state: latest_context
                .as_ref()
                .map(|payload| payload.pressure_state.clone()),
            latest_context_used_units: latest_context
                .as_ref()
                .map(|payload| payload.used_context_units),
            latest_context_current_estimated_input_units: latest_context
                .as_ref()
                .map(|payload| payload.current_estimated_input_units),
            latest_context_estimator_revision: latest_context
                .as_ref()
                .map(|payload| payload.estimator_revision),
            latest_context_budget_envelope: latest_context
                .as_ref()
                .and_then(|payload| payload.budget_envelope.clone()),
            latest_context_max_units: latest_context
                .as_ref()
                .map(|payload| payload.max_context_units),
            latest_context_pressure_source: latest_context
                .as_ref()
                .and_then(|payload| non_empty_string(payload.pressure_source.clone())),
            latest_context_calibration_source: latest_context
                .as_ref()
                .and_then(|payload| non_empty_string(payload.calibration_source.clone())),
            latest_context_degraded_reason: latest_context
                .as_ref()
                .and_then(|payload| payload.degraded_reason.clone()),
            memory_recall_state,
            memory_recall_count,
            latest_memory_recall_summary,
            memory_recall_citations,
            memory_recall_adapter_path: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_adapter_path.clone()),
            memory_recall_candidate_count: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_candidate_count),
            memory_recall_scored_count: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_scored_count),
            memory_recall_post_min_score_count: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_post_min_score_count),
            memory_recall_selected_count: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_selected_count),
            memory_recall_zero_match_bucket: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_zero_match_bucket.clone()),
            memory_recall_degraded_reason: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_degraded_reason.clone()),
            memory_recall_top_result_breakdown: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_top_result_breakdown.clone()),
            memory_recall_vector_readiness_state: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_vector_readiness_state.clone()),
            memory_recall_vector_policy_state: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_vector_policy_state.clone()),
            memory_recall_vector_degraded_reason: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_vector_degraded_reason.clone()),
            memory_recall_vector_candidate_count: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_vector_candidate_count),
            memory_recall_hybrid_selected_count: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_hybrid_selected_count),
            memory_recall_index_state: latest_context
                .as_ref()
                .and_then(|payload| payload.memory_recall_index_state.clone()),
            working_memory_state,
            working_memory_selected_count,
            working_memory_rendered_chars,
            working_memory_note,
            tool_rule_projection_state: latest_context
                .as_ref()
                .and_then(|payload| non_empty_string(payload.tool_rule_projection_state.clone())),
            tool_rule_projection_count: latest_context
                .as_ref()
                .map(|payload| payload.tool_rule_projection_count),
            tool_rule_projection_rendered_chars: latest_context
                .as_ref()
                .map(|payload| payload.tool_rule_projection_rendered_chars),
            tool_rule_projection_truncated: latest_context
                .as_ref()
                .map(|payload| payload.tool_rule_projection_truncated),
            tool_rule_projection_note: latest_context
                .as_ref()
                .and_then(|payload| non_empty_string(payload.tool_rule_projection_note.clone())),
            profile_context_state,
            profile_context_count,
            memory_write_state,
            recovery_projection_state,
        }
    }

    fn inspect_session_provider_tool_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        recovery_projection_state: Option<&str>,
        memory_recall_state: Option<&str>,
        memory_write_state: Option<&str>,
    ) -> SessionProviderToolDiagnosticsInput {
        let latest_model_metadata = latest_model_call_started_payload(events);
        let latest_provider_error = latest_provider_error_payload(events);
        let latest_tool_outcome = latest_tool_outcome_projection(events);
        let latest_policy_tool_metadata = latest_policy_tool_metadata_projection(events);
        let latest_sandbox_tool_metadata = latest_sandbox_tool_metadata_projection(events);
        let latest_budget_tool_metadata = latest_budget_tool_metadata_projection(events);

        SessionProviderToolDiagnosticsInput {
            latest_provider_error_category: latest_provider_error
                .as_ref()
                .map(|payload| payload.category.clone()),
            latest_provider_error_message: latest_provider_error
                .as_ref()
                .map(|payload| payload.message.clone()),
            latest_provider_error_provider: latest_provider_error
                .as_ref()
                .map(|payload| payload.provider.clone()),
            latest_provider_error_model: latest_provider_error
                .as_ref()
                .map(|payload| payload.model.clone()),
            latest_provider_error_note: latest_provider_error
                .as_ref()
                .and_then(|payload| non_empty_string(payload.operator_note.clone())),
            active_provider: latest_model_metadata
                .as_ref()
                .map(|payload| payload.provider.clone()),
            active_model: latest_model_metadata
                .as_ref()
                .map(|payload| payload.model.clone()),
            active_streaming_state: latest_model_metadata
                .as_ref()
                .and_then(|payload| non_empty_string(payload.streaming_state.clone())),
            active_streaming_unsupported_reason: latest_model_metadata
                .as_ref()
                .and_then(|payload| payload.streaming_unsupported_reason.clone()),
            active_tool_calls_state: latest_model_metadata
                .as_ref()
                .and_then(|payload| non_empty_string(payload.tool_calls_state.clone())),
            active_tool_calls_unsupported_reason: latest_model_metadata
                .as_ref()
                .and_then(|payload| payload.tool_calls_unsupported_reason.clone()),
            active_max_context_units: latest_model_metadata
                .as_ref()
                .and_then(|payload| payload.max_context_units),
            context_request_source: latest_model_metadata
                .as_ref()
                .and_then(|payload| non_empty_string(payload.context_request_source.clone())),
            context_policy_source: latest_model_metadata
                .as_ref()
                .and_then(|payload| non_empty_string(payload.context_policy_source.clone())),
            context_policy_normalization_reason: latest_model_metadata
                .as_ref()
                .and_then(|payload| payload.context_policy_normalization_reason.clone()),
            global_planner_selected_candidate_count: latest_model_metadata
                .as_ref()
                .map(|payload| payload.global_planner_selected_candidate_count),
            global_planner_dropped_candidate_count: latest_model_metadata
                .as_ref()
                .map(|payload| payload.global_planner_dropped_candidate_count),
            global_planner_planning_latency_micros: latest_model_metadata
                .as_ref()
                .and_then(|payload| payload.global_planner_planning_latency_micros),
            latest_policy_tool_category: latest_policy_tool_metadata.category,
            latest_policy_tool_scope: latest_policy_tool_metadata.scope,
            latest_policy_tool_permission_level: latest_policy_tool_metadata.permission_level,
            latest_policy_tool_toolset: latest_policy_tool_metadata.toolset,
            latest_policy_tool_source: latest_policy_tool_metadata.source,
            latest_policy_tool_availability: latest_policy_tool_metadata.availability,
            latest_policy_requires_approval_hint: latest_policy_tool_metadata
                .requires_approval_hint,
            latest_sandbox_required_capabilities: latest_sandbox_tool_metadata
                .required_capabilities,
            latest_sandbox_tool_permission_level: latest_sandbox_tool_metadata.permission_level,
            latest_sandbox_tool_toolset: latest_sandbox_tool_metadata.toolset,
            latest_budget_tool_toolset: latest_budget_tool_metadata.toolset,
            latest_budget_tool_source: latest_budget_tool_metadata.source,
            latest_budget_default_compaction_rule: latest_budget_tool_metadata
                .default_compaction_rule,
            latest_tool_name: latest_tool_outcome
                .as_ref()
                .map(|item| item.tool_name.clone()),
            latest_tool_outcome: latest_tool_outcome
                .as_ref()
                .map(|item| item.outcome.clone()),
            latest_tool_contract_kind: latest_tool_outcome
                .as_ref()
                .and_then(|item| item.contract_kind.clone()),
            latest_tool_not_executed: latest_tool_outcome
                .as_ref()
                .and_then(|item| item.not_executed),
            latest_tool_message: latest_tool_outcome
                .as_ref()
                .and_then(|item| item.message.clone()),
            latest_failure_chain: build_latest_failure_chain(
                latest_provider_error.as_ref(),
                latest_tool_outcome.as_ref(),
            ),
            latest_recovery_path: build_latest_recovery_path(
                recovery_projection_state,
                memory_recall_state,
                memory_write_state,
            ),
            latest_replay_rebuild_source: build_latest_replay_rebuild_source(
                recovery_projection_state,
            ),
            latest_mcp_tool_invoke: latest_tool_outcome.as_ref().and_then(|tool| {
                build_mcp_tool_invoke_outcome_from_tool_output(&tool.tool_name, &tool.output_json)
            }),
        }
    }
}

impl ReadinessProviderReader for TurnService {
    fn requested_tool_name(&self, prompt_text: Option<&str>) -> Option<String> {
        let trimmed = prompt_text?.trim_start();
        let rest = trimmed.strip_prefix("tool:")?;
        rest.split_whitespace().next().map(str::to_owned)
    }

    fn provider_readiness_input(
        &self,
        tool_prompt_requested: bool,
    ) -> (ProviderReadinessInput, bool) {
        self.inspect_provider_readiness_input(tool_prompt_requested)
    }
}

#[async_trait::async_trait]
impl ReadinessPromptContextReader for TurnService {
    async fn estimate_prompt_context_readiness_input(
        &self,
        session: Option<&SessionRecord>,
        workspace_id: &str,
        prompt_text: Option<&str>,
        skill_resolution: &SkillAttachmentResolution,
    ) -> Result<PromptContextReadinessInput> {
        self.estimate_prompt_context_readiness_input(PromptContextReadinessEstimateInput {
            session: session.cloned(),
            workspace_id: workspace_id.to_owned(),
            prompt_text: prompt_text.map(str::to_owned),
            skill_resolution: skill_resolution.clone(),
        })
        .await
    }

    fn inspect_prompt_context_readiness_check(
        &self,
        input: PromptContextReadinessInput,
    ) -> ReadinessCheckSnapshot {
        self.inspect_prompt_context_readiness_check(input)
    }

    async fn inspect_llm_compaction_readiness_check(
        &self,
        session_id: Option<&SessionId>,
        provider_capable: bool,
    ) -> Result<ReadinessCheckSnapshot> {
        self.inspect_llm_compaction_readiness_check(session_id, provider_capable)
            .await
    }
}

fn latest_context_payload(events: &[RuntimeEventRecord]) -> Option<ContextSignalEmittedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ContextSignalEmitted)
        .and_then(|event| {
            serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()
        })
}

fn latest_provider_usage_payload(
    events: &[RuntimeEventRecord],
) -> Option<ProviderUsageRecordedPayload> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ProviderUsageRecorded {
            return None;
        }
        serde_json::from_str::<ProviderUsageRecordedPayload>(&event.payload_json).ok()
    })
}

fn thinking_delta_count(events: &[RuntimeEventRecord]) -> u32 {
    events
        .iter()
        .filter(|event| event.event_kind == RuntimeEventKind::AssistantThinkingDelta)
        .count() as u32
}

fn thinking_event_summary(events: &[RuntimeEventRecord]) -> Option<String> {
    let count = thinking_delta_count(events);
    if count == 0 {
        return None;
    }
    let latest_index = events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::AssistantThinkingDelta {
            return None;
        }
        serde_json::from_str::<AssistantThinkingDeltaPayload>(&event.payload_json)
            .ok()
            .map(|payload| payload.delta_index)
    });
    Some(format!(
        "thinking_deltas={count} latest_delta_index={}",
        latest_index.unwrap_or_default()
    ))
}

fn provider_usage_summary(events: &[RuntimeEventRecord]) -> Option<String> {
    latest_provider_usage_payload(events).map(|_| "provider_usage_recorded".to_owned())
}

fn provider_cost_summary(events: &[RuntimeEventRecord]) -> Option<String> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ProviderCostEstimated {
            return None;
        }
        let payload: ProviderCostEstimatedPayload =
            serde_json::from_str(&event.payload_json).ok()?;
        Some(format!(
            "{}/{} state={} currency={} total_microunits={} reason={}",
            payload.provider,
            payload.model,
            payload.state,
            if payload.currency.is_empty() {
                "unknown"
            } else {
                payload.currency.as_str()
            },
            option_u64_label(payload.total_microunits),
            payload.reason
        ))
    })
}

#[derive(Default)]
struct LatestPolicyToolMetadataProjection {
    category: Option<String>,
    scope: Option<String>,
    permission_level: Option<String>,
    toolset: Option<String>,
    source: Option<String>,
    availability: Option<String>,
    requires_approval_hint: Option<bool>,
}

#[derive(Default)]
struct LatestSandboxToolMetadataProjection {
    required_capabilities: Vec<String>,
    permission_level: Option<String>,
    toolset: Option<String>,
}

#[derive(Default)]
struct LatestBudgetToolMetadataProjection {
    toolset: Option<String>,
    source: Option<String>,
    default_compaction_rule: Option<String>,
}

fn latest_model_call_started_payload(
    events: &[RuntimeEventRecord],
) -> Option<ModelCallStartedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ModelCallStarted)
        .and_then(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json).ok())
        .and_then(|mut value| {
            if let Some(object) = value.as_object_mut() {
                object.remove("context_control_evidence_v2");
                object.remove("context_evidence_projection_degraded_reason");
            }
            serde_json::from_value::<ModelCallStartedPayload>(value).ok()
        })
}

fn latest_provider_error_payload(
    events: &[RuntimeEventRecord],
) -> Option<ProviderErrorClassifiedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ProviderErrorClassified)
        .and_then(|event| {
            serde_json::from_str::<ProviderErrorClassifiedPayload>(&event.payload_json).ok()
        })
}

fn latest_policy_tool_metadata_projection(
    events: &[RuntimeEventRecord],
) -> LatestPolicyToolMetadataProjection {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::PolicyDecisionRecorded)
        .and_then(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json).ok())
        .map(|payload| LatestPolicyToolMetadataProjection {
            category: payload["tool_category"].as_str().map(str::to_owned),
            scope: payload["tool_scope"].as_str().map(str::to_owned),
            permission_level: payload["tool_permission_level"].as_str().map(str::to_owned),
            toolset: payload["tool_toolset"].as_str().map(str::to_owned),
            source: payload["tool_source"].as_str().map(str::to_owned),
            availability: payload["tool_availability"].as_str().map(str::to_owned),
            requires_approval_hint: payload["requires_approval_hint"].as_bool(),
        })
        .unwrap_or_default()
}

fn latest_sandbox_tool_metadata_projection(
    events: &[RuntimeEventRecord],
) -> LatestSandboxToolMetadataProjection {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::SandboxProfileSelected)
        .and_then(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json).ok())
        .map(|payload| LatestSandboxToolMetadataProjection {
            required_capabilities: payload["required_sandbox_capabilities"]
                .as_array()
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            permission_level: payload["tool_permission_level"].as_str().map(str::to_owned),
            toolset: payload["tool_toolset"].as_str().map(str::to_owned),
        })
        .unwrap_or_default()
}

fn latest_budget_tool_metadata_projection(
    events: &[RuntimeEventRecord],
) -> LatestBudgetToolMetadataProjection {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::BudgetCharged)
        .and_then(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json).ok())
        .map(|payload| LatestBudgetToolMetadataProjection {
            toolset: payload["tool_toolset"].as_str().map(str::to_owned),
            source: payload["tool_source"].as_str().map(str::to_owned),
            default_compaction_rule: payload["default_compaction_rule"]
                .as_str()
                .map(str::to_owned),
        })
        .unwrap_or_default()
}

fn build_latest_failure_chain(
    provider_error: Option<&ProviderErrorClassifiedPayload>,
    latest_tool: Option<&LatestToolOutcomeProjection>,
) -> Option<String> {
    let provider_segment = provider_error.map(|error| {
        let note = non_empty_string(error.operator_note.clone())
            .map(|note| format!(" note={note}"))
            .unwrap_or_default();
        format!(
            "provider_error: {} provider={} model={}{}",
            error.category, error.provider, error.model, note
        )
    });
    let tool_segment = latest_tool
        .filter(|tool| {
            tool.outcome.eq_ignore_ascii_case("FAILED")
                || tool.contract_kind.as_deref() == Some("tool_failed")
        })
        .map(format_latest_tool_failure_segment);

    match (provider_segment, tool_segment) {
        (Some(provider), Some(tool)) => Some(format!("latest_failure_chain: {provider} -> {tool}")),
        (Some(provider), None) => Some(format!("latest_failure_chain: {provider}")),
        (None, Some(tool)) => Some(format!("latest_failure_chain: {tool}")),
        (None, None) => None,
    }
}

fn format_latest_tool_failure_segment(tool: &LatestToolOutcomeProjection) -> String {
    let contract = tool
        .contract_kind
        .as_deref()
        .map(|kind| format!(" contract={kind}"))
        .unwrap_or_default();
    format!(
        "latest tool: {} outcome={}{}",
        tool.tool_name, tool.outcome, contract
    )
}

fn build_latest_recovery_path(
    recovery_projection_state: Option<&str>,
    memory_recall_state: Option<&str>,
    memory_write_state: Option<&str>,
) -> Option<String> {
    if let Some(projection) = recovery_projection_state {
        let memory = memory_recall_state.unwrap_or("UNKNOWN");
        return Some(format!(
            "latest_recovery_path: projection={projection} memory_recall={memory}"
        ));
    }
    memory_write_state
        .filter(|state| *state == "DEGRADED")
        .map(|state| format!("latest_recovery_path: memory_write={state}"))
}

fn build_latest_replay_rebuild_source(recovery_projection_state: Option<&str>) -> Option<String> {
    recovery_projection_state
        .map(|state| format!("latest_replay_rebuild_source: projection={state}"))
}

fn sanitize_memory_recall_citations(
    citations: &[MemoryRecallCitationPayload],
) -> Vec<MemoryRecallCitationPayload> {
    citations
        .iter()
        .map(|citation| MemoryRecallCitationPayload {
            memory_id: sanitize_diagnostic_note(&citation.memory_id),
            scope: sanitize_diagnostic_note(&citation.scope),
            score: citation.score,
            reason: sanitize_diagnostic_note(&citation.reason),
            matched_terms: citation
                .matched_terms
                .iter()
                .map(|term| sanitize_diagnostic_note(term))
                .collect(),
            title: sanitize_diagnostic_note(&citation.title),
            updated_at: sanitize_diagnostic_note(&citation.updated_at),
            degraded_reason: citation
                .degraded_reason
                .as_ref()
                .map(|reason| sanitize_diagnostic_note(reason)),
        })
        .collect()
}

fn parse_note_token<'a>(note: &'a str, key: &str) -> Option<&'a str> {
    note.split_whitespace()
        .find_map(|part| part.strip_prefix(key))
        .map(|value| value.trim_end_matches(';'))
}

fn parse_projection_state(note: &str) -> Option<String> {
    parse_note_token(note, "projection=").map(|value| value.to_ascii_uppercase())
}

fn non_empty_string(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn option_u64_label(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn sanitize_diagnostic_note(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_graphic() || ch == ' ' {
                ch
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_readiness_recovery_note(
    prompt_context: &crate::session::workflow::replay::SessionPromptContext,
    memory_recall_state: &str,
    memory_recall_count: usize,
    memory_recall_note: &str,
    memory_recall_error: Option<&MemoryRuntimeState>,
) -> String {
    let mut parts = vec![
        format!(
            "projection={}",
            if prompt_context.compressed_block.is_some() {
                "compressed"
            } else {
                "replay"
            }
        ),
        format!("memory_recall={memory_recall_state}"),
        format!("memory_recall_count={memory_recall_count}"),
        format!("memory_recall_note={memory_recall_note}"),
    ];
    if let Some(error) = memory_recall_error {
        parts.push(format!("memory_recall_error={}", error.as_note_str()));
    }
    if let Some(reason) = prompt_context.compression_reason.as_deref() {
        parts.push(format!("compression_reason={reason}"));
    }
    if let Some(through) = prompt_context.through_sequence_no {
        parts.push(format!("through_sequence_no={through}"));
    }
    parts.join(" ")
}

#[async_trait::async_trait]
impl ModelTurnGateway for TurnService {
    async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> Result<PromptContextSourceData> {
        Self::load_prompt_context(self, input).await
    }
}
