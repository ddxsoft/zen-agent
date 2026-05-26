use anyhow::{anyhow, Result};
use std::collections::BTreeMap;
use time::OffsetDateTime;
use zen_agent_domain::{
    ExecutableSourceLifecycleAction, ExecutableSourceLifecycleEvidence,
    ExecutableSourceLifecycleReasonCode, ExecutableSourceLifecycleSnapshot, InstallReviewDecision,
    RemoteCatalogEntryManifestSnapshot, RemoteRegistryRefreshEvidence, SkillPackageRuntimeState,
    SkillPackageStateRecord, WorkspaceId,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelPort, ContextProjectionStorePort, ExecutableSourceLifecycleQuery,
    ExperienceRecordStorePort, ExtensionCatalogPort, GatewayBindingStorePort,
    LearningIntentStorePort, MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort,
    ProfileFactStorePort, RemoteRegistryRefreshRequest, RemoteRegistryStagedProposalQuery,
    RuntimeEventStorePort, SandboxProfileCatalogPort, SessionStorePort, SkillCandidateStorePort,
    SkillRegistryStorePort, StewardshipStorePort, TaskEventStorePort, TaskStorePort,
    ToolCallStorePort, ToolExecutorPort, ToolRegistryPort,
};

use crate::{
    build_bootstrap_workspace,
    extensions::{
        lifecycle::{
            build_executable_source_lifecycle_evidence, build_executable_source_lifecycle_snapshot,
            ensure_recoverable_manifest, overlay_executable_lifecycle_on_sources,
            ExecutableSourceRollbackEvidenceRequest,
        },
        snapshot::{
            ExtensionsCatalogSnapshot, RemoteCatalogEntryOperatorSnapshot,
            RemoteRegistryInstallReviewSnapshot, RemoteRegistryRefreshSnapshot,
            RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
            SkillPackageExplanationSnapshot, SkillPackageFileViewSnapshot,
            SkillPackageInspectSnapshot, SkillPackageReadinessSnapshot, SkillPackageStateSnapshot,
            SkillPackageSummarySnapshot,
        },
        workflow::{
            approve_review_record, build_remote_catalog_entry_operator_snapshot,
            build_remote_registry_install_review_record,
            build_remote_registry_install_review_snapshot, build_remote_registry_refresh_snapshot,
            build_remote_registry_source_operator_snapshot, build_remote_registry_staged_proposal,
            build_remote_registry_staged_proposal_snapshot,
            build_skill_authoring_diagnostics_snapshot, build_skill_package_inspect_snapshot,
            build_skill_package_readiness_snapshot, build_skill_package_state_snapshot,
            build_skill_package_summary_snapshot,
            overlay_skill_package_state_on_executable_sources, reject_review_record,
            runtime_state_from_snapshot, state_records_by_skill_name, SkillPackageEvidenceSnapshot,
        },
    },
    readiness::{
        snapshot::ReadinessCheckSnapshot,
        workflow::{
            build_local_executable_sources_readiness_check,
            build_local_executable_sources_readiness_input,
            build_local_plugin_executable_readiness_check, build_skill_executable_readiness_check,
        },
    },
    session::workflow::skill_attachment::{
        build_skill_runtime_environment, evaluate_skill_package_attachment,
        SkillAttachmentDecision, SkillAttachmentPolicy,
    },
    session_runtime::SessionRuntimeAppService,
    shared::time::format_rfc3339,
};

const MAX_SKILL_PACKAGE_VIEW_BYTES: u64 = 16_384;

#[derive(Clone, Copy)]
pub struct ExtensionsAppService<
    'a,
    S,
    E,
    T,
    TE,
    TC,
    AR,
    BJ,
    N,
    P,
    R,
    X,
    M,
    Y,
    Z,
    Q,
    K,
    H,
    I,
    J,
    L,
    G,
    U,
> {
    runtime: &'a SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ExtensionsAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn new(
        runtime: &'a SessionRuntimeAppService<
            S,
            E,
            T,
            TE,
            TC,
            AR,
            BJ,
            N,
            P,
            R,
            X,
            M,
            Y,
            Z,
            Q,
            K,
            H,
            I,
            J,
            L,
            G,
            U,
        >,
    ) -> Self {
        Self { runtime }
    }

    pub async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot> {
        self.runtime.list_extensions().await
    }

    pub async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<RemoteRegistryRefreshSnapshot> {
        let sources = self
            .runtime
            .extension_catalog_ref()
            .list_remote_registry_sources()
            .await?;
        let source = sources
            .into_iter()
            .find(|source| source.registry_id == registry_id)
            .ok_or_else(|| anyhow!("remote registry source not found"))?;
        let catalog = self
            .runtime
            .remote_registry_catalog_ref()
            .ok_or_else(|| anyhow!("remote registry catalog adapter not configured"))?;
        let evidence_store = self
            .runtime
            .remote_registry_evidence_store_ref()
            .ok_or_else(|| anyhow!("remote registry evidence store not configured"))?;
        let outcome = catalog
            .refresh_registry_catalog(RemoteRegistryRefreshRequest { source })
            .await?;
        let evidence = evidence_store
            .record_remote_registry_refresh_evidence(outcome.evidence)
            .await?;
        Ok(build_remote_registry_refresh_snapshot(evidence))
    }

    pub async fn list_remote_registries(
        &self,
    ) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        let sources = self
            .runtime
            .extension_catalog_ref()
            .list_remote_registry_sources()
            .await?;
        let evidence_store = self.runtime.remote_registry_evidence_store_ref();
        let mut snapshots = Vec::with_capacity(sources.len());
        for source in sources {
            let latest = match evidence_store {
                Some(store) => {
                    store
                        .latest_remote_registry_refresh_evidence(&source.registry_id)
                        .await?
                }
                None => None,
            };
            snapshots.push(build_remote_registry_source_operator_snapshot(
                source, latest,
            ));
        }
        Ok(snapshots)
    }

    pub async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        Ok(self
            .list_remote_registries()
            .await?
            .into_iter()
            .find(|registry| registry.registry_id == registry_id))
    }

    pub async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        let evidence = self.latest_remote_registry_evidence(&registry_id).await?;
        Ok(evidence
            .entries
            .into_iter()
            .map(|entry| build_remote_catalog_entry_operator_snapshot(registry_id.clone(), entry))
            .collect())
    }

    pub async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        Ok(self
            .list_remote_catalog_entries(registry_id)
            .await?
            .into_iter()
            .find(|entry| entry.entry_id == entry_id))
    }

    pub async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        let evidence = self.latest_remote_registry_evidence(&registry_id).await?;
        let entry = require_remote_catalog_entry(&evidence, &entry_id)?;
        let now = now_rfc3339()?;
        let review = build_remote_registry_install_review_record(entry, &registry_id, &now);
        let review = self
            .remote_registry_review_store()?
            .record_remote_registry_install_review(review)
            .await?;
        Ok(build_remote_registry_install_review_snapshot(review, entry))
    }

    pub async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        let store = self.remote_registry_review_store()?;
        let review = store
            .get_remote_registry_install_review(&review_id)
            .await?
            .ok_or_else(|| anyhow!("remote registry install review not found: {review_id}"))?;
        if review.decision != InstallReviewDecision::Pending {
            return Err(anyhow!("remote registry install review is not pending"));
        }
        if review.target_kind == "plugin_executable.future_review" {
            return Err(anyhow!("remote plugin executable staging is deferred"));
        }
        let evidence = self
            .latest_remote_registry_evidence(&review.registry_id)
            .await?;
        let entry = require_remote_catalog_entry(&evidence, &review.entry_id)?;
        let now = now_rfc3339()?;
        let approved = approve_review_record(review, reviewed_by, review_note, now.clone());
        let approved = store
            .record_remote_registry_install_review(approved)
            .await?;
        let proposal = build_remote_registry_staged_proposal(&approved, now);
        store
            .record_remote_registry_staged_proposal(proposal)
            .await?;
        Ok(build_remote_registry_install_review_snapshot(
            approved, entry,
        ))
    }

    pub async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        let store = self.remote_registry_review_store()?;
        let review = store
            .get_remote_registry_install_review(&review_id)
            .await?
            .ok_or_else(|| anyhow!("remote registry install review not found: {review_id}"))?;
        if review.decision != InstallReviewDecision::Pending {
            return Err(anyhow!("remote registry install review is not pending"));
        }
        let evidence = self
            .latest_remote_registry_evidence(&review.registry_id)
            .await?;
        let entry = require_remote_catalog_entry(&evidence, &review.entry_id)?;
        let rejected = reject_review_record(review, reviewed_by, review_note, now_rfc3339()?);
        let rejected = store
            .record_remote_registry_install_review(rejected)
            .await?;
        Ok(build_remote_registry_install_review_snapshot(
            rejected, entry,
        ))
    }

    pub async fn list_remote_registry_staged_proposals(
        &self,
    ) -> Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        Ok(self
            .remote_registry_review_store()?
            .list_remote_registry_staged_proposals(RemoteRegistryStagedProposalQuery {
                registry_id: None,
                entry_id: None,
                state: None,
                limit: 500,
            })
            .await?
            .into_iter()
            .map(build_remote_registry_staged_proposal_snapshot)
            .collect())
    }

    pub async fn list_skill_packages(&self) -> Result<Vec<SkillPackageSummarySnapshot>> {
        let workspace_id = operator_workspace_id();
        let states = state_records_by_skill_name(
            self.runtime
                .skill_package_state_store_ref()
                .list_skill_package_states(&workspace_id)
                .await?,
        );
        let packages = self
            .runtime
            .extension_catalog_ref()
            .list_skill_packages()
            .await?;
        let authoring_by_skill = authoring_diagnostics_by_skill_name(
            self.runtime
                .extension_catalog_ref()
                .list_skill_authoring_diagnostics()
                .await?,
        );

        Ok(packages
            .into_iter()
            .map(|package| {
                let state = build_skill_package_state_snapshot(
                    states.get(&package.metadata.name).cloned(),
                    package.metadata.name.clone(),
                );
                let authoring = authoring_by_skill.get(&package.metadata.name).cloned();
                build_skill_package_summary_snapshot(
                    package,
                    state,
                    SkillPackageEvidenceSnapshot::default(),
                    authoring,
                )
            })
            .collect())
    }

    pub async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageInspectSnapshot> {
        let package = self.require_skill_package(&skill_name).await?;
        let state = self.skill_package_state_snapshot(&skill_name).await?;
        let authoring = self
            .runtime
            .extension_catalog_ref()
            .get_skill_authoring_diagnostics(&skill_name)
            .await?
            .map(build_skill_authoring_diagnostics_snapshot);
        Ok(build_skill_package_inspect_snapshot(
            package,
            state,
            SkillPackageEvidenceSnapshot::default(),
            authoring,
        ))
    }

    pub async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> Result<SkillPackageFileViewSnapshot> {
        self.require_skill_package(&skill_name).await?;
        let view = self
            .runtime
            .extension_catalog_ref()
            .view_skill_package_file(&skill_name, &relative_path, MAX_SKILL_PACKAGE_VIEW_BYTES)
            .await?
            .ok_or_else(|| anyhow!("skill package file not found"))?;
        Ok(SkillPackageFileViewSnapshot {
            skill_name: view.skill_name,
            relative_path: view.relative_path,
            content: view.content,
            size_bytes: view.size_bytes,
            truncated: view.truncated,
        })
    }

    pub async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> Result<SkillPackageStateSnapshot> {
        self.set_skill_package_state(skill_name, SkillPackageRuntimeState::Disabled, reason)
            .await
    }

    pub async fn enable_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageStateSnapshot> {
        self.set_skill_package_state(skill_name, SkillPackageRuntimeState::Enabled, None)
            .await
    }

    pub async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageExplanationSnapshot> {
        let package = self.require_skill_package(&skill_name).await?;
        let state = self.skill_package_state_snapshot(&skill_name).await?;
        let env = build_skill_runtime_environment(
            self.runtime.tool_registry_ref(),
            self.runtime.extension_catalog_ref(),
        )
        .await?;
        let policy = SkillAttachmentPolicy {
            disabled_skill_names: match runtime_state_from_snapshot(&state) {
                SkillPackageRuntimeState::Disabled => vec![skill_name.clone()],
                SkillPackageRuntimeState::Enabled => vec![],
            },
        };
        let (attach_decision, reason_code, reason) =
            match evaluate_skill_package_attachment(package.clone(), &env, &policy) {
                SkillAttachmentDecision::Attach(_) => (
                    "attachable".to_owned(),
                    "attachable".to_owned(),
                    "skill package is attachable".to_owned(),
                ),
                SkillAttachmentDecision::Skip(skipped) => {
                    ("skipped".to_owned(), skipped.reason_code, skipped.reason)
                }
            };

        Ok(SkillPackageExplanationSnapshot {
            skill_name,
            runtime_state: state.runtime_state,
            attach_decision,
            reason_code,
            reason,
            scan_verdict: format!("{:?}", package.scan.verdict),
            disabled_reason: state.disabled_reason,
            latest_evidence_kind: None,
            latest_evidence_reason_code: None,
            latest_evidence_reason: None,
        })
    }

    pub async fn inspect_skill_package_readiness(&self) -> Result<SkillPackageReadinessSnapshot> {
        let workspace_id = operator_workspace_id();
        let states = state_records_by_skill_name(
            self.runtime
                .skill_package_state_store_ref()
                .list_skill_package_states(&workspace_id)
                .await?,
        );
        let packages = self
            .runtime
            .extension_catalog_ref()
            .list_skill_packages()
            .await?;
        let env = build_skill_runtime_environment(
            self.runtime.tool_registry_ref(),
            self.runtime.extension_catalog_ref(),
        )
        .await?;

        Ok(build_skill_package_readiness_snapshot(
            packages, states, &env,
        ))
    }

    pub async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        let workspace_id = operator_workspace_id();
        let states = state_records_by_skill_name(
            self.runtime
                .skill_package_state_store_ref()
                .list_skill_package_states(&workspace_id)
                .await?,
        );
        let sources = overlay_skill_package_state_on_executable_sources(
            self.runtime
                .extension_catalog_ref()
                .list_local_executable_sources()
                .await?,
            &states,
        );
        let input = build_local_executable_sources_readiness_input(sources);
        Ok(vec![
            build_local_executable_sources_readiness_check(input.clone()),
            build_local_plugin_executable_readiness_check(input.clone()),
            build_skill_executable_readiness_check(input),
        ])
    }

    pub async fn list_executable_source_lifecycles(
        &self,
    ) -> Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        let sources = self
            .local_executable_sources_with_lifecycle_overlay()
            .await?;
        let store = self.executable_lifecycle_store()?;
        let workspace_id = operator_workspace_id();
        let mut snapshots = Vec::new();
        for source in sources {
            let latest = store
                .latest_executable_source_lifecycle_evidence(
                    &workspace_id,
                    source.source_kind.as_str(),
                    &source.source_id,
                )
                .await?;
            snapshots.push(build_executable_source_lifecycle_snapshot(&source, latest));
        }
        snapshots.sort_by(|left, right| {
            (left.source_kind.as_str(), left.source_id.as_str())
                .cmp(&(right.source_kind.as_str(), right.source_id.as_str()))
        });
        Ok(snapshots)
    }

    pub async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleSnapshot> {
        let source = self
            .require_local_executable_source(&source_kind, &source_id)
            .await?;
        let latest = self
            .executable_lifecycle_store()?
            .latest_executable_source_lifecycle_evidence(
                &operator_workspace_id(),
                &source_kind,
                &source_id,
            )
            .await?;
        Ok(build_executable_source_lifecycle_snapshot(&source, latest))
    }

    pub async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.record_executable_source_lifecycle_transition(
            source_kind,
            source_id,
            ExecutableSourceLifecycleAction::Enable,
            ExecutableSourceLifecycleReasonCode::OperatorEnabled,
            "operator enabled executable source".to_owned(),
            "none".to_owned(),
            None,
        )
        .await
    }

    pub async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.record_executable_source_lifecycle_transition(
            source_kind,
            source_id,
            ExecutableSourceLifecycleAction::Disable,
            ExecutableSourceLifecycleReasonCode::OperatorDisabled,
            reason.unwrap_or_else(|| "operator disabled executable source".to_owned()),
            "none".to_owned(),
            None,
        )
        .await
    }

    pub async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.record_executable_source_lifecycle_transition(
            source_kind,
            source_id,
            ExecutableSourceLifecycleAction::Degrade,
            ExecutableSourceLifecycleReasonCode::RuntimeDegraded,
            reason,
            "recoverable".to_owned(),
            None,
        )
        .await
    }

    pub async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        let source = self
            .require_local_executable_source(&source_kind, &source_id)
            .await?;
        let latest = self
            .executable_lifecycle_store()?
            .latest_executable_source_lifecycle_evidence(
                &operator_workspace_id(),
                &source_kind,
                &source_id,
            )
            .await?;
        ensure_recoverable_manifest(&source, latest.as_ref())?;
        self.record_executable_source_lifecycle_transition(
            source_kind,
            source_id,
            ExecutableSourceLifecycleAction::Recover,
            ExecutableSourceLifecycleReasonCode::RuntimeRecovered,
            "runtime recovered and manifest digest is unchanged".to_owned(),
            "none".to_owned(),
            None,
        )
        .await
    }

    pub async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.record_executable_source_lifecycle_transition(
            request.source_kind,
            request.source_id,
            ExecutableSourceLifecycleAction::RecordRollback,
            ExecutableSourceLifecycleReasonCode::RollbackEvidenceRecorded,
            request.reason,
            request.rollback_posture,
            request.operator_intent_id,
        )
        .await
    }

    async fn set_skill_package_state(
        &self,
        skill_name: String,
        runtime_state: SkillPackageRuntimeState,
        disabled_reason: Option<String>,
    ) -> Result<SkillPackageStateSnapshot> {
        self.require_skill_package(&skill_name).await?;
        let record = SkillPackageStateRecord {
            workspace_id: operator_workspace_id(),
            skill_name: skill_name.clone(),
            runtime_state,
            disabled_reason,
            updated_at: OffsetDateTime::now_utc(),
        };
        self.runtime
            .skill_package_state_store_ref()
            .upsert_skill_package_state(record)
            .await?;
        self.skill_package_state_snapshot(&skill_name).await
    }

    async fn require_skill_package(
        &self,
        skill_name: &str,
    ) -> Result<zen_agent_domain::SkillPackageDescriptor> {
        self.runtime
            .extension_catalog_ref()
            .get_skill_package(skill_name)
            .await?
            .ok_or_else(|| anyhow!("skill package not found: {skill_name}"))
    }

    async fn skill_package_state_snapshot(
        &self,
        skill_name: &str,
    ) -> Result<SkillPackageStateSnapshot> {
        let record = self
            .runtime
            .skill_package_state_store_ref()
            .get_skill_package_state(&operator_workspace_id(), skill_name)
            .await?;
        Ok(build_skill_package_state_snapshot(record, skill_name))
    }

    async fn record_executable_source_lifecycle_transition(
        &self,
        source_kind: String,
        source_id: String,
        action: ExecutableSourceLifecycleAction,
        reason_code: ExecutableSourceLifecycleReasonCode,
        reason: String,
        rollback_posture: String,
        operator_intent_id: Option<String>,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        let source = self
            .require_local_executable_source(&source_kind, &source_id)
            .await?;
        let store = self.executable_lifecycle_store()?;
        let workspace_id = operator_workspace_id();
        let previous = store
            .latest_executable_source_lifecycle_evidence(&workspace_id, &source_kind, &source_id)
            .await?;
        let evidence = build_executable_source_lifecycle_evidence(
            workspace_id.0,
            &source,
            previous.as_ref(),
            action,
            reason_code,
            reason,
            operator_intent_id,
            rollback_posture,
        )?;
        store
            .record_executable_source_lifecycle_evidence(evidence.clone())
            .await?;
        Ok(evidence)
    }

    async fn require_local_executable_source(
        &self,
        source_kind: &str,
        source_id: &str,
    ) -> Result<zen_agent_domain::LocalExecutableSourceSnapshot> {
        self.local_executable_sources_without_lifecycle_overlay()
            .await?
            .into_iter()
            .find(|source| {
                source.source_kind.as_str() == source_kind && source.source_id == source_id
            })
            .ok_or_else(|| anyhow!("local executable source not found: {source_kind}/{source_id}"))
    }

    async fn local_executable_sources_without_lifecycle_overlay(
        &self,
    ) -> Result<Vec<zen_agent_domain::LocalExecutableSourceSnapshot>> {
        let workspace_id = operator_workspace_id();
        let states = state_records_by_skill_name(
            self.runtime
                .skill_package_state_store_ref()
                .list_skill_package_states(&workspace_id)
                .await?,
        );
        Ok(overlay_skill_package_state_on_executable_sources(
            self.runtime
                .extension_catalog_ref()
                .list_local_executable_sources()
                .await?,
            &states,
        ))
    }

    async fn local_executable_sources_with_lifecycle_overlay(
        &self,
    ) -> Result<Vec<zen_agent_domain::LocalExecutableSourceSnapshot>> {
        let workspace_id = operator_workspace_id();
        let sources = self
            .local_executable_sources_without_lifecycle_overlay()
            .await?;
        let Some(store) = self.runtime.executable_source_lifecycle_store_ref() else {
            return Ok(sources);
        };
        let evidence = store
            .list_executable_source_lifecycle_evidence(ExecutableSourceLifecycleQuery {
                workspace_id,
                source_kind: None,
                source_id: None,
                limit: 500,
            })
            .await?;
        let latest_by_source = evidence
            .into_iter()
            .map(|evidence| {
                (
                    (evidence.source_kind.clone(), evidence.source_id.clone()),
                    evidence,
                )
            })
            .collect::<BTreeMap<_, _>>();
        Ok(overlay_executable_lifecycle_on_sources(
            sources,
            &latest_by_source,
        ))
    }

    fn executable_lifecycle_store(
        &self,
    ) -> Result<&dyn zen_agent_ports::ExecutableSourceLifecycleStorePort> {
        self.runtime
            .executable_source_lifecycle_store_ref()
            .ok_or_else(|| anyhow!("executable source lifecycle store is not configured"))
    }

    fn remote_registry_review_store(
        &self,
    ) -> Result<&dyn zen_agent_ports::RemoteRegistryReviewStorePort> {
        self.runtime
            .remote_registry_review_store_ref()
            .ok_or_else(|| anyhow!("remote registry review store is not configured"))
    }

    async fn latest_remote_registry_evidence(
        &self,
        registry_id: &str,
    ) -> Result<RemoteRegistryRefreshEvidence> {
        self.runtime
            .remote_registry_evidence_store_ref()
            .ok_or_else(|| anyhow!("remote registry evidence store not configured"))?
            .latest_remote_registry_refresh_evidence(registry_id)
            .await?
            .ok_or_else(|| {
                anyhow!(
                    "remote registry has no cached refresh evidence; run explicit refresh first"
                )
            })
    }
}

fn operator_workspace_id() -> WorkspaceId {
    build_bootstrap_workspace()
}

fn authoring_diagnostics_by_skill_name(
    diagnostics: Vec<zen_agent_domain::SkillAuthoringDiagnostics>,
) -> BTreeMap<String, crate::extensions::snapshot::SkillAuthoringDiagnosticsSnapshot> {
    diagnostics
        .into_iter()
        .map(|diagnostics| {
            (
                diagnostics.skill_name.clone(),
                build_skill_authoring_diagnostics_snapshot(diagnostics),
            )
        })
        .collect()
}

fn require_remote_catalog_entry<'a>(
    evidence: &'a RemoteRegistryRefreshEvidence,
    entry_id: &str,
) -> Result<&'a RemoteCatalogEntryManifestSnapshot> {
    evidence
        .entries
        .iter()
        .find(|entry| entry.entry_id == entry_id)
        .ok_or_else(|| anyhow!("remote catalog entry not found: {entry_id}"))
}

fn now_rfc3339() -> Result<String> {
    format_rfc3339(OffsetDateTime::now_utc())
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn extensions(
        &self,
    ) -> ExtensionsAppService<
        '_,
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    > {
        ExtensionsAppService::new(self)
    }
}
