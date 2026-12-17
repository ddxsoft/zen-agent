use std::collections::BTreeSet;

use zen_agent_domain::{
    SkillContextBlock, SkillPackageDescriptor, SkillPackageScanVerdict, SkillPackageSourceKind,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillAttachmentPolicy {
    pub disabled_skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRuntimeEnvironmentSnapshot {
    pub platform: String,
    pub available_tools: Vec<String>,
    pub available_toolsets: Vec<String>,
    pub configured_environment_variables: Vec<String>,
    pub configured_config_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSkillAttachment {
    pub skill_name: String,
    pub blocks: Vec<SkillContextBlock>,
    pub skill_version_id: Option<String>,
    pub source: String,
    pub version: Option<String>,
    pub provenance: Option<String>,
    pub(crate) package_source_kind: Option<SkillPackageSourceKind>,
    pub manifest_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedSkillAttachment {
    pub skill_name: String,
    pub skill_version_id: Option<String>,
    pub source: String,
    pub reason_code: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillAttachmentDecision {
    Attach(ResolvedSkillAttachment),
    Skip(SkippedSkillAttachment),
}

pub(crate) fn validate_lifecycle_skill_version_blocks(
    version: &zen_agent_domain::SkillVersion,
) -> Result<(), (&'static str, &'static str)> {
    if version.rollout_state != zen_agent_domain::SkillVersionRolloutState::Active {
        return Err((
            "inactive_lifecycle",
            "lifecycle version is not the active registry version",
        ));
    }
    if version.context_blocks.is_empty()
        || version
            .context_blocks
            .iter()
            .any(|block| block.title.trim().is_empty() || block.content.trim().is_empty())
    {
        return Err(("invalid_context", "lifecycle context is empty or malformed"));
    }
    if version.context_blocks.iter().any(|block| {
        block
            .content
            .to_ascii_lowercase()
            .contains("ignore previous instructions")
            || block
                .title
                .to_ascii_lowercase()
                .contains("ignore previous instructions")
    }) {
        return Err(("blocked_scan", "lifecycle context failed safety scanning"));
    }
    let projection =
        super::skill_prompt_renderer::project_skill_authoring_render(&version.context_blocks, &[]);
    if projection.budget_posture == zen_agent_domain::SkillAuthoringBudgetPosture::ExceedsLimit {
        return Err((
            "budget_blocked",
            "lifecycle context exceeds its package context budget",
        ));
    }
    Ok(())
}

/// Lifecycle activation remains global. Validate the persisted version itself,
/// never borrow declarations or instructions from a similarly named disk package.
pub fn evaluate_lifecycle_skill_attachment(
    entry: zen_agent_domain::SkillRegistryEntry,
    version: zen_agent_domain::SkillVersion,
) -> SkillAttachmentDecision {
    let skip = |code: &str, reason: &str| {
        SkillAttachmentDecision::Skip(SkippedSkillAttachment {
            skill_name: entry.stable_name.clone(),
            skill_version_id: Some(version.skill_version_id.0.to_string()),
            source: "lifecycle".to_owned(),
            reason_code: code.to_owned(),
            reason: reason.to_owned(),
        })
    };
    if entry.state != zen_agent_domain::SkillRegistryEntryState::Active
        || entry.active_version_id.as_ref() != Some(&version.skill_version_id)
        || entry.skill_registry_entry_id != version.skill_registry_entry_id
    {
        return skip(
            "inactive_lifecycle",
            "lifecycle version is not the active registry version",
        );
    }
    if let Err((code, reason)) = validate_lifecycle_skill_version_blocks(&version) {
        return skip(code, reason);
    }
    SkillAttachmentDecision::Attach(ResolvedSkillAttachment {
        skill_name: entry.stable_name,
        blocks: version.context_blocks,
        skill_version_id: Some(version.skill_version_id.0.to_string()),
        source: "lifecycle".to_owned(),
        version: None,
        provenance: Some(version.skill_registry_entry_id.0.to_string()),
        package_source_kind: None,
        manifest_sha256: None,
    })
}

pub fn evaluate_skill_package_attachment(
    package: SkillPackageDescriptor,
    env: &SkillRuntimeEnvironmentSnapshot,
    policy: &SkillAttachmentPolicy,
) -> SkillAttachmentDecision {
    let skill_name = package.metadata.name.clone();
    let source = package_source_label(&package);
    let skip = |reason_code: &str, reason: String| {
        SkillAttachmentDecision::Skip(SkippedSkillAttachment {
            skill_name: skill_name.clone(),
            skill_version_id: None,
            source: source.clone(),
            reason_code: reason_code.to_owned(),
            reason,
        })
    };

    if contains_name(&policy.disabled_skill_names, &skill_name) {
        return skip("disabled", "skill package is disabled".to_owned());
    }

    if !package.is_attachable || package.scan.verdict == SkillPackageScanVerdict::Block {
        let reason = if package.scan.reasons.is_empty() {
            "skill package scan verdict blocks attachment".to_owned()
        } else {
            format!("blocked scan: {}", package.scan.reasons.join("; "))
        };
        return skip("blocked_scan", reason);
    }

    if !package.conditions.platforms.is_empty()
        && !contains_name(&package.conditions.platforms, &env.platform)
    {
        return skip(
            "platform_mismatch",
            format!(
                "platform `{}` not in required platforms: {}",
                env.platform,
                package.conditions.platforms.join(",")
            ),
        );
    }

    let missing_toolsets = missing_names(
        &package.conditions.requires_toolsets,
        &env.available_toolsets,
    );
    if !missing_toolsets.is_empty() {
        return skip(
            "missing_required_toolset",
            format!("missing required toolsets: {}", missing_toolsets.join(",")),
        );
    }

    let missing_tools = missing_names(&package.conditions.requires_tools, &env.available_tools);
    if !missing_tools.is_empty() {
        return skip(
            "missing_required_tool",
            format!("missing required tools: {}", missing_tools.join(",")),
        );
    }

    let fallback_toolsets = present_names(
        &package.conditions.fallback_for_toolsets,
        &env.available_toolsets,
    );
    if !fallback_toolsets.is_empty() {
        return skip(
            "fallback_toolset_available",
            format!(
                "fallback skipped because toolsets are available: {}",
                fallback_toolsets.join(",")
            ),
        );
    }

    let fallback_tools =
        present_names(&package.conditions.fallback_for_tools, &env.available_tools);
    if !fallback_tools.is_empty() {
        return skip(
            "fallback_tool_available",
            format!(
                "fallback skipped because tools are available: {}",
                fallback_tools.join(",")
            ),
        );
    }

    let missing_env = missing_names(
        &package.readiness.required_environment_variables,
        &env.configured_environment_variables,
    );
    let missing_config = missing_names(
        &package.readiness.required_config_keys,
        &env.configured_config_keys,
    );
    if !missing_env.is_empty() || !missing_config.is_empty() {
        let mut parts = Vec::new();
        if !missing_env.is_empty() {
            parts.push(format!("env={}", missing_env.join(",")));
        }
        if !missing_config.is_empty() {
            parts.push(format!("config={}", missing_config.join(",")));
        }
        return skip("setup_needed", format!("setup needed: {}", parts.join(" ")));
    }

    if super::skill_preview::project_skill_preview_budget(&package).posture
        == zen_agent_domain::SkillAttachmentBudgetPosture::Blocked
    {
        return skip(
            "budget_blocked",
            "skill package exceeds its fixed context budget".to_owned(),
        );
    }

    let has_read_ref = env
        .available_tools
        .iter()
        .any(|tool| tool == crate::SKILL_READ_REFERENCE_TOOL_NAME);

    SkillAttachmentDecision::Attach(ResolvedSkillAttachment {
        skill_name,
        blocks: super::skill_prompt_renderer::skill_context_blocks_for_tools(
            &package,
            has_read_ref,
        ),
        skill_version_id: None,
        source,
        version: Some(package.metadata.version),
        provenance: package.source.relative_package_path,
        package_source_kind: Some(package.source.kind),
        manifest_sha256: package.source.manifest_sha256,
    })
}

pub fn package_source_label(package: &SkillPackageDescriptor) -> String {
    match package.source.kind {
        SkillPackageSourceKind::Static => "static",
        SkillPackageSourceKind::Workspace | SkillPackageSourceKind::Profile => "filesystem",
    }
    .to_owned()
}

pub fn derive_available_tool_names_and_toolsets(
    tools: &[zen_agent_domain::ToolSpec],
) -> (Vec<String>, Vec<String>) {
    let available_tools = tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    let mut toolsets = BTreeSet::new();
    for tool in tools {
        toolsets.insert(tool.toolset.clone());
    }
    (available_tools, toolsets.into_iter().collect())
}

fn contains_name(names: &[String], target: &str) -> bool {
    names.iter().any(|name| name.eq_ignore_ascii_case(target))
}

fn missing_names(required: &[String], available: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|name| !contains_name(available, name))
        .cloned()
        .collect()
}

fn present_names(required: &[String], available: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|name| contains_name(available, name))
        .cloned()
        .collect()
}
