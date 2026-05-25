use anyhow::{anyhow, Result};
use std::collections::BTreeMap;
use time::OffsetDateTime;
use zen_agent_domain::{SkillPackageRuntimeState, SkillPackageStateRecord, WorkspaceId};
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelPort, ContextProjectionStorePort, ExperienceRecordStorePort,
    ExtensionCatalogPort, GatewayBindingStorePort, LearningIntentStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    RuntimeEventStorePort, SandboxProfileCatalogPort, SessionStorePort, SkillCandidateStorePort,
    SkillRegistryStorePort, StewardshipStorePort, TaskEventStorePort, TaskStorePort,
    ToolCallStorePort, ToolExecutorPort, ToolRegistryPort,
};

use crate::{
    build_bootstrap_workspace,
    extensions::{
        snapshot::{
            ExtensionsCatalogSnapshot, SkillPackageExplanationSnapshot,
            SkillPackageFileViewSnapshot, SkillPackageInspectSnapshot,
            SkillPackageReadinessSnapshot, SkillPackageStateSnapshot, SkillPackageSummarySnapshot,
        },
        workflow::{
            build_skill_authoring_diagnostics_snapshot,
            build_skill_package_inspect_snapshot, build_skill_package_readiness_snapshot,
            build_skill_package_state_snapshot, build_skill_package_summary_snapshot,
            overlay_skill_package_state_on_executable_sources, runtime_state_from_snapshot,
            state_records_by_skill_name, SkillPackageEvidenceSnapshot,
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
