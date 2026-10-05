mod skill_usage;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Instant,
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
    McpServerOperatorSnapshot, RemoteCatalogEntryManifestSnapshot, RemoteRegistryRefreshEvidence,
    RuntimeBootstrapEvidence, RuntimeCacheCleanupEvidence, RuntimeCacheEntrySnapshot,
    RuntimeCacheLifecycleReasonCode, RuntimeCachePruneProposal, RuntimeEventKind,
    RuntimeResolutionEvidence, RuntimeResolutionState, SessionRecord, SessionSkillAttachment,
    SessionSkillIdentityValue, SessionSkillMutationEventPayload, SessionSkillReasonCode,
    SkillAuthoringDiagnostics, SkillDiscoveryEventPayload, SkillPackageRuntimeState,
    SkillPackageStateRecord, SkillProposalEventPayload, SkillRecommendationPosture,
    SourceTransport, ToolSpec, WorkspaceId,
};
use zen_agent_ports::{
    ExecutableSourceLifecycleQuery, ExecutableSourceLifecycleStorePort, ExtensionCatalogPort,
    ExternalSourceTrustPolicyStorePort, McpAuthorizationStorePort, McpClientPort,
    McpCompareAndSwapDraftOutcome, McpCompareAndSwapDraftRequest, McpConfigStorePort,
    McpInitializeRequest, McpListResourcesRequest, McpListToolsRequest,
    McpOAuthDeviceAuthorizationStorePort, McpOperatorStorePort, McpReadResourceRequest,
    McpRegistryStorePort, RemoteRegistryCatalogPort, RemoteRegistryEvidenceStorePort,
    RemoteRegistryRefreshRequest, RemoteRegistryReviewStorePort, RemoteRegistryStagedProposalQuery,
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeCacheCleanupApplyRequest,
    RuntimeCacheLifecycleInspectRequest, RuntimeCacheLifecycleListRequest,
    RuntimeCacheLifecyclePort, RuntimeCacheLifecycleVerifyRequest,
    RuntimeCachePruneProposalRequest, RuntimeResolveRequest, RuntimeResolverPort,
    SkillPackageStateStorePort, SkillRegistryStorePort, ToolRegistryPort, ToolSpecQuery,
    MCP_STDIO_SESSION_CONTEXT_REQUIRED,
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
            evaluate_skill_recommendations, validate_recommend_skills_request,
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
        snapshot_for_invalid_mcp_config, tls_policy, McpOperatorConfigCatalogInput,
        McpOperatorConfigInput,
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
        CreateSkillAttachmentProposalInput, CreateSkillAttachmentProposalOutcome,
        DetachSessionSkillOutcome, ResolveProposalForM1Decision, ResolveProposalForM1Input,
        SessionSkillStateService, UpsertSessionSkillOutcome, ValidatedSessionSkillAttachment,
    },
    session::workflow::skill_attachment::{
        build_skill_runtime_environment, build_skill_runtime_environment_from_tools,
        evaluate_skill_package_attachment, resolve_skill_attachments_with_environment,
        SkillAttachmentDecision, SkillAttachmentPolicy, SkillAttachmentResolution,
    },
    session::workflow::skill_context::SkillIndexEntry,
    shared::time::format_rfc3339,
};

const MAX_SKILL_PACKAGE_VIEW_BYTES: u64 = 16_384;

fn snapshot_mcp_registry_candidate(
    candidate: &McpRegistryCandidate,
) -> McpRegistryCandidateSnapshot {
    let (state, reason_code, next_action) = match candidate.state() {
        McpRegistryCandidateState::Validated => {
            ("discovered", "mcp.registry.discovered", "approve")
        }
        McpRegistryCandidateState::Approved => (
            "approved_not_applied",
            "mcp.registry.approved_not_applied",
            "apply",
        ),
        McpRegistryCandidateState::Revoked | McpRegistryCandidateState::Disabled => {
            ("revoked", "mcp.registry.revoked", "rediscover")
        }
        McpRegistryCandidateState::Stale => ("stale", "mcp.registry.stale", "rediscover"),
    };
    McpRegistryCandidateSnapshot {
        candidate_id: candidate.candidate_id().as_str().to_owned(),
        registry_id: candidate.registry_id().to_owned(),
        server_package_id: candidate.server_package_id().to_owned(),
        version: candidate.version().to_owned(),
        state: state.to_owned(),
        manifest_digest: candidate.manifest_digest().to_owned(),
        artifact_digest: candidate.artifact_digest().map(str::to_owned),
        publisher_key_id: candidate.publisher_key_id().to_owned(),
        registry_key_id: candidate.registry_key_id().to_owned(),
        reason_code: reason_code.to_owned(),
        next_action: next_action.to_owned(),
        redaction_marker: "REDACTED".to_owned(),
    }
}

fn snapshot_mcp_registry_draft(draft: &McpRegistryDraft) -> McpRegistryDraftSnapshot {
    McpRegistryDraftSnapshot {
        candidate_id: draft.candidate().candidate_id().as_str().to_owned(),
        draft_digest: draft.digest().to_owned(),
        state: "approved_not_applied".to_owned(),
        reason_code: "mcp.registry.approved_not_applied".to_owned(),
        next_action: "apply".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
    }
}

fn mcp_registry_apply_rejected(reason_code: &str) -> McpRegistryApplySnapshot {
    McpRegistryApplySnapshot {
        state: "not_applied".to_owned(),
        reason_code: reason_code.to_owned(),
        config_revision: None,
        next_action: "review".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
    }
}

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

    pub(crate) fn dependency_count(&self) -> usize {
        let mcp_catalog = self.mcp_operator_config_catalog();
        let optional_count = [
            self.deps.mcp_client.is_some(),
            self.deps.mcp_operator_store.is_some(),
            self.deps.mcp_registry_store.is_some(),
            !mcp_catalog.configs.is_empty() || !mcp_catalog.errors.is_empty(),
            self.deps.external_source_trust_policy.is_some(),
            self.deps.remote_registry_catalog.is_some(),
            self.deps.remote_registry_evidence.is_some(),
            self.deps.remote_registry_review.is_some(),
            self.deps.executable_source_lifecycle.is_some(),
            self.deps.sandbox_process_bridge.is_some(),
        ]
        .into_iter()
        .filter(|configured| *configured)
        .count();
        let _ = (
            &self.deps.catalog,
            &self.deps.package_state,
            &self.deps.skill_registry,
            &self.deps.tools,
            &self.deps.workspace_root,
            &self.deps.sessions,
            &self.deps.session_skill_state,
            &self.deps.sandbox_process_bridge,
        );
        7 + optional_count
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
        let Ok(packages) = self.deps.catalog.list_skill_packages().await else {
            return Vec::new();
        };
        let Ok(disabled_skill_names) = self
            .deps
            .package_state
            .list_disabled_skill_names(&operator_workspace_id())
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

    pub(crate) async fn discover_mcp_registry(
        &self,
        request: McpRegistryDiscoverRequest,
    ) -> Result<McpRegistryDiscoverSnapshot> {
        let outcome = verify_signed_mcp_registry_index(
            &request.allowlist,
            &request.index_url,
            &request.index_bytes,
        );
        if outcome.status() != McpRegistryVerificationStatus::Verified {
            return Ok(McpRegistryDiscoverSnapshot {
                candidates: Vec::new(),
                reason_code: outcome.reason_code().to_owned(),
            });
        }

        let store = self.mcp_registry_store()?;
        let mut candidates = Vec::with_capacity(outcome.candidates().len());
        for candidate in outcome.candidates() {
            store.mark_superseded_candidates_stale(candidate).await?;
            candidates.push(snapshot_mcp_registry_candidate(
                &store.create_candidate(candidate.clone()).await?,
            ));
        }
        Ok(McpRegistryDiscoverSnapshot {
            candidates,
            reason_code: "mcp.registry.discovered".to_owned(),
        })
    }

    pub(crate) async fn inspect_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> Result<McpRegistryCandidateSnapshot> {
        let candidate_id = McpRegistryCandidateId::parse(candidate_id)?;
        let candidate = self
            .mcp_registry_store()?
            .get_candidate(&candidate_id)
            .await?
            .ok_or_else(|| anyhow!("mcp registry candidate not found"))?;
        Ok(snapshot_mcp_registry_candidate(&candidate))
    }

    pub(crate) async fn approve_mcp_registry_candidate(
        &self,
        request: McpRegistryApproveRequest,
    ) -> Result<McpRegistryDraftSnapshot> {
        let candidate_id = McpRegistryCandidateId::parse(request.candidate_id)?;
        let store = self.mcp_registry_store()?;
        let candidate = store
            .get_candidate(&candidate_id)
            .await?
            .ok_or_else(|| anyhow!("mcp registry candidate not found"))?;
        ensure!(
            candidate.state() == McpRegistryCandidateState::Validated,
            "mcp registry candidate is not approvable"
        );
        let candidate = store
            .update_candidate(candidate.with_state(McpRegistryCandidateState::Approved))
            .await?;
        let draft = store
            .save_draft(McpRegistryDraft::new(McpRegistryDraftInput {
                candidate,
                transport: request.transport,
                endpoint_or_command: request.endpoint_or_command,
                args: request.args,
                allowed_tool_names: request.allowed_tool_names,
                trust_policy_digest: request.trust_policy_digest,
                artifact_reference: request.artifact_reference,
                oauth_registration_id: request.oauth_registration_id,
                expires_at: request.expires_at,
            })?)
            .await?;
        Ok(snapshot_mcp_registry_draft(&draft))
    }

    pub(crate) async fn revoke_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> Result<McpRegistryCandidateSnapshot> {
        let candidate_id = McpRegistryCandidateId::parse(candidate_id)?;
        let candidate = self
            .mcp_registry_store()?
            .get_candidate(&candidate_id)
            .await?
            .ok_or_else(|| anyhow!("mcp registry candidate not found"))?;
        let candidate = self
            .mcp_registry_store()?
            .update_candidate(candidate.with_state(McpRegistryCandidateState::Revoked))
            .await?;
        Ok(snapshot_mcp_registry_candidate(&candidate))
    }

    pub(crate) async fn inspect_mcp_registry_draft(
        &self,
        candidate_id: String,
        draft_digest: String,
    ) -> Result<Option<McpRegistryDraftSnapshot>> {
        let candidate_id = McpRegistryCandidateId::parse(candidate_id)?;
        let store = self.mcp_registry_store()?;
        let Some(candidate) = store.get_candidate(&candidate_id).await? else {
            return Ok(None);
        };
        if candidate.state() != McpRegistryCandidateState::Approved {
            return Ok(None);
        }
        Ok(store
            .get_draft(&candidate_id, &draft_digest)
            .await?
            .as_ref()
            .map(snapshot_mcp_registry_draft))
    }

    pub(crate) async fn apply_mcp_registry_draft(
        &self,
        request: McpRegistryApplyRequest,
    ) -> Result<McpRegistryApplySnapshot> {
        let candidate_id = McpRegistryCandidateId::parse(request.candidate_id)?;
        let registry_store = self.mcp_registry_store()?;
        let candidate = registry_store
            .get_candidate(&candidate_id)
            .await?
            .ok_or_else(|| anyhow!("mcp registry candidate not found"))?;
        if candidate.state() != McpRegistryCandidateState::Approved {
            return Ok(mcp_registry_apply_rejected(
                "mcp.registry.draft_digest_mismatch",
            ));
        }
        let Some(draft) = registry_store
            .get_draft(&candidate_id, &request.draft_digest)
            .await?
        else {
            return Ok(mcp_registry_apply_rejected(
                "mcp.registry.draft_digest_mismatch",
            ));
        };
        let workspace_id = WorkspaceId(request.workspace_id);
        let reloaded_config = mcp_operator_config_from_registry_draft(&draft)?;
        match self
            .mcp_config_store()?
            .compare_and_swap_draft(McpCompareAndSwapDraftRequest {
                workspace_id,
                expected_revision: request.expected_config_revision,
                draft,
            })
            .await?
        {
            McpCompareAndSwapDraftOutcome::Applied(revision) => {
                self.reload_mcp_operator_config(reloaded_config);
                Ok(McpRegistryApplySnapshot {
                    state: "applied_pending_check".to_owned(),
                    reason_code: "mcp.registry.applied_pending_check".to_owned(),
                    config_revision: Some(revision.revision),
                    next_action: "mcp check".to_owned(),
                    redaction_marker: "REDACTED".to_owned(),
                })
            }
            McpCompareAndSwapDraftOutcome::RevisionConflict(_) => Ok(mcp_registry_apply_rejected(
                "mcp.registry.config_revision_conflict",
            )),
        }
    }

    pub(crate) async fn list_skill_catalog(
        &self,
        request: ListSkillCatalogRequest,
    ) -> Result<SkillCatalogProjection> {
        self.list_skill_catalog_with_evaluation(request, None).await
    }

    async fn list_skill_catalog_with_evaluation(
        &self,
        request: ListSkillCatalogRequest,
        evaluation: Option<&zen_agent_ports::SkillPackageEvaluationSnapshot>,
    ) -> Result<SkillCatalogProjection> {
        let workspace_id = operator_workspace_id();
        let source_revisions = match evaluation {
            Some(evaluation) => evaluation.source_revisions.clone(),
            None => {
                self.deps
                    .catalog
                    .skill_package_catalog_source_revisions()
                    .await?
            }
        };
        let package_states = self
            .deps
            .package_state
            .list_skill_package_states(&workspace_id)
            .await?;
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
        let environment = crate::extensions::skill_admission::current_skill_environment(
            &self.skill_visible_tools().await?,
        );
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
        let request = validate_recommend_skills_request(request).map_err(anyhow::Error::new)?;
        let catalog = self
            .list_skill_catalog(ListSkillCatalogRequest { refresh: false })
            .await?;
        let snapshot = evaluate_skill_recommendations(&request, &catalog);
        let recommendation_id = format!(
            "{}:{}:{}",
            snapshot.catalog_scope().workspace_id(),
            snapshot.catalog_generated_at().unix_timestamp_nanos(),
            "service"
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
            .recommend_skills(RecommendSkillsRequest {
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
            })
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

    async fn load_skill_evaluation_snapshot_with_refresh(
        &self,
        session: &SessionRecord,
        refresh: bool,
    ) -> Result<SkillEvaluationSnapshot, SkillPreviewServiceError> {
        let packages = self
            .deps
            .catalog
            .load_skill_evaluation_snapshot()
            .await
            .map_err(|_| preview_unavailable("skill.preview.catalog_unavailable"))?;
        let catalog = self
            .list_skill_catalog_with_evaluation(
                ListSkillCatalogRequest { refresh },
                Some(&packages),
            )
            .await
            .map_err(|_| preview_unavailable("skill.preview.catalog_unavailable"))?;
        if catalog.scope().to_metadata().workspace_id() != session.workspace_id {
            return Err(SkillPreviewServiceError::new(
                SkillPreviewServiceErrorKind::ScopeMismatch,
                "skill.preview.scope_mismatch",
            ));
        }
        let disabled_names = self
            .deps
            .package_state
            .list_disabled_skill_names(&WorkspaceId(session.workspace_id.clone()))
            .await
            .map_err(|_| preview_unavailable("skill.preview.catalog_unavailable"))?;
        let tools = self
            .skill_visible_tools()
            .await
            .map_err(|_| preview_unavailable("skill.preview.readiness_unavailable"))?;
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
            .find(|package| package.metadata.name == request.skill_name().as_str())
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

    pub(crate) async fn resolve_effective_turn_skill_attachments(
        &self,
        session: &SessionRecord,
        legacy_skill_names: &[String],
    ) -> Result<SkillAttachmentResolution> {
        let mut requests = BTreeMap::<String, EffectiveSkillRequest>::new();
        if self.deps.session_skill_prompt_inheritance_enabled {
            let state = self
                .deps
                .session_skill_state
                .get_state(&session.session_id, OffsetDateTime::now_utc())
                .await
                .map_err(anyhow::Error::new)?;
            for attachment in state.active_attachments {
                requests.insert(
                    attachment
                        .skill_identity
                        .stable_skill_name
                        .as_str()
                        .to_owned(),
                    EffectiveSkillRequest::Confirmed(attachment.skill_identity),
                );
            }
        }
        for raw_name in legacy_skill_names {
            match zen_agent_domain::SessionSkillName::new(raw_name.clone()) {
                Ok(name) => {
                    requests
                        .entry(name.as_str().to_owned())
                        .or_insert(EffectiveSkillRequest::Legacy);
                }
                Err(_) => {
                    // Request bounds are validated at ingress; preserve a generic bounded skip.
                }
            }
        }

        let mut resolution = SkillAttachmentResolution::default();
        let mut seen = BTreeSet::new();
        let evaluation = if requests.is_empty() {
            None
        } else {
            Some(
                self.load_skill_evaluation_snapshot(session)
                    .await
                    .map_err(anyhow::Error::new)?,
            )
        };
        for (skill_name, effective) in requests {
            let source = match effective {
                EffectiveSkillRequest::Confirmed(_) => "session_confirmed",
                EffectiveSkillRequest::Legacy => "legacy_explicit",
            };
            let validated = PreviewSkillForSessionRequest {
                session_id: session.session_id.0.to_string(),
                skill_name: skill_name.clone(),
                intent_summary: None,
            }
            .validate()
            .map_err(|_| anyhow!("skill.session.invalid_effective_name"))?;
            let identity_version = match &effective {
                EffectiveSkillRequest::Confirmed(identity) => identity.identity_version,
                EffectiveSkillRequest::Legacy => 2,
            };
            let current = match self
                .evaluate_skill_in_snapshot(
                    &validated,
                    identity_version,
                    session,
                    evaluation
                        .as_ref()
                        .expect("nonempty requests loaded snapshot"),
                    false,
                )
                .await
            {
                Ok(current) => current,
                Err(error) if error.kind() == SkillPreviewServiceErrorKind::NotFound => {
                    resolution.skipped.push(
                        crate::session::workflow::skill_attachment::SkippedSkillAttachment {
                            skill_name: skill_name.clone(),
                            skill_version_id: None,
                            source: source.to_owned(),
                            reason_code: "missing".to_owned(),
                            reason: "skill package is no longer available".to_owned(),
                        },
                    );
                    seen.insert(skill_name);
                    continue;
                }
                Err(error) => return Err(anyhow!(error.reason_code())),
            };
            if current.session.session_id != session.session_id {
                return Err(anyhow!("skill.preview.scope_mismatch"));
            }
            if let EffectiveSkillRequest::Confirmed(pinned) = effective {
                let current_identity = current
                    .snapshot
                    .content_identity()
                    .proposal_identity()
                    .map_err(|_| anyhow!("skill.session.identity_unavailable"))?;
                if !current_identity.same_binding(&pinned) {
                    resolution.skipped.push(
                        crate::session::workflow::skill_attachment::SkippedSkillAttachment {
                            skill_name: skill_name.clone(),
                            skill_version_id: None,
                            source: source.to_owned(),
                            reason_code:
                                zen_agent_domain::SessionSkillReasonCode::SessionAttachmentStale
                                    .as_str()
                                    .to_owned(),
                            reason: "confirmed skill content changed; preview and confirm again"
                                .to_owned(),
                        },
                    );
                    seen.insert(skill_name);
                    continue;
                }
            }
            if matches!(
                current.snapshot.posture(),
                SkillPreviewPosture::Ready | SkillPreviewPosture::Warn
            ) {
                resolution.attached.push(
                    crate::session::workflow::skill_attachment::ResolvedSkillAttachment {
                        skill_name: skill_name.clone(),
                        blocks: current.package.context_blocks,
                        skill_version_id: None,
                        source: source.to_owned(),
                        version: Some(current.package.metadata.version),
                        provenance: None,
                    },
                );
            } else {
                let (reason_code, reason) = if current.disabled {
                    ("disabled", "skill package is disabled")
                } else if current.snapshot.posture() == &SkillPreviewPosture::SetupRequired {
                    ("setup_needed", "skill package setup is incomplete")
                } else if current.snapshot.posture() == &SkillPreviewPosture::BudgetBlocked {
                    (
                        "budget_blocked",
                        "skill package exceeds its package context budget",
                    )
                } else {
                    (
                        "blocked_current_truth",
                        "skill package is not currently attachable",
                    )
                };
                resolution.skipped.push(
                    crate::session::workflow::skill_attachment::SkippedSkillAttachment {
                        skill_name: skill_name.clone(),
                        skill_version_id: None,
                        source: source.to_owned(),
                        reason_code: reason_code.to_owned(),
                        reason: reason.to_owned(),
                    },
                );
            }
            seen.insert(skill_name);
        }

        for version in self
            .deps
            .skill_registry
            .list_active_skill_versions()
            .await?
        {
            let Some(entry) = self
                .deps
                .skill_registry
                .get_skill_registry_entry(&version.skill_registry_entry_id)
                .await?
            else {
                continue;
            };
            if !seen.insert(entry.stable_name.clone()) {
                continue;
            }
            match crate::extensions::skill_attachment_evaluator::evaluate_lifecycle_skill_attachment(
                entry, version,
            ) {
                SkillAttachmentDecision::Attach(attachment) => resolution.attached.push(attachment),
                SkillAttachmentDecision::Skip(skipped) => resolution.skipped.push(skipped),
            }
        }
        resolution
            .attached
            .sort_by(|left, right| left.skill_name.cmp(&right.skill_name));
        resolution
            .skipped
            .sort_by(|left, right| left.skill_name.cmp(&right.skill_name));
        Ok(resolution)
    }

    pub(crate) async fn resolve_skill_attachment_proposal(
        &self,
        request: ResolveSkillAttachmentProposalRequest,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let request = request.validate()?;
        self.ensure_session_exists(&request.session_id).await?;
        let now = OffsetDateTime::now_utc();
        let proposal = self
            .deps
            .session_skill_state
            .get_proposal(&request.session_id, &request.proposal_id)
            .await
            .map_err(map_session_skill_state_error)?
            .ok_or_else(session_skill_not_found)?;

        if proposal.is_expired_at(now) {
            let expired = self
                .deps
                .session_skill_state
                .resolve_proposal_for_m1(ResolveProposalForM1Input {
                    session_id: request.session_id.clone(),
                    proposal_id: request.proposal_id,
                    decision: ResolveProposalForM1Decision::Expired,
                    source: zen_agent_domain::SkillAttachmentResolutionSource::ServiceExpiry,
                    now,
                })
                .await
                .map_err(map_session_skill_state_error)?;
            return self
                .proposal_only_mutation(
                    request.session_id,
                    expired,
                    "expired",
                    "skill.proposal.expired",
                    "preview",
                    RuntimeEventKind::SkillAttachmentProposalExpired,
                    now,
                )
                .await;
        }

        match request.decision {
            ResolveSkillAttachmentProposalDecision::Reject => {
                let rejected = self
                    .deps
                    .session_skill_state
                    .resolve_proposal_for_m1(ResolveProposalForM1Input {
                        session_id: request.session_id.clone(),
                        proposal_id: request.proposal_id,
                        decision: ResolveProposalForM1Decision::Rejected,
                        source: resolution_source(request.operator_source),
                        now,
                    })
                    .await
                    .map_err(map_session_skill_state_error)?;
                self.proposal_only_mutation(
                    request.session_id,
                    rejected,
                    "rejected",
                    "skill.proposal.rejected",
                    "none",
                    RuntimeEventKind::SkillAttachmentRejected,
                    now,
                )
                .await
            }
            ResolveSkillAttachmentProposalDecision::Accept => {
                self.accept_skill_attachment_proposal(request, proposal, now)
                    .await
            }
        }
    }

    async fn accept_skill_attachment_proposal(
        &self,
        request: ValidatedResolveSkillAttachmentProposalRequest,
        proposal: zen_agent_domain::SkillAttachmentProposal,
        now: OffsetDateTime,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        if proposal.status == zen_agent_domain::SkillAttachmentProposalStatus::Accepted {
            let state = self.state_snapshot(&request.session_id, now).await?;
            return Ok(SessionSkillMutationExecution {
                session_id: request.session_id,
                snapshot: SessionSkillMutationSnapshot::new(
                    "accepted",
                    "skill.proposal.accepted",
                    "none",
                    "proposal was already accepted",
                    state,
                    Some(SessionSkillPendingProposalSnapshot::from(&proposal)),
                )?,
                evidence: Vec::new(),
            });
        }
        if proposal.status != zen_agent_domain::SkillAttachmentProposalStatus::Pending {
            return Err(SessionSkillAttachmentServiceError::new(
                SessionSkillAttachmentServiceErrorKind::Conflict,
                "skill.proposal.terminal_conflict",
            ));
        }
        let validation_request = PreviewSkillForSessionRequest {
            session_id: request.session_id.0.to_string(),
            skill_name: proposal
                .skill_identity
                .stable_skill_name
                .as_str()
                .to_owned(),
            intent_summary: None,
        }
        .validate()
        .map_err(|_| session_skill_internal())?;
        let current = self
            .evaluate_current_skill_for_session_version(
                &validation_request,
                proposal.skill_identity.identity_version,
            )
            .await
            .map_err(map_preview_mutation_error)?;
        let current_identity = current
            .snapshot
            .content_identity()
            .proposal_identity()
            .map_err(|_| session_skill_internal())?;
        let digest_matches = current
            .snapshot
            .content_identity()
            .attachment_decision_digest()
            == proposal.attachment_decision_digest.as_str();
        let attachable = matches!(
            current.snapshot.posture(),
            SkillPreviewPosture::Ready | SkillPreviewPosture::Warn
        );
        if !current_identity.same_binding(&proposal.skill_identity)
            || !digest_matches
            || !attachable
        {
            let stale = self
                .deps
                .session_skill_state
                .resolve_proposal_for_m1(ResolveProposalForM1Input {
                    session_id: request.session_id.clone(),
                    proposal_id: request.proposal_id,
                    decision: ResolveProposalForM1Decision::Stale,
                    source: zen_agent_domain::SkillAttachmentResolutionSource::ServiceRevalidation,
                    now,
                })
                .await
                .map_err(map_session_skill_state_error)?;
            return self
                .proposal_only_mutation(
                    request.session_id,
                    stale,
                    "stale",
                    "skill.proposal.stale",
                    "preview",
                    RuntimeEventKind::SkillAttachmentProposalStale,
                    now,
                )
                .await;
        }

        let attachment = SessionSkillAttachment {
            skill_identity: current_identity,
            proposal_id: Some(proposal.proposal_id.clone()),
            attached_by: request.operator_source.attached_by(),
            attached_at: now,
        };
        let outcome = self
            .deps
            .session_skill_state
            .confirm_validated_proposal(ConfirmValidatedProposalInput {
                proposal,
                attachment: attachment.clone(),
                expected_revision: request.expected_revision,
                now,
            })
            .await
            .map_err(map_session_skill_state_error)?;
        let (posture, reason, next_action, proposal, state, emit) = match outcome {
            ConfirmValidatedProposalOutcome::Accepted { proposal, state } => (
                "accepted",
                "skill.proposal.accepted",
                "none",
                proposal,
                state,
                true,
            ),
            ConfirmValidatedProposalOutcome::AlreadyAccepted { proposal, state } => (
                "accepted",
                "skill.proposal.accepted",
                "none",
                proposal,
                state,
                false,
            ),
            ConfirmValidatedProposalOutcome::ProposalConflict { .. } => {
                return Err(SessionSkillAttachmentServiceError::new(
                    SessionSkillAttachmentServiceErrorKind::Conflict,
                    "skill.proposal.conflict",
                ));
            }
            ConfirmValidatedProposalOutcome::RevisionConflict { state } => {
                return self
                    .conflict_execution(request.session_id, state, now)
                    .await;
            }
            ConfirmValidatedProposalOutcome::ActiveLimitReached { state } => {
                let snapshot = self.state_snapshot_from(state).await?;
                return Ok(SessionSkillMutationExecution {
                    session_id: request.session_id,
                    snapshot: SessionSkillMutationSnapshot::new(
                        "active_limit_reached",
                        "skill.session.active_limit_reached",
                        "detach_then_retry",
                        "session skill attachment limit reached",
                        snapshot,
                        None,
                    )?,
                    evidence: Vec::new(),
                });
            }
        };
        let state_snapshot = self.state_snapshot_from(state.clone()).await?;
        let mut evidence = Vec::new();
        if emit {
            evidence.push(skill_evidence(
                RuntimeEventKind::SkillAttachmentConfirmed,
                &SkillProposalEventPayload::from_proposal(&proposal),
            )?);
            evidence.push(skill_evidence(
                RuntimeEventKind::SessionSkillAttached,
                &SessionSkillMutationEventPayload::from_state(
                    &state,
                    &attachment,
                    SessionSkillReasonCode::SessionAttached,
                    now,
                ),
            )?);
        }
        Ok(SessionSkillMutationExecution {
            session_id: request.session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                posture,
                reason,
                next_action,
                "skill attachment proposal accepted",
                state_snapshot,
                Some(SessionSkillPendingProposalSnapshot::from(&proposal)),
            )?,
            evidence,
        })
    }

    pub(crate) async fn attach_session_skill_direct(
        &self,
        request: AttachSessionSkillDirectRequest,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let request = request.validate()?;
        let validation_request = PreviewSkillForSessionRequest {
            session_id: request.session_id.0.to_string(),
            skill_name: request.skill_name.as_str().to_owned(),
            intent_summary: None,
        }
        .validate()
        .map_err(|_| session_skill_internal())?;
        let now = OffsetDateTime::now_utc();
        let current = self
            .evaluate_current_skill_for_session(&validation_request)
            .await
            .map_err(map_preview_mutation_error)?;
        if !matches!(
            current.snapshot.posture(),
            SkillPreviewPosture::Ready | SkillPreviewPosture::Warn
        ) {
            let (posture, reason, next_action) =
                if current.snapshot.posture() == &SkillPreviewPosture::SetupRequired {
                    (
                        "setup_required",
                        "skill.preview.setup_required",
                        "complete_setup",
                    )
                } else {
                    ("blocked", "skill.preview.blocked", "preview")
                };
            let state = self.state_snapshot(&request.session_id, now).await?;
            return Ok(SessionSkillMutationExecution {
                session_id: request.session_id,
                snapshot: SessionSkillMutationSnapshot::new(
                    posture,
                    reason,
                    next_action,
                    "skill is not currently attachable",
                    state,
                    None,
                )?,
                evidence: Vec::new(),
            });
        }
        let attachment = SessionSkillAttachment {
            skill_identity: current
                .snapshot
                .content_identity()
                .proposal_identity()
                .map_err(|_| session_skill_internal())?,
            proposal_id: None,
            attached_by: request.operator_source.attached_by(),
            attached_at: now,
        };
        let outcome = self
            .deps
            .session_skill_state
            .upsert_validated_attachment(
                ValidatedSessionSkillAttachment {
                    session_id: request.session_id.clone(),
                    attachment: attachment.clone(),
                },
                request.expected_revision,
            )
            .await
            .map_err(map_session_skill_state_error)?;
        let (posture, reason, state, emit) = match outcome {
            UpsertSessionSkillOutcome::Attached(state) => {
                ("attached", "skill.session.attached", state, true)
            }
            UpsertSessionSkillOutcome::Reattached(state) => {
                ("reattached", "skill.session.attached", state, true)
            }
            UpsertSessionSkillOutcome::AlreadyAttached(state) => (
                "already_attached",
                "skill.session.already_attached",
                state,
                false,
            ),
            UpsertSessionSkillOutcome::ActiveLimitReached(state) => {
                let snapshot = self.state_snapshot_from(state).await?;
                return Ok(SessionSkillMutationExecution {
                    session_id: request.session_id,
                    snapshot: SessionSkillMutationSnapshot::new(
                        "active_limit_reached",
                        "skill.session.active_limit_reached",
                        "detach_then_retry",
                        "session skill attachment limit reached",
                        snapshot,
                        None,
                    )?,
                    evidence: Vec::new(),
                });
            }
            UpsertSessionSkillOutcome::RevisionConflict(state) => {
                return self
                    .conflict_execution(request.session_id, state, now)
                    .await;
            }
        };
        let evidence = if emit {
            vec![skill_evidence(
                RuntimeEventKind::SessionSkillAttached,
                &SessionSkillMutationEventPayload::from_state(
                    &state,
                    &attachment,
                    SessionSkillReasonCode::SessionAttached,
                    now,
                ),
            )?]
        } else {
            Vec::new()
        };
        Ok(SessionSkillMutationExecution {
            session_id: request.session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                posture,
                reason,
                "none",
                "session skill attachment updated",
                self.state_snapshot_from(state).await?,
                None,
            )?,
            evidence,
        })
    }

    pub(crate) async fn detach_session_skill(
        &self,
        request: DetachSessionSkillRequest,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let request = request.validate()?;
        self.ensure_session_exists(&request.session_id).await?;
        let now = OffsetDateTime::now_utc();
        let before = self
            .deps
            .session_skill_state
            .get_state(&request.session_id, now)
            .await
            .map_err(map_session_skill_state_error)?;
        let removed = before
            .attachment(&request.skill_name)
            .cloned()
            .map(|mut attachment| {
                attachment.attached_by = request.operator_source.attached_by();
                attachment
            });
        let outcome = self
            .deps
            .session_skill_state
            .detach(
                request.session_id.clone(),
                request.skill_name,
                request.expected_revision,
                now,
            )
            .await
            .map_err(map_session_skill_state_error)?;
        let (posture, reason, state, emit) = match outcome {
            DetachSessionSkillOutcome::Detached(state) => {
                ("detached", "skill.session.detached", state, true)
            }
            DetachSessionSkillOutcome::NotAttached(state) => {
                ("not_attached", "skill.session.not_attached", state, false)
            }
            DetachSessionSkillOutcome::RevisionConflict(state) => {
                return self
                    .conflict_execution(request.session_id, state, now)
                    .await;
            }
        };
        let evidence = if emit {
            removed
                .as_ref()
                .map(|attachment| {
                    skill_evidence(
                        RuntimeEventKind::SessionSkillDetached,
                        &SessionSkillMutationEventPayload::from_state(
                            &state,
                            attachment,
                            SessionSkillReasonCode::SessionDetached,
                            now,
                        ),
                    )
                })
                .transpose()?
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };
        Ok(SessionSkillMutationExecution {
            session_id: request.session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                posture,
                reason,
                "none",
                "session skill detach completed",
                self.state_snapshot_from(state).await?,
                None,
            )?,
            evidence,
        })
    }

    pub(crate) async fn get_session_skill_state(
        &self,
        request: GetSessionSkillStateRequest,
    ) -> Result<SessionSkillStateSnapshot, SessionSkillAttachmentServiceError> {
        let session_id = request.validate()?;
        self.ensure_session_exists(&session_id).await?;
        self.state_snapshot(&session_id, OffsetDateTime::now_utc())
            .await
    }

    async fn ensure_session_exists(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<(), SessionSkillAttachmentServiceError> {
        let exists = self
            .deps
            .sessions
            .get_session(session_id)
            .await
            .map_err(|_| session_skill_unavailable())?
            .is_some();
        if !exists {
            return Err(session_skill_not_found());
        }
        Ok(())
    }

    async fn state_snapshot(
        &self,
        session_id: &zen_agent_domain::SessionId,
        now: OffsetDateTime,
    ) -> Result<SessionSkillStateSnapshot, SessionSkillAttachmentServiceError> {
        let state = self
            .deps
            .session_skill_state
            .get_state(session_id, now)
            .await
            .map_err(map_session_skill_state_error)?;
        self.state_snapshot_from(state).await
    }

    async fn state_snapshot_from(
        &self,
        state: zen_agent_domain::SessionSkillState,
    ) -> Result<SessionSkillStateSnapshot, SessionSkillAttachmentServiceError> {
        let pending = self
            .deps
            .session_skill_state
            .list_pending(&state.session_id)
            .await
            .map_err(map_session_skill_state_error)?;
        Ok(SessionSkillStateSnapshot::from_state(&state, &pending))
    }

    async fn conflict_execution(
        &self,
        session_id: zen_agent_domain::SessionId,
        state: zen_agent_domain::SessionSkillState,
        _now: OffsetDateTime,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        Ok(SessionSkillMutationExecution {
            session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                "revision_conflict",
                "skill.session.revision_conflict",
                "retry_with_latest_revision",
                "session skill state revision changed",
                self.state_snapshot_from(state).await?,
                None,
            )?,
            evidence: Vec::new(),
        })
    }

    async fn proposal_only_mutation(
        &self,
        session_id: zen_agent_domain::SessionId,
        proposal: zen_agent_domain::SkillAttachmentProposal,
        posture: &str,
        reason: &str,
        next_action: &str,
        event_kind: RuntimeEventKind,
        now: OffsetDateTime,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let snapshot = self.state_snapshot(&session_id, now).await?;
        Ok(SessionSkillMutationExecution {
            session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                posture,
                reason,
                next_action,
                "skill attachment proposal resolved",
                snapshot,
                Some(SessionSkillPendingProposalSnapshot::from(&proposal)),
            )?,
            evidence: vec![skill_evidence(
                event_kind,
                &SkillProposalEventPayload::from_proposal(&proposal),
            )?],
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

    pub(crate) async fn list_mcp_servers_for_operator(
        &self,
    ) -> Result<Vec<McpServerOperatorSnapshot>> {
        let catalog = self.mcp_operator_config_catalog();
        let mut snapshots = Vec::new();
        for config in &catalog.configs {
            snapshots.push(self.snapshot_for_mcp_config(config).await?);
        }
        for error in &catalog.errors {
            snapshots.push(snapshot_for_invalid_mcp_config(error));
        }
        snapshots.sort_by(|left, right| left.server_id.cmp(&right.server_id));
        Ok(snapshots)
    }

    pub(crate) async fn inspect_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerOperatorSnapshot> {
        let server_id = server_id.as_ref();
        if let Some(config) = self.mcp_operator_config(server_id) {
            return self.snapshot_for_mcp_config(&config).await;
        }
        if let Some(error) = self
            .mcp_operator_config_catalog()
            .errors
            .iter()
            .find(|error| error.file_name == server_id)
        {
            return Ok(snapshot_for_invalid_mcp_config(error));
        }
        Err(anyhow!("unknown MCP server: {server_id}"))
    }

    pub(crate) async fn enable_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.set_mcp_server_enabled_override(server_id.as_ref(), true, None)
            .await
    }

    pub(crate) async fn disable_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.set_mcp_server_enabled_override(server_id.as_ref(), false, disabled_reason)
            .await
    }

    pub(crate) async fn check_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerCheckEvidence> {
        let server_id = server_id.as_ref();
        let config = self
            .mcp_operator_config(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))?;
        let store = self.mcp_operator_store()?;
        let workspace_id = build_bootstrap_workspace();
        let override_record = store
            .get_mcp_server_enabled_override(&workspace_id, server_id)
            .await?;
        let effective_enabled = override_record
            .as_ref()
            .map(|record| record.enabled)
            .unwrap_or(config.enabled);
        if !effective_enabled {
            let evidence = self
                .build_mcp_check_evidence(
                    &config,
                    McpOperatorServerRuntimeState::Disabled,
                    McpOperatorReasonCode::ConfigDisabled.as_str().to_owned(),
                    "MCP server is disabled by configuration or operator override".to_owned(),
                    "skipped".to_owned(),
                    0,
                    None,
                    0,
                    0,
                    0,
                    0,
                )
                .await?;
            store
                .record_mcp_server_check_evidence(evidence.clone())
                .await?;
            return Ok(evidence);
        }

        if is_remote_mcp_transport(&config.transport) {
            if let Some(reason_code) = self.mcp_check_trust_block_reason(&config).await? {
                let evidence = self
                    .build_mcp_check_evidence(
                        &config,
                        McpOperatorServerRuntimeState::Blocked,
                        reason_code,
                        "MCP remote check is blocked by trust policy".to_owned(),
                        "trust_blocked".to_owned(),
                        config.timeout_secs.saturating_mul(1000),
                        None,
                        0,
                        0,
                        0,
                        0,
                    )
                    .await?;
                store
                    .record_mcp_server_check_evidence(evidence.clone())
                    .await?;
                return Ok(evidence);
            }
        }

        if config.transport == "stdio" && config.runtime_kind.is_some() {
            let runtime_resolution = config.runtime_resolution.clone();
            if !runtime_resolution
                .as_ref()
                .is_some_and(|evidence| evidence.state == RuntimeResolutionState::Ready)
            {
                let evidence = self
                    .build_mcp_check_evidence(
                        &config,
                        McpOperatorServerRuntimeState::Blocked,
                        McpOperatorReasonCode::RuntimeSetupNeeded
                            .as_str()
                            .to_owned(),
                        "MCP stdio runtime is not ready".to_owned(),
                        "runtime_setup_needed".to_owned(),
                        config.timeout_secs.saturating_mul(1000),
                        None,
                        0,
                        0,
                        0,
                        0,
                    )
                    .await?;
                store
                    .record_mcp_server_check_evidence(evidence.clone())
                    .await?;
                return Ok(evidence);
            }
        }

        if config.transport == "stdio" {
            let evidence = self
                .build_mcp_check_evidence(
                    &config,
                    McpOperatorServerRuntimeState::Blocked,
                    MCP_STDIO_SESSION_CONTEXT_REQUIRED.to_owned(),
                    "MCP stdio requires a contextful approved process session".to_owned(),
                    "session_context_required".to_owned(),
                    config.timeout_secs.saturating_mul(1000),
                    None,
                    0,
                    0,
                    0,
                    0,
                )
                .await?;
            store
                .record_mcp_server_check_evidence(evidence.clone())
                .await?;
            return Ok(evidence);
        }

        let mcp_client = self
            .deps
            .mcp_client
            .clone()
            .ok_or_else(|| anyhow!("MCP client is not configured"))?;
        let timeout_ms = config.timeout_secs.saturating_mul(1000);
        let init_result = mcp_client
            .initialize(McpInitializeRequest {
                server_id: server_id.to_owned(),
            })
            .await;
        let (
            runtime_state,
            reason_code,
            message,
            startup_result,
            transport_error_category,
            tool_count,
            resource_count,
            degraded_tool_count,
            degraded_resource_count,
            catalog_tools,
            catalog_resources,
        ) = match init_result {
            Ok(status) => {
                let tools = mcp_client
                    .list_tools(McpListToolsRequest {
                        server_id: server_id.to_owned(),
                    })
                    .await;
                let resources = mcp_client
                    .list_resources(McpListResourcesRequest {
                        server_id: server_id.to_owned(),
                    })
                    .await;
                match (tools, resources) {
                    (Ok(tools), Ok(resources)) => {
                        let sanitized = sanitize_mcp_catalog_for_snapshot(tools, resources);
                        (
                            McpOperatorServerRuntimeState::Ready,
                            McpOperatorReasonCode::CheckSucceeded.as_str().to_owned(),
                            status.message,
                            "initialized".to_owned(),
                            None,
                            sanitized.tools.len() as u32,
                            sanitized.resources.len() as u32,
                            sanitized.degraded_tool_count,
                            sanitized.degraded_resource_count,
                            Some(sanitized.tools),
                            Some(sanitized.resources),
                        )
                    }
                    (tools, resources) => (
                        McpOperatorServerRuntimeState::Degraded,
                        McpOperatorReasonCode::CatalogDegraded.as_str().to_owned(),
                        format!(
                            "MCP catalog check failed after initialize: tools={} resources={}",
                            error_message(tools.err()),
                            error_message(resources.err())
                        ),
                        "initialized_catalog_degraded".to_owned(),
                        None,
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                    ),
                }
            }
            Err(error) => {
                let (reason_code, transport_error_category) =
                    classify_mcp_operator_transport_error(&error);
                (
                    McpOperatorServerRuntimeState::Degraded,
                    reason_code.as_str().to_owned(),
                    format!("MCP initialize failed: {error}"),
                    "failed".to_owned(),
                    Some(transport_error_category),
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                )
            }
        };

        let evidence = self
            .build_mcp_check_evidence(
                &config,
                runtime_state,
                reason_code.clone(),
                message,
                startup_result,
                timeout_ms,
                transport_error_category,
                tool_count,
                resource_count,
                degraded_resource_count,
                degraded_tool_count,
            )
            .await?;
        store
            .record_mcp_server_check_evidence(evidence.clone())
            .await?;

        if runtime_state == McpOperatorServerRuntimeState::Ready
            && reason_code == McpOperatorReasonCode::CheckSucceeded.as_str()
        {
            if let (Some(tools), Some(resources)) = (catalog_tools, catalog_resources) {
                let trust_policy = self.mcp_trust_policy_for_config(&config).await?;
                let snapshot = McpCatalogSnapshot {
                    workspace_id: workspace_id.0.clone(),
                    server_id: config.server_id.clone(),
                    config_digest: digest_mcp_config(&config),
                    policy_revision: catalog_snapshot_query_for_config(
                        &config,
                        &workspace_id.0,
                        trust_policy.as_ref(),
                    )
                    .policy_revision,
                    tools,
                    resources,
                    tool_count,
                    resource_count,
                    degraded_tool_count,
                    degraded_resource_count,
                    captured_at: evidence.checked_at.clone(),
                };
                store.replace_catalog_snapshot(snapshot).await?;
            }
        }

        Ok(evidence)
    }

    pub(crate) async fn current_mcp_catalog_snapshot_for_operator(
        &self,
        server_id: &str,
    ) -> Result<Option<McpCatalogSnapshot>> {
        let config = self
            .mcp_operator_config(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))?;
        if config.transport == "stdio" {
            return Err(anyhow!(MCP_STDIO_SESSION_CONTEXT_REQUIRED));
        }
        let store = self.mcp_operator_store()?;
        let workspace_id = build_bootstrap_workspace();
        let trust_policy = self.mcp_trust_policy_for_config(&config).await?;
        let query =
            catalog_snapshot_query_for_config(&config, &workspace_id.0, trust_policy.as_ref());
        store.current_catalog_snapshot(query).await
    }

    pub(crate) async fn project_current_mcp_registry_tools(
        &self,
    ) -> Result<McpSnapshotRegistryProjection> {
        let Some(store) = self.deps.mcp_operator_store.as_ref() else {
            return Ok(McpSnapshotRegistryProjection {
                tools: Vec::new(),
                conflicts: Vec::new(),
            });
        };
        let workspace_id = build_bootstrap_workspace();
        let mut tools = Vec::new();
        let mut owners_by_tool = BTreeMap::<String, Vec<String>>::new();

        for config in &self.mcp_operator_config_catalog().configs {
            if config.transport == "stdio" {
                continue;
            }
            if !self
                .mcp_server_effective_enabled(&workspace_id, config)
                .await?
            {
                continue;
            }
            if self.mcp_check_trust_block_reason(config).await?.is_some() {
                continue;
            }
            let trust_policy = self.mcp_trust_policy_for_config(config).await?;
            let query =
                catalog_snapshot_query_for_config(config, &workspace_id.0, trust_policy.as_ref());
            let Some(snapshot) = store.current_catalog_snapshot(query).await? else {
                continue;
            };
            let trust_state = trust_policy
                .as_ref()
                .map(|policy| policy.readiness_state.as_str())
                .or(config.trust_state.as_deref());
            let server_tools =
                project_snapshot_tools_for_config(config, &snapshot.tools, trust_state)?;
            for tool in server_tools {
                owners_by_tool
                    .entry(tool.name.clone())
                    .or_default()
                    .push(config.server_id.clone());
                tools.push(tool);
            }
        }

        Ok(resolve_snapshot_projection_conflicts(tools, owners_by_tool))
    }

    async fn mcp_server_effective_enabled(
        &self,
        workspace_id: &WorkspaceId,
        config: &McpOperatorConfigInput,
    ) -> Result<bool> {
        let store = self.mcp_operator_store()?;
        let override_record = store
            .get_mcp_server_enabled_override(workspace_id, &config.server_id)
            .await?;
        Ok(override_record
            .as_ref()
            .map(|record| record.enabled)
            .unwrap_or(config.enabled))
    }

    async fn mcp_trust_policy_for_config(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<Option<zen_agent_domain::ExternalSourceTrustPolicy>> {
        let Some(store) = self.deps.external_source_trust_policy.as_deref() else {
            return Ok(None);
        };
        let source_id = ExternalSourceId::new(format!("mcp.{}", config.server_id))?;
        store
            .get_trust_policy_for_source(ExternalSourceKind::Mcp, &source_id)
            .await
    }

    fn mcp_operator_config_catalog(&self) -> McpOperatorConfigCatalogInput {
        self.deps
            .mcp_operator_config_catalog
            .read()
            .expect("mcp operator config catalog lock")
            .clone()
    }

    fn reload_mcp_operator_config(&self, config: McpOperatorConfigInput) {
        let mut catalog = self
            .deps
            .mcp_operator_config_catalog
            .write()
            .expect("mcp operator config catalog lock");
        catalog
            .configs
            .retain(|existing| existing.server_id != config.server_id);
        catalog.configs.push(config);
    }

    fn mcp_operator_config(&self, server_id: &str) -> Option<McpOperatorConfigInput> {
        self.deps
            .mcp_operator_config_catalog
            .read()
            .expect("mcp operator config catalog lock")
            .configs
            .iter()
            .find(|config| config.server_id == server_id)
            .cloned()
    }

    fn mcp_operator_store(&self) -> Result<&dyn McpOperatorStorePort> {
        self.deps
            .mcp_operator_store
            .as_deref()
            .ok_or_else(|| anyhow!("MCP operator store is not configured"))
    }

    fn mcp_registry_store(&self) -> Result<&dyn McpRegistryStorePort> {
        self.deps
            .mcp_registry_store
            .as_deref()
            .ok_or_else(|| anyhow!("MCP registry store is not configured"))
    }

    fn mcp_config_store(&self) -> Result<&dyn McpConfigStorePort> {
        self.deps
            .mcp_config_store
            .as_deref()
            .ok_or_else(|| anyhow!("MCP config store is not configured"))
    }

    async fn mcp_check_trust_block_reason(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<Option<String>> {
        let Some(store) = self.deps.external_source_trust_policy.as_deref() else {
            return Ok(Some("mcp.trust.missing_policy".to_owned()));
        };
        let source_id = ExternalSourceId::new(format!("mcp.{}", config.server_id))?;
        let Some(policy) = store
            .get_trust_policy_for_source(ExternalSourceKind::Mcp, &source_id)
            .await?
        else {
            return Ok(Some("mcp.trust.missing_policy".to_owned()));
        };
        Ok(remote_trust_block_reason(&policy, &config.transport))
    }

    async fn set_mcp_server_enabled_override(
        &self,
        server_id: &str,
        enabled: bool,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.mcp_operator_config(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))?;
        let store = self.mcp_operator_store()?;
        let workspace_id = build_bootstrap_workspace();
        store
            .set_mcp_server_enabled_override(McpServerEnabledOverride {
                workspace_id: workspace_id.0,
                server_id: server_id.to_owned(),
                enabled,
                disabled_reason: if enabled { None } else { disabled_reason },
                updated_at: now_rfc3339()?,
            })
            .await?;
        self.inspect_mcp_server_for_operator(server_id).await
    }

    async fn snapshot_for_mcp_config(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<McpServerOperatorSnapshot> {
        let store = self.mcp_operator_store()?;
        let workspace_id = build_bootstrap_workspace();
        let override_record = store
            .get_mcp_server_enabled_override(&workspace_id, &config.server_id)
            .await?;
        let latest_check = store
            .latest_mcp_server_check_evidence(&workspace_id, &config.server_id)
            .await?;
        let enabled = override_record
            .as_ref()
            .map(|record| record.enabled)
            .unwrap_or(config.enabled);
        let runtime_state = if !enabled {
            McpOperatorServerRuntimeState::Disabled.as_str().to_owned()
        } else {
            latest_check
                .as_ref()
                .map(|check| check.runtime_state.clone())
                .unwrap_or_else(|| McpOperatorServerRuntimeState::Enabled.as_str().to_owned())
        };
        let reason_code = if !enabled {
            McpOperatorReasonCode::ConfigDisabled.as_str().to_owned()
        } else {
            latest_check
                .as_ref()
                .map(|check| check.reason_code.clone())
                .unwrap_or_else(|| McpOperatorReasonCode::ConfigReady.as_str().to_owned())
        };
        let authorization = self.mcp_authorization_lifecycle_for_config(config).await?;
        let next_action = authorization
            .as_ref()
            .and_then(|authorization| authorization.next_action.clone())
            .unwrap_or_else(|| mcp_operator_next_action(config, enabled, &reason_code));
        let catalog = self
            .current_mcp_catalog_snapshot_for_operator(&config.server_id)
            .await
            .ok()
            .flatten();
        let read_only_source = catalog
            .as_ref()
            .map(|snapshot| {
                crate::mcp::catalog_projection::read_only_source_label(config, &snapshot.tools)
            })
            .unwrap_or_else(|| {
                if config.operator_attest_read_only {
                    "operator_attested".to_owned()
                } else {
                    "none".to_owned()
                }
            });
        Ok(McpServerOperatorSnapshot {
            server_id: config.server_id.clone(),
            display_name: config.display_name.clone(),
            enabled,
            transport: config.transport.clone(),
            endpoint_summary: endpoint_summary(config.endpoint_url.as_deref()),
            network_egress_posture: network_egress_posture(
                config,
                runtime_state_for_network(&runtime_state),
            ),
            tls_policy: tls_policy(config.endpoint_url.as_deref()),
            runtime_state,
            reason_code,
            config_digest: digest_mcp_config(config),
            startup_policy: config.startup_policy.clone(),
            read_only: config.read_only,
            operator_attest_read_only: config.operator_attest_read_only,
            read_only_source: Some(read_only_source),
            credential_refs: if config.transport == "stdio" {
                config.env_keys.clone()
            } else {
                mcp_credential_refs(config)
            },
            trust_state: config.trust_state.clone(),
            allowed_tool_name_prefixes: config.allowed_tool_name_prefixes.clone(),
            allowed_resource_uri_prefixes: config.allowed_resource_uri_prefixes.clone(),
            latest_check: latest_check.clone(),
            next_action: Some(next_action),
            authorization_state: authorization
                .as_ref()
                .map(|authorization| authorization.state.as_str().to_owned()),
            authorization_reason_code: authorization
                .as_ref()
                .and_then(|authorization| authorization.reason_code.clone()),
            authorization_expiry: authorization
                .as_ref()
                .map(|authorization| authorization.expiry.as_str().to_owned()),
            authorization_redaction_marker: authorization
                .as_ref()
                .map(|authorization| authorization.redaction_marker.clone()),
            runtime_resolution: latest_check
                .as_ref()
                .and_then(|check| check.runtime_resolution.clone())
                .or_else(|| config.runtime_resolution.clone()),
            oauth_registration: config.oauth_registration.clone(),
        })
    }

    async fn mcp_authorization_lifecycle_for_config(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<Option<McpAuthorizationLifecycleSnapshot>> {
        if !matches!(config.transport.as_str(), "http" | "sse")
            || config.oauth_registration.is_none()
        {
            return Ok(None);
        }
        let (Some(device_store), Some(authorization_store)) = (
            self.deps.mcp_oauth_device_authorization_store.as_deref(),
            self.deps.mcp_authorization_store.as_deref(),
        ) else {
            return Ok(None);
        };
        let workspace_id = build_bootstrap_workspace();
        let server_id = McpServerId::new(config.server_id.clone())?;
        let Some(metadata_record) = device_store
            .current_oauth_metadata_for_server(
                &workspace_id,
                &server_id,
                &config_digest_without_prefix(config),
            )
            .await?
        else {
            return Ok(None);
        };
        let binding = metadata_record.registration.to_token_binding(
            workspace_id.clone(),
            server_id.clone(),
            metadata_record.config_digest.clone(),
        )?;
        if let Some(record) = authorization_store.current_authorization(&binding).await? {
            return Ok(Some(McpAuthorizationLifecycleSnapshot::from_record(
                &record,
                OffsetDateTime::now_utc(),
            )));
        }
        Ok(device_store
            .current_device_authorization_job(&workspace_id, &server_id)
            .await?
            .as_ref()
            .map(McpAuthorizationLifecycleSnapshot::from_device_authorization_job))
    }

    async fn mcp_authorization_lifecycle_for_loaded_config(
        &self,
        config: &zen_agent_adapters::McpServerConfig,
    ) -> Result<Option<McpAuthorizationLifecycleSnapshot>> {
        let oauth_registration =
            config
                .oauth_registration
                .as_ref()
                .map(|oauth| McpOperatorOAuthRegistrationSummary {
                    issuer: oauth.issuer.clone(),
                    client_id: oauth.client_id.clone(),
                    scopes: oauth.scopes.clone(),
                    audience: oauth.audience.clone(),
                    resource: oauth.resource.clone(),
                    grant_policy: oauth.grant_policy.clone(),
                });
        let operator_config = McpOperatorConfigInput {
            server_id: config.server_id.clone(),
            display_name: config.display_name.clone(),
            enabled: config.enabled,
            transport: config.transport.clone(),
            command: config.command.clone(),
            runtime_kind: config.runtime_kind.clone(),
            script_entrypoint: config.script_entrypoint.clone(),
            runtime_resolution: None,
            endpoint_url: config.endpoint_url.clone(),
            args: config.args.clone(),
            working_dir: config.working_dir.clone(),
            env_keys: config.env_keys.clone(),
            credential_ref: None,
            header_ref_names: config
                .header_bindings
                .iter()
                .map(|binding| binding.name.clone())
                .collect(),
            credential_env_keys: config
                .credential_definitions
                .iter()
                .map(|definition| definition.env_key.clone())
                .collect(),
            timeout_secs: config.timeout_secs,
            connect_timeout_secs: config.connect_timeout_secs,
            request_timeout_secs: config.request_timeout_secs,
            tool_execution_timeout_secs: config.tool_execution_timeout_secs,
            max_response_bytes: config.max_response_bytes,
            allow_localhost: config.allow_localhost,
            startup_policy: config.startup_policy.clone(),
            allowed_tool_name_prefixes: config.allowed_tool_name_prefixes.clone(),
            allowed_tool_names: config.allowed_tool_names.clone(),
            allowed_resource_uri_prefixes: config.allowed_resource_uri_prefixes.clone(),
            read_only: config.read_only,
            operator_attest_read_only: config.operator_attest_read_only,
            trust_state: None,
            oauth_registration,
        };
        self.mcp_authorization_lifecycle_for_config(&operator_config)
            .await
    }

    pub(crate) async fn record_mcp_authorization_blocked_check(
        &self,
        server_id: &str,
        reason_code: impl Into<String>,
    ) -> Result<McpServerCheckEvidence> {
        let config = self
            .mcp_operator_config(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))?;
        let evidence = self
            .build_mcp_check_evidence(
                &config,
                McpOperatorServerRuntimeState::Blocked,
                reason_code.into(),
                "MCP OAuth authorization refresh failed before check".to_owned(),
                "authorization_blocked".to_owned(),
                config.timeout_secs.saturating_mul(1000),
                Some("authorization".to_owned()),
                0,
                0,
                0,
                0,
            )
            .await?;
        self.mcp_operator_store()?
            .record_mcp_server_check_evidence(evidence.clone())
            .await?;
        Ok(evidence)
    }

    async fn build_mcp_check_evidence(
        &self,
        config: &McpOperatorConfigInput,
        runtime_state: McpOperatorServerRuntimeState,
        reason_code: impl Into<String>,
        message: String,
        startup_result: String,
        timeout_ms: u64,
        transport_error_category: Option<String>,
        tool_count: u32,
        resource_count: u32,
        degraded_resource_count: u32,
        degraded_tool_count: u32,
    ) -> Result<McpServerCheckEvidence> {
        Ok(McpServerCheckEvidence {
            evidence_id: Uuid::new_v4().to_string(),
            workspace_id: build_bootstrap_workspace().0,
            server_id: config.server_id.clone(),
            config_digest: digest_mcp_config(config),
            runtime_state: runtime_state.as_str().to_owned(),
            reason_code: reason_code.into(),
            message,
            credential_refs: mcp_credential_refs(config),
            trust_state: config.trust_state.clone(),
            startup_result,
            timeout_ms,
            tool_count,
            resource_count,
            degraded_resource_count,
            degraded_tool_count,
            transport: config.transport.clone(),
            endpoint_summary: endpoint_summary(config.endpoint_url.as_deref()),
            network_egress_posture: network_egress_posture(config, runtime_state),
            tls_policy: tls_policy(config.endpoint_url.as_deref()),
            response_byte_bound: config.max_response_bytes,
            transport_error_category,
            redaction_marker: "credential_refs_only".to_owned(),
            checked_at: now_rfc3339()?,
            runtime_resolution: config.runtime_resolution.clone(),
        })
    }

    pub(crate) fn inspect_dependency_preparation(
        workspace_root: &Path,
        declaration: DependencyPreparationDeclaration,
    ) -> Result<DependencyPreparationSnapshot> {
        LocalDependencyPreparationInspector::new().inspect(workspace_root, declaration)
    }

    pub(crate) fn create_dependency_preparation_proposal(
        workspace_root: &Path,
        declaration: DependencyPreparationDeclaration,
    ) -> Result<DependencyPreparationProposal> {
        let inspector = LocalDependencyPreparationInspector::new();
        let snapshot = inspector.inspect(workspace_root, declaration)?;
        inspector.build_prepare_proposal(&snapshot)
    }

    pub(crate) fn review_dependency_preparation_proposal(
        mut proposal: DependencyPreparationProposal,
        decision: DependencyPreparationReviewDecision,
    ) -> DependencyPreparationProposal {
        proposal.review_decision = Some(decision);
        proposal.reason_code = match decision {
            DependencyPreparationReviewDecision::Approved => {
                DependencyPreparationReasonCode::Approved
            }
            DependencyPreparationReviewDecision::Rejected => {
                DependencyPreparationReasonCode::Rejected
            }
        };
        proposal
    }

    pub(crate) fn run_dependency_preparation_proposal(
        proposal: &DependencyPreparationProposal,
    ) -> DependencyPreparationRunEvidence {
        DependencyPreparationRunEvidence {
            proposal_id: proposal.proposal_id.clone(),
            state: DependencyReadinessState::PolicyBlocked.as_str().to_owned(),
            reason_code: DependencyPreparationReasonCode::RunDisabled
                .as_str()
                .to_owned(),
            message: "Dependency preparation run is disabled in v0.7.9-M2.".to_owned(),
        }
    }

    pub(crate) async fn run_managed_runtime_bootstrap_workflow(
        bootstrapper: &dyn RuntimeBootstrapPort,
        resolver: &dyn RuntimeResolverPort,
        input: ManagedRuntimeBootstrapWorkflowInput,
    ) -> Result<ManagedRuntimeBootstrapWorkflowOutput> {
        let bootstrap = bootstrapper
            .bootstrap_runtime(RuntimeBootstrapRequest {
                kind: input.kind,
                config: input.config.clone(),
                source_policy: input.source_policy,
            })
            .await?;

        let resolved = if bootstrap.state == RuntimeResolutionState::Ready {
            Some(
                resolver
                    .resolve_runtime(RuntimeResolveRequest {
                        kind: input.kind,
                        config: input.config,
                    })
                    .await?,
            )
        } else {
            None
        };

        Ok(ManagedRuntimeBootstrapWorkflowOutput {
            bootstrap,
            resolved,
        })
    }

    pub(crate) async fn list_managed_runtime_cache_entries(
        lifecycle: &dyn RuntimeCacheLifecyclePort,
        input: ManagedRuntimeCacheLifecycleInput,
    ) -> Result<Vec<RuntimeCacheEntrySnapshot>> {
        lifecycle
            .list_cache_entries(RuntimeCacheLifecycleListRequest {
                config: input.config,
            })
            .await
    }

    pub(crate) async fn inspect_managed_runtime_cache_entry(
        lifecycle: &dyn RuntimeCacheLifecyclePort,
        input: ManagedRuntimeCacheEntryInput,
    ) -> Result<RuntimeCacheEntrySnapshot> {
        lifecycle
            .inspect_cache_entry(RuntimeCacheLifecycleInspectRequest {
                config: input.config,
                cache_key: input.cache_key,
            })
            .await
    }

    pub(crate) async fn verify_managed_runtime_cache_entry(
        lifecycle: &dyn RuntimeCacheLifecyclePort,
        input: ManagedRuntimeCacheEntryInput,
    ) -> Result<RuntimeCacheEntrySnapshot> {
        lifecycle
            .verify_cache_entry(RuntimeCacheLifecycleVerifyRequest {
                config: input.config,
                cache_key: input.cache_key,
            })
            .await
    }

    pub(crate) async fn create_managed_runtime_cache_prune_proposal(
        lifecycle: &dyn RuntimeCacheLifecyclePort,
        input: ManagedRuntimeCacheLifecycleInput,
    ) -> Result<RuntimeCachePruneProposal> {
        lifecycle
            .create_prune_proposal(RuntimeCachePruneProposalRequest {
                config: input.config,
            })
            .await
    }

    pub(crate) async fn apply_managed_runtime_cache_cleanup(
        lifecycle: &dyn RuntimeCacheLifecyclePort,
        input: ManagedRuntimeCacheCleanupInput,
    ) -> Result<RuntimeCacheCleanupEvidence> {
        if !input.apply {
            return Ok(RuntimeCacheCleanupEvidence {
                proposal_id: input.proposal.proposal_id,
                applied: false,
                deleted_cache_keys: Vec::new(),
                skipped_cache_keys: input
                    .proposal
                    .entries
                    .into_iter()
                    .map(|entry| entry.cache_key)
                    .collect(),
                reason_code: RuntimeCacheLifecycleReasonCode::CleanupNoop,
                operator_hint: Some("Cleanup requires explicit operator intent.".to_owned()),
            });
        }

        lifecycle
            .apply_cleanup(RuntimeCacheCleanupApplyRequest {
                config: input.config,
                proposal: input.proposal,
            })
            .await
    }

    pub(crate) async fn list_managed_runtime_statuses(
        resolver: &dyn RuntimeResolverPort,
        input: ManagedRuntimeStatusInput,
    ) -> Result<Vec<ManagedRuntimeStatusSnapshot>> {
        let latest_bootstrap = input.latest_bootstrap;
        let mut statuses = Vec::new();
        for kind in [ManagedRuntimeKind::Node, ManagedRuntimeKind::Python] {
            let evidence = resolver
                .resolve_runtime(RuntimeResolveRequest {
                    kind,
                    config: input.config.clone(),
                })
                .await?;
            let enabled = match kind {
                ManagedRuntimeKind::Node => input.config.node.enabled,
                ManagedRuntimeKind::Python => input.config.python.enabled,
            };
            statuses.push(status_from_managed_runtime_evidence(
                evidence,
                enabled,
                latest_bootstrap
                    .iter()
                    .find(|bootstrap| bootstrap.runtime_kind == kind),
            ));
        }
        Ok(statuses)
    }

    pub(crate) async fn read_mcp_resource(
        &self,
        request: ReadMcpResourceRequest,
    ) -> Result<McpResourceReadSnapshot> {
        if self
            .mcp_operator_config(&request.server_id)
            .is_some_and(|config| config.transport == "stdio")
        {
            return Err(anyhow!(MCP_STDIO_SESSION_CONTEXT_REQUIRED));
        }
        let mcp_client = self
            .deps
            .mcp_client
            .clone()
            .ok_or_else(|| anyhow!("MCP client is not configured"))?;
        Self::read_mcp_resource_with_client(mcp_client, request).await
    }

    pub(crate) async fn read_mcp_resource_with_client(
        mcp_client: Arc<dyn McpClientPort>,
        request: ReadMcpResourceRequest,
    ) -> Result<McpResourceReadSnapshot> {
        let (normalized_resource_uri, raw_resource_uri) =
            Self::normalize_mcp_resource_uri(&request.server_id, &request.resource_uri)?;
        if !request
            .allowed_uri_prefixes
            .iter()
            .any(|prefix| normalized_resource_uri.starts_with(prefix))
        {
            return Err(anyhow!(
                "{}: MCP resource URI is outside allowed prefixes",
                McpReadinessReasonCode::ResourcePrefixBlocked.as_str()
            ));
        }

        let status = mcp_client.connection_status(&request.server_id).await?;
        if status.state != McpConnectionState::Ready.as_str() {
            return Err(anyhow!(
                "MCP server {} is not ready: {}",
                request.server_id,
                status.message
            ));
        }

        let result = mcp_client
            .read_resource(McpReadResourceRequest {
                server_id: request.server_id.clone(),
                resource_uri: raw_resource_uri,
                max_result_bytes: request.max_result_bytes,
            })
            .await?;
        let reason_code = "mcp.resource.read_succeeded";
        let truncation_reason_code = result
            .truncated
            .then(|| McpReadinessReasonCode::OutputTruncated.as_str().to_owned());
        let audit_json = serde_json::json!({
            "contract_kind": "mcp_resource_read",
            "server_id": request.server_id,
            "normalized_resource_uri": normalized_resource_uri,
            "raw_resource_uri": result.resource_uri,
            "outcome": "SUCCEEDED",
            "original_bytes": result.original_bytes,
            "returned_bytes": result.returned_bytes,
            "truncated": result.truncated,
            "reason_code": reason_code,
            "truncation_reason_code": truncation_reason_code,
        })
        .to_string();

        Ok(McpResourceReadSnapshot {
            server_id: result.server_id,
            normalized_resource_uri,
            outcome: "SUCCEEDED".to_owned(),
            original_bytes: result.original_bytes as u32,
            returned_bytes: result.returned_bytes as u32,
            truncated: result.truncated,
            reason_code: reason_code.to_owned(),
            truncation_reason_code,
            reason: "MCP resource read succeeded".to_owned(),
            audit_json,
        })
    }

    pub(crate) fn normalize_mcp_resource_uri(
        server_id: &str,
        resource_uri: &str,
    ) -> Result<(String, String)> {
        let mcp_prefix = "mcp://";
        if let Some(rest) = resource_uri.strip_prefix(mcp_prefix) {
            let (uri_server_id, raw_resource_uri) = rest
                .split_once('/')
                .ok_or_else(|| anyhow!("invalid MCP resource URI"))?;
            if uri_server_id != server_id {
                return Err(anyhow!("MCP resource URI server does not match request"));
            }
            if raw_resource_uri.is_empty() {
                return Err(anyhow!("invalid MCP resource URI"));
            }
            return Ok((resource_uri.to_owned(), raw_resource_uri.to_owned()));
        }

        Ok((
            format!("mcp://{server_id}/{resource_uri}"),
            resource_uri.to_owned(),
        ))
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
}

fn mcp_operator_config_from_registry_draft(
    draft: &McpRegistryDraft,
) -> Result<McpOperatorConfigInput> {
    let server_id = draft.candidate().server_package_id().to_owned();
    let raw_tool_prefix = format!("mcp.{server_id}.");
    let allowed_tool_names = draft
        .allowed_tool_names()
        .iter()
        .map(|tool_name| {
            tool_name
                .strip_prefix(&raw_tool_prefix)
                .filter(|raw_tool_name| !raw_tool_name.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("mcp.registry.draft_tool_name_mismatch"))
        })
        .collect::<Result<Vec<_>>>()?;
    let transport = draft.transport().as_str().to_owned();
    let is_stdio = transport == "stdio";

    Ok(McpOperatorConfigInput {
        server_id: server_id.clone(),
        display_name: server_id,
        enabled: true,
        transport,
        command: is_stdio.then(|| draft.endpoint_or_command().to_owned()),
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        endpoint_url: (!is_stdio).then(|| draft.endpoint_or_command().to_owned()),
        args: draft.args().to_vec(),
        working_dir: None,
        env_keys: vec![],
        credential_ref: None,
        header_ref_names: vec![],
        credential_env_keys: vec![],
        timeout_secs: 30,
        connect_timeout_secs: 10,
        request_timeout_secs: 30,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 65_536,
        allow_localhost: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: vec![],
        allowed_tool_names,
        allowed_resource_uri_prefixes: vec![],
        read_only: true,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: None,
    })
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

fn session_skill_not_found() -> SessionSkillAttachmentServiceError {
    SessionSkillAttachmentServiceError::new(
        SessionSkillAttachmentServiceErrorKind::NotFound,
        "skill.session.not_found",
    )
}

fn session_skill_unavailable() -> SessionSkillAttachmentServiceError {
    SessionSkillAttachmentServiceError::new(
        SessionSkillAttachmentServiceErrorKind::Unavailable,
        "skill.session.unavailable",
    )
}

fn session_skill_internal() -> SessionSkillAttachmentServiceError {
    SessionSkillAttachmentServiceError::new(
        SessionSkillAttachmentServiceErrorKind::Internal,
        "skill.session.internal",
    )
}

fn map_preview_mutation_error(
    error: SkillPreviewServiceError,
) -> SessionSkillAttachmentServiceError {
    let kind = match error.kind() {
        SkillPreviewServiceErrorKind::InvalidArgument => {
            SessionSkillAttachmentServiceErrorKind::InvalidArgument
        }
        SkillPreviewServiceErrorKind::NotFound => SessionSkillAttachmentServiceErrorKind::NotFound,
        SkillPreviewServiceErrorKind::ScopeMismatch => {
            SessionSkillAttachmentServiceErrorKind::Conflict
        }
        SkillPreviewServiceErrorKind::Unavailable => {
            SessionSkillAttachmentServiceErrorKind::Unavailable
        }
        SkillPreviewServiceErrorKind::Internal => SessionSkillAttachmentServiceErrorKind::Internal,
    };
    SessionSkillAttachmentServiceError::new(kind, error.reason_code())
}

fn map_session_skill_state_error(
    error: crate::session::session_skill_state::SessionSkillStateServiceError,
) -> SessionSkillAttachmentServiceError {
    use crate::session::session_skill_state::SessionSkillStateServiceErrorKind as Kind;
    let kind = match error.kind() {
        Kind::InvalidArgument => SessionSkillAttachmentServiceErrorKind::InvalidArgument,
        Kind::NotFound => SessionSkillAttachmentServiceErrorKind::NotFound,
        Kind::Conflict | Kind::ConfirmationRevalidationRequired => {
            SessionSkillAttachmentServiceErrorKind::Conflict
        }
        Kind::PersistenceUnavailable => SessionSkillAttachmentServiceErrorKind::Unavailable,
    };
    SessionSkillAttachmentServiceError::new(kind, error.reason_code())
}

fn skill_evidence<T: serde::Serialize>(
    event_kind: RuntimeEventKind,
    payload: &T,
) -> Result<SkillDiscoveryEvidenceRecord, SessionSkillAttachmentServiceError> {
    Ok(SkillDiscoveryEvidenceRecord {
        event_kind,
        payload_json: serde_json::to_string(payload).map_err(|_| session_skill_internal())?,
    })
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
}

fn config_digest_without_prefix(config: &McpOperatorConfigInput) -> String {
    let digest = digest_mcp_config(config);
    digest
        .strip_prefix("sha256:")
        .unwrap_or(digest.as_str())
        .to_owned()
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

fn status_from_managed_runtime_evidence(
    evidence: RuntimeResolutionEvidence,
    enabled: bool,
    latest_bootstrap: Option<&RuntimeBootstrapEvidence>,
) -> ManagedRuntimeStatusSnapshot {
    ManagedRuntimeStatusSnapshot {
        runtime_kind: evidence.runtime_kind.as_str().to_owned(),
        enabled,
        required_version: evidence.required_version,
        resolution_state: evidence.state.as_str().to_owned(),
        resolution_source: evidence.source.as_str().to_owned(),
        reason_code: evidence.reason_code.as_str().to_owned(),
        resolved_version: evidence.resolved_version,
        path_label: evidence.path_label,
        cache_key: evidence.cache_key,
        checksum_state: evidence.checksum_state,
        download_source_label: evidence.download_source_label,
        operator_hint: evidence.operator_hint,
        side_effects: evidence.side_effects.as_str().to_owned(),
        latest_bootstrap: latest_bootstrap.map(|bootstrap| ManagedRuntimeLatestBootstrapSummary {
            state: bootstrap.state.as_str().to_owned(),
            reason_code: bootstrap.reason_code.as_str().to_owned(),
            source: bootstrap.source.as_str().to_owned(),
            cache_key: bootstrap.cache_key.clone(),
            checksum_state: bootstrap.checksum_state.clone(),
            download_source_label: bootstrap.download_source_label.clone(),
            path_label: bootstrap.path_label.clone(),
        }),
    }
}

fn now_rfc3339() -> Result<String> {
    format_rfc3339(OffsetDateTime::now_utc())
}
