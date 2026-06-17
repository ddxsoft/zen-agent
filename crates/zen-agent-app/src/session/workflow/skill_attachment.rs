use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use zen_agent_domain::{
    SkillContextBlock, SkillPackageDescriptor, SkillPackageScanVerdict, SkillPackageSourceKind,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillRegistryStorePort, ToolRegistryPort, ToolSpecQuery,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SkillAttachmentPolicy {
    pub disabled_skill_names: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SkillAttachmentPolicySource {
    disabled_skill_names: Arc<Mutex<Vec<String>>>,
}

impl SkillAttachmentPolicySource {
    pub(crate) fn snapshot(&self) -> SkillAttachmentPolicy {
        SkillAttachmentPolicy {
            disabled_skill_names: self
                .disabled_skill_names
                .lock()
                .expect("disabled skill names")
                .clone(),
        }
    }

    pub(crate) fn disable_for_test(&self, skill_name: impl Into<String>) {
        let mut disabled = self
            .disabled_skill_names
            .lock()
            .expect("disabled skill names");
        let skill_name = skill_name.into();
        if !disabled.iter().any(|existing| existing == &skill_name) {
            disabled.push(skill_name);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkillRuntimeEnvironment {
    pub platform: String,
    pub available_tools: Vec<String>,
    pub available_toolsets: Vec<String>,
    pub configured_environment_variables: Vec<String>,
    pub configured_config_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedSkillAttachment {
    pub skill_name: String,
    pub blocks: Vec<SkillContextBlock>,
    pub skill_version_id: Option<String>,
    pub source: String,
    pub version: Option<String>,
    pub provenance: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkippedSkillAttachment {
    pub skill_name: String,
    pub skill_version_id: Option<String>,
    pub source: String,
    pub reason_code: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SkillAttachmentResolution {
    pub attached: Vec<ResolvedSkillAttachment>,
    pub skipped: Vec<SkippedSkillAttachment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SkillAttachmentDecision {
    Attach(ResolvedSkillAttachment),
    Skip(SkippedSkillAttachment),
}

pub(crate) fn evaluate_skill_package_attachment(
    package: SkillPackageDescriptor,
    env: &SkillRuntimeEnvironment,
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

    SkillAttachmentDecision::Attach(ResolvedSkillAttachment {
        skill_name,
        blocks: package.context_blocks,
        skill_version_id: None,
        source,
        version: Some(package.metadata.version),
        provenance: package.source.relative_package_path,
    })
}

pub(crate) async fn build_skill_runtime_environment<R, K>(
    tool_registry: &R,
    extension_catalog: &K,
) -> Result<SkillRuntimeEnvironment>
where
    R: ToolRegistryPort + ?Sized,
    K: ExtensionCatalogPort + ?Sized,
{
    let tools = tool_registry.list_tools(ToolSpecQuery::all()).await?;
    build_skill_runtime_environment_from_tools(tools, extension_catalog).await
}

pub(crate) async fn build_skill_runtime_environment_from_tools<K>(
    visible_tools: Vec<zen_agent_domain::ToolSpec>,
    extension_catalog: &K,
) -> Result<SkillRuntimeEnvironment>
where
    K: ExtensionCatalogPort + ?Sized,
{
    let (available_tools, available_toolsets) =
        derive_available_tool_names_and_toolsets(&visible_tools);
    let packages = extension_catalog.list_skill_packages().await?;
    let configured_environment_variables = packages
        .iter()
        .flat_map(|package| {
            package
                .readiness
                .required_environment_variables
                .iter()
                .filter(|name| std::env::var_os(name).is_some())
                .cloned()
        })
        .collect();

    Ok(SkillRuntimeEnvironment {
        platform: std::env::consts::OS.to_owned(),
        available_tools,
        available_toolsets,
        configured_environment_variables,
        configured_config_keys: vec![],
    })
}

#[allow(dead_code)]
pub(crate) async fn resolve_skill_attachments<R, K, L>(
    skill_names: &[String],
    tool_registry: &R,
    extension_catalog: &K,
    skill_registry_store: &L,
    policy: SkillAttachmentPolicy,
) -> Result<SkillAttachmentResolution>
where
    R: ToolRegistryPort,
    K: ExtensionCatalogPort + ?Sized,
    L: SkillRegistryStorePort + ?Sized,
{
    let env = build_skill_runtime_environment(tool_registry, extension_catalog).await?;
    resolve_skill_attachments_with_environment(
        skill_names,
        extension_catalog,
        skill_registry_store,
        policy,
        env,
    )
    .await
}

pub(crate) async fn resolve_skill_attachments_with_environment<K, L>(
    skill_names: &[String],
    extension_catalog: &K,
    skill_registry_store: &L,
    policy: SkillAttachmentPolicy,
    env: SkillRuntimeEnvironment,
) -> Result<SkillAttachmentResolution>
where
    K: ExtensionCatalogPort + ?Sized,
    L: SkillRegistryStorePort + ?Sized,
{
    let mut resolution = SkillAttachmentResolution::default();
    for skill_name in skill_names {
        let Some(package) = extension_catalog.get_skill_package(skill_name).await? else {
            return Err(anyhow::anyhow!("skill not found: {skill_name}"));
        };
        match evaluate_skill_package_attachment(package, &env, &policy) {
            SkillAttachmentDecision::Attach(attachment) => {
                resolution.attached.push(attachment);
            }
            SkillAttachmentDecision::Skip(skipped) => {
                resolution.skipped.push(skipped);
            }
        }
    }

    let active_versions = skill_registry_store.list_active_skill_versions().await?;
    for version in active_versions {
        let Some(entry) = skill_registry_store
            .get_skill_registry_entry(&version.skill_registry_entry_id)
            .await?
        else {
            continue;
        };
        resolution.attached.push(ResolvedSkillAttachment {
            skill_name: entry.stable_name,
            blocks: version.context_blocks,
            skill_version_id: Some(version.skill_version_id.0.to_string()),
            source: "lifecycle".to_owned(),
            version: None,
            provenance: Some(version.skill_registry_entry_id.0.to_string()),
        });
    }

    Ok(resolution)
}

pub(crate) fn package_source_label(package: &SkillPackageDescriptor) -> String {
    match package.source.kind {
        SkillPackageSourceKind::Static => "static",
        SkillPackageSourceKind::Workspace | SkillPackageSourceKind::Profile => "filesystem",
    }
    .to_owned()
}

pub(crate) fn derive_available_tool_names_and_toolsets(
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

#[cfg(test)]
mod tests {
    use zen_agent_domain::{
        SkillContextBlock, SkillPackageConditionSummary, SkillPackageDescriptor,
        SkillPackageFormat, SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport,
        SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind, ToolInputSchema,
        ToolSpec,
    };

    use super::{
        derive_available_tool_names_and_toolsets, evaluate_skill_package_attachment,
        SkillAttachmentDecision, SkillAttachmentPolicy, SkillRuntimeEnvironment,
    };

    fn env() -> SkillRuntimeEnvironment {
        SkillRuntimeEnvironment {
            platform: "windows".to_owned(),
            available_tools: vec!["native.echo".to_owned()],
            available_toolsets: vec!["native".to_owned()],
            configured_environment_variables: vec![],
            configured_config_keys: vec![],
        }
    }

    fn package(name: &str) -> SkillPackageDescriptor {
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: name.to_owned(),
                description: "Test package.".to_owned(),
                version: "1.0.0".to_owned(),
                category: "test".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: SkillPackageSourceKind::Workspace,
                root_label: "workspace".to_owned(),
                relative_package_path: Some(format!("skills/{name}")),
            },
            format: SkillPackageFormat::DirectorySkillPackage,
            conditions: SkillPackageConditionSummary::default(),
            readiness: SkillPackageReadiness::default(),
            context_blocks: vec![SkillContextBlock::new(name, "Use the test skill.")],
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Allow,
                reasons: vec![],
            },
            is_attachable: true,
            may_be_runtime_owner: false,
        }
    }

    #[test]
    fn allowed_package_attaches() {
        let decision = evaluate_skill_package_attachment(
            package("skill.allowed"),
            &env(),
            &SkillAttachmentPolicy::default(),
        );

        match decision {
            SkillAttachmentDecision::Attach(attachment) => {
                assert_eq!(attachment.skill_name, "skill.allowed");
                assert_eq!(attachment.source, "filesystem");
                assert_eq!(attachment.blocks.len(), 1);
            }
            SkillAttachmentDecision::Skip(skip) => panic!("unexpected skip: {skip:?}"),
        }
    }

    #[test]
    fn blocked_package_skips() {
        let mut package = package("skill.blocked");
        package.is_attachable = false;
        package.scan.verdict = SkillPackageScanVerdict::Block;
        package.scan.reasons = vec!["prompt injection pattern".to_owned()];

        let decision =
            evaluate_skill_package_attachment(package, &env(), &SkillAttachmentPolicy::default());

        match decision {
            SkillAttachmentDecision::Skip(skip) => {
                assert_eq!(skip.reason_code, "blocked_scan");
                assert!(skip.reason.contains("prompt injection pattern"));
            }
            SkillAttachmentDecision::Attach(_) => panic!("blocked package attached"),
        }
    }

    #[test]
    fn missing_required_toolset_skips() {
        let mut package = package("skill.requires-browser");
        package.conditions.requires_toolsets = vec!["browser".to_owned()];

        let decision =
            evaluate_skill_package_attachment(package, &env(), &SkillAttachmentPolicy::default());

        match decision {
            SkillAttachmentDecision::Skip(skip) => {
                assert_eq!(skip.reason_code, "missing_required_toolset");
                assert!(skip.reason.contains("browser"));
            }
            SkillAttachmentDecision::Attach(_) => panic!("missing toolset package attached"),
        }
    }

    #[test]
    fn fallback_toolset_available_skips() {
        let mut package = package("skill.fallback");
        package.conditions.fallback_for_toolsets = vec!["native".to_owned()];

        let decision =
            evaluate_skill_package_attachment(package, &env(), &SkillAttachmentPolicy::default());

        match decision {
            SkillAttachmentDecision::Skip(skip) => {
                assert_eq!(skip.reason_code, "fallback_toolset_available");
            }
            SkillAttachmentDecision::Attach(_) => panic!("fallback package attached"),
        }
    }

    #[test]
    fn setup_needed_skips_without_secret_values() {
        let mut package = package("skill.needs-secret");
        package.readiness.required_environment_variables = vec!["ZEN_AGENT_TEST_SECRET".to_owned()];

        let decision =
            evaluate_skill_package_attachment(package, &env(), &SkillAttachmentPolicy::default());

        match decision {
            SkillAttachmentDecision::Skip(skip) => {
                assert_eq!(skip.reason_code, "setup_needed");
                assert!(skip.reason.contains("ZEN_AGENT_TEST_SECRET"));
                assert!(!skip.reason.contains("SECRET_VALUE"));
            }
            SkillAttachmentDecision::Attach(_) => panic!("setup-needed package attached"),
        }
    }

    #[test]
    fn disabled_package_skips_before_other_checks() {
        let mut package = package("skill.disabled");
        package.scan.verdict = SkillPackageScanVerdict::Block;
        package.is_attachable = false;
        let policy = SkillAttachmentPolicy {
            disabled_skill_names: vec!["skill.disabled".to_owned()],
        };

        let decision = evaluate_skill_package_attachment(package, &env(), &policy);

        match decision {
            SkillAttachmentDecision::Skip(skip) => assert_eq!(skip.reason_code, "disabled"),
            SkillAttachmentDecision::Attach(_) => panic!("disabled package attached"),
        }
    }

    #[test]
    fn derives_available_tools_and_toolsets_from_tool_metadata() {
        let tools = vec![
            ToolSpec::native(
                "native.fs.read",
                "Read",
                ToolInputSchema::object(vec![("path".to_owned(), "string".to_owned())]),
            )
            .with_toolset("filesystem"),
            ToolSpec::legacy_compat(
                "legacy.echo",
                "Echo",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            ),
        ];

        let (available_tools, available_toolsets) =
            derive_available_tool_names_and_toolsets(&tools);

        assert_eq!(available_tools, vec!["native.fs.read", "legacy.echo"]);
        assert_eq!(available_toolsets, vec!["filesystem", "legacy"]);
    }
}
