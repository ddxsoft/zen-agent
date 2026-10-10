use std::collections::BTreeSet;

use zen_agent_domain::{ToolAvailability, ToolPermissionLevel, ToolScope, ToolSpec};

pub(crate) const VISIBLE: &str = "VISIBLE";
pub(crate) const FILTERED_SCOPE: &str = "FILTERED_SCOPE";
pub(crate) const FILTERED_PERMISSION: &str = "FILTERED_PERMISSION";
pub(crate) const FILTERED_SANDBOX: &str = "FILTERED_SANDBOX";
pub(crate) const FILTERED_TOOLSET: &str = "FILTERED_TOOLSET";
pub(crate) const FILTERED_DISABLED: &str = "FILTERED_DISABLED";
pub(crate) const FILTERED_UNAVAILABLE: &str = "FILTERED_UNAVAILABLE";
pub(crate) const FILTERED_MODEL_UNSUPPORTED: &str = "FILTERED_MODEL_UNSUPPORTED";
pub(crate) const FILTERED_PROMPT_MODE: &str = "FILTERED_PROMPT_MODE";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisibleToolPromptMode {
    Normal,
    DraftOnlyNoTools,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VisibleToolResolverContext {
    pub prompt_mode: VisibleToolPromptMode,
    pub model_supports_tools: bool,
    pub allowed_toolsets: Vec<String>,
    pub denied_toolsets: Vec<String>,
    pub sandbox_capabilities: Vec<String>,
}

impl Default for VisibleToolResolverContext {
    fn default() -> Self {
        Self {
            prompt_mode: VisibleToolPromptMode::Normal,
            model_supports_tools: true,
            allowed_toolsets: Vec::new(),
            denied_toolsets: Vec::new(),
            sandbox_capabilities: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VisibleToolDecision {
    pub tool_name: String,
    pub reason_code: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VisibleToolResolution {
    pub visible_tools: Vec<ToolSpec>,
    pub decisions: Vec<VisibleToolDecision>,
    pub would_be_visible_without_model_capability_count: usize,
}

pub(crate) fn runtime_visible_tool_sandbox_capabilities() -> Vec<String> {
    vec![
        "workspace_read".to_owned(),
        "filesystem_read".to_owned(),
        "workspace_write".to_owned(),
        "shell_command".to_owned(),
        "mcp_stdio".to_owned(),
        "mcp_http".to_owned(),
        "mcp_sse".to_owned(),
        "local_process".to_owned(),
    ]
}

pub(crate) fn resolve_visible_tools(
    registered_tools: Vec<ToolSpec>,
    context: VisibleToolResolverContext,
) -> VisibleToolResolution {
    let allowed_toolsets = context
        .allowed_toolsets
        .iter()
        .map(|value| value.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let denied_toolsets = context
        .denied_toolsets
        .iter()
        .map(|value| value.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let sandbox_capabilities = context
        .sandbox_capabilities
        .iter()
        .map(|value| value.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();

    let mut visible_tools = Vec::new();
    let mut decisions = Vec::new();
    let mut would_be_visible_without_model_capability_count = 0;

    for tool in registered_tools {
        let (pre_model_reason, pre_model_message) = pre_model_filter_reason(
            &tool,
            context.prompt_mode,
            &allowed_toolsets,
            &denied_toolsets,
            &sandbox_capabilities,
        );

        if let Some(reason_code) = pre_model_reason {
            decisions.push(VisibleToolDecision {
                tool_name: tool.name,
                reason_code: reason_code.to_owned(),
                reason: pre_model_message,
            });
            continue;
        }

        would_be_visible_without_model_capability_count += 1;

        if !context.model_supports_tools {
            decisions.push(VisibleToolDecision {
                tool_name: tool.name,
                reason_code: FILTERED_MODEL_UNSUPPORTED.to_owned(),
                reason: "active model does not support tool calls".to_owned(),
            });
            continue;
        }

        decisions.push(VisibleToolDecision {
            tool_name: tool.name.clone(),
            reason_code: VISIBLE.to_owned(),
            reason: "tool is model-visible".to_owned(),
        });
        visible_tools.push(tool);
    }

    VisibleToolResolution {
        visible_tools,
        decisions,
        would_be_visible_without_model_capability_count,
    }
}

fn pre_model_filter_reason(
    tool: &ToolSpec,
    prompt_mode: VisibleToolPromptMode,
    allowed_toolsets: &BTreeSet<String>,
    denied_toolsets: &BTreeSet<String>,
    sandbox_capabilities: &BTreeSet<String>,
) -> (Option<&'static str>, String) {
    if prompt_mode == VisibleToolPromptMode::DraftOnlyNoTools {
        return (
            Some(FILTERED_PROMPT_MODE),
            "prompt mode does not allow tools".to_owned(),
        );
    }
    if tool.scope != ToolScope::ModelVisible {
        return (
            Some(FILTERED_SCOPE),
            format!("tool scope `{}` is not model-visible", tool.scope.as_str()),
        );
    }
    if tool.permission_level == ToolPermissionLevel::Dangerous {
        return (
            Some(FILTERED_PERMISSION),
            "dangerous tools are not model-visible in M3".to_owned(),
        );
    }
    let toolset = tool.toolset.to_ascii_lowercase();
    if !allowed_toolsets.is_empty() && !allowed_toolsets.contains(&toolset) {
        return (
            Some(FILTERED_TOOLSET),
            format!("toolset `{}` is not allowed", tool.toolset),
        );
    }
    if denied_toolsets.contains(&toolset) {
        return (
            Some(FILTERED_TOOLSET),
            format!("toolset `{}` is denied", tool.toolset),
        );
    }
    if tool.availability == ToolAvailability::Disabled {
        return (Some(FILTERED_DISABLED), "tool is disabled".to_owned());
    }
    if tool.availability != ToolAvailability::Available {
        return (
            Some(FILTERED_UNAVAILABLE),
            format!("tool availability is `{}`", tool.availability.as_str()),
        );
    }
    let missing_capabilities = tool
        .required_sandbox_capabilities
        .iter()
        .filter(|capability| !sandbox_capabilities.contains(&capability.to_ascii_lowercase()))
        .cloned()
        .collect::<Vec<_>>();
    if !missing_capabilities.is_empty() {
        return (
            Some(FILTERED_SANDBOX),
            format!(
                "missing sandbox capabilities: {}",
                missing_capabilities.join(",")
            ),
        );
    }
    (None, String::new())
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn v0221_retrieval_readiness_and_model_gates_use_actual_registry() {
        use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};
        let registry =
            zen_agent_adapters::StaticNativeToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(
            );
        let retrieval = |tools: Vec<ToolSpec>| {
            tools
                .into_iter()
                .filter(|t| {
                    matches!(
                        t.name.as_str(),
                        "native.web.search"
                            | "native.web.fetch"
                            | "knowledge.search"
                            | "knowledge.fetch"
                    )
                })
                .collect::<Vec<_>>()
        };
        let context = VisibleToolResolverContext {
            sandbox_capabilities: super::runtime_visible_tool_sandbox_capabilities(),
            ..Default::default()
        };
        assert!(resolve_visible_tools(
            retrieval(registry.list_tools(ToolSpecQuery::all()).await.unwrap()),
            context.clone()
        )
        .visible_tools
        .is_empty());
        let ready = registry
            .with_retrieval_availability(ToolAvailability::Available, ToolAvailability::Available);
        let tools = retrieval(ready.list_tools(ToolSpecQuery::all()).await.unwrap());
        let result = resolve_visible_tools(tools.clone(), context.clone());
        assert_eq!(
            result
                .visible_tools
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec!["knowledge.search", "knowledge.fetch"]
        );
        assert!(result
            .decisions
            .iter()
            .filter(|d| d.tool_name.starts_with("native.web."))
            .all(|d| d.reason_code == FILTERED_SANDBOX));
        for no_tools in [true, false] {
            let mut denied = context.clone();
            denied.sandbox_capabilities.push("network".into());
            if no_tools {
                denied.prompt_mode = VisibleToolPromptMode::DraftOnlyNoTools;
            } else {
                denied.model_supports_tools = false;
            }
            assert!(resolve_visible_tools(tools.clone(), denied)
                .visible_tools
                .is_empty());
        }
    }
    use zen_agent_domain::{
        ToolAvailability, ToolBackend, ToolCategory, ToolInputSchema, ToolPermissionLevel,
        ToolScope, ToolSpec,
    };

    use super::{
        resolve_visible_tools, VisibleToolPromptMode, VisibleToolResolverContext,
        FILTERED_DISABLED, FILTERED_MODEL_UNSUPPORTED, FILTERED_PERMISSION, FILTERED_PROMPT_MODE,
        FILTERED_SANDBOX, FILTERED_SCOPE, FILTERED_TOOLSET, FILTERED_UNAVAILABLE, VISIBLE,
    };

    fn tool(name: &str) -> ToolSpec {
        ToolSpec::native(
            name,
            "Test tool",
            ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
        )
    }

    #[test]
    fn resolver_keeps_available_model_visible_tools_visible() {
        let resolution = resolve_visible_tools(
            vec![tool("native.echo")],
            VisibleToolResolverContext::default(),
        );

        assert_eq!(resolution.visible_tools.len(), 1);
        assert_eq!(resolution.visible_tools[0].name, "native.echo");
        assert_eq!(resolution.decisions[0].reason_code, VISIBLE);
        assert_eq!(
            resolution.would_be_visible_without_model_capability_count,
            1
        );
    }

    #[test]
    fn resolver_filters_non_model_visible_scopes() {
        let resolution = resolve_visible_tools(
            vec![tool("native.internal").with_scope(ToolScope::InternalOnly)],
            VisibleToolResolverContext::default(),
        );

        assert!(resolution.visible_tools.is_empty());
        assert_eq!(resolution.decisions[0].reason_code, FILTERED_SCOPE);
        assert_eq!(
            resolution.would_be_visible_without_model_capability_count,
            0
        );
    }

    #[test]
    fn resolver_filters_everything_for_draft_only_prompt_mode() {
        let resolution = resolve_visible_tools(
            vec![tool("native.echo")],
            VisibleToolResolverContext {
                prompt_mode: VisibleToolPromptMode::DraftOnlyNoTools,
                ..VisibleToolResolverContext::default()
            },
        );

        assert!(resolution.visible_tools.is_empty());
        assert_eq!(resolution.decisions[0].reason_code, FILTERED_PROMPT_MODE);
        assert_eq!(
            resolution.would_be_visible_without_model_capability_count,
            0
        );
    }

    #[test]
    fn resolver_records_model_unsupported_without_losing_pre_capability_count() {
        let resolution = resolve_visible_tools(
            vec![tool("native.echo")],
            VisibleToolResolverContext {
                model_supports_tools: false,
                ..VisibleToolResolverContext::default()
            },
        );

        assert!(resolution.visible_tools.is_empty());
        assert_eq!(
            resolution.decisions[0].reason_code,
            FILTERED_MODEL_UNSUPPORTED
        );
        assert_eq!(
            resolution.would_be_visible_without_model_capability_count,
            1
        );
    }

    #[test]
    fn resolver_filters_disabled_and_unavailable_tools() {
        let resolution = resolve_visible_tools(
            vec![
                tool("native.disabled").with_availability(ToolAvailability::Disabled),
                tool("native.setup").with_availability(ToolAvailability::SetupNeeded),
            ],
            VisibleToolResolverContext::default(),
        );

        assert!(resolution.visible_tools.is_empty());
        assert_eq!(resolution.decisions[0].reason_code, FILTERED_DISABLED);
        assert_eq!(resolution.decisions[1].reason_code, FILTERED_UNAVAILABLE);
    }

    #[test]
    fn resolver_filters_dangerous_permission() {
        let resolution = resolve_visible_tools(
            vec![tool("native.dangerous").with_permission_level(ToolPermissionLevel::Dangerous)],
            VisibleToolResolverContext::default(),
        );

        assert!(resolution.visible_tools.is_empty());
        assert_eq!(resolution.decisions[0].reason_code, FILTERED_PERMISSION);
    }

    #[test]
    fn resolver_applies_toolset_allow_and_deny_lists() {
        let resolution = resolve_visible_tools(
            vec![
                tool("native.echo").with_toolset("core"),
                tool("native.fs.read")
                    .with_category(ToolCategory::Filesystem)
                    .with_toolset("filesystem"),
                tool("native.shell.run")
                    .with_category(ToolCategory::Shell)
                    .with_toolset("shell"),
            ],
            VisibleToolResolverContext {
                allowed_toolsets: vec!["core".to_owned(), "filesystem".to_owned()],
                denied_toolsets: vec!["filesystem".to_owned()],
                ..VisibleToolResolverContext::default()
            },
        );

        assert_eq!(
            resolution
                .visible_tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["native.echo"]
        );
        assert_eq!(resolution.decisions[1].reason_code, FILTERED_TOOLSET);
        assert_eq!(resolution.decisions[2].reason_code, FILTERED_TOOLSET);
    }

    #[test]
    fn resolver_filters_missing_sandbox_capabilities() {
        let resolution = resolve_visible_tools(
            vec![tool("native.fs.read")
                .with_toolset("filesystem")
                .with_required_sandbox_capabilities(vec!["workspace_read".to_owned()])],
            VisibleToolResolverContext::default(),
        );

        assert!(resolution.visible_tools.is_empty());
        assert_eq!(resolution.decisions[0].reason_code, FILTERED_SANDBOX);
    }

    #[test]
    fn resolver_allows_matching_sandbox_capabilities() {
        let resolution = resolve_visible_tools(
            vec![tool("native.fs.read")
                .with_toolset("filesystem")
                .with_required_sandbox_capabilities(vec!["workspace_read".to_owned()])],
            VisibleToolResolverContext {
                sandbox_capabilities: vec!["workspace_read".to_owned()],
                ..VisibleToolResolverContext::default()
            },
        );

        assert_eq!(resolution.visible_tools.len(), 1);
    }

    #[test]
    fn resolver_allows_local_plugin_process_capability_when_granted() {
        let plugin = tool("plugin.echo.run")
            .with_backend(ToolBackend::LocalPluginExecutable)
            .with_category(ToolCategory::Integration)
            .with_permission_level(ToolPermissionLevel::Execute)
            .with_toolset("plugin.local")
            .with_required_sandbox_capabilities(vec!["local_process".to_owned()]);

        let resolution = resolve_visible_tools(
            vec![plugin],
            VisibleToolResolverContext {
                sandbox_capabilities: vec!["local_process".to_owned()],
                ..VisibleToolResolverContext::default()
            },
        );

        assert_eq!(resolution.visible_tools[0].name, "plugin.echo.run");
        assert_eq!(resolution.decisions[0].reason_code, VISIBLE);
    }
}
