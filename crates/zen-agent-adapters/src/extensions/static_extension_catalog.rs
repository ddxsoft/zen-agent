use anyhow::Result;
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState, GatewayDescriptor,
    LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, ManagedRuntimeKind, ManagedRuntimeReasonCode,
    PluginDescriptor, RemoteCatalogEntryKind, RemoteRegistrySourceConfig, RemoteRegistryTransport,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, SkillContextBlock, SkillDescriptor, SkillPackageConditionSummary,
    SkillPackageDescriptor, SkillPackageFileViewDescriptor, SkillPackageFormat,
    SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport, SkillPackageScanVerdict,
    SkillPackageSource, SkillPackageSourceKind, ToolPermissionLevel, ToolSource,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageCatalogSourceRevision, SkillPackageExportDescriptor,
    SkillPackageExportRequest,
};

#[derive(Debug, Clone)]
pub struct StaticExtensionCatalog {
    gateways: Vec<GatewayDescriptor>,
    plugins: Vec<PluginDescriptor>,
    skills: Vec<SkillDescriptor>,
    local_executable_sources: Vec<LocalExecutableSourceSnapshot>,
    remote_registry_sources: Vec<RemoteRegistrySourceConfig>,
}

impl StaticExtensionCatalog {
    pub fn with_local_executable_sources(
        mut self,
        local_executable_sources: Vec<LocalExecutableSourceSnapshot>,
    ) -> Self {
        self.local_executable_sources = local_executable_sources;
        self
    }

    pub fn for_p5_m1() -> Self {
        Self {
            gateways: vec![GatewayDescriptor::session_prompt_ingress(
                "gateway.loopback",
                "Loopback external ingress through control-plane RPC.",
            )],
            plugins: vec![PluginDescriptor::control_plane_consumer(
                "plugin.control-plane-observer",
                vec![
                    "GetSession".to_owned(),
                    "GetSessionTranscript".to_owned(),
                    "WatchSessionEvents".to_owned(),
                    "ListTasks".to_owned(),
                    "GetTask".to_owned(),
                ],
            )],
            skills: vec![
                SkillDescriptor::static_context(
                    "skill.safe-execution",
                    "Keep work aligned with policy, approval, and sandbox boundaries.",
                    vec![SkillContextBlock::new(
                        "skill.safe-execution",
                        "Prefer approved, budget-safe actions and surface blockers explicitly.",
                    )],
                ),
                SkillDescriptor::static_context(
                    "skill.workspace-research",
                    "Bias the assistant toward careful workspace-grounded reasoning.",
                    vec![SkillContextBlock::new(
                        "skill.workspace-research",
                        "Use existing workspace state and transcript evidence before guessing.",
                    )],
                ),
            ],
            local_executable_sources: Vec::new(),
            remote_registry_sources: Vec::new(),
        }
    }

    pub fn for_v0_7_2_m2_remote_registry_fixture(index_url: impl Into<String>) -> Result<Self> {
        Ok(Self {
            remote_registry_sources: vec![RemoteRegistrySourceConfig::new(
                "registry.docs",
                "Docs Registry",
                true,
                RemoteRegistryTransport::File,
                index_url,
                Some("trust.registry.docs".to_owned()),
                Some("credential.registry.docs".to_owned()),
                vec!["docs-team".to_owned()],
                vec![RemoteCatalogEntryKind::SkillPackage],
                vec!["MIT".to_owned()],
                "sha256",
                512 * 1024,
                10,
                3600,
                true,
                true,
            )?],
            ..Self::for_p5_m1()
        })
    }

    pub fn for_v0_6_6_m2_local_plugin_executable() -> Self {
        let manifest = LocalExecutableToolManifestSnapshot {
            source_kind: ExecutableSourceKind::PluginLocal,
            source_id: "plugin.local.echo".to_owned(),
            source_version: "0.1.0".to_owned(),
            tool_stable_id: "plugin.local.echo/run".to_owned(),
            display_name: "Echo Plugin Run".to_owned(),
            normalized_tool_name: "plugin.echo.run".to_owned(),
            source: ToolSource::Plugin,
            entrypoint: LocalExecutableEntrypointRef {
                command: "echo-plugin".to_owned(),
                args: vec!["run".to_owned(), "--json".to_owned()],
                working_dir_ref: Some("plugin_root".to_owned()),
                runtime_kind: None,
                script_entrypoint: None,
                resolved_runtime_executable_path: None,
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
            runtime_resolution: None,
        };

        Self {
            local_executable_sources: vec![LocalExecutableSourceSnapshot {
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
                tools: vec![manifest],
                next_action: None,
            }],
            ..Self::for_p5_m1()
        }
    }

    pub fn for_v0_6_6_m2_conflicted_local_plugin_executable() -> Self {
        let mut catalog = Self::for_v0_6_6_m2_local_plugin_executable();
        let source = catalog
            .local_executable_sources
            .first_mut()
            .expect("local plugin executable fixture");
        let tool = source.tools.first_mut().expect("plugin executable tool");
        tool.normalized_tool_name = "native.echo".to_owned();
        tool.tool_stable_id = "plugin.local.echo/native-echo-shadow".to_owned();
        catalog
    }

    pub fn for_v0_7_9_m1_runtime_declared_plugin_executable() -> Self {
        Self::runtime_declared_plugin_executable(None)
    }

    pub fn for_v0_7_9_m1_runtime_ready_plugin_executable() -> Self {
        Self::runtime_declared_plugin_executable(Some(RuntimeResolutionEvidence {
            runtime_kind: ManagedRuntimeKind::Node,
            required_version: "22.x".to_owned(),
            resolved_version: Some("v22.11.0".to_owned()),
            source: RuntimeResolutionSource::ManagedCache,
            state: RuntimeResolutionState::Ready,
            path_label: Some("managed-cache:node-v22.11.0".to_owned()),
            cache_key: Some("node-v22.11.0".to_owned()),
            checksum_state: Some("verified".to_owned()),
            download_source_label: None,
            reason_code: ManagedRuntimeReasonCode::RuntimeReady,
            operator_hint: None,
            side_effects: RuntimeSideEffectMode::None,
        }))
    }

    pub fn for_v0_7_9_m1_runtime_setup_needed_plugin_executable() -> Self {
        Self::runtime_declared_plugin_executable(Some(RuntimeResolutionEvidence {
            runtime_kind: ManagedRuntimeKind::Node,
            required_version: "22.x".to_owned(),
            resolved_version: None,
            source: RuntimeResolutionSource::Unresolved,
            state: RuntimeResolutionState::SetupNeeded,
            path_label: None,
            cache_key: None,
            checksum_state: None,
            download_source_label: None,
            reason_code: ManagedRuntimeReasonCode::SetupNeeded,
            operator_hint: Some("Run explicit managed runtime bootstrap.".to_owned()),
            side_effects: RuntimeSideEffectMode::None,
        }))
    }

    fn runtime_declared_plugin_executable(
        runtime_resolution: Option<RuntimeResolutionEvidence>,
    ) -> Self {
        let runtime_ready = runtime_resolution
            .as_ref()
            .is_none_or(|evidence| evidence.state == RuntimeResolutionState::Ready);
        let source_state = if runtime_ready {
            ExecutableSourceState::CatalogVisible
        } else {
            ExecutableSourceState::SetupNeeded
        };
        let reason_code = if runtime_ready {
            ExecutableSourceReasonCode::CatalogVisible
        } else {
            ExecutableSourceReasonCode::RuntimeSetupNeeded
        };
        let manifest = LocalExecutableToolManifestSnapshot {
            source_kind: ExecutableSourceKind::PluginLocal,
            source_id: "plugin.runtime.echo".to_owned(),
            source_version: "0.1.0".to_owned(),
            tool_stable_id: "plugin.runtime.echo/run".to_owned(),
            display_name: "Runtime Plugin Echo Run".to_owned(),
            normalized_tool_name: "plugin.runtime.echo.run".to_owned(),
            source: ToolSource::Plugin,
            entrypoint: LocalExecutableEntrypointRef {
                command: String::new(),
                args: vec!["--json".to_owned()],
                working_dir_ref: Some("plugin_root".to_owned()),
                runtime_kind: Some(ManagedRuntimeKind::Node),
                script_entrypoint: Some("bin/echo.js".to_owned()),
                resolved_runtime_executable_path: runtime_resolution
                    .as_ref()
                    .filter(|evidence| evidence.state == RuntimeResolutionState::Ready)
                    .map(|_| "runtime-node".to_owned()),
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
            trust_policy_ref: Some("trust.plugin.runtime.echo".to_owned()),
            state: source_state,
            reason_code,
            redaction_marker: "[REDACTED:plugin.runtime.echo]".to_owned(),
            runtime_resolution,
        };

        Self {
            local_executable_sources: vec![LocalExecutableSourceSnapshot {
                source_kind: ExecutableSourceKind::PluginLocal,
                source_id: "plugin.runtime.echo".to_owned(),
                source_version: "0.1.0".to_owned(),
                display_name: "Runtime Echo Plugin".to_owned(),
                enabled: true,
                state: source_state,
                reason_code,
                trust_policy_ref: Some("trust.plugin.runtime.echo".to_owned()),
                required_sandbox_capabilities: vec!["local_process".to_owned()],
                requires_approval_count: 1,
                tool_count: 1,
                tools: vec![manifest],
                next_action: None,
            }],
            ..Self::for_p5_m1()
        }
    }

    fn skill_package_from_static_skill(skill: SkillDescriptor) -> SkillPackageDescriptor {
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: skill.name,
                description: skill.description,
                version: "static".to_owned(),
                category: "compatibility".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: SkillPackageSourceKind::Static,
                root_label: "static".to_owned(),
                relative_package_path: None,
                manifest_sha256: None,
            },
            format: SkillPackageFormat::StaticCompatibility,
            conditions: SkillPackageConditionSummary::default(),
            readiness: SkillPackageReadiness::default(),
            context_blocks: skill.context_blocks,
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Allow,
                reasons: vec![],
            },
            is_attachable: true,
            may_be_runtime_owner: false,
        }
    }

    pub(crate) fn skill_packages(&self) -> Vec<SkillPackageDescriptor> {
        self.skills
            .clone()
            .into_iter()
            .map(Self::skill_package_from_static_skill)
            .collect()
    }
}

impl Default for StaticExtensionCatalog {
    fn default() -> Self {
        Self::for_p5_m1()
    }
}

#[async_trait]
impl ExtensionCatalogPort for StaticExtensionCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        Ok(self.gateways.clone())
    }

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>> {
        Ok(self
            .gateways
            .iter()
            .find(|gateway| gateway.name == gateway_name)
            .cloned())
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        Ok(self.plugins.clone())
    }

    async fn list_local_executable_sources(&self) -> Result<Vec<LocalExecutableSourceSnapshot>> {
        Ok(self.local_executable_sources.clone())
    }

    async fn list_remote_registry_sources(&self) -> Result<Vec<RemoteRegistrySourceConfig>> {
        Ok(self.remote_registry_sources.clone())
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(self.skills.clone())
    }

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>> {
        Ok(self
            .skills
            .iter()
            .find(|skill| skill.name == skill_name)
            .cloned())
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        Ok(self.skill_packages())
    }

    async fn skill_package_catalog_source_revisions(
        &self,
    ) -> Result<Vec<SkillPackageCatalogSourceRevision>> {
        let mut hasher = Sha256::new();
        for package in self.skill_packages() {
            hasher.update(package.metadata.name.as_bytes());
            hasher.update(package.metadata.version.as_bytes());
            hasher.update(format!("{:?}", package.scan.verdict).as_bytes());
        }
        Ok(vec![SkillPackageCatalogSourceRevision {
            source_kind: SkillPackageSourceKind::Static,
            root_label: "static".to_owned(),
            source_fingerprint: format!("sha256:{:x}", hasher.finalize()),
        }])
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
    ) -> Result<Option<SkillPackageFileViewDescriptor>> {
        Ok(None)
    }

    async fn export_skill_package(
        &self,
        _request: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        Err(anyhow::anyhow!(
            "static extension catalog does not support skill package export"
        ))
    }
}
