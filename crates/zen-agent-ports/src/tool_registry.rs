use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::ToolSpec;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolSpecQuery {
    pub high_frequency_only: bool,
}

impl ToolSpecQuery {
    pub fn all() -> Self {
        Self {
            high_frequency_only: false,
        }
    }
}

#[async_trait]
pub trait ToolRegistryPort: Send + Sync {
    async fn list_tools(&self, query: ToolSpecQuery) -> Result<Vec<ToolSpec>>;

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>>;
}
