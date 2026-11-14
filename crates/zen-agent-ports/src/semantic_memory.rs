use anyhow::Result;
use async_trait::async_trait;
use std::time::Instant;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    EmbeddingBatch, EmbeddingChunk, EmbeddingIdentity, EmbeddingRequest, SemanticActive,
    SemanticBuild, SemanticPartition, SemanticPrivacyExclusion, SemanticPublish,
    SemanticSourcePage, SemanticVectorPage, SemanticVectorRow,
};

#[async_trait]
pub trait EmbeddingPort: Send + Sync {
    fn identity(&self) -> &EmbeddingIdentity;
    /// Trusted per-text bound, only for a metered single inference path.
    fn metered_input_token_limit(&self) -> Option<u32> {
        None
    }
    async fn embed_with_usage(
        &self,
        input: EmbeddingRequest,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<(EmbeddingBatch, Option<u64>)> {
        Ok((self.embed(input, deadline, cancel).await?, None))
    }
    /// Terminal worker health; a busy worker can still be available.
    fn is_available(&self) -> bool {
        true
    }
    /// Exposes tokenizer offsets so the application never invents byte-based windows.
    fn chunk_passage(&self, content: &str) -> Result<Vec<EmbeddingChunk>>;
    async fn embed(
        &self,
        input: EmbeddingRequest,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<EmbeddingBatch>;
    async fn shutdown(&self, deadline: Instant) -> Result<()>;
}

#[async_trait]
pub trait SemanticMemoryStorePort: Send + Sync {
    async fn begin_build(
        &self,
        partition: &SemanticPartition,
        identity: &EmbeddingIdentity,
        desired_nonce: u64,
    ) -> Result<SemanticBuild>;
    async fn source_page(
        &self,
        build: &SemanticBuild,
        cursor: Option<&str>,
        limit: u16,
    ) -> Result<SemanticSourcePage>;
    async fn stage_vectors(&self, build: &SemanticBuild, rows: &[SemanticVectorRow]) -> Result<()>;
    async fn stage_privacy_exclusions(
        &self,
        build: &SemanticBuild,
        rows: &[SemanticPrivacyExclusion],
    ) -> Result<()>;
    async fn publish(&self, build: &SemanticBuild) -> Result<SemanticPublish>;
    async fn active(&self, partition: &SemanticPartition) -> Result<Option<SemanticActive>>;
    async fn lease_active(&self, active: &SemanticActive) -> Result<SemanticActive>;
    async fn release_lease(&self, lease_id: &str) -> Result<()>;
    async fn vector_page(
        &self,
        active: &SemanticActive,
        cursor: Option<&str>,
        limit: u16,
    ) -> Result<SemanticVectorPage>;
    async fn invalidate(&self, partition: &SemanticPartition) -> Result<()>;
    /// Delete only inactive staging/obsolete rows, at most 500 per call.
    async fn discard_build(&self, build: &SemanticBuild) -> Result<()>;
    async fn cleanup_inactive(&self) -> Result<u32>;
    /// Startup-only recovery, before admitting builders. Marks at most 500 abandoned builds.
    async fn recover_staging(&self) -> Result<u32>;
    /// Retire derived generations, preserving authoritative facts; return distinct active memories.
    async fn retire_partition(&self, partition: &SemanticPartition) -> Result<u32>;
}
