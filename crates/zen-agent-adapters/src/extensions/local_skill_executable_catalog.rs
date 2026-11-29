use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceState, LocalExecutableToolManifestSnapshot,
    ToolAvailability, ToolBackend, ToolCategory, ToolExecutionMode, ToolInputField,
    ToolInputSchema, ToolScope, ToolSource, ToolSpec,
};

pub fn try_local_skill_executable_tool_spec_from_manifest(
    manifest: &LocalExecutableToolManifestSnapshot,
) -> anyhow::Result<ToolSpec> {
    if manifest.source_kind != ExecutableSourceKind::SkillPackageLocal {
        anyhow::bail!(
            "expected SkillPackageLocal manifest, got {:?}",
            manifest.source_kind
        );
    }

    Ok(ToolSpec {
        name: manifest.normalized_tool_name.clone(),
        description: manifest.display_name.clone(),
        execution_mode: ToolExecutionMode::Native,
        backend: ToolBackend::LocalSkillExecutable,
        risk_class: Some(zen_agent_domain::ToolRiskClass::ExecuteProcess),
        input_schema: ToolInputSchema {
            required_fields: vec![ToolInputField {
                name: "input_json".to_owned(),
                value_type: "string".to_owned(),
            }],
            optional_fields: Vec::new(),
            raw_json_schema: None,
        },
        is_high_frequency: false,
        category: ToolCategory::Integration,
        scope: ToolScope::ModelVisible,
        permission_level: manifest.permission_level.clone(),
        toolset: manifest.toolset.clone(),
        required_sandbox_capabilities: manifest.required_sandbox_capabilities.clone(),
        requires_approval_hint: manifest.requires_approval_hint,
        max_result_bytes: manifest.max_result_bytes,
        default_compaction_rule: manifest.default_compaction_rule.clone(),
        concurrency_safe: manifest.concurrency_safe,
        source: ToolSource::SkillPackage,
        availability: availability_from_executable_source_state(manifest.state),
    })
}

pub fn local_skill_executable_tool_spec_from_manifest(
    manifest: &LocalExecutableToolManifestSnapshot,
) -> ToolSpec {
    try_local_skill_executable_tool_spec_from_manifest(manifest)
        .expect("local skill executable manifest must have SkillPackageLocal source kind")
}

fn availability_from_executable_source_state(state: ExecutableSourceState) -> ToolAvailability {
    match state {
        ExecutableSourceState::CatalogVisible => ToolAvailability::Available,
        ExecutableSourceState::Disabled => ToolAvailability::Disabled,
        ExecutableSourceState::SetupNeeded | ExecutableSourceState::ApprovalRequired => {
            ToolAvailability::SetupNeeded
        }
        ExecutableSourceState::Degraded => ToolAvailability::Degraded,
        ExecutableSourceState::Configured
        | ExecutableSourceState::InvalidManifest
        | ExecutableSourceState::TrustBlocked
        | ExecutableSourceState::SandboxBlocked
        | ExecutableSourceState::Conflicted => ToolAvailability::Unavailable,
    }
}
