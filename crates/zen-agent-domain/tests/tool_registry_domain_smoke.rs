use zen_agent_domain::{
    ToolAvailability, ToolCategory, ToolExecutionMode, ToolInputSchema, ToolPermissionLevel,
    ToolScope, ToolSource, ToolSpec,
};

#[test]
fn tool_spec_freezes_name_mode_and_schema_contract() {
    let spec = ToolSpec::native(
        "native.echo",
        "Echo text for smoke testing",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    );

    assert_eq!(spec.name, "native.echo");
    assert_eq!(spec.execution_mode, ToolExecutionMode::Native);
    assert!(spec.input_schema.requires_field("text"));
    assert!(spec.is_high_frequency);
}

#[test]
fn tool_metadata_enum_string_values_are_stable() {
    assert_eq!(ToolCategory::System.as_str(), "system");
    assert_eq!(ToolCategory::Filesystem.as_str(), "filesystem");
    assert_eq!(ToolCategory::Shell.as_str(), "shell");
    assert_eq!(ToolCategory::Legacy.as_str(), "legacy");

    assert_eq!(ToolScope::ModelVisible.as_str(), "model_visible");
    assert_eq!(ToolScope::CliRpcOnly.as_str(), "cli_rpc_only");
    assert_eq!(ToolScope::InternalOnly.as_str(), "internal_only");

    assert_eq!(ToolPermissionLevel::None.as_str(), "none");
    assert_eq!(ToolPermissionLevel::Read.as_str(), "read");
    assert_eq!(ToolPermissionLevel::Write.as_str(), "write");
    assert_eq!(ToolPermissionLevel::Execute.as_str(), "execute");
    assert_eq!(ToolPermissionLevel::Dangerous.as_str(), "dangerous");

    assert_eq!(ToolSource::StaticBuiltin.as_str(), "static_builtin");
    assert_eq!(ToolSource::LegacyCompat.as_str(), "legacy_compat");
    assert_eq!(ToolSource::Mcp.as_str(), "mcp");
    assert_eq!(ToolSource::Plugin.as_str(), "plugin");
    assert_eq!(ToolSource::SkillPackage.as_str(), "skill_package");

    assert_eq!(ToolAvailability::Available.as_str(), "available");
    assert_eq!(ToolAvailability::Unavailable.as_str(), "unavailable");
    assert_eq!(ToolAvailability::SetupNeeded.as_str(), "setup_needed");
    assert_eq!(ToolAvailability::Disabled.as_str(), "disabled");
    assert_eq!(ToolAvailability::Degraded.as_str(), "degraded");
}
