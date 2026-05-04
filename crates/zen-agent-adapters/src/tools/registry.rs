use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ToolInputSchema, ToolSpec};
use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};

#[derive(Debug, Clone)]
pub struct StaticToolRegistry {
    tools: Vec<ToolSpec>,
}

impl StaticToolRegistry {
    pub fn for_p4_m3() -> Self {
        Self {
            tools: vec![
                ToolSpec::native(
                    "native.echo",
                    "Echo text through the native Rust tool path.",
                    ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
                ),
                ToolSpec::legacy_compat(
                    "legacy.echo",
                    "Compatibility adapter for legacy echo-style tool calls.",
                    ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
                ),
            ],
        }
    }
}

impl Default for StaticToolRegistry {
    fn default() -> Self {
        Self::for_p4_m3()
    }
}

#[async_trait]
impl ToolRegistryPort for StaticToolRegistry {
    async fn list_tools(&self, query: ToolSpecQuery) -> Result<Vec<ToolSpec>> {
        let tools = self
            .tools
            .iter()
            .filter(|tool| !query.high_frequency_only || tool.is_high_frequency)
            .cloned()
            .collect();
        Ok(tools)
    }

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>> {
        if tool_name == "echo" {
            return Ok(self
                .tools
                .iter()
                .find(|tool| tool.name == "legacy.echo")
                .cloned());
        }

        Ok(self
            .tools
            .iter()
            .find(|tool| tool.name == tool_name)
            .cloned())
    }
}
