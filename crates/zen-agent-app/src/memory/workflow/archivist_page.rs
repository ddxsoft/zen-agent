use super::{
    archivist::{build_deterministic_archivist_proposals, MemoryArchivistWorkflowInput},
    archivist_source::build_archivist_sources,
    deposition::build_memory_deposition_candidate,
    write::admit_memory_record_write,
};
use crate::app::contracts::RuntimeEventJournal;
use anyhow::{anyhow, Result};
use std::collections::HashMap;
use time::OffsetDateTime;
use zen_agent_domain::*;
use zen_agent_ports::{LearningIntentStorePort, MemoryDepositionStorePort};

pub(crate) async fn run_archivist_page(
    journal: &dyn RuntimeEventJournal,
    deposition: &dyn MemoryDepositionStorePort,
    learning: &(dyn LearningIntentStorePort + Send + Sync),
    policy: &MemoryDepositionPolicy,
    workspace_id: String,
    session_id: Option<String>,
    trigger: &str,
) -> Result<MemoryDepositionRunSummary> {
    let now = OffsetDateTime::now_utc();
    let Some(session_id) = session_id else {
        return deposition
            .persist_memory_deposition_run(MemoryDepositionRunSummary::new(
                workspace_id,
                trigger.to_owned(),
                0,
                0,
                0,
                0,
                0,
                now,
            )?)
            .await;
    };
    let session = SessionId(uuid::Uuid::parse_str(&session_id)?);
    let progress = deposition
        .get_memory_archivist_progress(&workspace_id, &session)
        .await?;
    let after = progress.as_ref().map_or(0, |p| p.scanned_through_sequence);
    let through = match progress.as_ref().and_then(|p| p.pending_through_sequence) {
        Some(through) => through,
        None => journal.archivist_latest_sequence(&session).await?,
    };
    let (source_limit, candidate_limit, preview_limit) = if trigger == "threshold" {
        (
            policy.thresholds.max_source_events,
            policy.thresholds.max_candidates,
            policy.thresholds.max_preview_chars,
        )
    } else {
        (
            policy.max_source_events,
            policy.max_candidates,
            policy.max_preview_chars,
        )
    };
    let events = journal
        .archivist_page(&session, after, through, source_limit as usize)
        .await?;
    // A prompt's guard may be on a later page. Read only the matching tasks' verdicts,
    // within the frozen window, rather than materializing the entire session journal.
    let task_ids = events
        .iter()
        .filter(|event| event.event_kind == RuntimeEventKind::UserPromptSubmitted)
        .filter_map(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json).ok())
        .filter_map(|value| {
            value["memory_provenance_v1"]["task_id"]
                .as_str()
                .map(str::to_owned)
        })
        .collect::<Vec<_>>();
    let mut source_events = events.clone();
    source_events.extend(
        journal
            .archivist_verdicts(&session, &task_ids, through)
            .await?,
    );
    let sources = build_archivist_sources(&workspace_id, Some(session_id), &source_events);
    let proposals = build_deterministic_archivist_proposals(MemoryArchivistWorkflowInput {
        workspace_id: workspace_id.clone(),
        session_id: Some(session.0.to_string()),
        sources,
        now,
    })?;
    let pending = learning
        .list_learning_intents(
            &workspace_id,
            Some(LearningIntentReviewState::PendingReview),
            50,
        )
        .await?;
    let mut admissions = HashMap::new();
    for proposal in proposals {
        let mut candidate =
            build_memory_deposition_candidate(proposal, preview_limit as usize, now)?;
        let normalize = |text: &str| {
            text.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase()
        };
        let content = normalize(&candidate.content_preview);
        if candidate.state == MemoryDepositionState::Proposed
            && pending.iter().any(|intent| {
                let other = normalize(&intent.proposed_content);
                !content.is_empty()
                    && !other.is_empty()
                    && (other.contains(&content) || content.contains(&other))
            })
        {
            candidate.state = MemoryDepositionState::Skipped;
            candidate.skip_reason = Some(MemoryDepositionSkipReason::PendingLearningIntent);
        }
        let accepted_memory = if candidate.state == MemoryDepositionState::Proposed
            && policy.auto_accept_kinds.contains(&candidate.kind)
        {
            let memory = match candidate.scope {
                MemoryScope::User => MemoryRecord::new_user(
                    candidate.title_preview.clone(),
                    candidate.content_preview.clone(),
                    now,
                ),
                MemoryScope::Workspace => MemoryRecord::new_workspace(
                    workspace_id.clone(),
                    candidate.title_preview.clone(),
                    candidate.content_preview.clone(),
                    now,
                ),
                MemoryScope::Session => {
                    return Err(anyhow!("SESSION auto deposition is unsupported"))
                }
            };
            let memory = admit_memory_record_write(memory).record;
            candidate.state = MemoryDepositionState::Accepted;
            candidate.accepted_memory_id = Some(memory.memory_id.clone());
            Some(memory)
        } else {
            None
        };
        let sequence = candidate
            .source_sequence_start
            .ok_or_else(|| anyhow!("archivist source sequence unavailable"))?;
        admissions.insert(
            sequence,
            MemoryDepositionAdmission {
                candidate,
                accepted_memory,
            },
        );
    }
    let items = events
        .into_iter()
        .map(|event| MemoryArchivistPageItem {
            sequence_no: event.sequence_no,
            admission: admissions.remove(&event.sequence_no),
        })
        .collect();
    let outcome = deposition
        .commit_memory_archivist_page(MemoryArchivistPageCommit {
            workspace_id: workspace_id.clone(),
            session_id: session,
            expected_revision: progress.map(|p| p.revision),
            pending_through_sequence: through,
            items,
            max_source_events: source_limit as usize,
            max_candidates: candidate_limit as usize,
            run: MemoryDepositionRunSummary::new(
                workspace_id,
                trigger.to_owned(),
                0,
                0,
                0,
                0,
                0,
                now,
            )?,
        })
        .await?;
    match outcome {
        MemoryArchivistPageCommitOutcome::Committed { run, .. } => Ok(run),
        MemoryArchivistPageCommitOutcome::Conflict => {
            Err(anyhow!("memory archivist page revision conflict"))
        }
    }
}
