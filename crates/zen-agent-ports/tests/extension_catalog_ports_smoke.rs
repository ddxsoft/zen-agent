use anyhow::Result;
use async_trait::async_trait;
use std::sync::Mutex;
use time::OffsetDateTime;
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState, GatewayDescriptor,
    InstallReviewDecision, LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, PluginDescriptor, RemoteCatalogEntryKind,
    RemoteCatalogEntryManifestSnapshot, RemoteCatalogEntryState, RemoteRegistryInstallReviewRecord,
    RemoteRegistryRefreshEvidence, RemoteRegistrySourceConfig, RemoteRegistryStagedInstallProposal,
    RemoteRegistryTransport, SkillContextBlock, SkillDescriptor, SkillPackageConditionSummary,
    SkillPackageDescriptor, SkillPackageFormat, SkillPackageMetadata, SkillPackageReadiness,
    SkillPackageRuntimeState, SkillPackageScanReport, SkillPackageScanVerdict, SkillPackageSource,
    SkillPackageSourceKind, SkillPackageStateRecord, ToolPermissionLevel, ToolSource, WorkspaceId,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageCatalogSourceRevision, SkillPackageExportDescriptor,
    SkillPackageExportRequest, SkillPackageStateStorePort,
};
#[derive(Debug)]
struct RevisionOnlyCatalog;

#[async_trait]
impl ExtensionCatalogPort for RevisionOnlyCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        Ok(Vec::new())
    }
    async fn get_gateway(&self, _: &str) -> Result<Option<GatewayDescriptor>> {
        Ok(None)
    }
    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        Ok(Vec::new())
    }
    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(Vec::new())
    }
    async fn get_skill(&self, _: &str) -> Result<Option<SkillDescriptor>> {
        Ok(None)
    }
    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        Ok(Vec::new())
    }
    async fn get_skill_package(&self, _: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(None)
    }
    async fn view_skill_package_file(
        &self,
        _: &str,
        _: &str,
        _: u64,
    ) -> Result<Option<zen_agent_domain::SkillPackageFileViewDescriptor>> {
        Ok(None)
    }
    async fn export_skill_package(
        &self,
        _: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        anyhow::bail!("not supported")
    }
}

#[tokio::test]
async fn extension_catalog_port_exposes_source_revisions_with_default() -> Result<()> {
    let revisions = RevisionOnlyCatalog
        .skill_package_catalog_source_revisions()
        .await?;
    assert!(revisions.is_empty());
    let manual = SkillPackageCatalogSourceRevision {
        source_kind: SkillPackageSourceKind::Workspace,
        root_label: "workspace".to_owned(),
        source_fingerprint: "rev-1".to_owned(),
    };
    assert_eq!(manual.root_label, "workspace");
    Ok(())
}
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

#[tokio::test]
async fn remote_registry_catalog_port_refreshes_read_only_evidence() -> Result<()> {
    use zen_agent_ports::{
        RemoteRegistryCatalogPort, RemoteRegistryRefreshRequest, RemoteRegistryRefreshStatus,
    };

    let catalog = FakeRemoteRegistryCatalog;
    let source = fake_remote_registry_config()?;

    let outcome = catalog
        .refresh_registry_catalog(RemoteRegistryRefreshRequest { source })
        .await?;

    assert_eq!(outcome.status, RemoteRegistryRefreshStatus::Succeeded);
    assert_eq!(outcome.evidence.registry_id, "registry.docs");
    assert_eq!(outcome.evidence.entry_count, 1);
    assert_eq!(outcome.evidence.entries[0].entry_id, "skill.docs-search");
    assert!(!format!("{outcome:?}").contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn remote_registry_evidence_store_lists_latest_evidence() -> Result<()> {
    use zen_agent_ports::{RemoteRegistryEvidenceQuery, RemoteRegistryEvidenceStorePort};

    let store = FakeRemoteRegistryEvidenceStore::default();
    let evidence = fake_remote_registry_refresh_evidence();

    store
        .record_remote_registry_refresh_evidence(evidence.clone())
        .await?;
    let latest = store
        .latest_remote_registry_refresh_evidence("registry.docs")
        .await?
        .expect("latest evidence");
    let listed = store
        .list_remote_registry_refresh_evidence(RemoteRegistryEvidenceQuery {
            registry_id: Some("registry.docs".to_owned()),
            limit: 10,
        })
        .await?;

    assert_eq!(latest.evidence_id, evidence.evidence_id);
    assert_eq!(listed.len(), 1);
    Ok(())
}

#[tokio::test]
async fn remote_registry_review_store_tracks_decisions_and_staged_proposals() -> Result<()> {
    use zen_agent_ports::{
        RemoteRegistryReviewQuery, RemoteRegistryReviewStorePort, RemoteRegistryStagedProposalQuery,
    };

    let store = FakeRemoteRegistryReviewStore::default();
    let review = fake_remote_registry_install_review();
    let proposal = fake_remote_registry_staged_proposal(&review);

    store
        .record_remote_registry_install_review(review.clone())
        .await?;
    store
        .record_remote_registry_staged_proposal(proposal.clone())
        .await?;

    let loaded = store
        .get_remote_registry_install_review(&review.review_id)
        .await?
        .expect("review");
    let reviews = store
        .list_remote_registry_install_reviews(RemoteRegistryReviewQuery {
            registry_id: Some("registry.docs".to_owned()),
            entry_id: Some("skill.docs-search".to_owned()),
            decision: None,
            limit: 10,
        })
        .await?;
    let proposals = store
        .list_remote_registry_staged_proposals(RemoteRegistryStagedProposalQuery {
            registry_id: Some("registry.docs".to_owned()),
            entry_id: None,
            state: Some("staged".to_owned()),
            limit: 10,
        })
        .await?;

    assert_eq!(loaded.review_id, review.review_id);
    assert_eq!(reviews.len(), 1);
    assert_eq!(proposals[0].review_id, review.review_id);
    Ok(())
}

struct FakeExtensionCatalog;

#[derive(Debug)]
struct FakeRemoteRegistryCatalog;

#[derive(Debug, Default)]
struct FakeRemoteRegistryEvidenceStore {
    records: Mutex<Vec<RemoteRegistryRefreshEvidence>>,
}

#[derive(Debug, Default)]
struct FakeRemoteRegistryReviewStore {
    reviews: Mutex<Vec<RemoteRegistryInstallReviewRecord>>,
    proposals: Mutex<Vec<RemoteRegistryStagedInstallProposal>>,
}

fn fake_remote_registry_config() -> Result<RemoteRegistrySourceConfig> {
    RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::Http,
        "https://registry.example.test/index.json",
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
        false,
    )
}

fn fake_remote_registry_refresh_evidence() -> RemoteRegistryRefreshEvidence {
    RemoteRegistryRefreshEvidence {
        evidence_id: "evidence.registry.docs.1".to_owned(),
        registry_id: "registry.docs".to_owned(),
        transport: RemoteRegistryTransport::Http,
        index_url_summary: "https://registry.example.test".to_owned(),
        trust_policy_ref: Some("trust.registry.docs".to_owned()),
        credential_refs: vec!["credential.registry.docs".to_owned()],
        network_egress_allowed: true,
        request_timeout_secs: 10,
        max_index_bytes: 512 * 1024,
        index_digest_algorithm: "sha256".to_owned(),
        index_digest: "abcdef".repeat(10),
        entry_count: 1,
        blocked_entry_count: 0,
        degraded_entry_count: 0,
        reason_code: "remote_registry.refresh.succeeded".to_owned(),
        redaction_marker: "names_only".to_owned(),
        refreshed_at: "2026-05-26T00:00:00Z".to_owned(),
        entries: vec![RemoteCatalogEntryManifestSnapshot {
            entry_id: "skill.docs-search".to_owned(),
            kind: RemoteCatalogEntryKind::SkillPackage,
            state: RemoteCatalogEntryState::ReviewRequired,
            name: "Docs Search".to_owned(),
            summary: "Search documentation.".to_owned(),
            publisher: "docs-team".to_owned(),
            publisher_url: None,
            provenance_url: None,
            source_url: None,
            version: "1.0.0".to_owned(),
            digest_algorithm: "sha256".to_owned(),
            digest: "0123456789abcdef".repeat(4),
            license: "MIT".to_owned(),
            capability_declarations: vec!["prompt_context".to_owned()],
            required_credentials: vec!["credential.registry.docs".to_owned()],
            required_transports: vec!["http".to_owned()],
            declared_tools: vec![],
            declared_resources: vec![],
            declared_sandbox_profile: Some("workspace_read".to_owned()),
            declared_approval_requirement: Some("operator_review".to_owned()),
            declared_budget_hint: Some("low".to_owned()),
            compatibility: vec!["zen-agent>=0.7.2".to_owned()],
            reason_code: "remote_registry.entry.review_required".to_owned(),
            created_at: Some("2026-05-26T00:00:00Z".to_owned()),
            updated_at: Some("2026-05-26T00:00:00Z".to_owned()),
        }],
    }
}

fn fake_remote_registry_install_review() -> RemoteRegistryInstallReviewRecord {
    RemoteRegistryInstallReviewRecord {
        review_id: "review.registry.docs.1".to_owned(),
        registry_id: "registry.docs".to_owned(),
        entry_id: "skill.docs-search".to_owned(),
        entry_kind: "skill_package".to_owned(),
        entry_name: "Docs Search".to_owned(),
        entry_version: "1.0.0".to_owned(),
        entry_digest_algorithm: "sha256".to_owned(),
        entry_digest: "0123456789abcdef".repeat(4),
        decision: InstallReviewDecision::Pending,
        target_kind: "skill_package.import_candidate".to_owned(),
        target_summary: "stage inactive skill package import candidate".to_owned(),
        reviewed_by: None,
        review_note: None,
        reason_code: "remote_registry.review.pending".to_owned(),
        created_at: "2026-05-26T00:00:00Z".to_owned(),
        decided_at: None,
        expires_at: Some("2026-05-27T00:00:00Z".to_owned()),
        redaction_marker: "names_only".to_owned(),
    }
}

fn fake_remote_registry_staged_proposal(
    review: &RemoteRegistryInstallReviewRecord,
) -> RemoteRegistryStagedInstallProposal {
    RemoteRegistryStagedInstallProposal {
        proposal_id: "proposal.registry.docs.1".to_owned(),
        review_id: review.review_id.clone(),
        registry_id: review.registry_id.clone(),
        entry_id: review.entry_id.clone(),
        source_digest_algorithm: review.entry_digest_algorithm.clone(),
        source_digest: review.entry_digest.clone(),
        target_kind: review.target_kind.clone(),
        target_summary: review.target_summary.clone(),
        state: "staged".to_owned(),
        next_action: "Inspect and consume through a future explicit local import workflow."
            .to_owned(),
        created_at: "2026-05-26T00:00:00Z".to_owned(),
        redaction_marker: "names_only".to_owned(),
    }
}

#[derive(Debug, Default)]
struct FakeSkillPackageStateStore {
    records: Mutex<Vec<SkillPackageStateRecord>>,
}

#[async_trait]
impl zen_agent_ports::RemoteRegistryCatalogPort for FakeRemoteRegistryCatalog {
    async fn refresh_registry_catalog(
        &self,
        request: zen_agent_ports::RemoteRegistryRefreshRequest,
    ) -> Result<zen_agent_ports::RemoteRegistryRefreshOutcome> {
        let mut evidence = fake_remote_registry_refresh_evidence();
        evidence.registry_id = request.source.registry_id;
        Ok(zen_agent_ports::RemoteRegistryRefreshOutcome {
            status: zen_agent_ports::RemoteRegistryRefreshStatus::Succeeded,
            evidence,
        })
    }
}

#[async_trait]
impl zen_agent_ports::RemoteRegistryEvidenceStorePort for FakeRemoteRegistryEvidenceStore {
    async fn record_remote_registry_refresh_evidence(
        &self,
        evidence: RemoteRegistryRefreshEvidence,
    ) -> Result<RemoteRegistryRefreshEvidence> {
        self.records.lock().expect("records").push(evidence.clone());
        Ok(evidence)
    }

    async fn latest_remote_registry_refresh_evidence(
        &self,
        registry_id: &str,
    ) -> Result<Option<RemoteRegistryRefreshEvidence>> {
        Ok(self
            .records
            .lock()
            .expect("records")
            .iter()
            .rev()
            .find(|record| record.registry_id == registry_id)
            .cloned())
    }

    async fn list_remote_registry_refresh_evidence(
        &self,
        query: zen_agent_ports::RemoteRegistryEvidenceQuery,
    ) -> Result<Vec<RemoteRegistryRefreshEvidence>> {
        let limit = query.limit.min(100);
        Ok(self
            .records
            .lock()
            .expect("records")
            .iter()
            .filter(|record| {
                query
                    .registry_id
                    .as_ref()
                    .map(|registry_id| record.registry_id == *registry_id)
                    .unwrap_or(true)
            })
            .take(limit)
            .cloned()
            .collect())
    }
}

#[async_trait]
impl zen_agent_ports::RemoteRegistryReviewStorePort for FakeRemoteRegistryReviewStore {
    async fn record_remote_registry_install_review(
        &self,
        review: RemoteRegistryInstallReviewRecord,
    ) -> Result<RemoteRegistryInstallReviewRecord> {
        self.reviews.lock().expect("reviews").push(review.clone());
        Ok(review)
    }

    async fn get_remote_registry_install_review(
        &self,
        review_id: &str,
    ) -> Result<Option<RemoteRegistryInstallReviewRecord>> {
        Ok(self
            .reviews
            .lock()
            .expect("reviews")
            .iter()
            .find(|review| review.review_id == review_id)
            .cloned())
    }

    async fn list_remote_registry_install_reviews(
        &self,
        query: zen_agent_ports::RemoteRegistryReviewQuery,
    ) -> Result<Vec<RemoteRegistryInstallReviewRecord>> {
        Ok(self
            .reviews
            .lock()
            .expect("reviews")
            .iter()
            .filter(|review| {
                query
                    .registry_id
                    .as_ref()
                    .map(|registry_id| review.registry_id == *registry_id)
                    .unwrap_or(true)
                    && query
                        .entry_id
                        .as_ref()
                        .map(|entry_id| review.entry_id == *entry_id)
                        .unwrap_or(true)
                    && query
                        .decision
                        .as_ref()
                        .map(|decision| review.decision.as_str() == decision)
                        .unwrap_or(true)
            })
            .take(query.limit)
            .cloned()
            .collect())
    }

    async fn record_remote_registry_staged_proposal(
        &self,
        proposal: RemoteRegistryStagedInstallProposal,
    ) -> Result<RemoteRegistryStagedInstallProposal> {
        self.proposals
            .lock()
            .expect("proposals")
            .push(proposal.clone());
        Ok(proposal)
    }

    async fn list_remote_registry_staged_proposals(
        &self,
        query: zen_agent_ports::RemoteRegistryStagedProposalQuery,
    ) -> Result<Vec<RemoteRegistryStagedInstallProposal>> {
        Ok(self
            .proposals
            .lock()
            .expect("proposals")
            .iter()
            .filter(|proposal| {
                query
                    .registry_id
                    .as_ref()
                    .map(|registry_id| proposal.registry_id == *registry_id)
                    .unwrap_or(true)
                    && query
                        .entry_id
                        .as_ref()
                        .map(|entry_id| proposal.entry_id == *entry_id)
                        .unwrap_or(true)
                    && query
                        .state
                        .as_ref()
                        .map(|state| proposal.state == *state)
                        .unwrap_or(true)
            })
            .take(query.limit)
            .cloned()
            .collect())
    }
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
                    manifest_sha256: None,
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
                    manifest_sha256: None,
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
