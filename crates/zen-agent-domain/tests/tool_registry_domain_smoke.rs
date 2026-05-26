use zen_agent_domain::{
    ToolAvailability, ToolBackend, ToolCategory, ToolExecutionMode, ToolInputSchema,
    ToolPermissionLevel, ToolScope, ToolSource, ToolSpec,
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
    assert_eq!(spec.backend, ToolBackend::NativeBuiltin);
    assert!(spec.input_schema.requires_field("text"));
    assert!(spec.is_high_frequency);
}

#[test]
fn tool_metadata_enum_string_values_are_stable() {
    assert_eq!(ToolBackend::NativeBuiltin.as_str(), "native_builtin");
    assert_eq!(ToolBackend::LegacyCompat.as_str(), "legacy_compat");
    assert_eq!(ToolBackend::Mcp.as_str(), "mcp");
    assert_eq!(
        ToolBackend::LocalPluginExecutable.as_str(),
        "local_plugin_executable"
    );
    assert_eq!(
        ToolBackend::LocalSkillExecutable.as_str(),
        "local_skill_executable"
    );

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

#[test]
fn native_tool_constructor_sets_metadata_defaults() {
    let spec = ToolSpec::native(
        "native.echo",
        "Echo text for smoke testing",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    );

    assert_eq!(spec.category, ToolCategory::System);
    assert_eq!(spec.backend, ToolBackend::NativeBuiltin);
    assert_eq!(spec.scope, ToolScope::ModelVisible);
    assert_eq!(spec.permission_level, ToolPermissionLevel::None);
    assert_eq!(spec.toolset, "core");
    assert!(spec.required_sandbox_capabilities.is_empty());
    assert!(!spec.requires_approval_hint);
    assert_eq!(spec.max_result_bytes, Some(16 * 1024));
    assert_eq!(spec.default_compaction_rule, "builtin_default");
    assert!(spec.concurrency_safe);
    assert_eq!(spec.source, ToolSource::StaticBuiltin);
    assert_eq!(spec.availability, ToolAvailability::Available);
}

#[test]
fn legacy_compat_constructor_sets_legacy_metadata_defaults() {
    let spec = ToolSpec::legacy_compat(
        "legacy.echo",
        "Echo text through legacy compatibility",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    );

    assert_eq!(spec.category, ToolCategory::Legacy);
    assert_eq!(spec.backend, ToolBackend::LegacyCompat);
    assert_eq!(spec.scope, ToolScope::ModelVisible);
    assert_eq!(spec.permission_level, ToolPermissionLevel::None);
    assert_eq!(spec.toolset, "legacy");
    assert_eq!(spec.source, ToolSource::LegacyCompat);
    assert_eq!(spec.availability, ToolAvailability::Available);
    assert!(!spec.is_high_frequency);
}

#[test]
fn tool_spec_metadata_customizers_keep_constructor_calls_small() {
    let spec = ToolSpec::native(
        "native.fs.read",
        "Read a UTF-8 workspace file",
        ToolInputSchema::object(vec![("path".to_owned(), "string".to_owned())]),
    )
    .with_category(ToolCategory::Filesystem)
    .with_permission_level(ToolPermissionLevel::Read)
    .with_toolset("filesystem")
    .with_required_sandbox_capabilities(vec!["workspace_read".to_owned()])
    .with_max_result_bytes(Some(64 * 1024))
    .with_default_compaction_rule("text_file_preview")
    .with_requires_approval_hint(false)
    .with_concurrency_safe(true);

    assert_eq!(spec.category, ToolCategory::Filesystem);
    assert_eq!(spec.permission_level, ToolPermissionLevel::Read);
    assert_eq!(spec.toolset, "filesystem");
    assert_eq!(spec.required_sandbox_capabilities, vec!["workspace_read"]);
    assert_eq!(spec.max_result_bytes, Some(64 * 1024));
    assert_eq!(spec.default_compaction_rule, "text_file_preview");
    assert!(!spec.requires_approval_hint);
    assert!(spec.concurrency_safe);
}

#[test]
fn executable_source_vocabulary_string_values_are_stable() {
    use zen_agent_domain::{
        ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
    };

    assert_eq!(ExecutableSourceKind::PluginLocal.as_str(), "plugin.local");
    assert_eq!(
        ExecutableSourceKind::SkillPackageLocal.as_str(),
        "skill_package.local"
    );

    assert_eq!(ExecutableSourceState::Configured.as_str(), "configured");
    assert_eq!(ExecutableSourceState::Disabled.as_str(), "disabled");
    assert_eq!(
        ExecutableSourceState::InvalidManifest.as_str(),
        "invalid_manifest"
    );
    assert_eq!(ExecutableSourceState::SetupNeeded.as_str(), "setup_needed");
    assert_eq!(
        ExecutableSourceState::TrustBlocked.as_str(),
        "trust_blocked"
    );
    assert_eq!(
        ExecutableSourceState::SandboxBlocked.as_str(),
        "sandbox_blocked"
    );
    assert_eq!(
        ExecutableSourceState::ApprovalRequired.as_str(),
        "approval_required"
    );
    assert_eq!(
        ExecutableSourceState::CatalogVisible.as_str(),
        "catalog_visible"
    );
    assert_eq!(ExecutableSourceState::Degraded.as_str(), "degraded");
    assert_eq!(ExecutableSourceState::Conflicted.as_str(), "conflicted");

    assert_eq!(
        ExecutableSourceReasonCode::ConfigDisabled.as_str(),
        "executable_source.config.disabled"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ManifestInvalidShape.as_str(),
        "executable_source.manifest.invalid_shape"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ManifestMissingToolMetadata.as_str(),
        "executable_source.manifest.missing_tool_metadata"
    );
    assert_eq!(
        ExecutableSourceReasonCode::TrustMissingPolicy.as_str(),
        "executable_source.trust.missing_policy"
    );
    assert_eq!(
        ExecutableSourceReasonCode::TrustBlocked.as_str(),
        "executable_source.trust.blocked"
    );
    assert_eq!(
        ExecutableSourceReasonCode::SandboxMissingCapability.as_str(),
        "executable_source.sandbox.missing_capability"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ApprovalRequired.as_str(),
        "executable_source.approval.required"
    );
    assert_eq!(
        ExecutableSourceReasonCode::CatalogConflict.as_str(),
        "executable_source.catalog.conflict"
    );
    assert_eq!(
        ExecutableSourceReasonCode::CatalogVisible.as_str(),
        "executable_source.catalog.visible"
    );
    assert_eq!(
        ExecutableSourceReasonCode::RuntimeDegraded.as_str(),
        "executable_source.runtime.degraded"
    );
    assert_eq!(
        ExecutableSourceReasonCode::OutputTruncated.as_str(),
        "executable_source.output.truncated"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ExecutionSucceeded.as_str(),
        "executable_source.execution.succeeded"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ExecutionFailed.as_str(),
        "executable_source.execution.failed"
    );
}
