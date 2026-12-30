use crate::{DelegationParent, ResearchEvidenceRef};
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedResearchScope, DelegatedTaskScope, SessionId, SubagentResourceLimit, SubagentResult, SubagentState, TaskId,
};

#[derive(Debug, Serialize, Deserialize)]
pub struct SubagentSnapshot {
    pub child_id: TaskId,
    pub state: SubagentState,
    pub reason_code: Option<String>,
    pub result_available: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SubagentList {
    pub children: Vec<SubagentSnapshot>,
    pub used_slots: u32,
    pub next_cursor: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SubagentChange {
    pub cursor: i64,
    pub child_id: TaskId,
    pub state: SubagentState,
    pub reason_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untrusted_summary: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SubagentResultPage {
    pub result: SubagentResult,
    pub body: String,
    pub offset: usize,
    pub next_offset: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct ResearchResultEvidencePage {
    #[serde(flatten)]
    pub reference: ResearchEvidenceRef,
    pub content: String,
}

#[derive(Debug, Serialize)]
pub struct ResearchResultEvidence {
    pub child_id: TaskId,
    pub generation: i64,
    pub result_ref: String,
    pub pages: Vec<ResearchResultEvidencePage>,
    pub next_evidence_offset: Option<usize>,
}

#[derive(Debug)]
pub struct ResearchResultEvidenceRequest<'a> {
    pub offset: usize,
    pub limit: usize,
    pub result_tool_call_id: &'a str,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub struct ClaimChild {
    pub worker: Uuid,
    pub now: OffsetDateTime,
    pub max_running: u32,
    pub lease_secs: u32,
}

#[derive(Debug, Clone)]
pub struct ClaimResearchResume {
    pub worker: Uuid,
    pub now: OffsetDateTime,
    pub lease_secs: u32,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ResearchResumeLease {
    pub model_profile_id: Option<String>,
    pub resume_id: Uuid,
    pub root_task_id: TaskId,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub turn_id: Uuid,
    pub owner_id: Uuid,
    pub worker: Uuid,
    pub generation: i64,
    pub lease_until_us: i64,
}

#[derive(Debug, Clone)]
pub struct ChildLease {
    pub worker: Uuid,
    pub generation: i64,
    pub lease_until_us: i64,
    pub deadline_us: i64,
    pub child_id: TaskId,
    pub parent_id: TaskId,
    pub session_id: SessionId,
    pub turn_id: Uuid,
    pub owner_id: Uuid,
    pub project_id: Option<String>,
    pub scope: DelegatedTaskScope,
    pub model_route_json: String,
    pub policy_digest: String,
    pub limit: SubagentResourceLimit,
    pub credential_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct DispatchIntent {
    pub lease: ChildLease,
    pub step: u32,
    pub resources: SubagentResourceLimit,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchCommit {
    Granted,
    AlreadyCommitted,
}

#[derive(Debug, Clone)]
pub enum ChildTerminal {
    Completed {
        summary: String,
        body: String,
        sources: Vec<String>,
        gaps: Vec<String>,
    },
    CompletedResearch {
        summary: String,
        body: String,
        sources: Vec<String>,
        gaps: Vec<String>,
        evidence: Vec<ResearchEvidenceRef>,
    },
    Failed,
    Canceled,
}

/// Trusted service-side root admission, before any parent model attempt.
#[derive(Debug, Clone)]
pub struct NewResearchRoot {
    pub model_profile_id: Option<String>,
    pub parent: DelegationParent,
    pub workspace_id: String,
    pub project_id: Option<String>,
    pub policy_digest: String,
    pub web_config_digest: String,
    pub research_digest: String,
    pub deadline_us: i64,
    pub parent_limit: SubagentResourceLimit,
    pub now: OffsetDateTime,
}

/// Current runtime binding, sampled by trusted dispatch rather than the model.
#[derive(Debug, Clone)]
pub struct ResearchCredentialCheck {
    pub policy_digest: String,
    pub web_config_digest: String,
    pub domains: Vec<String>,
    pub advanced: bool,
    pub now: OffsetDateTime,
}

#[async_trait]
pub trait SubagentRunStorePort: Send + Sync {
    async fn check_research_credential(&self, _lease: &ChildLease, _check: &ResearchCredentialCheck) -> Result<DelegatedResearchScope> {
        anyhow::bail!("subagent.credential_required")
    }
    async fn open_research_root(&self, _root: NewResearchRoot) -> Result<()> {
        anyhow::bail!("subagent.research_unavailable")
    }
    async fn seal_research_root(&self, _root: &TaskId, _now: OffsetDateTime) -> Result<()> {
        anyhow::bail!("subagent.research_unavailable")
    }
    async fn close_research_root(&self, _root: &TaskId, _reason: &str, _now: OffsetDateTime) -> Result<()> {
        anyhow::bail!("subagent.research_unavailable")
    }
    /// The caller must hold the live foreground context for the original parent turn.
    async fn claim_foreground_research_merge(
        &self,
        _parent: &DelegationParent,
        _now: OffsetDateTime,
    ) -> Result<bool> {
        Ok(false)
    }
    async fn claim_research_resume(
        &self,
        _claim: ClaimResearchResume,
    ) -> Result<Option<ResearchResumeLease>> {
        Ok(None)
    }
    /// Return the renewed expiry (UTC microseconds), or None if ownership was lost.
    async fn renew_research_resume(
        &self,
        _key: &crate::ResearchRunKey,
        _now: OffsetDateTime,
        _lease_secs: u32,
    ) -> Result<Option<i64>> {
        anyhow::bail!("subagent.resume_unavailable")
    }
    /// Publish a verified resume report and settle its assignment in one transaction.
    async fn publish_research_resume(
        &self,
        _key: &crate::ResearchRunKey,
        _report: &str,
        _now: OffsetDateTime,
    ) -> Result<i64> {
        anyhow::bail!("subagent.resume_unavailable")
    }
    async fn check_research_resume(
        &self,
        _key: &crate::ResearchRunKey,
        _policy_digest: &str,
        _scope: &DelegatedResearchScope,
        _now: OffsetDateTime,
    ) -> Result<()> {
        anyhow::bail!("subagent.resume_unavailable")
    }
    async fn list_subagents(&self, parent: &DelegationParent) -> Result<SubagentList>;
    async fn wait_subagents(
        &self,
        parent: &DelegationParent,
        children: &[TaskId],
        after: i64,
        hold: std::time::Duration,
    ) -> Result<Vec<SubagentChange>>;
    async fn read_subagent_result(
        &self,
        parent: &DelegationParent,
        child: &TaskId,
        offset: usize,
        limit: usize,
    ) -> Result<SubagentResultPage>;
    async fn project_research_result_evidence(
        &self,
        _parent: &DelegationParent,
        _child: &TaskId,
        _page: ResearchResultEvidenceRequest<'_>,
    ) -> Result<ResearchResultEvidence> {
        anyhow::bail!("subagent.result_unavailable")
    }
    async fn read_projected_research_evidence(
        &self,
        _parent: &DelegationParent,
        _ids: &[&str],
        _now: OffsetDateTime,
    ) -> Result<Vec<ResearchResultEvidencePage>> {
        anyhow::bail!("subagent.result_unavailable")
    }
    async fn cancel_subagent(
        &self,
        parent: &DelegationParent,
        child: &TaskId,
        now: OffsetDateTime,
    ) -> Result<SubagentState>;
    async fn claim_child(&self, request: ClaimChild) -> Result<Option<ChildLease>>;
    async fn renew_child(
        &self,
        lease: &ChildLease,
        now: OffsetDateTime,
        lease_secs: u32,
    ) -> Result<bool>;
    async fn child_can_dispatch(&self, lease: &ChildLease, now: OffsetDateTime) -> Result<bool>;
    async fn commit_dispatch(&self, intent: DispatchIntent) -> Result<DispatchCommit>;
    async fn finish_child(
        &self,
        lease: &ChildLease,
        terminal: ChildTerminal,
        now: OffsetDateTime,
    ) -> Result<SubagentState>;
    async fn reconcile_children(
        &self,
        now: OffsetDateTime,
        readonly_enabled: bool,
        research_enabled: bool,
        startup: bool,
    ) -> Result<()>;
}
