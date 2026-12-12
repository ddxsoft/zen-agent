use crate::DelegationParent;
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskScope, SessionId, SubagentResourceLimit, SubagentResult, SubagentState, TaskId,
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

#[derive(Debug, Clone)]
pub struct ClaimChild {
    pub worker: Uuid,
    pub now: OffsetDateTime,
    pub max_running: u32,
    pub lease_secs: u32,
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
    Failed,
    Canceled,
}

#[async_trait]
pub trait SubagentRunStorePort: Send + Sync {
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
        enabled: bool,
        startup: bool,
    ) -> Result<()>;
}
