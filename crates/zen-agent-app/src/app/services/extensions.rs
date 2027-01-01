mod mcp_operator;
mod mcp_registry;
mod session_skills;
mod skill_usage;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Instant,
};

use crate::{
    app::contracts::{
        McpCatalogRegistryReader, ReadinessExtensionReader, SessionRuntimeReader,
        SkillDiscoveryToolRuntime, ToolDiagnosticsEvidenceReader,
    },
    app::sandbox_process_bridge::SandboxProcessBridge,
    build_bootstrap_workspace,
    extensions::{
        catalog_projection::{
            assemble_skill_catalog_projection_with_environment, skill_catalog_cache_key,
            ExplainSkillCatalogRequest, ListSkillCatalogRequest, SkillCatalogCacheLookup,
            SkillCatalogProjectionAssemblyInput, SkillCatalogProjectionCache,
        },
        catalog_snapshot::{SkillCatalogExplainSnapshot, SkillCatalogProjection},
        lifecycle::{
            build_executable_source_lifecycle_evidence, build_executable_source_lifecycle_snapshot,
            ensure_recoverable_manifest, overlay_executable_lifecycle_on_sources,
            ExecutableSourceRollbackEvidenceRequest,
        },
        session_skill_attachment::{
            AttachSessionSkillDirectRequest, DetachSessionSkillRequest,
            GetSessionSkillStateRequest, ResolveSkillAttachmentProposalDecision,
            ResolveSkillAttachmentProposalRequest, SessionSkillAttachmentServiceError,
            SessionSkillAttachmentServiceErrorKind, SessionSkillMutationExecution,
            SessionSkillMutationSnapshot, SessionSkillPendingProposalSnapshot,
            SessionSkillStateSnapshot, ValidatedResolveSkillAttachmentProposalRequest,
        },
        skill_daily_plan::{
            validate_preview_skill_daily_plan_request, PreviewSkillDailyPlanRequest,
            SkillDailyPlanSnapshot, ValidatedSkillDailyPlanIntent,
        },
        skill_daily_plan_service::{
            focused_plan_from_catalog, recommended_plan_from_snapshot, SkillDailyPlanError,
        },
        skill_preview::{
            build_skill_preview_snapshot, project_skill_preview_budget,
            PreviewSkillForSessionRequest, SessionSkillRecommendationRequest,
            SkillDiscoveryEvidenceRecord, SkillPreviewBuildInput, SkillPreviewExecution,
            SkillPreviewPosture, SkillPreviewProposalSummary, SkillPreviewServiceError,
            SkillPreviewServiceErrorKind, SkillPreviewSnapshot, SkillRecommendationExecution,
            ValidatedPreviewSkillForSessionRequest,
        },
        skill_recommendation::{
            recommend_skills_with_semantic_retriever, validate_recommend_skills_request,
            RecommendSkillsRequest, SkillRecommendationSnapshot,
        },
        snapshot::{
            ExtensionsCatalogSnapshot, GatewaySnapshot, McpRegistryApplyRequest,
            McpRegistryApplySnapshot, McpRegistryApproveRequest, McpRegistryCandidateSnapshot,
            McpRegistryDiscoverRequest, McpRegistryDiscoverSnapshot, McpRegistryDraftSnapshot,
            PluginSnapshot, RemoteCatalogEntryOperatorSnapshot,
            RemoteRegistryInstallReviewSnapshot, RemoteRegistryRefreshSnapshot,
            RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
            SkillAuthoringDiagnosticsSnapshot, SkillPackageExplanationSnapshot,
            SkillPackageFileViewSnapshot, SkillPackageInspectSnapshot,
            SkillPackageReadinessSnapshot, SkillPackageStateSnapshot, SkillPackageSummarySnapshot,
            SkillSnapshot,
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
    external_source_trust::{
        build_external_source_trust_readiness_input, build_trust_readiness_source,
        ExternalSourceTrustRequirement,
    },
    mcp::catalog_projection::{
        project_snapshot_tools_for_config, resolve_snapshot_projection_conflicts,
        McpSnapshotRegistryProjection,
    },
    mcp::catalog_snapshot::{catalog_snapshot_query_for_config, sanitize_mcp_catalog_for_snapshot},
    mcp::operator::{
        classify_mcp_operator_transport_error, digest_mcp_config, endpoint_summary, error_message,
        is_remote_mcp_transport, mcp_credential_refs, mcp_operator_next_action,
        network_egress_posture, remote_trust_block_reason, runtime_state_for_network,
        snapshot_for_invalid_mcp_config, stdio_trust_block_reason, tls_policy,
        McpOperatorConfigCatalogInput, McpOperatorConfigInput,
    },
    mcp::{
        diagnostics::McpRuntimeDiagnosticsInput, resource_read::ReadMcpResourceRequest,
        snapshot::McpResourceReadSnapshot,
    },
    readiness::{
        dependency_preparation::DependencyPreparationRunEvidence,
        managed_runtime_bootstrap::{
            ManagedRuntimeBootstrapWorkflowInput, ManagedRuntimeBootstrapWorkflowOutput,
        },
        managed_runtime_cache_lifecycle::{
            ManagedRuntimeCacheCleanupInput, ManagedRuntimeCacheEntryInput,
            ManagedRuntimeCacheLifecycleInput,
        },
        managed_runtime_status::{
            ManagedRuntimeLatestBootstrapSummary, ManagedRuntimeStatusInput,
            ManagedRuntimeStatusSnapshot,
        },
    },
    readiness::{
        snapshot::ReadinessCheckSnapshot,
        workflow::{
            build_external_source_trust_readiness_check,
            build_invalid_mcp_server_static_readiness_input,
            build_local_executable_sources_readiness_check,
            build_local_executable_sources_readiness_input,
            build_local_plugin_executable_readiness_check, build_mcp_server_static_readiness_input,
            build_mcp_static_readiness_check, build_registry_static_readiness_check,
            build_skill_executable_readiness_check, build_skill_package_catalog_readiness_check,
            build_skill_readiness_check, McpServerStaticReadinessConfigInput,
            McpServerStaticReadinessErrorInput, McpStaticReadinessInput,
            RegistryStaticReadinessInput, RegistryStaticReadinessSourceInput,
            SkillPackageReadinessCheckInput, SkillReadinessInput, SkillReadinessSkip,
        },
    },
    session::session_skill_state::{
        ConfirmValidatedProposalInput, ConfirmValidatedProposalOutcome,
        ConfirmValidatedProposalResult, CreateSkillAttachmentProposalInput,
        CreateSkillAttachmentProposalOutcome, DetachSessionSkillOutcome,
        ResolveProposalForM1Decision, ResolveProposalForM1Input, SessionSkillStateService,
        SetSessionSkillStageOutcome, UpsertSessionSkillOutcome, UpsertSessionSkillResult,
        ValidatedSessionSkillAttachment,
    },
    session::workflow::skill_attachment::{
        build_skill_runtime_environment, build_skill_runtime_environment_from_tools,
        evaluate_skill_package_attachment, resolve_skill_attachments_with_environment,
        SkillAttachmentDecision, SkillAttachmentPolicy, SkillAttachmentResolution,
    },
    session::workflow::skill_context::SkillIndexEntry,
    shared::time::format_rfc3339,
};
use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{
    verify_signed_mcp_registry_index, LocalDependencyPreparationInspector,
    McpRegistryVerificationStatus,
};
use zen_agent_domain::{
    CredentialScope, DependencyPreparationDeclaration, DependencyPreparationProposal,
    DependencyPreparationReasonCode, DependencyPreparationReviewDecision,
    DependencyPreparationSnapshot, DependencyReadinessState, ExecutableSourceLifecycleAction,
    ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleReasonCode,
    ExecutableSourceLifecycleSnapshot, ExternalSourceId, ExternalSourceKind, InstallReviewDecision,
    LocalExecutableSourceSnapshot, ManagedRuntimeKind, McpAuthorizationLifecycleSnapshot,
    McpCatalogSnapshot, McpConnectionState, McpOperatorOAuthRegistrationSummary,
    McpOperatorReasonCode, McpOperatorServerRuntimeState, McpReadinessReasonCode,
    McpRegistryCandidate, McpRegistryCandidateId, McpRegistryCandidateState, McpRegistryDraft,
    McpRegistryDraftInput, McpServerCheckEvidence, McpServerEnabledOverride, McpServerId,
    McpServerOperatorSnapshot, McpToolGrant, RemoteCatalogEntryManifestSnapshot,
    RemoteRegistryRefreshEvidence, RuntimeBootstrapEvidence, RuntimeCacheCleanupEvidence,
    RuntimeCacheEntrySnapshot, RuntimeCacheLifecycleReasonCode, RuntimeCachePruneProposal,
    RuntimeEventKind, RuntimeResolutionEvidence, RuntimeResolutionState, SessionRecord,
    SessionSkillAttachment, SessionSkillIdentityValue, SessionSkillMutationEventPayload,
    SessionSkillReasonCode, SkillAuthoringDiagnostics, SkillDiscoveryEventPayload,
    SkillPackageRuntimeState, SkillPackageStateRecord, SkillProposalEventPayload,
    SkillRecommendationPosture, SourceTransport, ToolSpec, WorkspaceId,
};
use zen_agent_ports::{
    ExecutableSourceLifecycleQuery, ExecutableSourceLifecycleStorePort, ExtensionCatalogPort,
    ExternalSourceTrustPolicyStorePort, McpAuthorizationStorePort, McpClientPort,
    McpCompareAndSwapDraftOutcome, McpCompareAndSwapDraftRequest, McpConfigStorePort,
    McpInitializeRequest, McpListResourcesRequest, McpListToolsRequest,
    McpOAuthDeviceAuthorizationStorePort, McpOperatorStorePort, McpReadResourceRequest,
    McpRegistryStorePort, McpToolGrantStorePort, RemoteRegistryCatalogPort,
    RemoteRegistryEvidenceStorePort, RemoteRegistryRefreshRequest, RemoteRegistryReviewStorePort,
    RemoteRegistryStagedProposalQuery, RuntimeBootstrapPort, RuntimeBootstrapRequest,
    RuntimeCacheCleanupApplyRequest, RuntimeCacheLifecycleInspectRequest,
    RuntimeCacheLifecycleListRequest, RuntimeCacheLifecyclePort,
    RuntimeCacheLifecycleVerifyRequest, RuntimeCachePruneProposalRequest, RuntimeResolveRequest,
    RuntimeResolverPort, SkillPackageStateStorePort, SkillRegistryStorePort, ToolRegistryPort,
    ToolSpecQuery, MCP_STDIO_SESSION_CONTEXT_REQUIRED,
};

const MAX_SKILL_PACKAGE_VIEW_BYTES: u64 = 16_384;

fn summarize_registry_index_url(index_url: &str) -> String {
    if let Some(rest) = index_url.strip_prefix("https://") {
        return format!(
            "https://{}",
            rest.split(['/', '?', '#']).next().unwrap_or_default()
        );
    }
    if let Some(rest) = index_url.strip_prefix("http://") {
        return format!(
            "http://{}",
            rest.split(['/', '?', '#']).next().unwrap_or_default()
        );
    }
    let without_query = index_url.split(['?', '#']).next().unwrap_or(index_url);
    without_query
        .rsplit(['/', '\\'])
        .next()
        .filter(|label| !label.is_empty())
        .unwrap_or("registry-index")
        .to_owned()
}

#[derive(Clone)]
pub(crate) struct ExtensionServiceDeps {
    pub catalog: Arc<dyn ExtensionCatalogPort>,
    pub package_state: Arc<dyn SkillPackageStateStorePort>,
    pub skill_registry: Arc<dyn SkillRegistryStorePort>,
    pub skill_catalog_cache: Arc<SkillCatalogProjectionCache>,
    pub skill_semantic_retriever: Option<Arc<dyn zen_agent_ports::SkillSemanticRetrieverPort>>,
    pub authoring: Arc<crate::SkillAuthoringService>,
    pub tools: Arc<dyn ToolRegistryPort>,
    pub model_supports_tools: bool,
    pub runtime_events: Arc<dyn zen_agent_ports::RuntimeEventStorePort>,
    pub tasks: Arc<dyn zen_agent_ports::TaskStorePort>,
    pub task_graphs: Arc<dyn crate::app::composition::TaskGraphRuntimeStore>,
    pub workspace_root: PathBuf,
    pub mcp_client: Option<Arc<dyn McpClientPort>>,
    pub mcp_operator_store: Option<Arc<dyn McpOperatorStorePort>>,
    pub mcp_registry_store: Option<Arc<dyn McpRegistryStorePort>>,
    pub mcp_config_store: Option<Arc<dyn McpConfigStorePort>>,
    pub mcp_tool_grants: Option<Arc<dyn McpToolGrantStorePort>>,
    pub mcp_operator_config_catalog: Arc<RwLock<McpOperatorConfigCatalogInput>>,
    pub mcp_authorization_store: Option<Arc<dyn McpAuthorizationStorePort>>,
    pub mcp_oauth_device_authorization_store: Option<Arc<dyn McpOAuthDeviceAuthorizationStorePort>>,
    pub external_source_trust_policy: Option<Arc<dyn ExternalSourceTrustPolicyStorePort>>,
    pub remote_registry_catalog: Option<Arc<dyn RemoteRegistryCatalogPort>>,
    pub remote_registry_evidence: Option<Arc<dyn RemoteRegistryEvidenceStorePort>>,
    pub remote_registry_review: Option<Arc<dyn RemoteRegistryReviewStorePort>>,
    pub executable_source_lifecycle: Option<Arc<dyn ExecutableSourceLifecycleStorePort>>,
    pub skill_effectiveness: Arc<crate::SkillEffectivenessLearningService>,
    pub sessions: Arc<dyn SessionRuntimeReader>,
    pub session_skill_state: Arc<SessionSkillStateService>,
    pub skill_daily_use_ui_enabled: bool,
    pub skill_proposal_creation_enabled: bool,
    pub session_skill_prompt_inheritance_enabled: bool,
    pub team_enforced: bool,
    #[allow(dead_code)]
    pub sandbox_process_bridge: Option<Arc<SandboxProcessBridge>>,
}

#[derive(Clone)]
pub(crate) struct ExtensionService {
    deps: ExtensionServiceDeps,
}

pub(crate) struct CurrentSkillValidation {
    pub session: SessionRecord,
    pub snapshot: SkillPreviewSnapshot,
    pub package: zen_agent_domain::SkillPackageDescriptor,
    pub disabled: bool,
}

struct SkillEvaluationSnapshot {
    catalog: SkillCatalogProjection,
    packages: zen_agent_ports::SkillPackageEvaluationSnapshot,
    disabled_names: Vec<String>,
    tools: Vec<zen_agent_domain::ToolSpec>,
}

enum EffectiveSkillRequest {
    Confirmed(zen_agent_domain::SkillAttachmentContentIdentity),
    Legacy,
}

#[allow(dead_code)]
impl ExtensionService {
    pub(crate) fn new(deps: ExtensionServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "extensions"
    }

    pub(crate) async fn load_skill_index_entries(&self) -> Vec<SkillIndexEntry> {
        let Ok(tools) = self.skill_visible_tools().await else {
            return Vec::new();
        };
        self.load_skill_index_entries_with_tools(&tools).await
    }

    pub(crate) async fn load_skill_index_entries_with_tools(
        &self,
        tools: &[ToolSpec],
    ) -> Vec<SkillIndexEntry> {
        self.load_skill_index_entries_with_tools_for_workspace(&operator_workspace_id(), tools)
            .await
    }

    pub(crate) async fn load_skill_index_entries_with_tools_for_session(
        &self,
        session: &SessionRecord,
        tools: &[ToolSpec],
    ) -> Vec<SkillIndexEntry> {
        let active_stage = self
            .deps
            .session_skill_state
            .read_persisted_state(&session.session_id)
            .await
            .ok()
            .flatten()
            .and_then(|state| state.active_stage);
        self.load_skill_index_entries_with_tools_for_workspace_and_stage(
            &WorkspaceId(session.workspace_id.clone()),
            tools,
            active_stage.as_deref(),
        )
        .await
    }

    pub(crate) async fn load_skill_index_entries_with_tools_for_workspace(
        &self,
        workspace_id: &WorkspaceId,
        tools: &[ToolSpec],
    ) -> Vec<SkillIndexEntry> {
        self.load_skill_index_entries_with_tools_for_workspace_and_stage(workspace_id, tools, None)
            .await
    }

    async fn load_skill_index_entries_with_tools_for_workspace_and_stage(
        &self,
        workspace_id: &WorkspaceId,
        tools: &[ToolSpec],
        active_stage: Option<&str>,
    ) -> Vec<SkillIndexEntry> {
        let Ok(packages) = self.deps.catalog.list_skill_packages().await else {
            return Vec::new();
        };
        let packages = crate::session::workflow::skill_context::retain_packages_for_stage(
            packages,
            active_stage,
        );
        let Ok(disabled_skill_names) = self
            .deps
            .package_state
            .list_disabled_skill_names(workspace_id)
            .await
        else {
            return Vec::new();
        };
        crate::extensions::skill_prompt_renderer::build_skill_index_entries_with_admission(
            packages,
            &crate::extensions::skill_admission::current_skill_environment(tools),
            &SkillAttachmentPolicy {
                disabled_skill_names,
            },
        )
    }

    async fn skill_visible_tools(&self) -> Result<Vec<ToolSpec>> {
        use crate::task::workflow::visible_tools::{
            resolve_visible_tools, runtime_visible_tool_sandbox_capabilities,
            VisibleToolResolverContext,
        };
        let mut tools = self.deps.tools.list_tools(ToolSpecQuery::all()).await?;
        if self.mcp_catalog_projection_enabled() {
            tools.retain(|tool| tool.source != zen_agent_domain::ToolSource::Mcp);
            tools = super::tool::merge_registry_tools_with_snapshot(
                tools,
                self.deps.tools.list_conflicts().await?,
                self.project_current_mcp_registry_tools().await?,
            )
            .0;
        }
        Ok(resolve_visible_tools(
            tools,
            VisibleToolResolverContext {
                model_supports_tools: self.deps.model_supports_tools,
                sandbox_capabilities: runtime_visible_tool_sandbox_capabilities(),
                ..Default::default()
            },
        )
        .visible_tools)
    }

    pub(crate) async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot> {
        let gateways = self.deps.catalog.list_gateways().await?;
        let plugins = self.deps.catalog.list_plugins().await?;
        let skills = self.deps.catalog.list_skill_packages().await?;

        Ok(ExtensionsCatalogSnapshot {
            gateways: gateways
                .into_iter()
                .map(|gateway| GatewaySnapshot {
                    name: gateway.name,
                    description: gateway.description,
                })
                .collect(),
            plugins: plugins
                .into_iter()
                .map(|plugin| PluginSnapshot {
                    name: plugin.name,
                    description: plugin.description,
                    allowed_rpcs: plugin.allowed_rpcs,
                })
                .collect(),
            skills: skills
                .into_iter()
                .map(|skill| SkillSnapshot {
                    name: skill.metadata.name,
                    description: skill.metadata.description,
                    context_titles: skill
                        .context_blocks
                        .into_iter()
                        .map(|block| block.title)
                        .collect(),
                    source: format!("{:?}", skill.source.kind),
                    format: format!("{:?}", skill.format),
                    scan_verdict: format!("{:?}", skill.scan.verdict),
                    is_attachable: skill.is_attachable,
                    linked_file_count: skill.linked_files.len() as u32,
                    required_environment_variables: skill.readiness.required_environment_variables,
                    required_config_keys: skill.readiness.required_config_keys,
                })
                .collect(),
        })
    }

    pub(crate) async fn list_skill_catalog(
        &self,
        request: ListSkillCatalogRequest,
    ) -> Result<SkillCatalogProjection> {
        self.list_skill_catalog_with_evaluation_for_workspace(
            &operator_workspace_id(),
            request,
            None,
            None,
            None,
        )
        .await
    }

    pub(crate) async fn list_skill_catalog_for_workspace(
        &self,
        workspace_id: &WorkspaceId,
        request: ListSkillCatalogRequest,
    ) -> Result<SkillCatalogProjection> {
        self.list_skill_catalog_with_evaluation_for_workspace(
            workspace_id,
            request,
            None,
            None,
            None,
        )
        .await
    }

    async fn list_skill_catalog_with_evaluation_for_workspace(
        &self,
        workspace_id: &WorkspaceId,
        request: ListSkillCatalogRequest,
        evaluation: Option<&zen_agent_ports::SkillPackageEvaluationSnapshot>,
        preloaded_tools: Option<&[ToolSpec]>,
        preloaded_package_states: Option<Vec<zen_agent_domain::SkillPackageStateRecord>>,
    ) -> Result<SkillCatalogProjection> {
        let workspace_id = workspace_id.clone();
        let source_revisions = match evaluation {
            Some(evaluation) => evaluation.source_revisions.clone(),
            None => {
                self.deps
                    .catalog
                    .skill_package_catalog_source_revisions()
                    .await?
            }
        };
        let package_states = match preloaded_package_states {
            Some(states) => states,
            None => {
                self.deps
                    .package_state
                    .list_skill_package_states(&workspace_id)
                    .await?
            }
        };
        let registry_entries = self
            .deps
            .skill_registry
            .list_skill_registry_entries(None, 10_000)
            .await?;
        let active_versions = self
            .deps
            .skill_registry
            .list_active_skill_versions()
            .await?;
        let package_state_revision = revision_for_package_states(&package_states);
        let lifecycle_revision = revision_for_lifecycle(&registry_entries, &active_versions);
        let runtime_readiness_revision =
            runtime_readiness_revision(self.deps.tools.as_ref()).await?;
        let owned_tools;
        let visible_tools = match preloaded_tools {
            Some(tools) => tools,
            None => {
                owned_tools = self.skill_visible_tools().await?;
                &owned_tools
            }
        };
        let environment =
            crate::extensions::skill_admission::current_skill_environment(visible_tools);
        let mut readiness_hasher = Sha256::new();
        readiness_hasher.update(runtime_readiness_revision.as_bytes());
        readiness_hasher.update(serde_json::to_vec(&(
            &environment.platform,
            &environment.available_tools,
            &environment.available_toolsets,
            &environment.configured_environment_variables,
        ))?);
        let runtime_readiness_revision = format!("sha256:{:x}", readiness_hasher.finalize());
        let key = skill_catalog_cache_key(
            &workspace_id,
            &source_revisions,
            &package_state_revision,
            &lifecycle_revision,
            &runtime_readiness_revision,
        );

        let mut cache_miss_reason = if request.refresh {
            "refresh_flag"
        } else {
            "key_miss"
        };
        if !request.refresh {
            match self.deps.skill_catalog_cache.lookup(&key) {
                SkillCatalogCacheLookup::Hit(cached) => {
                    tracing::debug!(
                        target: "skill_catalog",
                        cache_hit = true,
                        refresh = request.refresh,
                        entry_count = cached.entries().len(),
                        "skill catalog projection cache hit"
                    );
                    return Ok(self.enrich_skill_catalog_effectiveness(cached).await);
                }
                SkillCatalogCacheLookup::Expired => cache_miss_reason = "expired",
                SkillCatalogCacheLookup::Missing => {}
            }
        }

        let guard = self
            .deps
            .skill_catalog_cache
            .acquire_build_guard(&key)
            .await;
        tracing::debug!(
            target: "skill_catalog",
            joined_existing = guard.joined_existing(),
            "skill catalog projection build coordinated"
        );
        if !request.refresh {
            match self.deps.skill_catalog_cache.lookup(&key) {
                SkillCatalogCacheLookup::Hit(cached) => {
                    tracing::debug!(
                        target: "skill_catalog",
                        cache_hit = true,
                        refresh = request.refresh,
                        entry_count = cached.entries().len(),
                        "skill catalog projection cache hit"
                    );
                    return Ok(self.enrich_skill_catalog_effectiveness(cached).await);
                }
                SkillCatalogCacheLookup::Expired => cache_miss_reason = "expired",
                SkillCatalogCacheLookup::Missing => {}
            }
        }
        let started = Instant::now();
        let (packages, authoring_diagnostics) = match evaluation {
            Some(evaluation) => (
                evaluation.candidates.clone(),
                evaluation.diagnostics.clone(),
            ),
            None => (
                self.deps
                    .catalog
                    .list_skill_package_projection_candidates()
                    .await?,
                self.deps.catalog.list_skill_authoring_diagnostics().await?,
            ),
        };
        let versions = self
            .load_skill_versions_for_entries(&registry_entries)
            .await?;
        let projection = assemble_skill_catalog_projection_with_environment(
            SkillCatalogProjectionAssemblyInput {
                workspace_id,
                source_revisions,
                runtime_readiness_fingerprint: runtime_readiness_revision,
                package_state_revision,
                lifecycle_revision,
                packages,
                package_states,
                authoring_diagnostics,
                registry_entries,
                versions,
                generated_at: OffsetDateTime::now_utc(),
            },
            &environment,
        )?;
        tracing::debug!(
            target: "skill_catalog",
            cache_hit = false,
            cache_miss_reason,
            entry_count = projection.entries().len(),
            build_duration_ms = started.elapsed().as_millis() as u64,
            "skill catalog projection cache miss"
        );
        let projection = self.deps.skill_catalog_cache.insert(key, projection);
        Ok(self.enrich_skill_catalog_effectiveness(projection).await)
    }

    async fn enrich_skill_catalog_effectiveness(
        &self,
        mut projection: crate::SkillCatalogProjection,
    ) -> crate::SkillCatalogProjection {
        let workspace_id = projection.scope().to_metadata().workspace_id().to_owned();
        let generated_at = OffsetDateTime::now_utc();
        for entry in projection.entries_mut() {
            let request = crate::GetSkillEffectivenessFeedbackRequest {
                workspace_id: workspace_id.clone(),
                stable_skill_name: entry.identity().stable_name().to_owned(),
                lifecycle_version_id: None,
                generated_at,
            };
            match self
                .deps
                .skill_effectiveness
                .get_feedback_summary(request)
                .await
            {
                Ok(feedback) => entry.set_effectiveness_feedback(feedback),
                Err(crate::SkillEffectivenessFeedbackReadError::NotFound { .. }) => {
                    // Cold-start skill with no signals in the new feedback store: preserve
                    // legacy/catalog effectiveness summary instead of wiping it out.
                }
                Err(_) => entry.set_effectiveness_unavailable(),
            }
        }
        projection
    }

    pub(crate) async fn create_skill_package(
        &self,
        request: crate::CreateSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringCreateSnapshot, crate::SkillAuthoringCreateError> {
        self.deps.authoring.create_skill_package(request).await
    }
    pub(crate) async fn check_skill_package(
        &self,
        request: crate::CheckSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringCheckSnapshot, crate::SkillAuthoringCheckError> {
        self.deps.authoring.check_skill_package(request).await
    }
    pub(crate) async fn dry_run_skill_package(
        &self,
        request: crate::DryRunSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringDryRunSnapshot, crate::SkillAuthoringDryRunError> {
        self.deps.authoring.dry_run_skill_package(request).await
    }
    pub(crate) async fn preview_skill_daily_plan(
        &self,
        request: PreviewSkillDailyPlanRequest,
    ) -> Result<SkillDailyPlanSnapshot> {
        let request = validate_preview_skill_daily_plan_request(request)
            .map_err(SkillDailyPlanError::Validation)
            .map_err(anyhow::Error::new)?;
        let generated_at = OffsetDateTime::now_utc();

        match request.intent() {
            ValidatedSkillDailyPlanIntent::Focus { .. } => {
                let catalog = self
                    .list_skill_catalog(ListSkillCatalogRequest { refresh: false })
                    .await?;
                focused_plan_from_catalog(&request, &catalog, generated_at)
                    .map_err(anyhow::Error::new)
            }
            ValidatedSkillDailyPlanIntent::Recommendation { prompt_preview } => {
                let recommendation = self
                    .recommend_skills(RecommendSkillsRequest {
                        prompt_preview: prompt_preview.clone(),
                        session_id: None,
                        active_skill_names: request.active_skill_names().to_vec(),
                        limit: request.limit(),
                    })
                    .await?;
                recommended_plan_from_snapshot(&request, &recommendation, generated_at)
                    .map_err(anyhow::Error::new)
            }
        }
    }
    pub(crate) async fn recommend_skills(
        &self,
        request: RecommendSkillsRequest,
    ) -> Result<SkillRecommendationSnapshot> {
        self.recommend_skills_for_workspace(&operator_workspace_id(), request)
            .await
    }

    pub(crate) async fn recommend_skills_for_workspace(
        &self,
        workspace_id: &WorkspaceId,
        request: RecommendSkillsRequest,
    ) -> Result<SkillRecommendationSnapshot> {
        let request = validate_recommend_skills_request(request).map_err(anyhow::Error::new)?;
        let catalog = self
            .list_skill_catalog_for_workspace(
                workspace_id,
                ListSkillCatalogRequest { refresh: false },
            )
            .await?;
        let snapshot = recommend_skills_with_semantic_retriever(
            &request,
            &catalog,
            workspace_id,
            self.deps.skill_semantic_retriever.as_deref(),
        )
        .await;
        let recommendation_id = format!(
            "{}:{}:service",
            snapshot.catalog_scope().workspace_id(),
            Uuid::new_v4()
        );
        for entry in snapshot
            .entries()
            .iter()
            .filter(|entry| entry.posture() == &SkillRecommendationPosture::Recommended)
        {
            let _ = self
                .deps
                .skill_effectiveness
                .record_recommendation(crate::RecommendationEmittedFact {
                    workspace_id: snapshot.catalog_scope().workspace_id().to_owned(),
                    recommendation_id: recommendation_id.clone(),
                    stable_skill_name: entry.identity().stable_name().to_owned(),
                    occurred_at: OffsetDateTime::now_utc(),
                })
                .await;
        }
        Ok(snapshot)
    }

    pub(crate) async fn recommend_skills_for_session(
        &self,
        input: SessionSkillRecommendationRequest,
    ) -> Result<SkillRecommendationExecution> {
        let session = self
            .deps
            .sessions
            .get_session(&input.session_id)
            .await?
            .ok_or_else(|| anyhow!("skill.preview.session_not_found"))?;
        let state = self
            .deps
            .session_skill_state
            .get_state(&input.session_id, OffsetDateTime::now_utc())
            .await
            .map_err(anyhow::Error::new)?;
        let snapshot = self
            .recommend_skills_for_workspace(
                &WorkspaceId(session.workspace_id.clone()),
                RecommendSkillsRequest {
                    prompt_preview: input.query_text,
                    session_id: Some(input.session_id.0.to_string()),
                    active_skill_names: state
                        .active_attachments
                        .iter()
                        .map(|attachment| {
                            attachment
                                .skill_identity
                                .stable_skill_name
                                .as_str()
                                .to_owned()
                        })
                        .collect(),
                    limit: input.limit,
                },
            )
            .await?;
        ensure!(
            snapshot.catalog_scope().workspace_id() == session.workspace_id,
            "skill.preview.scope_mismatch"
        );
        let reason = if snapshot.returned_count() == 0 {
            SessionSkillReasonCode::DiscoveryNoReliableMatch
        } else {
            SessionSkillReasonCode::DiscoveryViewed
        };
        let payload = SkillDiscoveryEventPayload::new(
            input.session_id,
            None,
            vec![reason],
            snapshot.matched_count(),
            snapshot.returned_count(),
            0,
            OffsetDateTime::now_utc(),
        )?;
        Ok(SkillRecommendationExecution {
            snapshot,
            evidence: vec![SkillDiscoveryEvidenceRecord {
                event_kind: RuntimeEventKind::SkillRecommendationViewed,
                payload_json: serde_json::to_string(&payload)?,
            }],
        })
    }

    pub(crate) async fn preview_skill_for_session(
        &self,
        request: PreviewSkillForSessionRequest,
    ) -> Result<SkillPreviewExecution, SkillPreviewServiceError> {
        let request = request.validate().map_err(|_| {
            SkillPreviewServiceError::new(
                SkillPreviewServiceErrorKind::InvalidArgument,
                "skill.preview.invalid_request",
            )
        })?;
        let now = OffsetDateTime::now_utc();
        let CurrentSkillValidation {
            session,
            mut snapshot,
            ..
        } = self.evaluate_current_skill_for_session(&request).await?;

        let mut proposal_for_evidence = None;
        if matches!(
            snapshot.posture(),
            SkillPreviewPosture::Ready | SkillPreviewPosture::Warn
        ) {
            if !self.deps.skill_proposal_creation_enabled {
                snapshot.add_reason(SessionSkillReasonCode::ProposalCreationDisabled);
                snapshot.set_no_confirmation();
            } else {
                let mut reason_codes = vec![
                    SessionSkillReasonCode::PreviewContentWithheld,
                    SessionSkillReasonCode::PreviewReady,
                    SessionSkillReasonCode::ProposalPending,
                ];
                reason_codes.sort_by(|left, right| left.as_str().cmp(right.as_str()));
                match self
                    .deps
                    .session_skill_state
                    .create_or_reuse_proposal(CreateSkillAttachmentProposalInput {
                        session_id: session.session_id.clone(),
                        skill_identity: snapshot
                            .content_identity()
                            .proposal_identity()
                            .map_err(|_| preview_internal())?,
                        attachment_decision_digest: SessionSkillIdentityValue::new(
                            snapshot
                                .content_identity()
                                .attachment_decision_digest()
                                .to_owned(),
                        )
                        .map_err(|_| preview_internal())?,
                        budget_projection: snapshot.budget().clone(),
                        reason_codes,
                        now,
                    })
                    .await
                {
                    Ok(CreateSkillAttachmentProposalOutcome::Created(proposal))
                    | Ok(CreateSkillAttachmentProposalOutcome::Reused(proposal)) => {
                        snapshot.attach_proposal(SkillPreviewProposalSummary::new(
                            proposal.proposal_id.clone(),
                            proposal.status.clone(),
                            proposal.created_at,
                            proposal.expires_at,
                        ));
                        snapshot.add_reason(SessionSkillReasonCode::ProposalPending);
                        proposal_for_evidence = Some(proposal);
                    }
                    Ok(CreateSkillAttachmentProposalOutcome::PendingLimitReached { .. }) => {
                        snapshot.add_reason(SessionSkillReasonCode::ProposalPendingLimitReached);
                        snapshot.set_no_confirmation();
                    }
                    Err(_) => {
                        snapshot.degrade(SessionSkillReasonCode::ProposalStoreUnavailable);
                    }
                }
            }
        }

        let preview_payload = SkillDiscoveryEventPayload::new(
            session.session_id.clone(),
            Some(
                snapshot
                    .content_identity()
                    .proposal_identity()
                    .map_err(|_| preview_internal())?
                    .stable_skill_name,
            ),
            snapshot.reason_codes().to_vec(),
            1,
            1,
            serde_json::to_vec(&snapshot)
                .map_err(|_| preview_internal())?
                .len()
                .try_into()
                .map_err(|_| preview_internal())?,
            now,
        )
        .map_err(|_| preview_internal())?;
        let mut evidence = vec![SkillDiscoveryEvidenceRecord {
            event_kind: RuntimeEventKind::SkillPreviewed,
            payload_json: serde_json::to_string(&preview_payload)
                .map_err(|_| preview_internal())?,
        }];
        if let Some(proposal) = proposal_for_evidence {
            evidence.push(SkillDiscoveryEvidenceRecord {
                event_kind: RuntimeEventKind::SkillAttachmentProposed,
                payload_json: serde_json::to_string(&SkillProposalEventPayload::from_proposal(
                    &proposal,
                ))
                .map_err(|_| preview_internal())?,
            });
        }
        Ok(SkillPreviewExecution {
            session_id: session.session_id,
            snapshot,
            evidence,
        })
    }

    pub(crate) async fn read_skill_reference_for_session(
        &self,
        request: crate::ReadSkillReferenceRequest,
    ) -> Result<crate::SkillReferenceReadExecution, crate::SkillReferenceReadError> {
        let now = OffsetDateTime::now_utc();
        let validated_read = request.validate()?;
        let state = self
            .deps
            .session_skill_state
            .get_state(validated_read.session_id(), now)
            .await
            .map_err(|_| crate::SkillReferenceReadError::new("skill.reference_unavailable"))?;
        let attachment = state
            .active_attachments
            .iter()
            .find(|item| {
                item.skill_identity.stable_skill_name.as_str()
                    == validated_read.skill_name().as_str()
            })
            .ok_or_else(|| crate::SkillReferenceReadError::new("skill.reference_not_allowed"))?;
        let preview_req = PreviewSkillForSessionRequest {
            session_id: validated_read.session_id().0.to_string(),
            skill_name: validated_read.skill_name().as_str().to_owned(),
            intent_summary: None,
        }
        .validate()
        .map_err(|_| crate::SkillReferenceReadError::new("skill.reference_invalid_request"))?;
        let current = self
            .evaluate_current_skill_for_session_version(
                &preview_req,
                attachment.skill_identity.identity_version,
            )
            .await
            .map_err(|err| match err.kind() {
                SkillPreviewServiceErrorKind::NotFound => {
                    crate::SkillReferenceReadError::new("skill.reference_not_allowed")
                }
                SkillPreviewServiceErrorKind::InvalidArgument => {
                    crate::SkillReferenceReadError::new("skill.reference_invalid_request")
                }
                SkillPreviewServiceErrorKind::ScopeMismatch => {
                    crate::SkillReferenceReadError::new("skill.reference_not_allowed")
                }
                SkillPreviewServiceErrorKind::Unavailable
                | SkillPreviewServiceErrorKind::Internal => {
                    crate::SkillReferenceReadError::new("skill.reference_unavailable")
                }
            })?;
        let current_identity = current
            .snapshot
            .content_identity()
            .proposal_identity()
            .map_err(|_| crate::SkillReferenceReadError::new("skill.reference_unavailable"))?;
        if !current_identity.same_binding(&attachment.skill_identity) {
            return Err(crate::SkillReferenceReadError::new(
                "skill.reference_not_allowed",
            ));
        }
        crate::extensions::skill_reference_reader::read_skill_reference_with_catalog(
            self.deps.catalog.as_ref(),
            &current.package,
            current.snapshot.posture().clone(),
            current.disabled,
            &validated_read,
            now,
        )
        .await
    }

    pub(crate) async fn evaluate_current_skill_for_session(
        &self,
        request: &ValidatedPreviewSkillForSessionRequest,
    ) -> Result<CurrentSkillValidation, SkillPreviewServiceError> {
        self.evaluate_current_skill_for_session_version(request, 2)
            .await
    }

    async fn evaluate_current_skill_for_session_version(
        &self,
        request: &ValidatedPreviewSkillForSessionRequest,
        identity_version: u32,
    ) -> Result<CurrentSkillValidation, SkillPreviewServiceError> {
        let session = self
            .deps
            .sessions
            .get_session(request.session_id())
            .await
            .map_err(|_| preview_unavailable("skill.preview.session_unavailable"))?
            .ok_or_else(|| {
                SkillPreviewServiceError::new(
                    SkillPreviewServiceErrorKind::NotFound,
                    "skill.preview.session_not_found",
                )
            })?;
        let snapshot = self.load_skill_evaluation_snapshot(&session).await?;
        self.evaluate_skill_in_snapshot(request, identity_version, &session, &snapshot, true)
            .await
    }

    async fn load_skill_evaluation_snapshot(
        &self,
        session: &SessionRecord,
    ) -> Result<SkillEvaluationSnapshot, SkillPreviewServiceError> {
        self.load_skill_evaluation_snapshot_with_refresh(session, false)
            .await
    }

    pub(super) async fn exclusive_group_map_for_session(
        &self,
        session: &SessionRecord,
    ) -> Result<BTreeMap<String, String>, SkillPreviewServiceError> {
        let evaluation = self.load_skill_evaluation_snapshot(session).await?;
        Ok(evaluation
            .packages
            .packages
            .iter()
            .filter_map(|package| {
                package
                    .conditions
                    .exclusive_group
                    .clone()
                    .map(|group| (package.metadata.name.clone(), group))
            })
            .collect())
    }

    async fn load_skill_evaluation_snapshot_with_refresh(
        &self,
        session: &SessionRecord,
        refresh: bool,
    ) -> Result<SkillEvaluationSnapshot, SkillPreviewServiceError> {
        let workspace_id = WorkspaceId(session.workspace_id.clone());
        let evaluation = self
            .load_workspace_skill_evaluation(&workspace_id, refresh)
            .await?;
        if evaluation.catalog.scope().to_metadata().workspace_id() != session.workspace_id {
            return Err(SkillPreviewServiceError::new(
                SkillPreviewServiceErrorKind::ScopeMismatch,
                "skill.preview.scope_mismatch",
            ));
        }
        Ok(evaluation)
    }

    async fn load_workspace_skill_evaluation(
        &self,
        workspace_id: &WorkspaceId,
        refresh: bool,
    ) -> Result<SkillEvaluationSnapshot, SkillPreviewServiceError> {
        let unavailable = |_| preview_unavailable("skill.preview.catalog_unavailable");
        let packages = self
            .deps
            .catalog
            .load_skill_evaluation_snapshot()
            .await
            .map_err(unavailable)?;
        let tools = self
            .skill_visible_tools()
            .await
            .map_err(|_| preview_unavailable("skill.preview.readiness_unavailable"))?;
        let package_states = self
            .deps
            .package_state
            .list_skill_package_states(workspace_id)
            .await
            .map_err(unavailable)?;
        let disabled_names = package_states
            .iter()
            .filter(|state| state.runtime_state == SkillPackageRuntimeState::Disabled)
            .map(|state| state.skill_name.clone())
            .collect();
        let catalog = self
            .list_skill_catalog_with_evaluation_for_workspace(
                workspace_id,
                ListSkillCatalogRequest { refresh },
                Some(&packages),
                Some(&tools),
                Some(package_states),
            )
            .await
            .map_err(unavailable)?;
        Ok(SkillEvaluationSnapshot {
            catalog,
            packages,
            disabled_names,
            tools,
        })
    }

    async fn evaluate_skill_in_snapshot(
        &self,
        request: &ValidatedPreviewSkillForSessionRequest,
        identity_version: u32,
        session: &SessionRecord,
        evaluation: &SkillEvaluationSnapshot,
        include_executable_metadata: bool,
    ) -> Result<CurrentSkillValidation, SkillPreviewServiceError> {
        let catalog = &evaluation.catalog;
        let catalog_entry = catalog
            .entries()
            .iter()
            .find(|entry| entry.identity().stable_name() == request.skill_name().as_str())
            .cloned()
            .ok_or_else(|| {
                SkillPreviewServiceError::new(
                    SkillPreviewServiceErrorKind::NotFound,
                    "skill.preview.skill_not_found",
                )
            })?;
        let package = evaluation
            .packages
            .packages
            .iter()
            .find(|package| {
                package.metadata.name == catalog_entry.identity().stable_name()
                    && package.source.kind == *catalog_entry.identity().source_kind()
                    && package.source.root_label == catalog_entry.identity().root_label()
                    && package.source.relative_package_path.as_deref()
                        == catalog_entry.identity().relative_package_path()
            })
            .or_else(|| {
                evaluation
                    .packages
                    .packages
                    .iter()
                    .find(|package| package.metadata.name == request.skill_name().as_str())
            })
            .cloned()
            .ok_or_else(|| {
                SkillPreviewServiceError::new(
                    SkillPreviewServiceErrorKind::NotFound,
                    "skill.preview.skill_not_found",
                )
            })?;
        let disabled = evaluation
            .disabled_names
            .iter()
            .any(|name| name == request.skill_name().as_str());
        let environment =
            crate::extensions::skill_admission::current_skill_environment(&evaluation.tools);
        let attachment_decision = crate::extensions::skill_admission::evaluate_skill_admission(
            &package,
            &environment,
            &SkillAttachmentPolicy {
                disabled_skill_names: evaluation.disabled_names.clone(),
            },
        )
        .decision;
        let budget_projection = project_skill_preview_budget(&package);
        let executable_source = if include_executable_metadata {
            self.deps
                .catalog
                .list_local_executable_sources()
                .await
                .map_err(|_| preview_unavailable("skill.preview.executable_metadata_unavailable"))?
                .into_iter()
                .find(|source| {
                    source.source_kind == zen_agent_domain::ExecutableSourceKind::SkillPackageLocal
                        && source.source_id == request.skill_name().as_str()
                })
        } else {
            None
        };
        let snapshot = build_skill_preview_snapshot(SkillPreviewBuildInput {
            identity_version,
            source_root_identity: evaluation
                .packages
                .source_identities
                .iter()
                .find(|(kind, _)| kind == &package.source.kind)
                .map(|(_, identity)| identity.clone())
                .ok_or_else(|| preview_unavailable("skill.preview.source_unavailable"))?,
            request: request.clone(),
            catalog_scope_fingerprint: catalog.scope().opaque_fingerprint(),
            catalog_generated_at: catalog.generated_at(),
            catalog_entry,
            package: package.clone(),
            lifecycle_version_id: None,
            attachment_decision,
            budget_projection,
            executable_source,
            match_reason_codes: Vec::new(),
        })
        .map_err(|error| {
            tracing::warn!(
                skill = %request.skill_name().as_str(),
                reason = %error,
                "skill preview projection failed"
            );
            SkillPreviewServiceError::new(
                SkillPreviewServiceErrorKind::Internal,
                "skill.preview.unsafe_projection",
            )
        })?;
        Ok(CurrentSkillValidation {
            session: session.clone(),
            snapshot,
            package,
            disabled,
        })
    }

    pub(crate) async fn explain_skill_catalog(
        &self,
        request: ExplainSkillCatalogRequest,
    ) -> Result<SkillCatalogExplainSnapshot> {
        let skill_name = request.skill_name.clone();
        let projection = self
            .list_skill_catalog(ListSkillCatalogRequest {
                refresh: request.refresh,
            })
            .await?;
        let entry = projection
            .entries()
            .iter()
            .find(|entry| entry.identity().stable_name() == skill_name)
            .cloned()
            .ok_or_else(|| anyhow!("skill catalog entry not found: {skill_name}"))?;
        Ok(SkillCatalogExplainSnapshot::new(
            projection.scope().clone(),
            projection.generated_at(),
            entry,
        ))
    }
    pub(crate) async fn list_skill_packages(&self) -> Result<Vec<SkillPackageSummarySnapshot>> {
        let workspace_id = operator_workspace_id();
        let states = state_records_by_skill_name(
            self.deps
                .package_state
                .list_skill_package_states(&workspace_id)
                .await?,
        );
        let packages = self.deps.catalog.list_skill_packages().await?;
        let authoring_by_skill = authoring_diagnostics_by_skill_name(
            self.deps.catalog.list_skill_authoring_diagnostics().await?,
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

    pub(crate) async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<RemoteRegistryRefreshSnapshot> {
        let sources = self.deps.catalog.list_remote_registry_sources().await?;
        let source = sources
            .into_iter()
            .find(|source| source.registry_id == registry_id)
            .ok_or_else(|| anyhow!("remote registry source not found"))?;
        let outcome = self
            .remote_registry_catalog_store()?
            .refresh_registry_catalog(RemoteRegistryRefreshRequest { source })
            .await?;
        let evidence = self
            .remote_registry_evidence_store()?
            .record_remote_registry_refresh_evidence(outcome.evidence)
            .await?;
        Ok(build_remote_registry_refresh_snapshot(evidence))
    }

    pub(crate) async fn list_remote_registries(
        &self,
    ) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        let sources = self.deps.catalog.list_remote_registry_sources().await?;
        let evidence_store = self.deps.remote_registry_evidence.as_deref();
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

    pub(crate) async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        Ok(self
            .list_remote_registries()
            .await?
            .into_iter()
            .find(|registry| registry.registry_id == registry_id))
    }

    pub(crate) async fn list_remote_catalog_entries(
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

    pub(crate) async fn inspect_remote_catalog_entry(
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

    pub(crate) async fn open_remote_registry_install_review(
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

    pub(crate) async fn approve_remote_registry_install_review(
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

    pub(crate) async fn reject_remote_registry_install_review(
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

    pub(crate) async fn list_remote_registry_staged_proposals(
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

    pub(crate) async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageInspectSnapshot> {
        let package = self.require_skill_package(&skill_name).await?;
        let state = self.skill_package_state_snapshot(&skill_name).await?;
        let authoring = self
            .deps
            .catalog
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

    pub(crate) async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> Result<SkillPackageFileViewSnapshot> {
        self.require_skill_package(&skill_name).await?;
        let view = self
            .deps
            .catalog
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

    pub(crate) async fn disable_skill_package(
        &self,
        skill_name: String,
        disabled_reason: Option<String>,
    ) -> Result<SkillPackageStateSnapshot> {
        self.set_skill_package_state(
            skill_name,
            SkillPackageRuntimeState::Disabled,
            disabled_reason,
        )
        .await
    }

    pub(crate) async fn enable_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageStateSnapshot> {
        self.set_skill_package_state(skill_name, SkillPackageRuntimeState::Enabled, None)
            .await
    }

    pub(crate) async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageExplanationSnapshot> {
        let package = self.require_skill_package(&skill_name).await?;
        let state = self.skill_package_state_snapshot(&skill_name).await?;
        let env =
            build_skill_runtime_environment(self.deps.tools.as_ref(), self.deps.catalog.as_ref())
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

    pub(crate) async fn inspect_skill_package_readiness(
        &self,
    ) -> Result<SkillPackageReadinessSnapshot> {
        let workspace_id = operator_workspace_id();
        let states = state_records_by_skill_name(
            self.deps
                .package_state
                .list_skill_package_states(&workspace_id)
                .await?,
        );
        let packages = self.deps.catalog.list_skill_packages().await?;
        let env =
            build_skill_runtime_environment(self.deps.tools.as_ref(), self.deps.catalog.as_ref())
                .await?;

        Ok(build_skill_package_readiness_snapshot(
            packages, states, &env,
        ))
    }

    pub(crate) async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        let workspace_id = operator_workspace_id();
        let states = state_records_by_skill_name(
            self.deps
                .package_state
                .list_skill_package_states(&workspace_id)
                .await?,
        );
        let sources = overlay_skill_package_state_on_executable_sources(
            self.deps.catalog.list_local_executable_sources().await?,
            &states,
        );
        let input = build_local_executable_sources_readiness_input(sources);
        Ok(vec![
            build_local_executable_sources_readiness_check(input.clone()),
            build_local_plugin_executable_readiness_check(input.clone()),
            build_skill_executable_readiness_check(input),
        ])
    }

    pub(crate) async fn inspect_extension_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        let mut checks = self
            .inspect_local_executable_source_readiness_checks()
            .await?;
        let skill_package_readiness = self.inspect_skill_package_readiness().await?;
        checks.push(build_skill_package_catalog_readiness_check(
            SkillPackageReadinessCheckInput {
                package_count: skill_package_readiness.total_count,
                disabled_count: skill_package_readiness.disabled_count,
                setup_needed_count: skill_package_readiness.setup_needed_count,
                blocked_count: skill_package_readiness.blocked_count,
                script_warning_count: skill_package_readiness.script_warning_count,
                reason_codes: skill_package_readiness.reason_codes,
                evidence_json: skill_package_readiness.evidence_json,
            },
        ));
        Ok(checks)
    }

    pub(crate) async fn inspect_static_external_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        let mut trust_sources = vec![self.provider_trust_readiness_source().await?];
        let mcp_static_input = self.load_mcp_static_readiness_input().await?;
        trust_sources.extend(mcp_static_input.trust_sources.clone());
        let registry_static_input = self.load_registry_static_readiness_input().await?;

        Ok(vec![
            build_mcp_static_readiness_check(mcp_static_input),
            build_registry_static_readiness_check(registry_static_input),
            build_external_source_trust_readiness_check(
                build_external_source_trust_readiness_input(trust_sources),
            ),
        ])
    }

    pub(crate) async fn inspect_tool_diagnostics_evidence(
        &self,
        mut mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<(
        McpRuntimeDiagnosticsInput,
        Vec<LocalExecutableSourceSnapshot>,
        Vec<ExecutableSourceLifecycleEvidence>,
    )> {
        let executable_sources = self.deps.catalog.list_local_executable_sources().await?;
        let workspace_id = build_bootstrap_workspace();
        if let Some(store) = self.deps.mcp_operator_store.as_ref() {
            for config in &self.mcp_operator_config_catalog().configs {
                if let Some(evidence) = store
                    .latest_mcp_server_check_evidence(&workspace_id, &config.server_id)
                    .await?
                {
                    mcp_evidence.latest_server_checks.push(evidence);
                }
            }
        }
        let executable_lifecycle_evidence =
            if let Some(store) = self.deps.executable_source_lifecycle.as_ref() {
                store
                    .list_executable_source_lifecycle_evidence(ExecutableSourceLifecycleQuery {
                        workspace_id,
                        source_kind: None,
                        source_id: None,
                        limit: 500,
                    })
                    .await?
            } else {
                Vec::new()
            };

        Ok((
            mcp_evidence,
            executable_sources,
            executable_lifecycle_evidence,
        ))
    }

    async fn load_mcp_static_readiness_input(&self) -> Result<McpStaticReadinessInput> {
        let mcp_dir = self.deps.workspace_root.join(".zen-agent").join("mcp");
        match zen_agent_adapters::load_mcp_server_configs_from_dir(&mcp_dir) {
            Ok(report) => {
                let mut trust_sources = Vec::new();
                let mut servers = Vec::new();
                for config in &report.configs {
                    let source_id = ExternalSourceId::new(format!("mcp.{}", config.server_id))?;
                    let requested_transport = match config.transport.as_str() {
                        "stdio" => SourceTransport::Stdio,
                        "http" => SourceTransport::Http,
                        "sse" => SourceTransport::Sse,
                        _ => SourceTransport::Stdio,
                    };
                    let trust_source = self
                        .mcp_trust_readiness_source(source_id, requested_transport)
                        .await?;
                    let mut server = build_mcp_server_static_readiness_input(
                        McpServerStaticReadinessConfigInput {
                            server_id: config.server_id.clone(),
                            display_name: config.display_name.clone(),
                            enabled: config.enabled,
                            transport: config.transport.clone(),
                            read_only: config.read_only,
                            startup_policy: config.startup_policy.clone(),
                            env_keys: config.env_keys.clone(),
                            credential_refs: config
                                .header_bindings
                                .iter()
                                .map(|binding| binding.credential_ref.clone())
                                .collect(),
                            allowed_tool_name_prefixes: config.allowed_tool_name_prefixes.clone(),
                            allowed_resource_uri_prefixes: config
                                .allowed_resource_uri_prefixes
                                .clone(),
                        },
                        &trust_source,
                    );
                    if let Some(authorization) = self
                        .mcp_authorization_lifecycle_for_loaded_config(config)
                        .await?
                    {
                        server.authorization_state = Some(authorization.state.as_str().to_owned());
                        server.authorization_reason_code = authorization.reason_code;
                        server.authorization_expiry =
                            Some(authorization.expiry.as_str().to_owned());
                        server.authorization_redaction_marker =
                            Some(authorization.redaction_marker);
                        server.next_action = authorization.next_action;
                    }
                    servers.push(server);
                    trust_sources.push(trust_source);
                }
                for error in &report.errors {
                    servers.push(build_invalid_mcp_server_static_readiness_input(
                        McpServerStaticReadinessErrorInput {
                            file_name: error.file_name.clone(),
                            reason_code: error.reason_code.clone(),
                            message: error.message.clone(),
                        },
                    ));
                }
                let mut next_actions: Vec<String> = report
                    .errors
                    .iter()
                    .map(|error| {
                        format!(
                            "Fix invalid MCP config {}: {}",
                            error.file_name, error.message
                        )
                    })
                    .collect();
                next_actions.extend(
                    servers
                        .iter()
                        .filter_map(|server| server.next_action.clone()),
                );
                next_actions.sort();
                next_actions.dedup();
                Ok(McpStaticReadinessInput {
                    config_count: report.configs.len() + report.errors.len(),
                    enabled_count: report
                        .configs
                        .iter()
                        .filter(|config| config.enabled)
                        .count(),
                    invalid_count: report.errors.len(),
                    conflict_count: 0,
                    server_states: servers
                        .iter()
                        .map(|server| format!("{}:{}", server.server_id, server.state))
                        .collect(),
                    next_actions,
                    trust_sources,
                    servers,
                    conflict_owners: Vec::new(),
                })
            }
            Err(error) => Ok(McpStaticReadinessInput {
                config_count: 0,
                enabled_count: 0,
                invalid_count: 1,
                conflict_count: 0,
                server_states: vec!["mcp_config_loader:blocked".to_owned()],
                next_actions: vec![format!("Fix MCP config directory access: {error}")],
                trust_sources: Vec::new(),
                servers: Vec::new(),
                conflict_owners: Vec::new(),
            }),
        }
    }

    async fn load_registry_static_readiness_input(&self) -> Result<RegistryStaticReadinessInput> {
        let configs = self.deps.catalog.list_remote_registry_sources().await?;
        let mut sources = Vec::with_capacity(configs.len());
        for config in &configs {
            let latest_refresh = if let Some(store) = self.deps.remote_registry_evidence.as_deref()
            {
                store
                    .latest_remote_registry_refresh_evidence(&config.registry_id)
                    .await?
            } else {
                None
            };
            sources.push(RegistryStaticReadinessSourceInput {
                registry_id: config.registry_id.clone(),
                display_name: config.display_name.clone(),
                transport: config.transport.as_str().to_owned(),
                enabled: config.enabled,
                state: if config.enabled {
                    "configured".to_owned()
                } else {
                    "disabled".to_owned()
                },
                reason_code: "remote_registry.entry.review_required".to_owned(),
                trust_policy_ref: config.trust_policy_ref.clone(),
                trust_state: "needs_review".to_owned(),
                credential_refs: config.credential_ref.clone().into_iter().collect(),
                index_url_summary: summarize_registry_index_url(&config.index_url),
                network_egress_allowed: config.network_egress_allowed,
                latest_refresh_reason_code: latest_refresh
                    .as_ref()
                    .map(|evidence| evidence.reason_code.clone()),
                latest_refresh_entry_count: latest_refresh
                    .as_ref()
                    .map(|evidence| evidence.entry_count),
                latest_refresh_blocked_entry_count: latest_refresh
                    .as_ref()
                    .map(|evidence| evidence.blocked_entry_count),
                latest_refresh_degraded_entry_count: latest_refresh
                    .as_ref()
                    .map(|evidence| evidence.degraded_entry_count),
                next_action: config
                    .enabled
                    .then(|| "Review registry policy before refresh.".to_owned()),
            });
        }

        Ok(RegistryStaticReadinessInput {
            source_count: configs.len(),
            invalid_count: 0,
            trust_blocked_count: 0,
            credential_missing_count: configs
                .iter()
                .filter(|config| config.credential_ref.is_none())
                .count(),
            sources,
        })
    }

    async fn provider_trust_readiness_source(
        &self,
    ) -> Result<crate::readiness::workflow::ExternalSourceTrustReadinessSourceInput> {
        self.trust_readiness_source(ExternalSourceTrustRequirement {
            source_kind: ExternalSourceKind::Provider,
            source_id: ExternalSourceId::new("provider.default")?,
            requested_credential_scope: Some(CredentialScope::Provider),
            requested_transport: Some(SourceTransport::Local),
        })
        .await
    }

    async fn mcp_trust_readiness_source(
        &self,
        source_id: ExternalSourceId,
        transport: SourceTransport,
    ) -> Result<crate::readiness::workflow::ExternalSourceTrustReadinessSourceInput> {
        self.trust_readiness_source(ExternalSourceTrustRequirement {
            source_kind: ExternalSourceKind::Mcp,
            source_id,
            requested_credential_scope: Some(CredentialScope::Mcp),
            requested_transport: Some(transport),
        })
        .await
    }

    async fn trust_readiness_source(
        &self,
        requirement: ExternalSourceTrustRequirement,
    ) -> Result<crate::readiness::workflow::ExternalSourceTrustReadinessSourceInput> {
        let policy = if let Some(store) = self.deps.external_source_trust_policy.as_deref() {
            store
                .get_trust_policy_for_source(requirement.source_kind, &requirement.source_id)
                .await?
        } else {
            None
        };
        Ok(build_trust_readiness_source(requirement, policy.as_ref()))
    }

    pub(crate) async fn inspect_skill_readiness_with_resolution(
        &self,
        workspace_id: &str,
        skill_names: &[String],
        visible_tools: Vec<ToolSpec>,
        mut policy: SkillAttachmentPolicy,
    ) -> Result<(ReadinessCheckSnapshot, SkillAttachmentResolution)> {
        let mut missing_skill_names = Vec::new();
        let mut present_skill_names = Vec::new();
        for skill_name in skill_names {
            if self
                .deps
                .catalog
                .get_skill_package(skill_name)
                .await?
                .is_some()
            {
                present_skill_names.push(skill_name.clone());
            } else {
                missing_skill_names.push(skill_name.clone());
            }
        }

        for disabled in self
            .deps
            .package_state
            .list_disabled_skill_names(&WorkspaceId(workspace_id.to_owned()))
            .await?
        {
            if !policy
                .disabled_skill_names
                .iter()
                .any(|existing| existing == &disabled)
            {
                policy.disabled_skill_names.push(disabled);
            }
        }

        let resolution = if present_skill_names.is_empty() {
            SkillAttachmentResolution::default()
        } else {
            let env = build_skill_runtime_environment_from_tools(
                visible_tools,
                self.deps.catalog.as_ref(),
            )
            .await?;
            resolve_skill_attachments_with_environment(
                &present_skill_names,
                self.deps.catalog.as_ref(),
                self.deps.skill_registry.as_ref(),
                policy,
                env,
            )
            .await?
        };

        let input = SkillReadinessInput {
            requested_skill_names: skill_names.to_vec(),
            attached_skill_names: resolution
                .attached
                .iter()
                .filter(|attachment| {
                    present_skill_names
                        .iter()
                        .any(|name| name == &attachment.skill_name)
                })
                .map(|attachment| attachment.skill_name.clone())
                .collect(),
            skipped: resolution
                .skipped
                .iter()
                .map(|skip| SkillReadinessSkip {
                    skill_name: skip.skill_name.clone(),
                    reason_code: skip.reason_code.clone(),
                    reason: skip.reason.clone(),
                })
                .collect(),
            missing_skill_names,
        };
        let resolution_for_prompt = if input.missing_skill_names.is_empty() {
            resolution
        } else {
            SkillAttachmentResolution::default()
        };

        Ok((build_skill_readiness_check(input), resolution_for_prompt))
    }

    pub(crate) async fn list_executable_source_lifecycles(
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

    pub(crate) async fn inspect_executable_source_lifecycle(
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

    pub(crate) async fn enable_executable_source(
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

    pub(crate) async fn disable_executable_source(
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

    pub(crate) async fn degrade_executable_source(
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

    pub(crate) async fn recover_executable_source(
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

    pub(crate) async fn record_executable_source_rollback_evidence(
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

    fn remote_registry_review_store(&self) -> Result<&dyn RemoteRegistryReviewStorePort> {
        self.deps
            .remote_registry_review
            .as_deref()
            .ok_or_else(|| anyhow!("remote registry review store is not configured"))
    }

    fn remote_registry_catalog_store(&self) -> Result<&dyn RemoteRegistryCatalogPort> {
        self.deps
            .remote_registry_catalog
            .as_deref()
            .ok_or_else(|| anyhow!("remote registry catalog adapter not configured"))
    }

    fn remote_registry_evidence_store(&self) -> Result<&dyn RemoteRegistryEvidenceStorePort> {
        self.deps
            .remote_registry_evidence
            .as_deref()
            .ok_or_else(|| anyhow!("remote registry evidence store not configured"))
    }

    fn executable_lifecycle_store(&self) -> Result<&dyn ExecutableSourceLifecycleStorePort> {
        self.deps
            .executable_source_lifecycle
            .as_deref()
            .ok_or_else(|| anyhow!("executable source lifecycle store is not configured"))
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
            self.deps
                .package_state
                .list_skill_package_states(&workspace_id)
                .await?,
        );
        Ok(overlay_skill_package_state_on_executable_sources(
            self.deps.catalog.list_local_executable_sources().await?,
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
        let Some(store) = self.deps.executable_source_lifecycle.as_deref() else {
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
        let mut latest_by_source: BTreeMap<
            (String, String),
            zen_agent_domain::ExecutableSourceLifecycleEvidence,
        > = BTreeMap::new();
        for item in evidence {
            let key = (item.source_kind.clone(), item.source_id.clone());
            match latest_by_source.get(&key) {
                Some(existing) if existing.recorded_at >= item.recorded_at => {}
                _ => {
                    latest_by_source.insert(key, item);
                }
            }
        }
        Ok(overlay_executable_lifecycle_on_sources(
            sources,
            &latest_by_source,
        ))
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
        self.deps
            .package_state
            .upsert_skill_package_state(record)
            .await?;
        self.deps
            .skill_catalog_cache
            .invalidate_workspace(&operator_workspace_id());
        self.skill_package_state_snapshot(&skill_name).await
    }

    async fn load_skill_versions_for_entries(
        &self,
        entries: &[zen_agent_domain::SkillRegistryEntry],
    ) -> Result<Vec<zen_agent_domain::SkillVersion>> {
        let mut versions = Vec::new();
        for entry in entries {
            versions.extend(
                self.deps
                    .skill_registry
                    .list_skill_versions(&entry.skill_registry_entry_id)
                    .await?,
            );
        }
        Ok(versions)
    }
    async fn latest_remote_registry_evidence(
        &self,
        registry_id: &str,
    ) -> Result<RemoteRegistryRefreshEvidence> {
        self.deps
            .remote_registry_evidence
            .as_deref()
            .ok_or_else(|| anyhow!("remote registry evidence store is not configured"))?
            .latest_remote_registry_refresh_evidence(registry_id)
            .await?
            .ok_or_else(|| {
                anyhow!(
                    "remote registry has no cached refresh evidence; run explicit refresh first"
                )
            })
    }

    async fn require_skill_package(
        &self,
        skill_name: &str,
    ) -> Result<zen_agent_domain::SkillPackageDescriptor> {
        self.deps
            .catalog
            .get_skill_package(skill_name)
            .await?
            .ok_or_else(|| anyhow!("skill package not found: {skill_name}"))
    }

    async fn skill_package_state_snapshot(
        &self,
        skill_name: &str,
    ) -> Result<SkillPackageStateSnapshot> {
        let record = self
            .deps
            .package_state
            .get_skill_package_state(&operator_workspace_id(), skill_name)
            .await?;
        Ok(build_skill_package_state_snapshot(record, skill_name))
    }
}

impl crate::app::contracts::ExtensionDiagnosticsReader for ExtensionService {}

#[async_trait]
impl ReadinessExtensionReader for ExtensionService {
    async fn inspect_extension_readiness_checks(&self) -> Result<Vec<ReadinessCheckSnapshot>> {
        ExtensionService::inspect_extension_readiness_checks(self).await
    }

    async fn inspect_static_external_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        ExtensionService::inspect_static_external_readiness_checks(self).await
    }
}

#[async_trait]
impl ToolDiagnosticsEvidenceReader for ExtensionService {
    async fn inspect_tool_diagnostics_evidence(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<(
        McpRuntimeDiagnosticsInput,
        Vec<LocalExecutableSourceSnapshot>,
        Vec<ExecutableSourceLifecycleEvidence>,
    )> {
        ExtensionService::inspect_tool_diagnostics_evidence(self, mcp_evidence).await
    }
}

#[async_trait]
impl McpCatalogRegistryReader for ExtensionService {
    fn mcp_catalog_projection_enabled(&self) -> bool {
        self.deps.mcp_operator_store.is_some()
            && !self.mcp_operator_config_catalog().configs.is_empty()
    }

    async fn project_current_mcp_registry_tools(&self) -> Result<McpSnapshotRegistryProjection> {
        ExtensionService::project_current_mcp_registry_tools(self).await
    }

    async fn trusted_stdio_configs(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Vec<(McpOperatorConfigInput, String)>> {
        let mut configs = Vec::new();
        for config in &self.mcp_operator_config_catalog().configs {
            if self.deps.team_enforced && !config.read_only {
                continue;
            }
            if config.transport != "stdio"
                || !self.mcp_server_effective_enabled(workspace, config).await?
            {
                continue;
            }
            if self.mcp_check_trust_block_reason(config).await?.is_some() {
                continue;
            }
            if let Some(policy) = self.mcp_trust_policy_for_config(config).await? {
                if !policy.allow_local_process
                    || !policy
                        .allowed_transports
                        .contains(&zen_agent_domain::SourceTransport::Stdio)
                {
                    continue;
                }
                configs.push((config.clone(), serde_json::to_string(&policy)?));
            }
        }
        Ok(configs)
    }

    async fn trusted_remote_configs(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Vec<(McpOperatorConfigInput, String)>> {
        let mut configs = Vec::new();
        for config in &self.mcp_operator_config_catalog().configs {
            if self.deps.team_enforced && !config.read_only {
                continue;
            }
            if !is_remote_mcp_transport(&config.transport)
                || !self.mcp_server_effective_enabled(workspace, config).await?
            {
                continue;
            }
            if self.mcp_check_trust_block_reason(config).await?.is_some() {
                continue;
            }
            if let Some(policy) = self.mcp_trust_policy_for_config(config).await? {
                let required_transport = if config.transport == "sse" {
                    zen_agent_domain::SourceTransport::Sse
                } else {
                    zen_agent_domain::SourceTransport::Http
                };
                if !policy.allow_network_egress
                    || !policy.allowed_transports.contains(&required_transport)
                {
                    continue;
                }
                configs.push((config.clone(), serde_json::to_string(&policy)?));
            }
        }
        Ok(configs)
    }

    async fn mcp_operator_config_for_runtime(
        &self,
        server_id: &str,
    ) -> Result<Option<McpOperatorConfigInput>> {
        Ok(self.mcp_operator_config(server_id))
    }

    async fn mcp_server_enabled_for_runtime(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<bool> {
        self.mcp_server_effective_enabled(&operator_workspace_id(), config)
            .await
    }

    async fn mcp_stdio_trust_policy_for_runtime(
        &self,
        server_id: &str,
    ) -> Result<Option<zen_agent_domain::ExternalSourceTrustPolicy>> {
        let Some(config) = self.mcp_operator_config(server_id) else {
            return Ok(None);
        };
        self.mcp_trust_policy_for_config(&config).await
    }

    async fn record_approved_stdio_catalog_snapshot(
        &self,
        config: &McpOperatorConfigInput,
        raw_tools: Vec<zen_agent_ports::McpToolDescriptor>,
    ) -> Result<()> {
        ExtensionService::persist_approved_stdio_catalog_snapshot(self, config, raw_tools).await
    }
}

fn revision_for_package_states(records: &[SkillPackageStateRecord]) -> String {
    let mut records = records.to_vec();
    records.sort_by(|left, right| left.skill_name.cmp(&right.skill_name));
    let mut hasher = Sha256::new();
    for record in records {
        hasher.update(record.workspace_id.0.as_bytes());
        hasher.update(record.skill_name.as_bytes());
        hasher.update(format!("{:?}", record.runtime_state).as_bytes());
        if let Some(reason) = record.disabled_reason {
            hasher.update(reason.as_bytes());
        }
        hasher.update(record.updated_at.unix_timestamp_nanos().to_le_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

fn revision_for_lifecycle(
    entries: &[zen_agent_domain::SkillRegistryEntry],
    versions: &[zen_agent_domain::SkillVersion],
) -> String {
    let mut entry_refs = entries.iter().collect::<Vec<_>>();
    entry_refs.sort_by(|left, right| left.stable_name.cmp(&right.stable_name));
    let mut version_refs = versions.iter().collect::<Vec<_>>();
    version_refs.sort_by(|left, right| {
        left.skill_registry_entry_id
            .0
            .cmp(&right.skill_registry_entry_id.0)
            .then_with(|| left.version.cmp(&right.version))
            .then_with(|| left.skill_version_id.0.cmp(&right.skill_version_id.0))
    });
    let mut hasher = Sha256::new();
    for entry in entry_refs {
        hasher.update(entry.skill_registry_entry_id.0.as_bytes());
        hasher.update(entry.stable_name.as_bytes());
        hasher.update(entry.state.as_str().as_bytes());
        if let Some(active_version_id) = &entry.active_version_id {
            hasher.update(active_version_id.0.as_bytes());
        }
        hasher.update(entry.updated_at.unix_timestamp_nanos().to_le_bytes());
    }
    for version in version_refs {
        hasher.update(version.skill_registry_entry_id.0.as_bytes());
        hasher.update(version.skill_version_id.0.as_bytes());
        hasher.update(version.version.to_le_bytes());
        hasher.update(version.rollout_state.as_str().as_bytes());
        hasher.update(version.effectiveness.usage_count.to_le_bytes());
        hasher.update(version.effectiveness.successful_usage_count.to_le_bytes());
        hasher.update(version.effectiveness.failed_usage_count.to_le_bytes());
        hasher.update(
            version
                .effectiveness
                .operator_correction_count
                .to_le_bytes(),
        );
        hasher.update(version.updated_at.unix_timestamp_nanos().to_le_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

async fn runtime_readiness_revision(tools: &dyn ToolRegistryPort) -> Result<String> {
    let mut tool_specs = tools.list_tools(ToolSpecQuery::all()).await?;
    tool_specs.sort_by(|left, right| left.name.cmp(&right.name));
    let mut hasher = Sha256::new();
    for tool in tool_specs {
        hasher.update(tool.name.as_bytes());
        hasher.update(tool.toolset.as_bytes());
        hasher.update(format!("{:?}", tool.backend).as_bytes());
        hasher.update(format!("{:?}", tool.scope).as_bytes());
        hasher.update(format!("{:?}", tool.permission_level).as_bytes());
        hasher.update(format!("{:?}", tool.availability).as_bytes());
        hasher.update(format!("{:?}", tool.source).as_bytes());
        hasher.update(tool.default_compaction_rule.as_bytes());
        hasher.update([u8::from(tool.is_high_frequency)]);
        hasher.update([u8::from(tool.requires_approval_hint)]);
        hasher.update([u8::from(tool.concurrency_safe)]);
        for capability in tool.required_sandbox_capabilities {
            hasher.update(capability.as_bytes());
        }
    }
    let environment = crate::extensions::skill_admission::current_skill_environment(&[]);
    hasher.update(environment.platform.as_bytes());
    for name in environment.configured_environment_variables {
        hasher.update((name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}
fn operator_workspace_id() -> WorkspaceId {
    build_bootstrap_workspace()
}

fn preview_unavailable(reason_code: &'static str) -> SkillPreviewServiceError {
    SkillPreviewServiceError::new(SkillPreviewServiceErrorKind::Unavailable, reason_code)
}

fn preview_internal() -> SkillPreviewServiceError {
    SkillPreviewServiceError::new(
        SkillPreviewServiceErrorKind::Internal,
        "skill.preview.internal",
    )
}

fn resolution_source(
    source: crate::SessionSkillOperatorSource,
) -> zen_agent_domain::SkillAttachmentResolutionSource {
    match source {
        crate::SessionSkillOperatorSource::Cli => {
            zen_agent_domain::SkillAttachmentResolutionSource::OperatorCli
        }
        crate::SessionSkillOperatorSource::Tui => {
            zen_agent_domain::SkillAttachmentResolutionSource::OperatorTui
        }
        crate::SessionSkillOperatorSource::Api => {
            zen_agent_domain::SkillAttachmentResolutionSource::OperatorApi
        }
    }
}

#[async_trait]
impl SkillDiscoveryToolRuntime for ExtensionService {
    async fn recommend_skills_for_session(
        &self,
        input: SessionSkillRecommendationRequest,
    ) -> Result<SkillRecommendationExecution> {
        ExtensionService::recommend_skills_for_session(self, input).await
    }

    async fn preview_skill_for_session(
        &self,
        input: PreviewSkillForSessionRequest,
    ) -> Result<SkillPreviewExecution, SkillPreviewServiceError> {
        ExtensionService::preview_skill_for_session(self, input).await
    }

    async fn read_skill_reference_for_session(
        &self,
        input: crate::ReadSkillReferenceRequest,
    ) -> Result<crate::SkillReferenceReadExecution, crate::SkillReferenceReadError> {
        ExtensionService::read_skill_reference_for_session(self, input).await
    }

    async fn dynamic_skill_tool_availability(
        &self,
    ) -> Result<BTreeMap<String, zen_agent_domain::ToolAvailability>> {
        let sources = self
            .local_executable_sources_with_lifecycle_overlay()
            .await?;
        let mut availability = BTreeMap::new();
        for source in sources.into_iter().filter(|source| {
            source.source_kind == zen_agent_domain::ExecutableSourceKind::SkillPackageLocal
        }) {
            for tool in source.tools {
                let state = match tool.state {
                    zen_agent_domain::ExecutableSourceState::CatalogVisible => {
                        zen_agent_domain::ToolAvailability::Available
                    }
                    zen_agent_domain::ExecutableSourceState::Disabled => {
                        zen_agent_domain::ToolAvailability::Disabled
                    }
                    zen_agent_domain::ExecutableSourceState::Degraded => {
                        zen_agent_domain::ToolAvailability::Degraded
                    }
                    zen_agent_domain::ExecutableSourceState::SetupNeeded
                    | zen_agent_domain::ExecutableSourceState::ApprovalRequired => {
                        zen_agent_domain::ToolAvailability::SetupNeeded
                    }
                    _ => zen_agent_domain::ToolAvailability::Unavailable,
                };
                availability.insert(tool.normalized_tool_name, state);
            }
        }
        Ok(availability)
    }
}

fn authoring_diagnostics_by_skill_name(
    diagnostics: Vec<SkillAuthoringDiagnostics>,
) -> BTreeMap<String, SkillAuthoringDiagnosticsSnapshot> {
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

#[cfg(test)]
impl ExtensionService {
    pub(crate) fn poison_mcp_catalog_for_metadata_test(&self) {
        let catalog = self.deps.mcp_operator_config_catalog.clone();
        assert!(std::thread::spawn(move || {
            let _guard = catalog.write().unwrap();
            panic!("injected MCP catalog writer failure");
        })
        .join()
        .is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_recommend_skills_rejects_empty_query_and_inspect_missing_mcp_fails_closed(
    ) -> Result<()> {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| -> Result<()> {
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_stack_size(16 * 1024 * 1024)
                    .build()?
                    .block_on(Box::pin(async {
                        let app = crate::build_sqlite_zen_agent_app().await?;

                        let err = app
                            .extensions()
                            .recommend_skills(RecommendSkillsRequest {
                                prompt_preview: "   ".to_owned(),
                                session_id: None,
                                active_skill_names: Vec::new(),
                                limit: 3,
                            })
                            .await
                            .expect_err("blank recommend_skills query must fail");
                        assert!(
                            !err.to_string().is_empty(),
                            "error message must propagate to caller"
                        );

                        let err = app
                            .extensions()
                            .inspect_mcp_server_for_operator("missing-server-id".to_owned())
                            .await
                            .expect_err("missing mcp server must fail closed");
                        assert!(
                            err.to_string().contains("not found")
                                || err.to_string().contains("unknown")
                                || !err.to_string().is_empty(),
                            "missing server error must propagate"
                        );
                        Ok(())
                    }))
            })?
            .join()
            .expect("extensions behavior test panicked")
    }

    #[test]
    fn trusted_stdio_configs_excludes_write_servers_in_team_edition() -> Result<()> {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| -> Result<()> {
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_stack_size(16 * 1024 * 1024)
                    .build()?
                    .block_on(Box::pin(async {
                        let workspace = std::env::temp_dir().join(format!(
                            "zen-agent-trusted-stdio-team-{}",
                            uuid::Uuid::new_v4()
                        ));
                        std::fs::create_dir_all(&workspace)?;
                        let db_path = std::env::temp_dir().join(format!(
                            "zen-agent-trusted-stdio-team-{}.sqlite3",
                            uuid::Uuid::new_v4()
                        ));
                        let database_url = format!(
                            "sqlite://{}",
                            db_path.to_string_lossy().replace('\\', "/")
                        );
                        let store =
                            zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(
                                &db_path,
                                zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
                            )
                            .await?;
                        store
                            .upsert_trust_policy(
                                crate::app::test_support::stdio_mcp_trust_policy_for_test(
                                    "00000000-0000-0000-0000-000000000751",
                                    "mcp.doc_writer",
                                )?,
                            )
                            .await?;
                        let policy_path = std::env::temp_dir().join(format!(
                            "zen-agent-team-risk-policy-{}.toml",
                            uuid::Uuid::new_v4()
                        ));
                        std::fs::write(
                            &policy_path,
                            "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
                        )?;
                        let config = McpOperatorConfigInput {
                            server_id: "doc_writer".to_owned(),
                            display_name: "Workspace Doc Writer".to_owned(),
                            enabled: true,
                            transport: "stdio".to_owned(),
                            command: Some("bundles/doc-writer/server".to_owned()),
                            runtime_kind: None,
                            script_entrypoint: None,
                            runtime_resolution: None,
                            endpoint_url: None,
                            args: vec![],
                            working_dir: None,
                            env_keys: vec![],
                            credential_ref: None,
                            header_ref_names: vec![],
                            credential_env_keys: vec![],
                            timeout_secs: 5,
                            connect_timeout_secs: 2,
                            request_timeout_secs: 2,
                            tool_execution_timeout_secs: 30,
                            max_response_bytes: 65_536,
                            allow_localhost: false,
                            allow_insecure_http: false,
                            startup_policy: "manual".to_owned(),
                            allowed_tool_name_prefixes: vec![],
                            allowed_tool_names: vec!["read_doc".to_owned(), "write_doc".to_owned()],
                            allowed_mutation_tools: vec!["write_doc".to_owned()],
                            mutation_risk_class: Some("write_workspace".to_owned()),
                            mutation_scope: Some("docs/out".to_owned()),
                            mutation_grant_ttl_secs: 86_400,
                            mutation_max_input_bytes: 65_536,
                            mutation_max_output_bytes: 65_536,
                            allowed_resource_uri_prefixes: vec![],
                            read_only: false,
                            operator_attest_read_only: false,
                            trust_state: None,
                            oauth_registration: None,
                        };
                        let app = crate::RuntimeBuilder::sqlite_defaults()
                            .with_database_url(database_url)
                            .with_sqlite_runtime_state_store(store.clone())
                            .with_workspace_root(workspace)
                            .with_external_source_trust_policy_store(Arc::new(store.clone()))
                            .with_mcp_operator_store(Arc::new(store.clone()))
                            .with_mcp_tool_grant_store(Arc::new(store.clone()))
                            .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
                                configs: vec![config],
                                errors: vec![],
                            })
                            .with_team_enforced(true)
                            .with_team_risk_policy_path(policy_path)
                            .build()
                            .await?;
                        let trusted = app
                            .architecture()
                            .extensions_service()
                            .trusted_stdio_configs(&operator_workspace_id())
                            .await?;
                        assert!(trusted.is_empty());
                        Ok(())
                    }))
            })?
            .join()
            .expect("trusted_stdio_configs behavior test panicked")
    }

    #[test]
    fn extensions_domain_eliminates_runtime_architecture_pass_throughs_and_splits_submodules(
    ) -> Result<()> {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let comp = std::fs::read_to_string(
            manifest_dir.join("src/app/composition/extensions_memory_task_tool.rs"),
        )?;
        let boundary =
            std::fs::read_to_string(manifest_dir.join("src/app/boundaries/extensions.rs"))?;
        for forbidden in [
            "async fn list_extensions(",
            "async fn discover_mcp_registry(",
            "async fn inspect_mcp_registry_candidate(",
            "async fn approve_mcp_registry_candidate(",
            "async fn revoke_mcp_registry_candidate(",
            "async fn inspect_mcp_registry_draft(",
            "async fn apply_mcp_registry_draft(",
            "async fn load_skill_index_entries(",
            "async fn list_skill_catalog(",
            "async fn explain_skill_catalog(",
            "async fn create_skill_package(",
            "async fn check_skill_package(",
            "async fn dry_run_skill_package(",
            "async fn preview_skill_daily_plan(",
            "async fn recommend_skills(",
            "async fn get_session_skill_usage(",
            "async fn get_session_skill_state(",
            "async fn list_skill_packages(",
            "async fn list_mcp_servers_for_operator(",
            "async fn inspect_mcp_server_for_operator(",
            "async fn enable_mcp_server_for_operator(",
            "async fn disable_mcp_server_for_operator(",
            "async fn current_mcp_catalog_snapshot_for_operator(",
            "async fn refresh_remote_registry(",
            "async fn list_remote_registries(",
            "async fn inspect_remote_registry(",
            "async fn list_remote_catalog_entries(",
            "async fn inspect_remote_catalog_entry(",
            "async fn open_remote_registry_install_review(",
            "async fn approve_remote_registry_install_review(",
            "async fn reject_remote_registry_install_review(",
            "async fn list_remote_registry_staged_proposals(",
            "async fn inspect_skill_package(",
            "async fn view_skill_package_file(",
            "async fn disable_skill_package(",
            "async fn enable_skill_package(",
            "async fn explain_skill_package(",
            "async fn inspect_skill_package_readiness(",
            "async fn inspect_local_executable_source_readiness_checks(",
            "async fn list_executable_source_lifecycles(",
            "async fn inspect_executable_source_lifecycle(",
            "async fn enable_executable_source(",
            "async fn disable_executable_source(",
            "async fn degrade_executable_source(",
            "async fn recover_executable_source(",
            "async fn record_executable_source_rollback_evidence(",
        ] {
            assert!(
                !comp.contains(forbidden) && !boundary.contains(forbidden),
                "RuntimeArchitecture must not retain extensions pass-through: {forbidden}"
            );
        }

        // Cross-service coordinators must remain on RuntimeArchitecture.
        for retained in [
            "async fn prepare_skill_use(",
            "async fn confirm_skill_use(",
            "async fn preview_skill_for_session(",
            "async fn resolve_skill_attachment_proposal(",
            "async fn attach_session_skill_direct(",
            "async fn detach_session_skill(",
            "async fn check_mcp_server_for_operator(",
            "async fn read_mcp_resource_for_test(",
        ] {
            assert!(
                comp.contains(retained),
                "RuntimeArchitecture must keep cross-service coordinator: {retained}"
            );
        }

        // Pure reads are wired at construction. The runtime boundary now
        // contains only operations that coordinate multiple services.
        let runtime = std::fs::read_to_string(manifest_dir.join("src/app/runtime.rs"))?
            .split_whitespace()
            .collect::<String>();
        let facade = std::fs::read_to_string(manifest_dir.join("src/extensions/service.rs"))?
            .split_whitespace()
            .collect::<String>();
        assert!(
            runtime.contains("ExtensionsAppService::new(self.architecture().extensions_service(),"),
            "extensions facade must receive extensions_service()"
        );
        for query in ["get_session_skill_state", "list_mcp_servers_for_operator"] {
            assert!(
                facade.contains(&format!("self.service.{query}(")),
                "extensions facade must issue {query} directly on the service"
            );
        }

        for submodule in [
            "src/app/services/extensions/mcp_registry.rs",
            "src/app/services/extensions/mcp_operator.rs",
            "src/app/services/extensions/session_skills.rs",
        ] {
            let path = manifest_dir.join(submodule);
            let src = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("expected split submodule {}: {err}", path.display()));
            assert!(
                !src.contains("SqliteRuntimeStateStore"),
                "{submodule} must not depend on concrete SQLite store"
            );
        }
        Ok(())
    }
}
