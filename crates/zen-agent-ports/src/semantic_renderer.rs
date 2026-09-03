use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChatCompletionRequest, SemanticRenderOutput, SemanticRouteIdentity};

use crate::{ModelAttemptContext, ModelRouteDescriptor, NormalizedProviderUsage};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SemanticRenderPortOutcome {
    Output(SemanticRenderOutput),
    UnexpectedToolCall,
    InvalidSchema,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticRenderPortResult {
    pub outcome: SemanticRenderPortOutcome,
    pub usage: Option<NormalizedProviderUsage>,
    pub latency_micros: u64,
}

#[async_trait]
pub trait SemanticRendererPort: Send + Sync {
    fn route(&self) -> ModelRouteDescriptor;

    async fn render(
        &self,
        request: ChatCompletionRequest,
        expected_route: &SemanticRouteIdentity,
        attempt: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult>;
}
