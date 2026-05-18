use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ToolCategory, ToolInputSchema, ToolScope, ToolSpec};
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

#[test]
fn tool_spec_query_supports_metadata_filters_without_forcing_callers() {
    let all = ToolSpecQuery::all();
    assert!(!all.high_frequency_only);
    assert!(all.toolset.is_none());
    assert!(all.category.is_none());
    assert!(all.scope.is_none());
    assert!(all.availability.is_none());

    let query = ToolSpecQuery::all()
        .high_frequency_only()
        .with_toolset("filesystem")
        .with_category(ToolCategory::Filesystem)
        .with_scope(ToolScope::ModelVisible);

    assert!(query.high_frequency_only);
    assert_eq!(query.toolset.as_deref(), Some("filesystem"));
    assert_eq!(query.category, Some(ToolCategory::Filesystem));
    assert_eq!(query.scope, Some(ToolScope::ModelVisible));
}
