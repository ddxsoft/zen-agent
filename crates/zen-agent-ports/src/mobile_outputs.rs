//! Output persistence shares the access database without expanding AccessStorePort mocks.
use async_trait::async_trait;
use zen_agent_domain::mobile_access::*;
#[async_trait]
pub trait OutputStorePort: Send + Sync {
    async fn find_output(
        &self,
        owner: &OwnerKey,
        session_id: &str,
        client_output_id: &str,
    ) -> AccessResult<Option<OutputRecord>>;
    async fn claim_output(
        &self,
        owner: &OwnerKey,
        session_id: &str,
        command: &OutputCommand,
        frozen: &FrozenOutputContext,
        preset_digest: &str,
        turn_id: &str,
    ) -> AccessResult<OutputClaim>;
    async fn get_output(&self, owner: &OwnerKey, id: &str) -> AccessResult<Option<OutputRecord>>;
    async fn list_outputs(
        &self,
        owner: &OwnerKey,
        query: &PageQuery,
    ) -> AccessResult<Page<OutputRecord>>;
    async fn cas_output(
        &self,
        owner: &OwnerKey,
        id: &str,
        expected_revision: u64,
        update: &OutputUpdate,
    ) -> AccessResult<OutputRecord>;
    async fn commit_ready(
        &self,
        owner: &OwnerKey,
        id: &str,
        expected_revision: u64,
        validated: &ValidatedOutput,
    ) -> AccessResult<OutputRecord>;
    async fn reconcile_outputs(&self, owner: &OwnerKey) -> AccessResult<usize>;
}
