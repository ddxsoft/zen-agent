use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ContextGuardState, SessionId};

#[async_trait]
pub trait ContextGuardStorePort: Send + Sync {
    async fn upsert_context_guard_state(
        &self,
        state: ContextGuardState,
    ) -> Result<ContextGuardState>;

    async fn get_context_guard_state(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ContextGuardState>>;
}
