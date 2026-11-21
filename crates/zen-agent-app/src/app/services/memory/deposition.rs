use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    LearningIntentReviewState, MemoryArchivistMode, MemoryDepositionCandidate,
    MemoryDepositionPolicy, MemoryDepositionRunSummary, MemoryDepositionSkipReason,
    MemoryDepositionState, MemoryImportanceSignal, MemoryRecord, MemoryScope, SessionId,
};

use crate::memory::workflow::{
    deposition::{build_memory_deposition_candidate, MemoryDepositionProposalInput},
    write::admit_memory_record_write,
};

use super::{normalize_deposition_match_text, MemoryService};

impl MemoryService {
    pub(crate) fn memory_deposition_policy_for_test(&self) -> MemoryDepositionPolicy {
        self.deps.deposition_policy.clone()
    }

    pub(crate) async fn propose_memory_deposition_candidate_for_test(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate> {
        if !self.deps.deposition_policy.enabled {
            let mut skipped = candidate;
            skipped.state = MemoryDepositionState::Skipped;
            skipped.skip_reason = Some(MemoryDepositionSkipReason::PolicyDisabled);
            skipped.updated_at = OffsetDateTime::now_utc();
            return Ok(skipped);
        }
        self.deps
            .deposition
            .persist_memory_deposition_candidate(candidate)
            .await
    }

    pub(crate) async fn propose_memory_deposition_candidate(
        &self,
        input: MemoryDepositionProposalInput,
    ) -> Result<MemoryDepositionCandidate> {
        Ok(self
            .admit_memory_deposition_proposal(input)
            .await?
            .candidate)
    }

    async fn admit_memory_deposition_proposal(
        &self,
        input: MemoryDepositionProposalInput,
    ) -> Result<zen_agent_domain::MemoryDepositionAdmissionReceipt> {
        let now = OffsetDateTime::now_utc();
        let mut candidate = build_memory_deposition_candidate(
            input,
            self.deps.deposition_policy.max_preview_chars as usize,
            now,
        )?;

        if !self.deps.deposition_policy.enabled {
            candidate.state = MemoryDepositionState::Skipped;
            candidate.skip_reason = Some(MemoryDepositionSkipReason::PolicyDisabled);
            candidate.updated_at = now;
            return Ok(zen_agent_domain::MemoryDepositionAdmissionReceipt {
                candidate,
                inserted: false,
            });
        }

        if candidate.state == MemoryDepositionState::Proposed
            && self
                .has_pending_learning_intent_for_deposition(&candidate)
                .await?
        {
            candidate.state = MemoryDepositionState::Skipped;
            candidate.skip_reason = Some(MemoryDepositionSkipReason::PendingLearningIntent);
            candidate.updated_at = now;
        }

        let mut accepted_memory = None;
        if candidate.state == MemoryDepositionState::Proposed
            && self
                .deps
                .deposition_policy
                .auto_accept_kinds
                .contains(&candidate.kind)
        {
            let record = match candidate.scope {
                MemoryScope::User => MemoryRecord::new_user(
                    candidate.title_preview.clone(),
                    candidate.content_preview.clone(),
                    now,
                ),
                MemoryScope::Workspace => MemoryRecord::new_workspace(
                    candidate.workspace_id.clone(),
                    candidate.title_preview.clone(),
                    candidate.content_preview.clone(),
                    now,
                ),
                MemoryScope::Session => {
                    candidate.state = MemoryDepositionState::Skipped;
                    candidate.skip_reason = Some(MemoryDepositionSkipReason::BudgetExceeded);
                    candidate.updated_at = now;
                    return self
                        .deps
                        .deposition
                        .admit_memory_deposition(zen_agent_domain::MemoryDepositionAdmission {
                            candidate,
                            accepted_memory: None,
                        })
                        .await;
                }
            };
            let admission = admit_memory_record_write(record);
            candidate.state = MemoryDepositionState::Accepted;
            candidate.accepted_memory_id = Some(admission.record.memory_id.clone());
            accepted_memory = Some(admission.record);
            candidate.updated_at = now;
        }

        self.deps
            .deposition
            .admit_memory_deposition(zen_agent_domain::MemoryDepositionAdmission {
                candidate,
                accepted_memory,
            })
            .await
    }

    async fn has_pending_learning_intent_for_deposition(
        &self,
        candidate: &MemoryDepositionCandidate,
    ) -> Result<bool> {
        let pending = self
            .deps
            .learning_intents
            .list_learning_intents(
                &candidate.workspace_id,
                Some(LearningIntentReviewState::PendingReview),
                50,
            )
            .await?;
        let candidate_content = normalize_deposition_match_text(&candidate.content_preview);
        Ok(pending.iter().any(|intent| {
            let intent_content = normalize_deposition_match_text(&intent.proposed_content);
            !candidate_content.is_empty()
                && (intent_content.contains(&candidate_content)
                    || candidate_content.contains(&intent_content))
        }))
    }

    pub(crate) async fn list_latest_memory_deposition_candidates_for_test(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>> {
        self.deps
            .deposition
            .list_latest_memory_deposition_candidates(workspace_id, limit)
            .await
    }

    pub(crate) async fn run_memory_archivist_for_test(
        &self,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        self.run_memory_archivist("explicit", workspace_id, session_id)
            .await
    }

    pub(crate) async fn run_memory_archivist_with_source_for_test(
        &self,
        workspace_id: String,
        source_text: String,
    ) -> Result<MemoryDepositionRunSummary> {
        let now = OffsetDateTime::now_utc();
        let proposal = MemoryDepositionProposalInput {
            workspace_id: workspace_id.clone(),
            scope: MemoryScope::Workspace,
            signal: MemoryImportanceSignal::StableWorkspaceDecision,
            rule_sub_key: None,
            title: "Archivist extracted workspace decision".to_owned(),
            content: source_text,
            confidence_label: "high".to_owned(),
            source_event_ids: vec!["manual:test".to_owned()],
            source_sequence_start: Some(1),
            source_sequence_end: Some(1),
        };
        let receipt = self.admit_memory_deposition_proposal(proposal).await?;
        let duplicate = !receipt.inserted;
        let candidate = receipt.candidate;
        let run = MemoryDepositionRunSummary::new(
            workspace_id,
            "explicit".to_owned(),
            1,
            1,
            u32::from(
                !duplicate
                    && (candidate.state == MemoryDepositionState::Proposed
                        || candidate.state == MemoryDepositionState::Accepted),
            ),
            u32::from(duplicate || candidate.state == MemoryDepositionState::Skipped),
            u32::from(duplicate),
            now,
        )?;
        self.deps
            .deposition
            .persist_memory_deposition_run(run)
            .await
    }

    pub(crate) async fn mark_memory_archivist_running_for_test(
        &self,
        workspace_id: String,
    ) -> Result<()> {
        self.archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .insert(workspace_id);
        Ok(())
    }

    pub(crate) async fn run_memory_archivist(
        &self,
        trigger: &str,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        let now = OffsetDateTime::now_utc();
        if !self.deps.deposition_policy.enabled
            || self.deps.deposition_policy.archivist_mode != MemoryArchivistMode::Deterministic
        {
            return MemoryDepositionRunSummary::new(
                workspace_id,
                trigger.to_owned(),
                0,
                0,
                0,
                1,
                0,
                now,
            );
        }

        if !self.acquire_memory_archivist_run(&workspace_id).await {
            let mut run = MemoryDepositionRunSummary::new(
                workspace_id,
                trigger.to_owned(),
                0,
                0,
                0,
                0,
                0,
                now,
            )?;
            run.degraded_count = 1;
            run.degraded_reason =
                Some(zen_agent_domain::MemoryDepositionDegradedReason::ReentrySuppressed);
            run.session_id = session_id
                .as_deref()
                .map(|id| Uuid::parse_str(id).map(SessionId))
                .transpose()?;
            return self
                .deps
                .deposition
                .persist_memory_deposition_run(run)
                .await;
        }

        let result = self
            .run_memory_archivist_inner(trigger, workspace_id.clone(), session_id)
            .await;
        self.release_memory_archivist_run(&workspace_id).await;
        result
    }

    async fn run_memory_archivist_inner(
        &self,
        trigger: &str,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        crate::memory::workflow::archivist_page::run_archivist_page(
            self.deps.journal.as_ref(),
            self.deps.deposition.as_ref(),
            self.deps.learning_intents.as_ref(),
            &self.deps.deposition_policy,
            workspace_id,
            session_id,
            trigger,
        )
        .await
    }

    async fn acquire_memory_archivist_run(&self, workspace_id: &str) -> bool {
        self.archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .insert(workspace_id.to_owned())
    }

    async fn release_memory_archivist_run(&self, workspace_id: &str) {
        self.archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .remove(workspace_id);
    }

    pub(crate) async fn list_latest_memory_deposition_runs_for_test(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>> {
        self.deps
            .deposition
            .list_latest_memory_deposition_runs(workspace_id, limit)
            .await
    }
}
