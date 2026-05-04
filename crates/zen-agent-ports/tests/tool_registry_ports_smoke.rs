use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ToolInputSchema, ToolSpec};
use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};

#[derive(Debug, Default)]
struct FakeToolRegistry;

#[async_trait]
impl ToolRegistryPort for FakeToolRegistry {
    async fn list_tools(&self, _query: ToolSpecQuery) -> Result<Vec<ToolSpec>> {
        Ok(vec![
            ToolSpec::native(
                "native.echo",
                "Echo text through native Rust",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            ),
            ToolSpec::legacy_compat(
                "legacy.echo",
                "Echo text through legacy compatibility",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            ),
        ])
    }

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>> {
        Ok(self
            .list_tools(ToolSpecQuery::all())
            .await?
            .into_iter()
            .find(|tool| tool.name == tool_name))
    }
}

#[tokio::test]
async fn registry_lists_native_tools_before_legacy_fallbacks() -> Result<()> {
    let registry = FakeToolRegistry;
    let tools = registry.list_tools(ToolSpecQuery::all()).await?;

    assert_eq!(tools[0].name, "native.echo");
    assert_eq!(tools[0].execution_mode.as_str(), "NATIVE");
    assert_eq!(tools[1].execution_mode.as_str(), "LEGACY_COMPAT");
    Ok(())
}
