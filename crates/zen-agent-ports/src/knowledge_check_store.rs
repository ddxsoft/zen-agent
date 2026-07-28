use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{KnowledgeBackendId, KnowledgeReasonCode, KnowledgeRequestScope};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeCheckState {
    Ready,
    Degraded,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeCheckLatencyBucket {
    Under10Ms,
    Under50Ms,
    Under200Ms,
    UnderOneSecond,
    AtLeastOneSecond,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeCheckProbe {
    pub state: KnowledgeCheckState,
    pub reason_code: KnowledgeReasonCode,
    pub inspected_count: u32,
    pub readable_count: u32,
    pub failure_count: u32,
    pub latency_bucket: KnowledgeCheckLatencyBucket,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeCheckEvidence {
    pub backend_id: KnowledgeBackendId,
    pub state: KnowledgeCheckState,
    pub reason_code: KnowledgeReasonCode,
    pub inspected_count: u32,
    pub readable_count: u32,
    pub failure_count: u32,
    pub latency_bucket: KnowledgeCheckLatencyBucket,
    pub checked_at: OffsetDateTime,
}

#[async_trait]
pub trait KnowledgeBackendCheckPort: Send + Sync {
    async fn check_backend(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe>;
}

#[async_trait]
pub trait KnowledgeCheckStorePort: Send + Sync {
    async fn upsert_latest(
        &self,
        evidence: KnowledgeCheckEvidence,
    ) -> Result<KnowledgeCheckEvidence>;

    async fn latest(
        &self,
        backend_id: &KnowledgeBackendId,
    ) -> Result<Option<KnowledgeCheckEvidence>>;

    async fn list_latest(&self) -> Result<Vec<KnowledgeCheckEvidence>>;
}
