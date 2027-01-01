use anyhow::Result;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    BackgroundJobCompletedPayload, MemoryDepositionCandidate, MemoryDepositionPolicy,
    MemoryDepositionRunSummary, MemoryDepositionSkipReason, MemoryDepositionState,
    MemoryEvidenceChunk, MemoryEvidenceQuery, MemoryEvidenceRetrievalScope,
    MemoryImportanceReviewState, MemoryQualityMetrics, MemoryQualitySnapshot, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SessionRecord, StewardshipGoalId,
};
use zen_agent_ports::MemoryQualityRecallEvent;

use crate::{
    app::contracts::{MemoryEvidenceDiagnosticsProjection, SessionMemoryPromptDiagnosticsInput},
    memory::{
        diagnostics::{
            diagnostic_recall_text, MemoryDepositionDiagnosticsSnapshot,
            MemoryDepositionHygieneSnapshot, MemoryOperatorDiagnosticsProjection,
            MemoryRecallToolDiagnosticsSnapshot,
        },
        workflow::on_demand_recall::MemoryOnDemandRecallProjection,
    },
};

use super::MemoryService;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct MemoryQualityStoreCounts {
    pub(super) committed_memory_count: u32,
    pub(super) committed_importance_tag_count: u32,
    pub(super) deposition_proposed_count: u32,
    pub(super) deposition_accepted_write_count: u32,
}

impl MemoryService {
    pub(crate) async fn inspect_memory_quality(
        &self,
        workspace_id: &str,
    ) -> Result<MemoryQualitySnapshot> {
        let now = OffsetDateTime::now_utc();
        match fetch_workspace_memory_quality_snapshot(
            self.deps.memories.as_ref(),
            self.deps.deposition.as_ref(),
            workspace_id,
        )
        .await
        {
            Ok(snapshot) => Ok(snapshot),
            Err(error) => {
                let mut degraded = MemoryQualitySnapshot::new(
                    workspace_id.to_owned(),
                    7,
                    30,
                    now,
                    MemoryQualityMetrics::default(),
                )?;
                degraded.degraded_reason = Some(format!("memory_quality_rollup_failed: {error}"));
                Ok(degraded)
            }
        }
    }

    pub(super) async fn inspect_memory_operator_diagnostics_impl(
        &self,
        workspace_id: &str,
        session_id: &SessionId,
    ) -> Result<MemoryOperatorDiagnosticsProjection> {
        const RUN_RETENTION_LIMIT: u32 = 100;
        const CANDIDATE_RETENTION_LIMIT: u32 = 100;

        let (runs, runs_degraded_reason) = match self
            .deps
            .deposition
            .list_latest_memory_deposition_runs(workspace_id, RUN_RETENTION_LIMIT)
            .await
        {
            Ok(runs) => (runs, None),
            Err(_) => (Vec::new(), Some("deposition_runs_unavailable".to_owned())),
        };
        let (candidates, candidates_degraded_reason) = match self
            .deps
            .deposition
            .list_latest_memory_deposition_candidates(workspace_id, CANDIDATE_RETENTION_LIMIT)
            .await
        {
            Ok(candidates) => (candidates, None),
            Err(_) => (
                Vec::new(),
                Some("deposition_candidates_unavailable".to_owned()),
            ),
        };
        let importance_records = self
            .deps
            .deposition
            .list_latest_memory_importance_records(workspace_id, CANDIDATE_RETENTION_LIMIT)
            .await?;
        let latest_run = runs.first();
        let latest_candidate = candidates.first();
        let latest_importance = importance_records.first();
        let accepted_count = candidates
            .iter()
            .filter(|candidate| candidate.state == MemoryDepositionState::Accepted)
            .count() as u32;
        let importance_proposed_count = importance_records
            .iter()
            .filter(|record| record.review_state == MemoryImportanceReviewState::Proposed)
            .count() as u32;
        let importance_committed_count = importance_records
            .iter()
            .filter(|record| record.review_state == MemoryImportanceReviewState::Committed)
            .count() as u32;
        let importance_rejected_count = importance_records
            .iter()
            .filter(|record| record.review_state == MemoryImportanceReviewState::Rejected)
            .count() as u32;
        let hygiene = build_memory_deposition_hygiene_snapshot(
            &self.deps.deposition_policy,
            &runs,
            &candidates,
            RUN_RETENTION_LIMIT,
            CANDIDATE_RETENTION_LIMIT,
            accepted_count,
        )
        .with_degraded_reason(runs_degraded_reason.or(candidates_degraded_reason));
        let diagnostics_degraded_reason = hygiene.degraded_reason.clone();
        let journal_events = self.deps.journal.list(session_id).await?;
        let deposition = MemoryDepositionDiagnosticsSnapshot {
            policy_enabled: self.deps.deposition_policy.enabled,
            archivist_mode: self
                .deps
                .deposition_policy
                .archivist_mode
                .as_str()
                .to_owned(),
            archivist_trigger: self
                .deps
                .deposition_policy
                .archivist_trigger
                .as_str()
                .to_owned(),
            archivist_preset: self.deps.deposition_policy.preset.as_str().to_owned(),
            threshold_opt_in_effective: self.deps.deposition_policy.enabled
                && self.deps.deposition_policy.preset.allows_threshold()
                && self.deps.deposition_policy.thresholds.enabled,
            threshold_turn_count: self.deps.deposition_policy.thresholds.turn_count,
            threshold_tool_call_count: self.deps.deposition_policy.thresholds.tool_call_count,
            threshold_context_pressure_basis_points: self
                .deps
                .deposition_policy
                .thresholds
                .context_pressure_basis_points
                as u32,
            latest_threshold_outcome: latest_memory_archivist_threshold_outcome(&journal_events),
            latest_run_trigger: latest_run.as_ref().map(|run| run.trigger.clone()),
            latest_run_source_sequence_start: latest_run
                .as_ref()
                .and_then(|run| run.source_sequence_start),
            latest_run_source_sequence_end: latest_run
                .as_ref()
                .and_then(|run| run.source_sequence_end),
            proposed_count: latest_run.as_ref().map_or(0, |run| run.proposed_count),
            skipped_count: latest_run.as_ref().map_or(0, |run| run.skipped_count),
            accepted_count,
            degraded_count: latest_run.as_ref().map_or(0, |run| run.degraded_count),
            duplicate_count: latest_run.as_ref().map_or(0, |run| run.duplicate_count),
            latest_candidate_kind: latest_candidate
                .map(|candidate| candidate.kind.as_str().to_owned()),
            latest_candidate_state: latest_candidate
                .map(|candidate| candidate.state.as_str().to_owned()),
            latest_skip_reason: latest_candidate
                .and_then(|candidate| candidate.skip_reason.as_ref())
                .map(|reason| reason.as_str().to_owned()),
            latest_degraded_reason: latest_candidate
                .and_then(|candidate| candidate.degraded_reason.as_ref())
                .map(|reason| reason.as_str().to_owned()),
            latest_confidence_label: latest_candidate
                .map(|candidate| candidate.confidence_label.clone()),
            accepted_write_count: accepted_count,
            accepted_write_sanitization_posture: if accepted_count == 0 {
                "none".to_owned()
            } else {
                "sanitized_metadata_only".to_owned()
            },
            confidence_vs_recall_score_note:
                "deposition confidence and recall score are separate signals".to_owned(),
            importance_proposed_count,
            importance_committed_count,
            importance_rejected_count,
            latest_importance_tag: latest_importance.map(|record| record.tag.as_str().to_owned()),
            latest_importance_review_state: latest_importance
                .map(|record| record.review_state.as_str().to_owned()),
            latest_importance_source: latest_importance
                .map(|record| record.source.as_str().to_owned()),
            hygiene,
            diagnostics_degraded_reason,
        };

        let recall_tool = journal_events
            .into_iter()
            .rev()
            .filter(|event| event.event_kind == RuntimeEventKind::ToolCallCompleted)
            .find_map(|event| {
                let payload = serde_json::from_str::<zen_agent_domain::ToolCallCompletedPayload>(
                    &event.payload_json,
                )
                .ok()?;
                if payload.tool_name != "memory.recall_on_demand" {
                    return None;
                }
                project_recall_tool_diagnostics(&payload.output_json)
            });

        Ok(MemoryOperatorDiagnosticsProjection {
            deposition,
            recall_tool,
        })
    }

    pub(super) async fn inspect_memory_evidence_diagnostics_impl(
        &self,
        workspace_id: String,
        scope: MemoryEvidenceRetrievalScope,
        goal_id: Option<String>,
        session_id: Option<SessionId>,
    ) -> Result<MemoryEvidenceDiagnosticsProjection> {
        let chunks = self
            .deps
            .evidence
            .list_memory_evidence(MemoryEvidenceQuery {
                workspace_id,
                scope,
                goal_id,
                session_id,
                include_lifecycle_states: None,
                include_review_states: None,
                limit: u32::MAX,
            })
            .await?;
        let latest = chunks.first();
        let pending_review_count = chunks
            .iter()
            .filter(|chunk| {
                chunk.review_state == zen_agent_domain::MemoryEvidenceReviewState::PendingReview
            })
            .count() as u32;
        let degraded_reason = latest.and_then(|chunk| {
            if chunk.lifecycle_state != zen_agent_domain::MemoryEvidenceLifecycleState::Admitted {
                return Some(format!(
                    "latest_chunk_not_admitted lifecycle={}",
                    chunk.lifecycle_state.as_str()
                ));
            }
            if chunk.review_state != zen_agent_domain::MemoryEvidenceReviewState::Accepted {
                return Some(format!(
                    "latest_chunk_requires_review review_state={}",
                    chunk.review_state.as_str()
                ));
            }
            None
        });

        Ok(MemoryEvidenceDiagnosticsProjection {
            chunk_count: chunks.len() as u32,
            pending_review_count,
            latest_chunk_id: latest.map(|chunk| chunk.chunk_id.0.clone()),
            latest_source_kind: latest
                .map(|chunk| chunk.provenance.source_kind.as_str().to_owned()),
            latest_lifecycle_state: latest.map(|chunk| chunk.lifecycle_state.as_str().to_owned()),
            degraded_reason,
        })
    }

    pub(super) async fn inspect_session_memory_prompt_diagnostics_impl(
        &self,
        session: &SessionRecord,
        active_goal_id: Option<StewardshipGoalId>,
        limit: usize,
    ) -> Result<SessionMemoryPromptDiagnosticsInput> {
        let mut chunks = Vec::new();
        if let Some(goal_id) = active_goal_id {
            self.append_prompt_memory_evidence_query_results(
                &mut chunks,
                MemoryEvidenceQuery {
                    workspace_id: session.workspace_id.clone(),
                    scope: MemoryEvidenceRetrievalScope::Goal,
                    goal_id: Some(goal_id.0.to_string()),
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
                self.append_prompt_memory_evidence_query_results(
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
                self.append_prompt_memory_evidence_query_results(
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
            self.append_prompt_memory_evidence_query_results(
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

        Ok(SessionMemoryPromptDiagnosticsInput {
            prompt_summary_count: chunks
                .iter()
                .filter(|chunk| chunk.is_prompt_eligible())
                .take(limit)
                .count() as u32,
        })
    }

    async fn append_prompt_memory_evidence_query_results(
        &self,
        chunks: &mut Vec<MemoryEvidenceChunk>,
        query: MemoryEvidenceQuery,
        limit: usize,
    ) -> Result<()> {
        for chunk in self.deps.evidence.list_memory_evidence(query).await? {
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

fn build_memory_deposition_hygiene_snapshot(
    policy: &MemoryDepositionPolicy,
    runs: &[MemoryDepositionRunSummary],
    candidates: &[MemoryDepositionCandidate],
    run_retention_limit: u32,
    candidate_retention_limit: u32,
    accepted_count: u32,
) -> MemoryDepositionHygieneSnapshot {
    let candidate_duplicate_count = candidates
        .iter()
        .filter(|candidate| candidate.skip_reason == Some(MemoryDepositionSkipReason::Duplicate))
        .count() as u32;
    let duplicate_count = runs
        .iter()
        .map(|run| run.duplicate_count)
        .sum::<u32>()
        .max(candidate_duplicate_count);
    let latest_duplicate_reason = candidates
        .iter()
        .find(|candidate| candidate.skip_reason == Some(MemoryDepositionSkipReason::Duplicate))
        .map(|_| "duplicate".to_owned())
        .or_else(|| (duplicate_count > 0).then(|| "duplicate".to_owned()));
    let zero_accepted_run_streak = if policy.enabled && accepted_count == 0 {
        runs.len() as u32
    } else {
        0
    };
    let mut misconfiguration_hints = Vec::new();
    if zero_accepted_run_streak >= policy.duplicate_window.max(1) {
        misconfiguration_hints.push("enabled_zero_accepted_runs".to_owned());
    }
    if duplicate_count >= policy.duplicate_window.max(1) {
        misconfiguration_hints.push("duplicate_window_saturated".to_owned());
    }
    MemoryDepositionHygieneSnapshot {
        run_retention_limit,
        candidate_retention_limit,
        duplicate_window: policy.duplicate_window,
        observed_run_count: runs.len() as u32,
        observed_candidate_count: candidates.len() as u32,
        duplicate_count,
        latest_duplicate_reason,
        accepted_count,
        accepted_sanitized_count: accepted_count,
        zero_accepted_run_streak,
        misconfiguration_hints,
        degraded_reason: None,
    }
}

pub(super) fn project_recall_tool_diagnostics(
    output: &str,
) -> Option<MemoryRecallToolDiagnosticsSnapshot> {
    if let Ok(projection) = serde_json::from_str::<MemoryOnDemandRecallProjection>(output) {
        return Some(MemoryRecallToolDiagnosticsSnapshot {
            state: projection.state,
            reason: projection.reason,
            citation_count: projection.citations.len() as u32,
            summary: projection.summary.as_deref().map(diagnostic_recall_text),
            rendered_chars: projection.rendered_chars,
            diagnostics_degraded_reason: None,
            adapter_path: projection.adapter_path,
            candidate_count: projection.candidate_count,
            scored_count: projection.scored_count,
            post_min_score_count: projection.post_min_score_count,
            selected_count: projection.selected_count,
            zero_match_bucket: projection.zero_match_bucket,
            degraded_reason: projection.degraded_reason,
            top_result_breakdown: projection.top_result_breakdown,
        });
    }
    // Model excerpts remain source data. Only fixed vocabulary and counters
    // may enter operator diagnostics; never copy entry text into a summary.
    let value: serde_json::Value = serde_json::from_str(output).ok()?;
    let state = value["state"].as_str()?;
    let reason = value["reason"].as_str()?;
    if value["content_trust"] != "untrusted_recalled_data"
        || !matches!(state, "ok" | "skipped")
        || !matches!(reason, "matched" | "budget_exhausted" | "no_match")
    {
        return None;
    }
    let count = |key: &str| value[key].as_u64().and_then(|n| u32::try_from(n).ok());
    let selected = count("selected_count")?;
    if selected as usize != value["entries"].as_array()?.len()
        || selected as usize != value["citations"].as_array()?.len()
    {
        return None;
    }
    Some(MemoryRecallToolDiagnosticsSnapshot {
        state: state.into(),
        reason: reason.into(),
        citation_count: selected,
        summary: None,
        rendered_chars: usize::try_from(value["rendered_chars"].as_u64()?).ok()?,
        diagnostics_degraded_reason: None,
        adapter_path: "model_projection".into(),
        candidate_count: count("candidate_count")?,
        scored_count: count("scored_count")?,
        post_min_score_count: count("post_min_score_count")?,
        selected_count: selected,
        zero_match_bucket: None,
        degraded_reason: None,
        top_result_breakdown: None,
    })
}

fn latest_memory_archivist_threshold_outcome(events: &[RuntimeEventRecord]) -> Option<String> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::BackgroundJobCompleted {
            return None;
        }
        let payload =
            serde_json::from_str::<BackgroundJobCompletedPayload>(&event.payload_json).ok()?;
        let output = serde_json::from_str::<serde_json::Value>(&payload.output_json).ok()?;
        (output["status"].as_str() == Some("threshold_evaluated"))
            .then(|| output["outcome"].as_str().map(str::to_owned))
            .flatten()
    })
}

pub(crate) async fn fetch_workspace_memory_quality_snapshot(
    memories: &dyn zen_agent_ports::MemoryStorePort,
    deposition: &dyn zen_agent_ports::MemoryDepositionStorePort,
    workspace_id: &str,
) -> Result<MemoryQualitySnapshot> {
    let now = OffsetDateTime::now_utc();
    let active_since = now - Duration::days(7);
    let archive_since = now - Duration::days(30);
    let rows = memories
        .list_memory_quality_recall_events(workspace_id, active_since, now, 10_000)
        .await?;
    let committed_memory_count = memories.count_committed_memories(workspace_id).await?;
    let committed_importance_tag_count = deposition
        .count_committed_memory_importance_tags(workspace_id)
        .await?;
    let deposition_counts = deposition
        .count_deposition_candidates_by_state(workspace_id, archive_since, now)
        .await?;
    build_memory_quality_snapshot_from_rows(
        workspace_id,
        now,
        rows,
        MemoryQualityStoreCounts {
            committed_memory_count,
            committed_importance_tag_count,
            deposition_proposed_count: deposition_counts
                .proposed_count
                .saturating_add(deposition_counts.accepted_write_count)
                .saturating_add(deposition_counts.rejected_count)
                .saturating_add(deposition_counts.skipped_count)
                .saturating_add(deposition_counts.degraded_count),
            deposition_accepted_write_count: deposition_counts.accepted_write_count,
        },
    )
}

pub(super) fn build_memory_quality_snapshot_from_rows(
    workspace_id: &str,
    generated_at: OffsetDateTime,
    rows: Vec<MemoryQualityRecallEvent>,
    counts: MemoryQualityStoreCounts,
) -> Result<MemoryQualitySnapshot> {
    let mut metrics = MemoryQualityMetrics {
        turn_sample_count: rows.len() as u32,
        committed_memory_count: counts.committed_memory_count,
        committed_importance_tag_count: counts.committed_importance_tag_count,
        deposition_proposed_count: counts.deposition_proposed_count,
        deposition_accepted_write_count: counts.deposition_accepted_write_count,
        ..MemoryQualityMetrics::default()
    };

    for row in rows {
        if row.event_kind == "memory.recall_on_demand" || row.recall_state == "ok" {
            metrics.on_demand_recall_turn_count += 1;
        }
        match row.recall_state.as_str() {
            "ok" if row.degraded_reason.is_none() => metrics.recall_ok_count += 1,
            "skipped" => metrics.recall_skipped_count += 1,
            "degraded" => metrics.recall_degraded_count += 1,
            _ if row.degraded_reason.is_some() => metrics.recall_degraded_count += 1,
            _ => {}
        }
        match row.zero_match_bucket.as_deref() {
            Some("store_empty") => metrics.zero_match_store_empty_count += 1,
            Some("no_terms") => metrics.zero_match_no_terms_count += 1,
            Some("below_min_score") => metrics.zero_match_below_min_score_count += 1,
            Some("budget_exhausted") => metrics.zero_match_budget_exhausted_count += 1,
            _ => {}
        }
        match row.adapter_path.as_deref() {
            Some("fts") => metrics.fts_count += 1,
            Some("keyword_fallback") => metrics.keyword_fallback_count += 1,
            _ => {}
        }
        if row.selected_count == 0 && row.zero_match_bucket.as_deref() != Some("store_empty") {
            metrics.paraphrase_proxy_miss_count += 1;
        }
        metrics.selected_memory_counts.push(row.selected_count);
    }

    MemoryQualitySnapshot::new(workspace_id.to_owned(), 7, 30, generated_at, metrics)
}
