use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    RetrievalError, WebResearchGrant, WebResearchGrantLimits, WebResearchScope,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResearchCallKey {
    pub turn_id: String,
    pub tool_call_id: String,
}

impl ResearchCallKey {
    pub fn new(turn_id: impl Into<String>, tool_call_id: impl Into<String>) -> Self {
        Self {
            turn_id: turn_id.into(),
            tool_call_id: tool_call_id.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnfinishedResearchCall {
    pub grant: WebResearchGrant,
    pub key: ResearchCallKey,
    pub dispatched_credits: Vec<(u8, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResearchDispatchId {
    pub grant_id: Uuid,
    pub call: ResearchCallKey,
    pub child_index: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchDispatchCharge {
    pub id: ResearchDispatchId,
    pub scope: WebResearchScope,
    pub credits: u32,
}

/// Sample the current time and verify the server-side dispatch context. The
/// caller keeps the verified policy/configuration snapshot valid until commit.
pub type ResearchDispatchCheck<'a> =
    dyn Fn() -> std::result::Result<OffsetDateTime, RetrievalError> + Send + Sync + 'a;

/// Trusted server-side storage. User authentication and input coverage checks
/// precede these operations. The write transaction arbitrates dispatch and revoke.
#[async_trait]
pub trait WebResearchGrantStorePort: Send + Sync {
    async fn current_web_research_grant(
        &self,
        scope: &WebResearchScope,
        now: OffsetDateTime,
    ) -> Result<Option<WebResearchGrant>>;

    async fn create_web_research_grant(
        &self,
        scope: &WebResearchScope,
        limits: &WebResearchGrantLimits,
        config_digest: &str,
        policy_revision: &str,
        now: OffsetDateTime,
    ) -> Result<WebResearchGrant>;

    async fn revoke_web_research_grant(
        &self,
        scope: &WebResearchScope,
        grant_id: Uuid,
        authorization_revision: u64,
        now: OffsetDateTime,
    ) -> Result<WebResearchGrant>;

    async fn reserve_web_research_call(
        &self,
        grant: &WebResearchGrant,
        key: &ResearchCallKey,
        estimates: &[u32],
        now: OffsetDateTime,
    ) -> Result<()>;

    /// Returns true only to the transaction that newly commits this child.
    /// The store runs the dispatch check inside the write transaction.
    /// A commit with unknown outcome returns a `RetrievalError` with dispatched evidence.
    async fn commit_web_research_dispatch(
        &self,
        grant: &WebResearchGrant,
        key: &ResearchCallKey,
        child_index: u8,
        check: &ResearchDispatchCheck<'_>,
    ) -> Result<bool>;

    /// Records publication of an authorized zero-credit call with the same dispatch check.
    async fn commit_web_research_publication(
        &self,
        grant: &WebResearchGrant,
        key: &ResearchCallKey,
        check: &ResearchDispatchCheck<'_>,
    ) -> Result<bool>;

    async fn release_web_research_call(
        &self,
        grant: &WebResearchGrant,
        key: &ResearchCallKey,
    ) -> Result<()>;

    async fn unfinished_web_research_calls(&self) -> Result<Vec<UnfinishedResearchCall>>;

    /// Reconcile after acquiring the runtime's exclusive writer authority and
    /// before accepting calls. Returns committed charges in their original window.
    async fn recover_web_research_dispatches(
        &self,
        now: OffsetDateTime,
    ) -> Result<Vec<ResearchDispatchCharge>>;
}
