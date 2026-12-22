use anyhow::Result;
use zen_agent_domain::{
    MemoryDepositionCandidate, MemoryDepositionPolicy, MemoryDepositionRunSummary,
    MemoryImportanceRecord, MemoryImportanceSignal, MemoryImportanceTag, MemoryQualitySnapshot,
};

use crate::{
    app::services::memory::MemoryService,
    memory::{
        snapshot::{
            ListWorkbenchMemoriesInput, MemoryEvidenceSnapshot, MemorySnapshot,
            RememberWorkbenchMemoryInput, WorkbenchMemoryList, WorkbenchMemorySnapshot,
        },
        workflow::{
            deposition::MemoryDepositionProposalInput,
            on_demand_recall::{MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection},
        },
    },
};

#[derive(Clone, Copy)]
pub struct MemoryAppService<'a> {
    service: &'a MemoryService,
}

impl<'a> MemoryAppService<'a> {
    pub(crate) fn new(service: &'a MemoryService) -> Self {
        Self { service }
    }

    pub async fn remember_user_memory(
        &self,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.service.remember_user_memory(title, content).await
    }

    pub async fn remember_workspace_memory(
        &self,
        workspace_id: String,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.service
            .remember_workspace_memory(workspace_id, title, content)
            .await
    }

    pub async fn remember_session_memory(
        &self,
        session_id: String,
        source_task_id: Option<String>,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.service
            .remember_session_memory(session_id, source_task_id, title, content)
            .await
    }

    pub async fn list_memories_for_workbench(
        &self,
        input: ListWorkbenchMemoriesInput,
    ) -> Result<WorkbenchMemoryList> {
        self.service.list_memories_for_workbench(input).await
    }

    pub async fn remember_memory_with_metadata(
        &self,
        input: RememberWorkbenchMemoryInput,
    ) -> Result<WorkbenchMemorySnapshot> {
        self.service.remember_memory_with_metadata(input).await
    }

    pub async fn delete_memory_for_workspace(
        &self,
        workspace_id: &str,
        memory_id: &str,
    ) -> Result<bool> {
        self.service
            .delete_memory_for_workspace(workspace_id, memory_id)
            .await
    }

    pub async fn list_memory_evidence_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.service
            .list_memory_evidence_for_session(session_id, limit)
            .await
    }

    pub async fn list_memory_evidence_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.service
            .list_memory_evidence_for_goal(goal_id, limit)
            .await
    }

    pub async fn list_memory_evidence_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.service
            .list_memory_evidence_for_workspace(workspace_id, limit)
            .await
    }

    pub async fn ingest_memory_evidence_for_test(
        &self,
        session_id: String,
        goal_id: Option<String>,
        source_text: String,
    ) -> Result<MemoryEvidenceSnapshot> {
        self.service
            .ingest_memory_evidence_for_test(session_id, goal_id, source_text)
            .await
    }

    pub async fn attempt_session_memory_write_for_test(
        &self,
        session_id: String,
        task_id: String,
        title: String,
        content: String,
    ) -> Result<()> {
        self.service
            .attempt_session_memory_write_for_test(session_id, task_id, title, content)
            .await
    }

    pub async fn recall_memory_on_demand(
        &self,
        input: MemoryOnDemandRecallInput,
    ) -> Result<MemoryOnDemandRecallProjection> {
        self.service.recall_memory_on_demand(input).await
    }

    pub async fn inspect_memory_quality(
        &self,
        workspace_id: &str,
    ) -> Result<MemoryQualitySnapshot> {
        self.service.inspect_memory_quality(workspace_id).await
    }

    pub fn memory_deposition_policy_for_test(&self) -> MemoryDepositionPolicy {
        self.service.memory_deposition_policy_for_test()
    }

    pub async fn propose_memory_deposition_candidate_for_test(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate> {
        self.service
            .propose_memory_deposition_candidate_for_test(candidate)
            .await
    }

    pub async fn propose_memory_importance_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        tag: MemoryImportanceTag,
        signal: MemoryImportanceSignal,
    ) -> Result<MemoryImportanceRecord> {
        self.service
            .propose_memory_importance_for_test(workspace_id, memory_id, tag, signal)
            .await
    }

    pub async fn propose_memory_importance_tag_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        signal: MemoryImportanceSignal,
    ) -> Result<Option<MemoryImportanceRecord>> {
        self.service
            .propose_memory_importance_tag(workspace_id, memory_id, signal)
            .await
    }

    pub async fn commit_memory_importance_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        self.service
            .commit_memory_importance_tag(workspace_id, memory_id, operator_note)
            .await
    }

    pub async fn commit_memory_importance(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        self.service
            .commit_memory_importance_tag(workspace_id, memory_id, operator_note)
            .await
    }

    pub async fn reject_memory_importance_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        self.service
            .reject_memory_importance_tag(workspace_id, memory_id, operator_note)
            .await
    }

    pub async fn override_memory_importance(
        &self,
        workspace_id: String,
        memory_id: String,
        tag: MemoryImportanceTag,
        signal: MemoryImportanceSignal,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        self.service
            .override_memory_importance_tag(workspace_id, memory_id, tag, signal, operator_note)
            .await
    }

    pub async fn propose_memory_deposition_for_test(
        &self,
        input: MemoryDepositionProposalInput,
    ) -> Result<MemoryDepositionCandidate> {
        self.service.propose_memory_deposition_candidate(input).await
    }

    pub async fn list_latest_memory_deposition_candidates_for_test(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>> {
        self.service
            .list_latest_memory_deposition_candidates_for_test(workspace_id, limit)
            .await
    }

    pub async fn list_latest_memory_importance(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>> {
        self.service
            .list_latest_memory_importance_for_test(workspace_id, limit)
            .await
    }

    pub async fn run_memory_archivist_for_test(
        &self,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        self.service
            .run_memory_archivist_for_test(workspace_id, session_id)
            .await
    }

    pub async fn run_memory_archivist_with_source_for_test(
        &self,
        workspace_id: String,
        source_text: String,
    ) -> Result<MemoryDepositionRunSummary> {
        self.service
            .run_memory_archivist_with_source_for_test(workspace_id, source_text)
            .await
    }

    pub async fn mark_memory_archivist_running_for_test(&self, workspace_id: String) -> Result<()> {
        self.service
            .mark_memory_archivist_running_for_test(workspace_id)
            .await
    }

    pub async fn list_latest_memory_deposition_runs_for_test(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>> {
        self.service
            .list_latest_memory_deposition_runs_for_test(workspace_id, limit)
            .await
    }
}
