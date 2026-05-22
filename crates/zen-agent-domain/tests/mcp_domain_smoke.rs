use zen_agent_domain::{McpReadinessReasonCode, McpServerReadinessState};

#[test]
fn mcp_readiness_state_strings_are_stable() {
    assert_eq!(McpServerReadinessState::Configured.as_str(), "configured");
    assert_eq!(McpServerReadinessState::Disabled.as_str(), "disabled");
    assert_eq!(
        McpServerReadinessState::InvalidConfig.as_str(),
        "invalid_config"
    );
    assert_eq!(
        McpServerReadinessState::SetupNeeded.as_str(),
        "setup_needed"
    );
    assert_eq!(
        McpServerReadinessState::TrustBlocked.as_str(),
        "trust_blocked"
    );
    assert_eq!(
        McpServerReadinessState::CatalogVisible.as_str(),
        "catalog_visible"
    );
    assert_eq!(McpServerReadinessState::Degraded.as_str(), "degraded");
    assert_eq!(McpServerReadinessState::Conflicted.as_str(), "conflicted");
}

#[test]
fn mcp_reason_code_strings_are_stable() {
    assert_eq!(
        McpReadinessReasonCode::ConfigDisabled.as_str(),
        "mcp.config.disabled"
    );
    assert_eq!(
        McpReadinessReasonCode::InvalidShape.as_str(),
        "mcp.config.invalid_shape"
    );
    assert_eq!(
        McpReadinessReasonCode::InvalidTransport.as_str(),
        "mcp.config.invalid_transport"
    );
    assert_eq!(
        McpReadinessReasonCode::ReadOnlyRequired.as_str(),
        "mcp.config.read_only_required"
    );
    assert_eq!(
        McpReadinessReasonCode::CommandBlocked.as_str(),
        "mcp.config.command_blocked"
    );
    assert_eq!(
        McpReadinessReasonCode::TrustMissingPolicy.as_str(),
        "mcp.trust.missing_policy"
    );
    assert_eq!(
        McpReadinessReasonCode::TrustBlocked.as_str(),
        "mcp.trust.blocked"
    );
    assert_eq!(
        McpReadinessReasonCode::CatalogConflict.as_str(),
        "mcp.catalog.conflict"
    );
    assert_eq!(
        McpReadinessReasonCode::CatalogUnavailable.as_str(),
        "mcp.catalog.unavailable"
    );
    assert_eq!(
        McpReadinessReasonCode::StaticReady.as_str(),
        "mcp.config.static_ready"
    );
    assert_eq!(
        McpReadinessReasonCode::RuntimeConnectionDegraded.as_str(),
        "mcp.runtime.connection_degraded"
    );
    assert_eq!(
        McpReadinessReasonCode::ResourcePrefixBlocked.as_str(),
        "mcp.resource.prefix_blocked"
    );
    assert_eq!(
        McpReadinessReasonCode::ResourceReadSucceeded.as_str(),
        "mcp.resource.read_succeeded"
    );
    assert_eq!(
        McpReadinessReasonCode::ToolInvokeSucceeded.as_str(),
        "mcp.tool.invoke_succeeded"
    );
    assert_eq!(
        McpReadinessReasonCode::OutputTruncated.as_str(),
        "mcp.output.truncated"
    );
}
