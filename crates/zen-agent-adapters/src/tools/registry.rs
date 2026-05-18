use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ToolCategory, ToolInputSchema, ToolPermissionLevel, ToolSpec};
use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};

fn filter_tools(tools: &[ToolSpec], query: ToolSpecQuery) -> Vec<ToolSpec> {
    tools
        .iter()
        .filter(|tool| !query.high_frequency_only || tool.is_high_frequency)
        .filter(|tool| {
            query
                .toolset
                .as_deref()
                .is_none_or(|toolset| tool.toolset == toolset)
        })
        .filter(|tool| {
            query
                .category
                .as_ref()
                .is_none_or(|category| &tool.category == category)
        })
        .filter(|tool| {
            query
                .scope
                .as_ref()
                .is_none_or(|scope| &tool.scope == scope)
        })
        .filter(|tool| {
            query
                .availability
                .as_ref()
                .is_none_or(|availability| &tool.availability == availability)
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone)]
pub struct StaticNativeToolRegistry {
    tools: Vec<ToolSpec>,
}

impl StaticNativeToolRegistry {
    pub fn for_v0_5_5_m2() -> Self {
        Self {
            tools: vec![
                ToolSpec::native(
                    "native.echo",
                    "Echo text through the native Rust tool path.",
                    ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
                ),
                ToolSpec::native(
                    "native.fs.read",
                    "Read a UTF-8 workspace file through the native Rust filesystem path.",
                    ToolInputSchema::object(vec![("path".to_owned(), "string".to_owned())]),
                )
                .with_category(ToolCategory::Filesystem)
                .with_permission_level(ToolPermissionLevel::Read)
                .with_toolset("filesystem")
                .with_required_sandbox_capabilities(vec!["workspace_read".to_owned()])
                .with_max_result_bytes(Some(64 * 1024))
                .with_default_compaction_rule("text_file_preview"),
                ToolSpec::native(
                    "native.fs.write",
                    "Write UTF-8 content to a workspace file through the native Rust filesystem path.",
                    ToolInputSchema::object(vec![
                        ("path".to_owned(), "string".to_owned()),
                        ("content".to_owned(), "string".to_owned()),
                    ]),
                )
                .with_category(ToolCategory::Filesystem)
                .with_permission_level(ToolPermissionLevel::Write)
                .with_toolset("filesystem")
                .with_required_sandbox_capabilities(vec!["workspace_write".to_owned()])
                .with_requires_approval_hint(true)
                .with_max_result_bytes(Some(64 * 1024))
                .with_default_compaction_rule("write_confirmation"),
                ToolSpec::native(
                    "native.shell.run",
                    "Run a bounded non-interactive shell command from the workspace root.",
                    ToolInputSchema::object(vec![("command".to_owned(), "string".to_owned())]),
                )
                .with_category(ToolCategory::Shell)
                .with_permission_level(ToolPermissionLevel::Execute)
                .with_toolset("shell")
                .with_required_sandbox_capabilities(vec!["shell_command".to_owned()])
                .with_requires_approval_hint(true)
                .with_max_result_bytes(Some(64 * 1024))
                .with_default_compaction_rule("shell_output_summary"),
            ],
        }
    }
}

#[async_trait]
impl ToolRegistryPort for StaticNativeToolRegistry {
    async fn list_tools(&self, query: ToolSpecQuery) -> Result<Vec<ToolSpec>> {
        Ok(filter_tools(&self.tools, query))
    }

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>> {
        Ok(self
            .tools
            .iter()
            .find(|tool| tool.name == tool_name)
            .cloned())
    }
}

#[derive(Debug, Clone)]
pub struct LegacyCompatToolRegistry {
    tools: Vec<ToolSpec>,
}

impl LegacyCompatToolRegistry {
    pub fn for_v0_5_5_m2() -> Self {
        Self {
            tools: vec![ToolSpec::legacy_compat(
                "legacy.echo",
                "Compatibility adapter for legacy echo-style tool calls.",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            )],
        }
    }
}

#[async_trait]
impl ToolRegistryPort for LegacyCompatToolRegistry {
    async fn list_tools(&self, query: ToolSpecQuery) -> Result<Vec<ToolSpec>> {
        Ok(filter_tools(&self.tools, query))
    }

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>> {
        Ok(self
            .tools
            .iter()
            .find(|tool| tool.name == tool_name)
            .cloned())
    }
}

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
                ToolSpec::native(
                    "native.fs.read",
                    "Read a UTF-8 workspace file through the native Rust filesystem path.",
                    ToolInputSchema::object(vec![("path".to_owned(), "string".to_owned())]),
                )
                .with_category(ToolCategory::Filesystem)
                .with_permission_level(ToolPermissionLevel::Read)
                .with_toolset("filesystem")
                .with_required_sandbox_capabilities(vec!["workspace_read".to_owned()])
                .with_max_result_bytes(Some(64 * 1024))
                .with_default_compaction_rule("text_file_preview"),
                ToolSpec::native(
                    "native.fs.write",
                    "Write UTF-8 content to a workspace file through the native Rust filesystem path.",
                    ToolInputSchema::object(vec![
                        ("path".to_owned(), "string".to_owned()),
                        ("content".to_owned(), "string".to_owned()),
                    ]),
                )
                .with_category(ToolCategory::Filesystem)
                .with_permission_level(ToolPermissionLevel::Write)
                .with_toolset("filesystem")
                .with_required_sandbox_capabilities(vec!["workspace_write".to_owned()])
                .with_requires_approval_hint(true)
                .with_max_result_bytes(Some(64 * 1024))
                .with_default_compaction_rule("write_confirmation"),
                ToolSpec::native(
                    "native.shell.run",
                    "Run a bounded non-interactive shell command from the workspace root.",
                    ToolInputSchema::object(vec![("command".to_owned(), "string".to_owned())]),
                )
                .with_category(ToolCategory::Shell)
                .with_permission_level(ToolPermissionLevel::Execute)
                .with_toolset("shell")
                .with_required_sandbox_capabilities(vec!["shell_command".to_owned()])
                .with_requires_approval_hint(true)
                .with_max_result_bytes(Some(64 * 1024))
                .with_default_compaction_rule("shell_output_summary"),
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
        Ok(filter_tools(&self.tools, query))
    }

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>> {
        Ok(self
            .tools
            .iter()
            .find(|tool| tool.name == tool_name)
            .cloned())
    }
}
