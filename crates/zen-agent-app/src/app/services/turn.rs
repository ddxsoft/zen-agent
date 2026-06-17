use std::sync::Arc;

use anyhow::Result;
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    LlmCompactionBreakerPolicy, LlmCompactionPolicy, MemoryEvidenceChunk, MemoryEvidenceQuery,
    MemoryEvidenceRetrievalScope, MemoryRuntimeState, ReactiveRetryAttemptRecordedPayload,
    RuntimeEventKind, RuntimeEventRecord, SessionId, SessionRecord, StewardshipGoal,
    ToolCallCompletedPayload,
};
use zen_agent_ports::{
    ChatModelPort, ContextProjectionStorePort, ExtensionCatalogPort, MemoryEvidenceStorePort,
    MemoryStorePort, ProfileFactStorePort, PromptGuardPort, RuntimeEventStorePort,
    StewardshipStorePort,
};

use crate::app::{
    contracts::{
        ModelTurnGateway, PromptContextSources, ReadinessPromptContextReader,
        ReadinessProviderReader, RuntimeSideEffects,
    },
    core_types::{PromptContextSourceData, PromptContextSourceRequest, ProviderCostEstimator},
};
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
    skill_context::load_skill_index_entries,
    submit_prompt::{assemble_turn_messages_with_trace, CompressionPromptContext},
};

#[derive(Clone)]
pub(crate) struct TurnServiceDeps {
    pub chat_model: Arc<dyn ChatModelPort>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub memories: Arc<dyn MemoryStorePort>,
    pub memory_evidence: Arc<dyn MemoryEvidenceStorePort>,
    pub profiles: Arc<dyn ProfileFactStorePort>,
    pub extension_catalog: Arc<dyn ExtensionCatalogPort>,
    pub stewardship: Arc<dyn StewardshipStorePort>,
    pub context_sources: Option<Arc<dyn PromptContextSources>>,
    pub provider_cost_estimator: Option<ProviderCostEstimator>,
    pub llm_compaction_policy: LlmCompactionPolicy,
    pub llm_compaction_breaker_policy: LlmCompactionBreakerPolicy,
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

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.chat_model,
            &self.deps.prompt_guard,
            &self.deps.context_projections,
            &self.deps.runtime_events,
            &self.deps.memories,
            &self.deps.memory_evidence,
            &self.deps.profiles,
            &self.deps.extension_catalog,
            &self.deps.stewardship,
            &self.deps.context_sources,
            &self.deps.provider_cost_estimator,
            &self.deps.llm_compaction_policy,
            &self.deps.llm_compaction_breaker_policy,
            &self.deps.side_effects,
        );
        14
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
                .list_memories_for_context(&input.workspace_id, Some(&session.session_id))
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let (profile_facts, profile_context_state, profile_context_note) = match self
            .deps
            .profiles
            .list_active_profile_facts_for_context(&input.workspace_id, 16)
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
        };
        let skill_blocks = input
            .skill_resolution
            .attached
            .iter()
            .flat_map(|attachment| attachment.blocks.clone())
            .collect::<Vec<_>>();
        let skill_index = load_skill_index_entries::<dyn ExtensionCatalogPort>(
            self.deps.extension_catalog.as_ref(),
        )
        .await;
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
