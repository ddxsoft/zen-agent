use anyhow::{Context, Result};
use time::OffsetDateTime;
use zen_agent_core::{compress_transcript_for_context, ContextCompressionPolicy};
use zen_agent_domain::{
    AssistantTurnCompletedPayload, AssistantTurnFailedPayload, AssistantTurnInterruptedPayload,
    CompactionCheckpointRecord, CompressionTriggerReason, FrontierRuntimeMode,
    ProjectionLifecycleSource, ReplayLoadBudget, RuntimeEventKind, RuntimeEventRecord,
    SessionContextProjectionRecord, SessionId, ToolCallCompletedPayload, TranscriptItem,
    TranscriptItemRole, TurnCancelledPayload, UserPromptSubmittedPayload,
};
use zen_agent_ports::{
    ContextProjectionStorePort, RuntimeEventStorePort, SessionProjectionRowEnvelope,
    UnreadableSessionProjection,
};

use super::{
    bounded_frontier::{
        freeze_frontier_invocation, load_frontier_catch_up, PreparedFrontierInvocation,
    },
    compression::{
        build_microcompact_decision, build_session_memory_checkpoint_decision,
        checkpoint_record_from_decision,
    },
    replay_projection::{
        decode_replay_projection, linked_frontier_checkpoint, ReplayProjectionDecodeStatus,
        ReplayProjectionPayload,
    },
    replay_window_loader::StoreReplayWindowLoader,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPromptContext {
    pub frontier_policy: Option<zen_agent_domain::ResolvedFrontierRuntimePolicy>,
    pub frontier_invocation: Option<PreparedFrontierInvocation>,
    pub compressed_block: Option<String>,
    pub checkpoint_block: Option<String>,
    pub checkpoint_layer: Option<String>,
    pub checkpoint_source_range: Option<(i64, i64)>,
    pub replay_events: Vec<RuntimeEventRecord>,
    pub through_sequence_no: Option<i64>,
    pub latest_sequence_no: i64,
    pub used_persisted_projection: bool,
    pub projection_source: String,
    pub source_first_sequence_no: Option<i64>,
    pub source_last_sequence_no: Option<i64>,
    pub source_event_count: usize,
    pub compression_reason: Option<String>,
}

// The section budget recognizes this framing in every runtime mode. The
// persisted value itself remains canonical V1 JSON without the prefix.
fn render_frontier_block(encoded: &str) -> String {
    format!("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{encoded}")
}

pub async fn prepare_bounded_submit_frontier(
    mode: FrontierRuntimeMode,
    session_id: &SessionId,
    event_store: &dyn RuntimeEventStorePort,
    projection_store: &dyn ContextProjectionStorePort,
    budget: ReplayLoadBudget,
) -> Result<PreparedFrontierInvocation> {
    let (prepared, _) = prepare_bounded_frontier(
        mode,
        session_id,
        event_store,
        projection_store,
        budget,
        false,
    )
    .await?;
    Ok(prepared)
}

async fn prepare_bounded_frontier(
    mode: FrontierRuntimeMode,
    session_id: &SessionId,
    event_store: &dyn RuntimeEventStorePort,
    projection_store: &dyn ContextProjectionStorePort,
    budget: ReplayLoadBudget,
    inspect: bool,
) -> Result<(
    PreparedFrontierInvocation,
    Option<SessionProjectionRowEnvelope>,
)> {
    if mode == FrontierRuntimeMode::Legacy {
        anyhow::bail!("legacy submit path does not prepare a bounded frontier");
    }
    let row = projection_store
        .get_latest_session_projection_row_envelope(session_id)
        .await?;
    if let Some(row) = row
        .as_ref()
        .filter(|row| row.compression_reason == "deterministic_frontier_v1")
    {
        linked_frontier_checkpoint(projection_store, &row.clone().into()).await?;
    }
    let through = row.as_ref().map(|row| row.token.through_sequence_no);
    // Shadow renders the Legacy transcript. Keep the exact row decoded here
    // so a concurrent write cannot replace it between validation and rendering.
    let shadow_row = if inspect && mode == FrontierRuntimeMode::Shadow {
        row.clone()
    } else {
        None
    };
    let projection = decode_replay_projection(row).context(UnreadableSessionProjection)?;
    let summary = event_store.summarize_session_events(session_id).await?;
    if through.is_some_and(|end| {
        end > summary.last_sequence_no.unwrap_or(0)
            || usize::try_from(end).map_or(true, |n| n > summary.event_count)
    }) {
        anyhow::bail!(UnreadableSessionProjection);
    }
    let prepared =
        freeze_frontier_invocation(mode, session_id.clone(), summary, projection, budget)?;
    Ok((prepared, shadow_row))
}

pub async fn load_submit_prompt_context_for_frontier_policy(
    resolved: zen_agent_domain::ResolvedFrontierRuntimePolicy,
    session_id: &SessionId,
    workspace_id: &str,
    event_store: &dyn RuntimeEventStorePort,
    projection_store: &dyn ContextProjectionStorePort,
    policy: &ContextCompressionPolicy,
) -> Result<SessionPromptContext> {
    if resolved.effective_mode == FrontierRuntimeMode::Legacy {
        let mut context = load_or_rebuild_session_prompt_context(
            session_id,
            workspace_id,
            event_store,
            projection_store,
            policy,
        )
        .await?;
        context.frontier_policy = Some(resolved);
        return Ok(context);
    }
    load_frozen_prompt_context(
        resolved,
        session_id,
        workspace_id,
        event_store,
        projection_store,
        policy,
        ReplayPurpose::Submit,
    )
    .await
}

enum ReplayPurpose {
    Submit,
    Resume(i64),
    Inspect,
}

/// Freeze replay without committing a projection. Approval recovery stops at
/// the event preceding the active prompt; inspection can use the current end.
pub async fn load_read_only_prompt_context_for_frontier_policy(
    resolved: zen_agent_domain::ResolvedFrontierRuntimePolicy,
    session_id: &SessionId,
    workspace_id: &str,
    event_store: &dyn RuntimeEventStorePort,
    projection_store: &dyn ContextProjectionStorePort,
    policy: &ContextCompressionPolicy,
    through: Option<i64>,
) -> Result<SessionPromptContext> {
    load_frozen_prompt_context(
        resolved,
        session_id,
        workspace_id,
        event_store,
        projection_store,
        policy,
        through.map_or(ReplayPurpose::Inspect, ReplayPurpose::Resume),
    )
    .await
}

async fn load_frozen_prompt_context(
    resolved: zen_agent_domain::ResolvedFrontierRuntimePolicy,
    session_id: &SessionId,
    workspace_id: &str,
    event_store: &dyn RuntimeEventStorePort,
    projection_store: &dyn ContextProjectionStorePort,
    policy: &ContextCompressionPolicy,
    purpose: ReplayPurpose,
) -> Result<SessionPromptContext> {
    let inspect = matches!(purpose, ReplayPurpose::Inspect);
    let through = match purpose {
        ReplayPurpose::Resume(limit) => Some(limit),
        _ => None,
    };
    if let Some(limit) = through {
        anyhow::ensure!(limit >= 0, "invalid frozen replay boundary");
    }
    if resolved.effective_mode == FrontierRuntimeMode::Legacy {
        let mut context = if let Some(limit) = through {
            load_legacy_session_prompt_context(
                session_id,
                workspace_id,
                event_store,
                projection_store,
                policy,
                LegacySource::Through(limit),
            )
            .await?
        } else {
            load_legacy_session_prompt_context_read_only(
                session_id,
                workspace_id,
                event_store,
                projection_store,
                policy,
            )
            .await?
        };
        context.frontier_policy = Some(resolved);
        return Ok(context);
    }

    let budget = ReplayLoadBudget::new(16_384, 256, 8 * 1024 * 1024, 2_000_000)?;
    let (mut prepared, shadow_row) = match prepare_bounded_frontier(
        resolved.effective_mode,
        session_id,
        event_store,
        projection_store,
        budget,
        inspect,
    )
    .await
    {
        Ok(prepared) => prepared,
        Err(error) if inspect && error.is::<UnreadableSessionProjection>() => {
            return Ok(degraded_replay(Some(resolved), 0, Vec::new()))
        }
        Err(error) => return Err(error),
    };
    if let ReplayProjectionDecodeStatus::Decoded { token, .. }
    | ReplayProjectionDecodeStatus::Quarantined { token, .. } = &prepared.projection
    {
        anyhow::ensure!(
            token.workspace_id == workspace_id,
            "frontier projection belongs to another workspace"
        );
    }
    if inspect
        && matches!(
            prepared.projection,
            ReplayProjectionDecodeStatus::Quarantined { .. }
        )
    {
        return Ok(degraded_replay(
            Some(resolved),
            prepared.high_water(),
            Vec::new(),
        ));
    }
    if let Some(limit) = through {
        use zen_agent_domain::{ReplayLoadSnapshot, ReplayLoadTarget};
        anyhow::ensure!(
            limit <= prepared.high_water(),
            "invalid frozen replay boundary"
        );
        if matches!(
            prepared.projection,
            ReplayProjectionDecodeStatus::Quarantined { .. }
        ) {
            anyhow::bail!("bounded frontier projection is quarantined");
        }
        let mut base = prepared.snapshot.initial_base_frontier();
        if base.is_some_and(|end| end > limit) {
            // An older client might have checkpointed part of this very turn.
            // Ignore the entire overlapping projection, never slice its facts.
            prepared.projection = ReplayProjectionDecodeStatus::Absent;
            base = None;
        }
        let target = if limit == 0 {
            ReplayLoadTarget::Empty
        } else {
            ReplayLoadTarget::Through(limit)
        };
        prepared.snapshot = ReplayLoadSnapshot::new(base, target, budget)?;
    }

    if resolved.effective_mode == FrontierRuntimeMode::Shadow {
        let mut context = load_legacy_session_prompt_context(
            session_id,
            workspace_id,
            event_store,
            projection_store,
            policy,
            if inspect {
                LegacySource::Inspection {
                    end: prepared.high_water(),
                    row: shadow_row.map(SessionContextProjectionRecord::from),
                }
            } else {
                LegacySource::Through(prepared.high_water())
            },
        )
        .await?;
        context.frontier_policy = Some(resolved);
        context.frontier_invocation = (!inspect).then_some(prepared);
        return Ok(context);
    }

    let loader = StoreReplayWindowLoader::new(event_store);
    let replay = load_frontier_catch_up(&prepared, &loader, 128, false, false).await?;
    if replay.progress.state != zen_agent_domain::ReplayLoadState::CaughtUp {
        anyhow::bail!("bounded frontier replay did not reach the frozen target");
    }
    let (compressed_block, through_sequence_no, source_first_sequence_no, source_event_count) =
        match &prepared.projection {
            ReplayProjectionDecodeStatus::Absent => (None, None, None, 0),
            ReplayProjectionDecodeStatus::Decoded {
                token,
                payload,
                source_first_sequence_no,
                source_event_count,
            } => {
                let (rendered, first, count) = match payload {
                    ReplayProjectionPayload::LegacyTranscript(value) => (
                        value.clone(),
                        *source_first_sequence_no,
                        *source_event_count,
                    ),
                    ReplayProjectionPayload::DeterministicFrontierJson(payload) => (
                        render_frontier_block(&serde_json::to_string(payload)?),
                        payload.source_first_sequence_no,
                        payload.source_event_count,
                    ),
                };
                (
                    Some(rendered),
                    Some(token.through_sequence_no),
                    Some(first),
                    count,
                )
            }
            ReplayProjectionDecodeStatus::Quarantined { .. } => {
                anyhow::bail!("bounded frontier projection is quarantined")
            }
        };
    let latest_sequence_no = prepared.high_water();
    Ok(SessionPromptContext {
        frontier_policy: Some(resolved),
        frontier_invocation: (!inspect).then_some(prepared),
        compressed_block,
        checkpoint_block: None,
        checkpoint_layer: None,
        checkpoint_source_range: None,
        replay_events: replay.output.durable_events,
        through_sequence_no,
        latest_sequence_no,
        used_persisted_projection: through_sequence_no.is_some(),
        projection_source: if through_sequence_no.is_some() {
            ProjectionLifecycleSource::Persisted.as_str().to_owned()
        } else {
            ProjectionLifecycleSource::None.as_str().to_owned()
        },
        source_first_sequence_no,
        source_last_sequence_no: through_sequence_no,
        source_event_count,
        compression_reason: None,
    })
}

fn degraded_replay(
    frontier_policy: Option<zen_agent_domain::ResolvedFrontierRuntimePolicy>,
    latest_sequence_no: i64,
    replay_events: Vec<RuntimeEventRecord>,
) -> SessionPromptContext {
    SessionPromptContext {
        frontier_policy,
        frontier_invocation: None,
        compressed_block: None,
        checkpoint_block: None,
        checkpoint_layer: None,
        checkpoint_source_range: None,
        replay_events,
        through_sequence_no: None,
        latest_sequence_no,
        used_persisted_projection: false,
        projection_source: ProjectionLifecycleSource::Degraded.as_str().to_owned(),
        source_first_sequence_no: None,
        source_last_sequence_no: None,
        source_event_count: 0,
        compression_reason: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantTerminalProjection {
    pub category: String,
    pub display_message: String,
    pub partial_text: String,
    pub partial_output_preserved: bool,
    pub recovery_path: String,
}

pub fn project_assistant_terminal(
    events: &[RuntimeEventRecord],
) -> Result<Option<AssistantTerminalProjection>> {
    let Some(event) = events.iter().rev().find(|event| {
        matches!(
            event.event_kind,
            RuntimeEventKind::AssistantTurnCompleted
                | RuntimeEventKind::AssistantTurnInterrupted
                | RuntimeEventKind::AssistantTurnFailed
                | RuntimeEventKind::TurnCancelled
        )
    }) else {
        return Ok(None);
    };
    let projection = match event.event_kind {
        RuntimeEventKind::AssistantTurnCompleted => {
            let payload: AssistantTurnCompletedPayload = serde_json::from_str(&event.payload_json)?;
            AssistantTerminalProjection {
                category: "completed".to_owned(),
                display_message: String::new(),
                partial_text: payload.assistant_text,
                partial_output_preserved: false,
                recovery_path: "completed".to_owned(),
            }
        }
        RuntimeEventKind::AssistantTurnInterrupted => {
            let payload: AssistantTurnInterruptedPayload =
                serde_json::from_str(&event.payload_json)?;
            AssistantTerminalProjection {
                category: if payload.category.is_empty() {
                    "interrupted".to_owned()
                } else {
                    payload.category
                },
                display_message: payload.display_message,
                partial_text: payload.partial_text,
                partial_output_preserved: payload.partial_output_preserved,
                recovery_path: payload.recovery_path,
            }
        }
        RuntimeEventKind::AssistantTurnFailed => {
            let payload: AssistantTurnFailedPayload = serde_json::from_str(&event.payload_json)?;
            AssistantTerminalProjection {
                category: if payload.category.is_empty() {
                    "failed".to_owned()
                } else {
                    payload.category
                },
                display_message: payload.display_message,
                partial_text: String::new(),
                partial_output_preserved: false,
                recovery_path: payload.recovery_path,
            }
        }
        RuntimeEventKind::TurnCancelled => {
            let payload: TurnCancelledPayload = serde_json::from_str(&event.payload_json)?;
            AssistantTerminalProjection {
                category: "cancelled".to_owned(),
                display_message: payload.reason,
                partial_text: String::new(),
                partial_output_preserved: false,
                recovery_path: "cancelled".to_owned(),
            }
        }
        _ => unreachable!("terminal event filter is exhaustive"),
    };
    Ok(Some(projection))
}

pub fn project_transcript(events: &[RuntimeEventRecord]) -> Result<Vec<TranscriptItem>> {
    let mut items = Vec::new();

    for event in events {
        match event.event_kind {
            RuntimeEventKind::SessionStarted => {}
            RuntimeEventKind::SessionInterrupted | RuntimeEventKind::SessionResumed => {}
            RuntimeEventKind::GatewayIngressReceived
            | RuntimeEventKind::ChannelPromptEvidenceRecorded
            | RuntimeEventKind::DraftFollowUpResumeCreated
            | RuntimeEventKind::DraftFollowUpResumeBlocked
            | RuntimeEventKind::DraftFollowUpResumeApprovalEscalated
            | RuntimeEventKind::PromptGuardVerdictRecorded
            | RuntimeEventKind::SkillContextAttached
            | RuntimeEventKind::SkillContextSkipped
            | RuntimeEventKind::SkillRecommendationViewed
            | RuntimeEventKind::SkillPreviewed
            | RuntimeEventKind::SkillAttachmentProposed
            | RuntimeEventKind::SkillAttachmentConfirmed
            | RuntimeEventKind::SkillAttachmentRejected
            | RuntimeEventKind::SkillAttachmentProposalExpired
            | RuntimeEventKind::SkillAttachmentProposalStale
            | RuntimeEventKind::SessionSkillAttached
            | RuntimeEventKind::SessionSkillDetached
            | RuntimeEventKind::SkillPromptIndexMeasured
            | RuntimeEventKind::SessionSkillStateRestored => {}
            RuntimeEventKind::PolicyDecisionRecorded
            | RuntimeEventKind::SandboxProfileSelected
            | RuntimeEventKind::ToolCallRequested
            | RuntimeEventKind::ToolCallStarted
            | RuntimeEventKind::BudgetCharged
            | RuntimeEventKind::ApprovalRequired
            | RuntimeEventKind::ApprovalResolved
            | RuntimeEventKind::ApprovalRememberedDecisionApplied
            | RuntimeEventKind::ApprovalRememberedDecisionRejected
            | RuntimeEventKind::BackgroundJobScheduled
            | RuntimeEventKind::BackgroundJobStarted
            | RuntimeEventKind::BackgroundJobCompleted
            | RuntimeEventKind::ModelCallStarted
            | RuntimeEventKind::ModelCallCompleted
            | RuntimeEventKind::AssistantDelta
            | RuntimeEventKind::AssistantThinkingDelta
            | RuntimeEventKind::ProviderUsageRecorded
            | RuntimeEventKind::CalibrationObservationDegraded
            | RuntimeEventKind::ProviderCostEstimated
            | RuntimeEventKind::TaskStateChanged
            | RuntimeEventKind::ContextSignalEmitted
            | RuntimeEventKind::MemoryRecallShadowCompared
            | RuntimeEventKind::ContextFinalGuardEvaluated
            | RuntimeEventKind::TurnCancelled
            | RuntimeEventKind::ProviderErrorClassified
            | RuntimeEventKind::ModelRetryScheduled
            | RuntimeEventKind::ProviderClientRebuilt
            | RuntimeEventKind::ModelFallbackSelected
            | RuntimeEventKind::AssistantTurnFailed
            | RuntimeEventKind::ReactiveRetryAttemptRecorded
            | RuntimeEventKind::KnowledgeRetrievalCompleted
            | RuntimeEventKind::WebResearchGrantChanged
            | RuntimeEventKind::SubagentSpawnRequested
            | RuntimeEventKind::SubagentStateChanged
            | RuntimeEventKind::SubagentSpawnDecided
            | RuntimeEventKind::ProgramRunStarted
            | RuntimeEventKind::ProgramRunFinished
            | RuntimeEventKind::ProgramRunProgress
            | RuntimeEventKind::ProgramRunUnknown
            | RuntimeEventKind::ProgramReconcileRequired
            | RuntimeEventKind::ProgramRunRecovered
            | RuntimeEventKind::ApprovalTrustAutoApproved
            | RuntimeEventKind::SkillReferenceRead
            | RuntimeEventKind::ProgramWakeupSuppressed
            | RuntimeEventKind::ShellRunStarted
            | RuntimeEventKind::ShellRunProgress
            | RuntimeEventKind::ShellRunFinished => {}
            RuntimeEventKind::UserPromptSubmitted => {
                let payload: UserPromptSubmittedPayload =
                    serde_json::from_str(&event.payload_json)?;
                items.push(TranscriptItem {
                    sequence_no: event.sequence_no,
                    role: TranscriptItemRole::User,
                    text: payload.prompt_text,
                    source_event_type: event.event_kind.as_str().to_owned(),
                    recorded_at: event.recorded_at,
                });
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                let payload: AssistantTurnCompletedPayload =
                    serde_json::from_str(&event.payload_json)?;
                items.push(TranscriptItem {
                    sequence_no: event.sequence_no,
                    role: TranscriptItemRole::Assistant,
                    text: payload.assistant_text,
                    source_event_type: event.event_kind.as_str().to_owned(),
                    recorded_at: event.recorded_at,
                });
            }
            RuntimeEventKind::AssistantTurnInterrupted => {
                let payload: AssistantTurnInterruptedPayload =
                    serde_json::from_str(&event.payload_json)?;
                if payload.partial_output_preserved && !payload.partial_text.is_empty() {
                    items.push(TranscriptItem {
                        sequence_no: event.sequence_no,
                        role: TranscriptItemRole::Assistant,
                        text: payload.partial_text,
                        source_event_type: event.event_kind.as_str().to_owned(),
                        recorded_at: event.recorded_at,
                    });
                }
            }
            RuntimeEventKind::ExecutionTodoChanged => {}
            RuntimeEventKind::ToolCallCompleted | RuntimeEventKind::ToolCallFailed => {
                let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json)?;
                let partial_summary = partial_tool_output_summary(&payload.output_json);
                let text = if payload.outcome != "SUCCEEDED" {
                    Some(payload.output_json)
                } else {
                    partial_summary
                };
                if let Some(text) = text {
                    items.push(TranscriptItem {
                        sequence_no: event.sequence_no,
                        role: TranscriptItemRole::Tool,
                        text,
                        source_event_type: event.event_kind.as_str().to_owned(),
                        recorded_at: event.recorded_at,
                    });
                }
            }
        }
    }

    Ok(items)
}

pub async fn load_or_rebuild_session_prompt_context<E, P>(
    session_id: &SessionId,
    workspace_id: &str,
    event_store: &E,
    projection_store: &P,
    policy: &ContextCompressionPolicy,
) -> Result<SessionPromptContext>
where
    E: RuntimeEventStorePort + ?Sized,
    P: ContextProjectionStorePort + ?Sized,
{
    load_legacy_session_prompt_context(
        session_id,
        workspace_id,
        event_store,
        projection_store,
        policy,
        LegacySource::Submit,
    )
    .await
}

pub async fn load_legacy_session_prompt_context_read_only<E, P>(
    session_id: &SessionId,
    workspace_id: &str,
    event_store: &E,
    projection_store: &P,
    policy: &ContextCompressionPolicy,
) -> Result<SessionPromptContext>
where
    E: RuntimeEventStorePort + ?Sized,
    P: ContextProjectionStorePort + ?Sized,
{
    let end = event_store
        .summarize_session_events(session_id)
        .await?
        .last_sequence_no
        .unwrap_or(0);
    let row = match projection_store
        .get_latest_session_projection(session_id)
        .await
    {
        Err(error) if error.is::<UnreadableSessionProjection>() => {
            return Ok(degraded_replay(None, end, Vec::new()))
        }
        result => result?,
    };
    load_legacy_session_prompt_context(
        session_id,
        workspace_id,
        event_store,
        projection_store,
        policy,
        LegacySource::Inspection { end, row },
    )
    .await
}

enum LegacySource {
    Submit,
    Through(i64),
    Inspection {
        end: i64,
        row: Option<SessionContextProjectionRecord>,
    },
}

async fn load_legacy_session_prompt_context<E, P>(
    session_id: &SessionId,
    workspace_id: &str,
    event_store: &E,
    projection_store: &P,
    policy: &ContextCompressionPolicy,
    source: LegacySource,
) -> Result<SessionPromptContext>
where
    E: RuntimeEventStorePort + ?Sized,
    P: ContextProjectionStorePort + ?Sized,
{
    let load_projection = || projection_store.get_latest_session_projection(session_id);
    let inspect = matches!(source, LegacySource::Inspection { .. });
    let (persist_rebuild, through, stored) = match source {
        LegacySource::Submit => (true, None, load_projection().await),
        LegacySource::Through(end) => (false, Some(end), load_projection().await),
        LegacySource::Inspection { end, row } => {
            if row.as_ref().is_some_and(|record| {
                !super::replay_projection::projection_is_readable(record, end)
            }) {
                return Ok(degraded_replay(None, end, Vec::new()));
            }
            (false, Some(end), Ok(row))
        }
    };
    let load_events = || async {
        let mut events = event_store.list_session_events(session_id).await?;
        if let Some(end) = through {
            events.retain(|event| event.sequence_no <= end);
        }
        Ok::<_, anyhow::Error>(events)
    };
    match stored {
        Ok(Some(projection)) if through.is_none_or(|end| projection.through_sequence_no <= end) => {
            anyhow::ensure!(
                projection.session_id == *session_id && projection.workspace_id == workspace_id,
                "context projection ownership mismatch"
            );
            let mut replay_events = event_store
                .list_session_events_after(session_id, projection.through_sequence_no)
                .await?;
            if let Some(end) = through {
                replay_events.retain(|event| event.sequence_no <= end);
            }
            // Prefer store summary MAX so submission never reuses a sequence that
            // was written outside the compressed/replay window (approval resumes).
            let latest_sequence_no = match through {
                Some(limit) => limit,
                None => event_store
                    .summarize_session_events(session_id)
                    .await?
                    .last_sequence_no
                    .unwrap_or(projection.through_sequence_no),
            };

            let frontier = projection.compression_reason == "deterministic_frontier_v1";
            let checkpoint = if frontier {
                if !super::replay_projection::projection_is_readable(
                    &projection,
                    latest_sequence_no,
                ) {
                    anyhow::bail!(UnreadableSessionProjection);
                }
                match linked_frontier_checkpoint(projection_store, &projection).await {
                    Ok(checkpoint) => Some(checkpoint),
                    Err(error) if inspect && error.is::<UnreadableSessionProjection>() => {
                        return Ok(degraded_replay(None, latest_sequence_no, Vec::new()))
                    }
                    Err(error) => return Err(error),
                }
            } else {
                projection_store
                    .get_latest_compaction_checkpoint(session_id)
                    .await
                    .ok()
                    .flatten()
                    .filter(|record| {
                        through.is_none_or(|end| record.evidence.source_sequence_end <= end)
                    })
            };
            return Ok(SessionPromptContext {
                frontier_policy: None,
                frontier_invocation: None,
                compressed_block: Some(if frontier {
                    render_frontier_block(&projection.compressed_transcript)
                } else {
                    projection.compressed_transcript
                }),
                checkpoint_block: checkpoint.as_ref().map(render_checkpoint_block),
                checkpoint_layer: checkpoint
                    .as_ref()
                    .map(|record| record.evidence.layer.as_str().to_owned()),
                checkpoint_source_range: checkpoint.as_ref().map(|record| {
                    (
                        record.evidence.source_sequence_start,
                        record.evidence.source_sequence_end,
                    )
                }),
                replay_events,
                through_sequence_no: Some(projection.through_sequence_no),
                latest_sequence_no,
                used_persisted_projection: true,
                projection_source: ProjectionLifecycleSource::Persisted.as_str().to_owned(),
                source_first_sequence_no: Some(projection.source_first_sequence_no),
                source_last_sequence_no: Some(projection.source_last_sequence_no),
                source_event_count: projection.source_event_count,
                compression_reason: Some(projection.compression_reason),
            });
        }
        Ok(_) => {}
        Err(_) => {
            let prior_events = load_events().await?;
            let latest_sequence_no = prior_events
                .iter()
                .map(|event| event.sequence_no)
                .max()
                .unwrap_or(0);

            return Ok(degraded_replay(None, latest_sequence_no, prior_events));
        }
    }

    let prior_events = load_events().await?;
    let transcript_items = project_transcript(&prior_events)?;
    // Legacy and Shadow construct a verbatim transcript prefix before any
    // Frontier decision. Check the original items before choosing a durable
    // cursor. Keep the raw event if the unescaped Legacy format would
    // truncate a rule or confuse one of its lines with a new message.
    let head_len = transcript_items.len().saturating_sub(policy.tail_items);
    let decision = if transcript_items
        .iter()
        .any(|item| super::frontier::contains_secret_like(&item.text))
        || transcript_items[..head_len].iter().any(|item| {
            item.role == TranscriptItemRole::User
                && (item.text.chars().count() > policy.max_chars_per_item
                    || ["\n- assistant: ", "\n- tool: ", "\n- user: "]
                        .iter()
                        .any(|label| item.text.contains(label)))
                && super::frontier::is_protected_instruction(&item.text)
        }) {
        zen_agent_core::ContextCompressionDecision {
            compressed_block: None,
            through_sequence_no: None,
            source_first_sequence_no: None,
            source_event_count: 0,
            compression_reason: None,
            tail_items: transcript_items,
        }
    } else {
        compress_transcript_for_context(&transcript_items, policy)
    };
    let latest_sequence_no = prior_events
        .iter()
        .map(|event| event.sequence_no)
        .max()
        .unwrap_or(0);

    let mut source_projection_id = None;
    if let (true, Some(through_sequence_no), Some(compressed_transcript)) = (
        persist_rebuild,
        decision.through_sequence_no,
        decision.compressed_block.as_ref(),
    ) {
        let now = OffsetDateTime::now_utc();
        let candidate = SessionContextProjectionRecord::new_for_compression(
            session_id.clone(),
            workspace_id.to_owned(),
            decision
                .source_first_sequence_no
                .unwrap_or(through_sequence_no),
            through_sequence_no,
            decision.source_event_count.max(1),
            decision.compression_reason.clone().unwrap_or_else(|| {
                CompressionTriggerReason::ThresholdExceeded
                    .as_str()
                    .to_owned()
            }),
            compressed_transcript.clone(),
            now,
        );
        let projection = projection_store
            .upsert_latest_session_projection(candidate)
            .await?;
        source_projection_id = Some(projection.projection_id.0.to_string());
    }

    let checkpoint_decision = match build_microcompact_decision(&prior_events)? {
        Some(decision) => Some(decision),
        None => build_session_memory_checkpoint_decision(&prior_events)?,
    };
    let checkpoint_block = checkpoint_decision
        .as_ref()
        .map(|decision| decision.summary_text.clone());
    let checkpoint_layer = checkpoint_decision
        .as_ref()
        .map(|decision| decision.layer.as_str().to_owned());
    let checkpoint_source_range = checkpoint_decision
        .as_ref()
        .map(|decision| (decision.source_sequence_start, decision.source_sequence_end));

    if persist_rebuild {
        if let Some(checkpoint_decision) = checkpoint_decision.as_ref() {
            if let Ok(checkpoint) = checkpoint_record_from_decision(
                session_id.clone(),
                checkpoint_decision,
                source_projection_id,
            ) {
                let _ = projection_store
                    .insert_compaction_checkpoint(checkpoint)
                    .await;
            }
        }
    }

    let replay_events = match decision.through_sequence_no {
        Some(sequence_no) => prior_events
            .into_iter()
            .filter(|event| event.sequence_no > sequence_no)
            .collect(),
        None => prior_events,
    };

    let has_compressed_block = decision.compressed_block.is_some();
    Ok(SessionPromptContext {
        frontier_policy: None,
        frontier_invocation: None,
        compressed_block: decision.compressed_block,
        checkpoint_block,
        checkpoint_layer,
        checkpoint_source_range,
        replay_events,
        through_sequence_no: decision.through_sequence_no,
        latest_sequence_no,
        used_persisted_projection: false,
        projection_source: if has_compressed_block {
            ProjectionLifecycleSource::Rebuilt.as_str().to_owned()
        } else {
            ProjectionLifecycleSource::None.as_str().to_owned()
        },
        source_first_sequence_no: decision.source_first_sequence_no,
        source_last_sequence_no: decision.through_sequence_no,
        source_event_count: decision.source_event_count,
        compression_reason: decision.compression_reason,
    })
}

fn partial_tool_output_summary(output_json: &str) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(output_json).ok()?;
    let truncated = value
        .get("truncated")
        .and_then(|flag| flag.as_bool())
        .unwrap_or(false);
    let stdout_truncated = value
        .get("stdout_truncated")
        .and_then(|flag| flag.as_bool())
        .unwrap_or(false);
    let stderr_truncated = value
        .get("stderr_truncated")
        .and_then(|flag| flag.as_bool())
        .unwrap_or(false);

    (truncated || stdout_truncated || stderr_truncated).then(|| {
        serde_json::json!({
            "outcome": "SUCCEEDED",
            "contract_kind": "tool_succeeded",
            "truncated": truncated,
            "stdout_truncated": stdout_truncated,
            "stderr_truncated": stderr_truncated,
        })
        .to_string()
    })
}

fn render_checkpoint_block(record: &CompactionCheckpointRecord) -> String {
    format!(
        "COMPRESSION CHECKPOINT\n- layer={}\n- trigger_reason={}\n- source_range={}..{}\n- input_bytes={}\n- output_bytes={}\n- retention_policy={}\n- dropped_policy={}",
        record.evidence.layer.as_str(),
        record.evidence.trigger_reason,
        record.evidence.source_sequence_start,
        record.evidence.source_sequence_end,
        record.evidence.input_bytes,
        record.evidence.output_bytes,
        record.evidence.retention_policy,
        record.evidence.dropped_policy
    )
}
