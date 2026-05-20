use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ToolAvailability, ToolBackend, ToolCategory, ToolScope, ToolSpec};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolSpecQuery {
    pub high_frequency_only: bool,
    pub toolset: Option<String>,
    pub category: Option<ToolCategory>,
    pub scope: Option<ToolScope>,
    pub availability: Option<ToolAvailability>,
    pub backend: Option<ToolBackend>,
}

impl ToolSpecQuery {
    pub fn all() -> Self {
        Self {
            high_frequency_only: false,
            toolset: None,
            category: None,
            scope: None,
            availability: None,
            backend: None,
        }
    }

    pub fn high_frequency_only(mut self) -> Self {
        self.high_frequency_only = true;
        self
    }

    pub fn with_toolset(mut self, toolset: impl Into<String>) -> Self {
        self.toolset = Some(toolset.into());
        self
    }

    pub fn with_category(mut self, category: ToolCategory) -> Self {
        self.category = Some(category);
        self
    }

    pub fn with_scope(mut self, scope: ToolScope) -> Self {
        self.scope = Some(scope);
        self
    }

    pub fn with_availability(mut self, availability: ToolAvailability) -> Self {
        self.availability = Some(availability);
        self
    }

    pub fn with_backend(mut self, backend: ToolBackend) -> Self {
        self.backend = Some(backend);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRegistryConflict {
    pub tool_name: String,
    pub source_names: Vec<String>,
    pub reason: String,
}

#[async_trait]
pub trait ToolRegistryPort: Send + Sync {
    async fn list_tools(&self, query: ToolSpecQuery) -> Result<Vec<ToolSpec>>;

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>>;

    async fn list_conflicts(&self) -> Result<Vec<ToolRegistryConflict>> {
        Ok(Vec::new())
    }
}
