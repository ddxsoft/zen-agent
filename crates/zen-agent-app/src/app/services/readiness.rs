use std::{path::PathBuf, sync::Arc};

use zen_agent_adapters::{classify_shell_command, classify_workspace_path};
use zen_agent_domain::{CredentialScope, PersonalBudgetLimit};
use zen_agent_ports::{
    CredentialReadinessQuery, HookLifecycleReadinessQuery, SessionSkillOperationsStorePort,
};

use crate::app::{
    composition::RuntimeOptions,
    contracts::{
        ReadinessExtensionReader, ReadinessLearningReader, ReadinessPromptContextReader,
        ReadinessProviderReader, ReadinessSessionReader, ReadinessSkillReader, ReadinessToolReader,
    },
};
use crate::readiness::snapshot::{ReadinessCheckSnapshot, ReadinessRequest, ReadinessSnapshot};
use crate::readiness::workflow::{
    build_basic_readiness_snapshot, build_credential_readiness_check,
    build_hook_lifecycle_readiness_check, build_mcp_credential_readiness_check,
    build_memory_deposition_readiness_check, build_path_readiness_check,
    build_provider_readiness_check, build_readiness_snapshot, build_sandbox_readiness_check,
    build_session_skill_readiness_check, build_shell_readiness_check, BasicReadinessInput,
    CredentialReadinessInput, CredentialReadinessReferenceInput, HookReadinessInput,
    MemoryDepositionReadinessInput, PathReadinessInput, ReadinessBuildInput,
    SessionSkillReadinessInput, ShellReadinessInput,
};

#[derive(Clone)]
pub(crate) struct ReadinessServiceDeps {
    pub session_reader: Arc<dyn ReadinessSessionReader>,
    pub provider_reader: Arc<dyn ReadinessProviderReader>,
    pub tool_reader: Arc<dyn ReadinessToolReader>,
    pub extension_reader: Arc<dyn ReadinessExtensionReader>,
    pub skill_reader: Arc<dyn ReadinessSkillReader>,
    pub learning_reader: Arc<dyn ReadinessLearningReader>,
    pub prompt_context_reader: Arc<dyn ReadinessPromptContextReader>,
    pub frontier_policy_store: Arc<dyn zen_agent_ports::WorkspaceFrontierRuntimePolicyStorePort>,
    pub knowledge: Arc<super::knowledge::KnowledgeService>,
    pub session_skill_operations: Arc<dyn SessionSkillOperationsStorePort>,
    pub session_skill_stores_configured: bool,
    pub options: RuntimeOptions,
    #[allow(dead_code)]
    pub workspace_root: PathBuf,
    #[allow(dead_code)]
    pub session_tool_budget_limit: PersonalBudgetLimit,
}

#[derive(Clone)]
pub(crate) struct ReadinessService {
    deps: ReadinessServiceDeps,
}

impl ReadinessService {
    pub(crate) fn new(deps: ReadinessServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "readiness"
    }

    pub(crate) async fn get_readiness(
        &self,
        request: ReadinessRequest,
    ) -> anyhow::Result<ReadinessSnapshot> {
        self.build_readiness(request).await
    }

    async fn build_readiness(
        &self,
        request: ReadinessRequest,
    ) -> anyhow::Result<ReadinessSnapshot> {
        let session_resolution = self
            .deps
            .session_reader
            .resolve_readiness_session(request.session_id.as_deref())
            .await?;
        let workspace_id = session_resolution.workspace_id;
        let session = session_resolution.session;
        let session_found = session_resolution.session_found;

        let requested_tool_name = self
            .deps
            .provider_reader
            .requested_tool_name(request.prompt_text.as_deref());
        let (provider, llm_compaction_provider_capable) = self
            .deps
            .provider_reader
            .provider_readiness_input(requested_tool_name.is_some());

        let mut checks = build_basic_readiness_snapshot(BasicReadinessInput {
            workspace_id: workspace_id.clone(),
            session_id: request.session_id.clone(),
            session_found,
        })?
        .checks;
        checks.push(build_sandbox_readiness_check(
            self.deps.options.sandbox_readiness_provider.snapshot(),
        ));
        checks.push(build_provider_readiness_check(provider));
        checks.push(build_credential_readiness_check(
            self.load_credential_readiness_input(CredentialReadinessQuery::default())
                .await?,
        ));
        checks.push(build_mcp_credential_readiness_check(
            self.load_credential_readiness_input(CredentialReadinessQuery {
                scope: Some(CredentialScope::Mcp),
            })
            .await?,
        ));

        let tool_diagnostics = self.deps.tool_reader.inspect_tool_diagnostics().await?;
        let recommend_tool = tool_diagnostics
            .tools
            .iter()
            .find(|tool| tool.name == "skill.recommend");
        let preview_tool = tool_diagnostics
            .tools
            .iter()
            .find(|tool| tool.name == "skill.preview");
        let store_inspection = self
            .deps
            .session_skill_operations
            .inspect_session_skill_store(time::OffsetDateTime::now_utc())
            .await;
        let store_error = store_inspection.is_err();
        let metrics = crate::inspect_session_skill_metrics(
            self.deps.session_skill_operations.as_ref(),
            time::OffsetDateTime::now_utc(),
        )
        .await
        .ok();
        checks.push(build_session_skill_readiness_check(
            SessionSkillReadinessInput {
                proposal_store_configured: self.deps.session_skill_stores_configured,
                state_store_configured: self.deps.session_skill_stores_configured,
                operations_store_configured: self.deps.session_skill_stores_configured,
                store_counts: store_inspection.ok(),
                store_error,
                discovery_tools_enabled: self.deps.options.skill_discovery_tools_enabled,
                recommend_tool_registered: recommend_tool.is_some(),
                preview_tool_registered: preview_tool.is_some(),
                recommend_tool_visible: recommend_tool.is_some_and(|tool| tool.model_visible),
                preview_tool_visible: preview_tool.is_some_and(|tool| tool.model_visible),
                proposal_creation_enabled: self.deps.options.skill_proposal_creation_enabled,
                prompt_inheritance_enabled: self
                    .deps
                    .options
                    .session_skill_prompt_inheritance_enabled,
                cleanup_enabled: self.deps.options.session_skill_maintenance_policy.enabled,
                metrics,
            },
        ));
        checks.extend(
            self.deps
                .tool_reader
                .inspect_tool_readiness_checks(&tool_diagnostics, requested_tool_name.clone()),
        );
        checks.extend(
            self.deps
                .extension_reader
                .inspect_extension_readiness_checks()
                .await?,
        );
        checks.extend(
            self.deps
                .extension_reader
                .inspect_static_external_readiness_checks()
                .await?,
        );
        let (skill_check, skill_resolution_for_prompt) = self
            .deps
            .skill_reader
            .inspect_skill_readiness_with_resolution(&workspace_id, &request.skill_names)
            .await?;
        checks.push(skill_check);
        checks.extend(
            self.deps
                .learning_reader
                .inspect_learning_readiness_checks()
                .await?,
        );
        let frontier_policy = if session.is_some() {
            Some(
                crate::app::frontier_rollout::resolve_frontier_runtime_policy(
                    &self.deps.options,
                    self.deps.frontier_policy_store.as_ref(),
                    &workspace_id,
                )
                .await?,
            )
        } else {
            None
        };
        let prompt_input = self
            .deps
            .prompt_context_reader
            .estimate_prompt_context_readiness_input(
                session.as_ref(),
                &workspace_id,
                request.prompt_text.as_deref(),
                &skill_resolution_for_prompt,
                frontier_policy,
            )
            .await?;
        checks.push(
            self.deps
                .prompt_context_reader
                .inspect_prompt_context_readiness_check(prompt_input),
        );
        checks.push(
            self.deps
                .prompt_context_reader
                .inspect_llm_compaction_readiness_check(
                    session.as_ref().map(|session| &session.session_id),
                    llm_compaction_provider_capable,
                )
                .await?,
        );
        checks.push(build_knowledge_readiness_check(
            self.deps
                .knowledge
                .readiness_for_operator(time::OffsetDateTime::now_utc())
                .await
                .map_err(anyhow::Error::new)?,
        )?);
        let memory_deposition_policy = &self.deps.options.memory_deposition_policy;
        let semantic = if let Some(deps) = &self.deps.options.semantic_memory {
            // This operator request has no verified actor. A supplied Team
            // session ID cannot grant access to tenant index diagnostics.
            let owner = if self.deps.options.team_enforced {
                None
            } else {
                session
                    .as_ref()
                    .filter(|s| s.owner_id == zen_agent_domain::UserId::local_single_user())
                    .map(|s| s.owner_id)
                    .or_else(|| {
                        request
                            .session_id
                            .is_none()
                            .then(zen_agent_domain::UserId::local_single_user)
                    })
            };
            if let Some(owner) = owner {
                let scope = zen_agent_domain::MemoryVectorIndexScope::new(
                    owner,
                    workspace_id.clone(),
                    vec![
                        zen_agent_domain::MemoryScope::User,
                        zen_agent_domain::MemoryScope::Workspace,
                    ],
                )?;
                deps.snapshot(&scope).await.unwrap_or_else(|_|serde_json::json!({"state":"unhealthy","reason_code":"semantic.store_unavailable","side_effects":"none"}))
            } else {
                serde_json::json!({"state":"unavailable","reason_code":"team.retrieval.denied","side_effects":"none"})
            }
        } else if self.deps.options.semantic_memory_setup_reason.is_some() {
            serde_json::json!({"state":"setup_needed","reason_code":"semantic.setup_needed","side_effects":"none"})
        } else {
            serde_json::json!({"state":"disabled","side_effects":"none"})
        };
        let semantic_state = semantic["state"].as_str().unwrap_or("unhealthy");
        checks.push(ReadinessCheckSnapshot {
            check_id: "memory.semantic".into(),
            category: "diagnostics".into(),
            state: if matches!(semantic_state, "ready" | "disabled") {
                "ready"
            } else {
                "warning"
            }
            .into(),
            reason_code: format!("readiness.memory.semantic.{semantic_state}"),
            message:
                "Local semantic index status; recall retains quality, privacy and operator gates."
                    .into(),
            evidence_json: serde_json::to_string(&semantic)?,
            next_action: if semantic_state == "setup_needed" {
                Some("Prepare the locked local model and restart the service.".into())
            } else {
                None
            },
        });
        checks.push(build_memory_deposition_readiness_check(
            MemoryDepositionReadinessInput {
                policy_enabled: memory_deposition_policy.enabled,
                archivist_mode: memory_deposition_policy.archivist_mode.as_str().to_owned(),
                archivist_trigger: memory_deposition_policy
                    .archivist_trigger
                    .as_str()
                    .to_owned(),
                store_available: true,
                latest_candidate_count: None,
                latest_run_count: None,
            },
        ));
        checks.push(
            self.deps
                .tool_reader
                .inspect_policy_sandbox_budget_readiness_check(
                    session.as_ref().and(request.session_id.as_deref()),
                    requested_tool_name,
                    &tool_diagnostics,
                )
                .await?,
        );

        checks.push(build_hook_lifecycle_readiness_check(
            self.load_hook_readiness_input().await?,
        ));

        let shell_classification = request.shell_command.as_deref().map(classify_shell_command);
        checks.push(build_shell_readiness_check(ShellReadinessInput {
            classification: shell_classification
                .as_ref()
                .map(|classification| classification.classification.clone()),
            reason_code: shell_classification
                .as_ref()
                .map(|classification| classification.reason_code.clone()),
            hint: shell_classification
                .as_ref()
                .map(|classification| classification.hint.clone()),
            command_preview_present: request.shell_command.is_some(),
        }));

        let path_classification = request.path.as_deref().map(classify_workspace_path);
        checks.push(build_path_readiness_check(PathReadinessInput {
            state: path_classification
                .as_ref()
                .map(|classification| classification.state.clone()),
            reason_code: path_classification
                .as_ref()
                .map(|classification| classification.reason_code.clone()),
            normalized_path_hint: path_classification
                .as_ref()
                .map(|classification| classification.normalized_path_hint.clone()),
            path_preview_present: request.path.is_some(),
        }));

        build_readiness_snapshot(ReadinessBuildInput {
            workspace_id,
            session_id: request.session_id,
            checks,
        })
    }

    async fn load_credential_readiness_input(
        &self,
        query: CredentialReadinessQuery,
    ) -> anyhow::Result<CredentialReadinessInput> {
        let Some(pool) = self.deps.options.credential_pool.as_ref() else {
            return Ok(CredentialReadinessInput::default());
        };
        let snapshot = pool.readiness_snapshot(query).await?;
        Ok(CredentialReadinessInput {
            total_count: snapshot.total_count,
            configured_count: snapshot.configured_count,
            missing_count: snapshot.missing_count,
            invalid_count: snapshot.invalid_count,
            disabled_count: snapshot.disabled_count,
            setup_needed_count: snapshot.setup_needed_count,
            missing_env_keys: snapshot
                .references
                .iter()
                .filter_map(|item| item.missing_env_key.clone())
                .collect(),
            redaction_markers: snapshot
                .references
                .iter()
                .map(|item| item.redaction_marker.clone())
                .collect(),
            reason_codes: snapshot
                .references
                .iter()
                .filter_map(|item| item.reason_code.clone())
                .collect(),
            references: snapshot
                .references
                .into_iter()
                .map(|item| CredentialReadinessReferenceInput {
                    credential_ref: item.credential_ref.as_str().to_owned(),
                    kind: item.kind.as_str().to_owned(),
                    scope: item.scope.as_str().to_owned(),
                    source: item.source.as_str().to_owned(),
                    state: item.state.as_str().to_owned(),
                    missing_env_key: item.missing_env_key,
                    last_checked_at: item.last_checked_at,
                    rotation_hint: item.rotation_hint,
                    redaction_marker: item.redaction_marker,
                    reason_code: item.reason_code,
                })
                .collect(),
        })
    }

    async fn load_hook_readiness_input(&self) -> anyhow::Result<HookReadinessInput> {
        let Some(registry) = self.deps.options.hook_registry.as_ref() else {
            return Ok(HookReadinessInput::default());
        };
        let snapshot = registry
            .lifecycle_readiness(HookLifecycleReadinessQuery::default())
            .await?;
        Ok(HookReadinessInput {
            total_count: snapshot.total_count,
            enabled_count: snapshot.enabled_count,
            disabled_count: snapshot.disabled_count,
            blocked_count: snapshot.blocked_count,
            setup_needed_count: snapshot.setup_needed_count,
            audit_only_count: snapshot.audit_only_count,
            external_execution_blocked_count: snapshot.external_execution_blocked_count,
            trusted_count: snapshot.trusted_count,
            needs_review_count: snapshot.needs_review_count,
            trust_blocked_count: snapshot.trust_blocked_count,
            unknown_trust_count: snapshot.unknown_trust_count,
            supported_lifecycle_events: snapshot.supported_lifecycle_events,
            blocked_reasons: snapshot.blocked_reasons.clone(),
            reason_codes: snapshot.blocked_reasons,
        })
    }
}

fn build_knowledge_readiness_check(
    snapshot: super::knowledge::KnowledgeReadinessSnapshot,
) -> anyhow::Result<ReadinessCheckSnapshot> {
    let backends = snapshot
        .backends
        .iter()
        .map(|backend| {
            let check = backend.latest_check.as_ref().map(|check| {
                serde_json::json!({
                    "state": match check.state {
                        zen_agent_ports::KnowledgeCheckState::Ready => "ready",
                        zen_agent_ports::KnowledgeCheckState::Degraded => "degraded",
                        zen_agent_ports::KnowledgeCheckState::Blocked => "blocked",
                    },
                    "reason_code": check.reason_code.as_str(),
                    "inspected_count": check.inspected_count,
                    "readable_count": check.readable_count,
                    "failure_count": check.failure_count,
                    "latency_bucket": match check.latency_bucket {
                        zen_agent_ports::KnowledgeCheckLatencyBucket::Under10Ms => "under_10_ms",
                        zen_agent_ports::KnowledgeCheckLatencyBucket::Under50Ms => "under_50_ms",
                        zen_agent_ports::KnowledgeCheckLatencyBucket::Under200Ms => "under_200_ms",
                        zen_agent_ports::KnowledgeCheckLatencyBucket::UnderOneSecond => "under_one_second",
                        zen_agent_ports::KnowledgeCheckLatencyBucket::AtLeastOneSecond => "at_least_one_second",
                    },
                    "checked_at": check.checked_at.format(
                        &time::format_description::well_known::Rfc3339
                    ).ok(),
                })
            });
            serde_json::json!({
                "backend_id": backend.backend_id.as_str(),
                "display_name": backend.descriptor.display_name,
                "adapter_kind": backend.descriptor.adapter_kind,
                "enabled": backend.descriptor.policy.enabled,
                "required": backend.descriptor.policy.required,
                "prompt_retrieval": match backend.descriptor.policy.prompt_retrieval {
                    zen_agent_domain::KnowledgePromptRetrievalPolicy::Disabled => "disabled",
                    zen_agent_domain::KnowledgePromptRetrievalPolicy::Automatic => "automatic",
                },
                "source_scope": match backend.descriptor.source_scope {
                    zen_agent_domain::KnowledgeBackendSourceScope::Profile => "profile",
                    zen_agent_domain::KnowledgeBackendSourceScope::Workspace => "workspace",
                },
                "location_label": backend.descriptor.location_label,
                "capabilities": {
                    "keyword": backend.descriptor.capabilities.keyword,
                    "vector": backend.descriptor.capabilities.vector,
                    "hybrid": backend.descriptor.capabilities.hybrid,
                    "metadata_filter": backend.descriptor.capabilities.metadata_filter,
                    "fetch": backend.descriptor.capabilities.fetch,
                    "freshness": backend.descriptor.capabilities.freshness,
                    "citations": backend.descriptor.capabilities.citations,
                    "max_query_bytes": backend.descriptor.capabilities.max_query_bytes,
                    "max_top_k": backend.descriptor.capabilities.max_top_k,
                    "max_result_count": backend.descriptor.capabilities.max_result_count,
                    "max_result_bytes": backend.descriptor.capabilities.max_result_bytes,
                },
                "latest_check": check,
            })
        })
        .collect::<Vec<_>>();
    Ok(ReadinessCheckSnapshot {
        check_id: "knowledge.backends".to_owned(),
        category: "knowledge".to_owned(),
        state: snapshot.state.clone(),
        reason_code: snapshot.reason_code.clone(),
        message: "knowledge backend readiness derived from static configuration and cached checks"
            .to_owned(),
        evidence_json: serde_json::json!({
            "configured_count": snapshot.configured_count,
            "enabled_count": snapshot.enabled_count,
            "required_count": snapshot.required_count,
            "invalid_count": snapshot.invalid_count,
            "automatic_count": snapshot.automatic_count,
            "ready_check_count": snapshot.ready_check_count,
            "warning_count": snapshot.warning_count,
            "blocker_count": snapshot.blocker_count,
            "state": snapshot.state,
            "reason_code": snapshot.reason_code,
            "backends": backends,
            "side_effects": snapshot.side_effects,
        })
        .to_string(),
        next_action: match snapshot.state.as_str() {
            "blocked" => Some("Fix required automatic Knowledge backend configuration.".to_owned()),
            "warning" => Some("Inspect Knowledge backend readiness evidence.".to_owned()),
            _ => None,
        },
    })
}

#[cfg(test)]
impl ReadinessService {
    pub(crate) fn with_session_reader_for_test(
        &self,
        reader: Arc<dyn ReadinessSessionReader>,
    ) -> Self {
        let mut deps = self.deps.clone();
        deps.session_reader = reader;
        Self::new(deps)
    }
}
