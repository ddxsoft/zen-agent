use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::ResearchDispatchCheck;

pub const RESEARCH_MAX_MODEL_STEPS: u32 = 10;
pub const RESEARCH_MAX_ROUNDS: u32 = 2;
pub const RESEARCH_MAX_PAGES: u32 = 4;
pub const RESEARCH_MAX_BATCH_ITEMS: usize = 4;
pub const RESEARCH_MAX_UNITS: u32 = 8;
pub const RESEARCH_DURATION_MINUTES: i64 = 30;
pub const RESEARCH_MAX_EVIDENCE: u32 = 32;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResearchEvidenceRef {
    pub evidence_id: String,
    pub tool_call_id: String,
    pub url: String,
    pub fetched_at: String,
    pub content_scope: zen_agent_domain::WebCitationKind,
    pub offset_bytes: usize,
    pub returned_bytes: usize,
    pub content_digest: String,
    pub source_digest: String,
    pub snapshot_id: String,
    pub fetch_origin: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResearchRunKey {
    pub workspace_id: String,
    pub owner_id: String,
    pub session_id: String,
    pub task_id: String,
    pub turn_id: String,
    /// Only constructed from the trusted current child lease, never model input.
    pub child_authority: Option<ResearchChildAuthority>,
    /// The resume worker must supply its own lease, since task and turn IDs survive retries.
    pub resume_lease: Option<crate::ResearchResumeLease>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResearchChildAuthority {
    pub credential_id: uuid::Uuid,
    pub worker: uuid::Uuid,
    pub generation: i64,
}

impl ResearchChildAuthority {
    pub fn from_lease(lease: &crate::ChildLease) -> Result<Self> {
        Ok(Self {
            credential_id: lease.credential_id.ok_or_else(|| anyhow::anyhow!("subagent.credential_required"))?,
            worker: lease.worker,
            generation: lease.generation,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResearchRunUsage {
    pub root_task_id: Option<String>,
    pub started_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub ended_at: Option<OffsetDateTime>,
    pub rounds_used: u32,
    pub extractions_used: u32,
    pub pages_used: u32,
    pub model_steps_used: u32,
    pub reserved_units: u32,
    pub dispatched_units: u32,
}

#[derive(Clone, Debug)]
pub enum ResearchRunCall {
    Search { query_count: usize },
    Extract { urls: Vec<String> },
    Continue { snapshot_id: String },
}

#[async_trait]
pub trait ResearchRunStorePort: Send + Sync {
    async fn start_research_run(&self, key: &ResearchRunKey, now: OffsetDateTime) -> Result<()>;

    /// A known task with a mismatched scope is rejected. Only a task without a
    /// research record can return None.
    async fn get_research_run(&self, key: &ResearchRunKey) -> Result<Option<ResearchRunUsage>>;

    async fn advance_research_model_step(
        &self,
        key: &ResearchRunKey,
        now: OffsetDateTime,
    ) -> Result<u32>;

    /// Parallel parent attempts use the durable allocation, including retries.
    /// Reject requests exceeding that allocation before charging or recording dispatch.
    /// None is returned for ordinary research; a duplicate attempt is rejected.
    async fn commit_parent_research_attempt(
        &self, _key: &ResearchRunKey, _attempt_id: &str, _now: OffsetDateTime,
        _policy_digest: &str, _scope: &zen_agent_domain::DelegatedResearchScope,
        _requested: zen_agent_domain::SubagentResourceLimit,
    ) -> Result<Option<zen_agent_domain::SubagentResourceLimit>> {
        anyhow::bail!("research.state_unavailable")
    }

    /// Each estimate occupies its provider part index. Zero denotes a cache hit.
    async fn reserve_research_run_call(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        kind: &ResearchRunCall,
        estimates: &[u32],
        now: OffsetDateTime,
    ) -> Result<()>;

    /// Returns true only once. The callback is sampled after acquiring write
    /// authority, so queued work cannot dispatch after cancellation or expiration.
    async fn commit_research_run_part(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        part_index: u8,
        check: &ResearchDispatchCheck<'_>,
    ) -> Result<bool>;

    async fn release_research_run_call(&self, key: &ResearchRunKey, call_id: &str) -> Result<()>;

    async fn record_research_search_sources(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        urls: &[String],
    ) -> Result<()>;
    async fn record_research_extract_snapshot(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        snapshot_id: &str,
    ) -> Result<()>;

    async fn stage_research_extract_sources(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        snapshot_id: &str,
        urls: &[String],
    ) -> Result<()>;

    async fn research_extract_origin(
        &self,
        key: &ResearchRunKey,
        snapshot_id: &str,
        url: &str,
    ) -> Result<Option<String>>;

    async fn index_research_evidence(
        &self,
        key: &ResearchRunKey,
        evidence: &ResearchEvidenceRef,
    ) -> Result<()>;

    async fn list_research_evidence(
        &self,
        key: &ResearchRunKey,
        now: OffsetDateTime,
    ) -> Result<Vec<ResearchEvidenceRef>>;

    async fn clean_research_evidence(&self, now: OffsetDateTime) -> Result<()>;

    async fn finish_research_run(&self, key: &ResearchRunKey, now: OffsetDateTime) -> Result<()>;

    /// Reconciles runs whose deadline (or end time) has passed and whose parts a
    /// crashed process left reserved. Live runs are never touched: two processes can
    /// share one database, and recovery must not release another process's in-flight
    /// reservations. The runtime invokes this before serving calls.
    async fn recover_research_runs(&self, now: OffsetDateTime) -> Result<()>;
}
