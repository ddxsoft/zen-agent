use anyhow::Result;
use async_trait::async_trait;
use std::sync::Mutex;
use time::OffsetDateTime;
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState, GatewayDescriptor,
    LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, PluginDescriptor, RemoteCatalogEntryKind,
    RemoteRegistrySourceConfig, RemoteRegistryTransport, SkillContextBlock, SkillDescriptor,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFormat, SkillPackageMetadata,
    SkillPackageReadiness, SkillPackageRuntimeState, SkillPackageScanReport,
    SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind, SkillPackageStateRecord,
    ToolPermissionLevel, ToolSource, WorkspaceId,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageExportDescriptor, SkillPackageExportRequest,
    SkillPackageStateStorePort,
};

#[tokio::test]
async fn extension_catalog_lists_gateways_plugins_and_skills() -> Result<()> {
    let catalog = FakeExtensionCatalog;

    let gateways = catalog.list_gateways().await?;
    let plugins = catalog.list_plugins().await?;
    let skills = catalog.list_skills().await?;
    let packages = catalog.list_skill_packages().await?;

    assert_eq!(gateways[0].name, "gateway.loopback");
    assert_eq!(plugins[0].name, "plugin.control-plane-observer");
    assert_eq!(skills[0].name, "skill.safe-execution");
    assert_eq!(packages[0].metadata.name, "skill.safe-execution");
    assert_eq!(packages[0].format, SkillPackageFormat::StaticCompatibility);
    assert_eq!(packages[0].scan.verdict, SkillPackageScanVerdict::Allow);
    assert!(packages[0].is_attachable);
    Ok(())
}

#[tokio::test]
async fn extension_catalog_package_lookup_keeps_blocked_packages_explainable() -> Result<()> {
    let catalog = FakeExtensionCatalog;

    let blocked = catalog
        .get_skill_package("skill.blocked")
        .await?
        .expect("blocked package");
    let legacy = catalog.get_skill("skill.blocked").await?;

    assert_eq!(blocked.scan.verdict, SkillPackageScanVerdict::Block);
    assert!(!blocked.is_attachable);
    assert!(legacy.is_none());
    Ok(())
}

#[tokio::test]
async fn skill_package_state_store_tracks_disabled_names_by_workspace() -> Result<()> {
    let store = FakeSkillPackageStateStore::default();
    let workspace = WorkspaceId("workspace-a".to_owned());

    assert!(store
        .get_skill_package_state(&workspace, "skill-a")
        .await?
        .is_none());

    store
        .upsert_skill_package_state(SkillPackageStateRecord {
            workspace_id: workspace.clone(),
            skill_name: "skill-a".to_owned(),
            runtime_state: SkillPackageRuntimeState::Disabled,
            disabled_reason: Some("operator disabled".to_owned()),
            updated_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .upsert_skill_package_state(SkillPackageStateRecord {
            workspace_id: workspace.clone(),
            skill_name: "skill-b".to_owned(),
            runtime_state: SkillPackageRuntimeState::Enabled,
            disabled_reason: None,
            updated_at: OffsetDateTime::now_utc(),
        })
        .await?;

    let state = store
        .get_skill_package_state(&workspace, "skill-a")
        .await?
        .expect("state");
    assert_eq!(state.runtime_state, SkillPackageRuntimeState::Disabled);
    assert_eq!(state.disabled_reason.as_deref(), Some("operator disabled"));
    assert_eq!(
        store.list_disabled_skill_names(&workspace).await?,
        vec!["skill-a".to_owned()]
    );
    Ok(())
}

#[tokio::test]
async fn extension_catalog_lists_local_executable_source_snapshots() -> Result<()> {
    let catalog = FakeExtensionCatalog;

    let sources = catalog.list_local_executable_sources().await?;

    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].source_kind.as_str(), "plugin.local");
    assert_eq!(sources[0].source_id, "plugin.local.echo");
    assert_eq!(sources[0].tools[0].normalized_tool_name, "plugin_echo_run");
    assert_eq!(sources[1].source_kind.as_str(), "skill_package.local");
    assert_eq!(sources[1].source_id, "skill.safe-execution");
    Ok(())
}

#[tokio::test]
async fn extension_catalog_lists_remote_registry_sources_without_fetching_catalog() -> Result<()> {
    let catalog = FakeExtensionCatalog;

    let registries = catalog.list_remote_registry_sources().await?;

    assert_eq!(registries.len(), 1);
    assert_eq!(registries[0].registry_id, "registry.docs");
    assert_eq!(registries[0].transport, RemoteRegistryTransport::Http);
    assert_eq!(
        registries[0].trust_policy_ref.as_deref(),
        Some("trust.registry.docs")
    );
    assert_eq!(
        registries[0].credential_ref.as_deref(),
        Some("credential.registry.docs")
    );
    Ok(())
}

struct FakeExtensionCatalog;

#[derive(Debug, Default)]
struct FakeSkillPackageStateStore {
    records: Mutex<Vec<SkillPackageStateRecord>>,
}

#[async_trait]
impl SkillPackageStateStorePort for FakeSkillPackageStateStore {
    async fn get_skill_package_state(
        &self,
        workspace_id: &WorkspaceId,
        skill_name: &str,
    ) -> Result<Option<SkillPackageStateRecord>> {
        Ok(self
            .records
            .lock()
            .expect("records")
            .iter()
            .find(|record| record.workspace_id == *workspace_id && record.skill_name == skill_name)
            .cloned())
    }

    async fn upsert_skill_package_state(&self, record: SkillPackageStateRecord) -> Result<()> {
        let mut records = self.records.lock().expect("records");
        records.retain(|existing| {
            existing.workspace_id != record.workspace_id || existing.skill_name != record.skill_name
        });
        records.push(record);
        Ok(())
    }

    async fn list_skill_package_states(
        &self,
        workspace_id: &WorkspaceId,
    ) -> Result<Vec<SkillPackageStateRecord>> {
        let mut records = self
            .records
            .lock()
            .expect("records")
            .iter()
            .filter(|record| record.workspace_id == *workspace_id)
            .cloned()
            .collect::<Vec<_>>();
        records.sort_by(|left, right| left.skill_name.cmp(&right.skill_name));
        Ok(records)
    }

    async fn list_disabled_skill_names(&self, workspace_id: &WorkspaceId) -> Result<Vec<String>> {
        let mut names = self
            .records
            .lock()
            .expect("records")
            .iter()
            .filter(|record| {
                record.workspace_id == *workspace_id
                    && record.runtime_state == SkillPackageRuntimeState::Disabled
            })
            .map(|record| record.skill_name.clone())
            .collect::<Vec<_>>();
        names.sort();
        Ok(names)
    }
}

#[async_trait]
impl ExtensionCatalogPort for FakeExtensionCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        Ok(vec![GatewayDescriptor::session_prompt_ingress(
            "gateway.loopback",
            "Loopback gateway ingress through control-plane RPC.",
        )])
    }

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>> {
        Ok(self
            .list_gateways()
            .await?
            .into_iter()
            .find(|gateway| gateway.name == gateway_name))
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        Ok(vec![PluginDescriptor::control_plane_consumer(
            "plugin.control-plane-observer",
            vec!["GetSession".to_owned(), "WatchSessionEvents".to_owned()],
        )])
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(self
            .list_skill_packages()
            .await?
            .into_iter()
            .filter(|package| package.is_attachable)
            .map(|package| {
                SkillDescriptor::static_context(
                    package.metadata.name,
                    package.metadata.description,
                    package.context_blocks,
                )
            })
            .collect())
    }

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>> {
        Ok(self
            .list_skills()
            .await?
            .into_iter()
            .find(|skill| skill.name == skill_name))
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        Ok(vec![
            SkillPackageDescriptor {
                metadata: SkillPackageMetadata {
                    name: "skill.safe-execution".to_owned(),
                    description: "Keep tool usage aligned with personal runtime policy.".to_owned(),
                    version: "static".to_owned(),
                    category: "compatibility".to_owned(),
                    tags: vec![],
                },
                source: SkillPackageSource {
                    kind: SkillPackageSourceKind::Static,
                    root_label: "static".to_owned(),
                    relative_package_path: None,
                },
                format: SkillPackageFormat::StaticCompatibility,
                conditions: SkillPackageConditionSummary::default(),
                readiness: SkillPackageReadiness::default(),
                context_blocks: vec![SkillContextBlock::new(
                    "policy",
                    "Respect approval and budget boundaries.",
                )],
                linked_files: vec![],
                scan: SkillPackageScanReport {
                    verdict: SkillPackageScanVerdict::Allow,
                    reasons: vec![],
                },
                is_attachable: true,
                may_be_runtime_owner: false,
            },
            SkillPackageDescriptor {
                metadata: SkillPackageMetadata {
                    name: "skill.blocked".to_owned(),
                    description: "Blocked package remains explainable.".to_owned(),
                    version: "0.0.0".to_owned(),
                    category: "invalid".to_owned(),
                    tags: vec![],
                },
                source: SkillPackageSource {
                    kind: SkillPackageSourceKind::Profile,
                    root_label: "profile".to_owned(),
                    relative_package_path: Some("skills/blocked".to_owned()),
                },
                format: SkillPackageFormat::DirectorySkillPackage,
                conditions: SkillPackageConditionSummary::default(),
                readiness: SkillPackageReadiness::default(),
                context_blocks: vec![],
                linked_files: vec![],
                scan: SkillPackageScanReport {
                    verdict: SkillPackageScanVerdict::Block,
                    reasons: vec!["missing required field: name".to_owned()],
                },
                is_attachable: false,
                may_be_runtime_owner: false,
            },
        ])
    }

    async fn get_skill_package(&self, skill_name: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(self
            .list_skill_packages()
            .await?
            .into_iter()
            .find(|package| package.metadata.name == skill_name))
    }

    async fn view_skill_package_file(
        &self,
        _skill_name: &str,
        _relative_path: &str,
        _max_bytes: u64,
    ) -> Result<Option<zen_agent_domain::SkillPackageFileViewDescriptor>> {
        Ok(None)
    }

    async fn export_skill_package(
        &self,
        request: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        Ok(SkillPackageExportDescriptor {
            skill_md_relative_path: format!("{}/SKILL.md", request.package_dir),
            package_dir: request.package_dir,
            overwritten: request.overwrite,
        })
    }

    async fn list_local_executable_sources(&self) -> Result<Vec<LocalExecutableSourceSnapshot>> {
        Ok(vec![
            LocalExecutableSourceSnapshot {
                source_kind: ExecutableSourceKind::PluginLocal,
                source_id: "plugin.local.echo".to_owned(),
                source_version: "0.1.0".to_owned(),
                display_name: "Echo Plugin".to_owned(),
                enabled: true,
                state: ExecutableSourceState::CatalogVisible,
                reason_code: ExecutableSourceReasonCode::CatalogVisible,
                trust_policy_ref: Some("trust.plugin.local.echo".to_owned()),
                required_sandbox_capabilities: vec!["local_process".to_owned()],
                requires_approval_count: 1,
                tool_count: 1,
                tools: vec![LocalExecutableToolManifestSnapshot {
                    source_kind: ExecutableSourceKind::PluginLocal,
                    source_id: "plugin.local.echo".to_owned(),
                    source_version: "0.1.0".to_owned(),
                    tool_stable_id: "plugin.local.echo/run".to_owned(),
                    display_name: "Echo".to_owned(),
                    normalized_tool_name: "plugin_echo_run".to_owned(),
                    source: ToolSource::Plugin,
                    entrypoint: LocalExecutableEntrypointRef {
                        command: "echo-tool".to_owned(),
                        args: vec!["--json".to_owned()],
                        working_dir_ref: Some("plugin_root".to_owned()),
                    },
                    input_schema_version: "json_schema.v1".to_owned(),
                    output_contract_version: "tool_output.v1".to_owned(),
                    permission_level: ToolPermissionLevel::Execute,
                    toolset: "plugin.local".to_owned(),
                    required_sandbox_capabilities: vec!["local_process".to_owned()],
                    requires_approval_hint: true,
                    max_result_bytes: Some(8192),
                    timeout_ms: 3_000,
                    default_compaction_rule: "executable_text_summary".to_owned(),
                    concurrency_safe: false,
                    required_env_names: vec!["ECHO_TOKEN".to_owned()],
                    required_config_keys: vec!["echo.endpoint".to_owned()],
                    trust_policy_ref: Some("trust.plugin.local.echo".to_owned()),
                    state: ExecutableSourceState::CatalogVisible,
                    reason_code: ExecutableSourceReasonCode::CatalogVisible,
                    redaction_marker: "[REDACTED:plugin.local.echo]".to_owned(),
                }],
                next_action: None,
            },
            LocalExecutableSourceSnapshot {
                source_kind: ExecutableSourceKind::SkillPackageLocal,
                source_id: "skill.safe-execution".to_owned(),
                source_version: "1.0.0".to_owned(),
                display_name: "Safe Execution Skill".to_owned(),
                enabled: false,
                state: ExecutableSourceState::Disabled,
                reason_code: ExecutableSourceReasonCode::ConfigDisabled,
                trust_policy_ref: None,
                required_sandbox_capabilities: vec![],
                requires_approval_count: 0,
                tool_count: 0,
                tools: vec![],
                next_action: Some(
                    "Enable executable tools explicitly before catalog visibility.".to_owned(),
                ),
            },
        ])
    }

    async fn list_remote_registry_sources(&self) -> Result<Vec<RemoteRegistrySourceConfig>> {
        Ok(vec![RemoteRegistrySourceConfig::new(
            "registry.docs",
            "Docs Registry",
            true,
            RemoteRegistryTransport::Http,
            "https://registry.example.test/index.json",
            Some("trust.registry.docs".to_owned()),
            Some("credential.registry.docs".to_owned()),
            vec!["docs-team".to_owned()],
            vec![
                RemoteCatalogEntryKind::SkillPackage,
                RemoteCatalogEntryKind::McpServer,
            ],
            vec!["MIT".to_owned(), "Apache-2.0".to_owned()],
            "sha256",
            512 * 1024,
            10,
            3600,
            true,
            false,
        )?])
    }
}
