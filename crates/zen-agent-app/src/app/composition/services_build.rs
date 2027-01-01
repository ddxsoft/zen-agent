#[allow(unused_imports)]
use super::*;

impl RuntimeServices {
    pub(crate) fn build(
        repos: &StorageRepos,
        adapters: &RuntimeAdapters,
        service_ports: &RuntimeServicePorts,
        options: &RuntimeOptions,
        skill_attachment_policy_source: SkillAttachmentPolicySource,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self {
        let session_skill_state = Arc::new(SessionSkillStateService::new(
            service_ports.session_skills.store.clone(),
        ));
        // One pool is shared by the tool dispatcher (promotion/poll/cancel) and
        // the session service (drain on interrupt), so a handle can never
        // outlive the session that owns it.
        let program_async_manager = options.program_async_manager.clone().unwrap_or_else(|| {
            Arc::new(crate::app::program_async_manager::ProgramAsyncRunManager::new())
        });
        // One lightweight shell pool is shared by the tool dispatcher
        // (promotion/poll/cancel) and the session service (drain on interrupt),
        // sourced from the same `Arc` the runtime accessor exposes.
        let shell_async_manager = options.shell_async_manager.clone();
        let session = Arc::new(
            SessionService::new(SessionServiceDeps {
                authorization_root: workspace_root.clone(),
                sessions: repos.core.sessions.clone(),
                runtime_events: repos.core.runtime_events.clone(),
                context_projections: repos.memory_and_context.context_projections.clone(),
                context_guard: repos.memory_and_context.context_guard.clone(),
                tasks: repos.core.tasks.clone(),
                approvals: repos.core.approvals.clone(),
                scoped_approvals: options.scoped_approval_handoff.clone(),
                background_jobs: repos.core.background_jobs.clone(),
                session_skills: session_skill_state.clone(),
                program_async_manager: Some(program_async_manager.clone()),
                shell_async_manager: shell_async_manager.clone(),
            })
            .with_team_identity_store(
                options
                    .team_feishu
                    .as_ref()
                    .and(options.team_stores.clone()),
            )
            .with_session_workspace(options.session_workspace.clone()),
        );
        let knowledge_runtime = options.knowledge.clone().unwrap_or_else(|| {
            Arc::new(crate::ReloadableKnowledgeRuntime::new(
                crate::RuntimeKnowledgeDeps::empty(),
            ))
        });
        if options.team_enforced || options.team_feishu.is_some() {
            let mut knowledge_deps = knowledge_runtime.snapshot();
            knowledge_deps.registry = match options.team_knowledge_store.clone() {
                Some(store) => Arc::new(zen_agent_adapters::TeamKnowledgeRegistry::new(
                    knowledge_deps.registry.clone(),
                    store,
                )),
                None => Arc::new(zen_agent_adapters::EmptyKnowledgeBackendRegistry),
            };
            knowledge_deps.coordinator = Arc::new(
                knowledge_deps
                    .coordinator
                    .with_registry(knowledge_deps.registry.clone()),
            );
            knowledge_runtime.replace(knowledge_deps);
        }
        let knowledge = Arc::new(KnowledgeService::new(KnowledgeServiceDeps {
            sessions: session.clone(),
            runtime: knowledge_runtime,
            prompt_guard: adapters.prompt_guard.clone(),
        }));
        let mut prompt_context = PromptContextService::new_with_policies(
            PromptContextServiceDeps {
                memories: repos.memory_and_context.memories.clone(),
                memory_deposition: repos.memory_and_context.memory_deposition.clone(),
                evidence: repos.memory_and_context.memory_evidence.clone(),
                profiles: repos.learning_and_skills.profiles.clone(),
                skill_registry: repos.learning_and_skills.skill_registry.clone(),
                vector_index: service_ports.memory_vector_index.clone(),
                hybrid_triage_evidence: options.hybrid_recall_triage_evidence.clone(),
                knowledge: Some(knowledge.clone()),
            },
            options.context_budget_policy.clone(),
            options.recall_rollout_policy.clone(),
        );
        prompt_context.set_semantic_memory(options.semantic_memory.clone());
        let prompt_context = Arc::new(prompt_context);
        let task = Arc::new(TaskService::new(TaskServiceDeps {
            web_retrieval: options.web_retrieval.clone(),
            memory_evidence: repos.memory_and_context.memory_evidence.clone(),
            runtime_events: repos.core.runtime_events.clone(),
            tasks: repos.core.tasks.clone(),
            task_events: repos.core.task_events.clone(),
            approvals: repos.core.approvals.clone(),
            remembered_approval_revoker: Some(repos.core.remembered_approval_revoker.clone()),
            scoped_approvals: options.scoped_approval_handoff.clone(),
            policy_tool_approvals: options.policy_tool_approval_handoff.clone(),
            sandbox_process_bridge: options.sandbox_process_bridge.clone(),
            tool_calls: repos.core.tool_calls.clone(),
            sessions: repos.core.sessions.clone(),
            background_jobs: repos.core.background_jobs.clone(),
            journal: session.clone(),
            memories: repos.memory_and_context.memories.clone(),
            memory_deposition: repos.memory_and_context.memory_deposition.clone(),
            learning_intents: repos.learning_and_skills.learning_intents.clone(),
            memory_deposition_policy: options.memory_deposition_policy.clone(),
            workspace_root: workspace_root.clone(),
            local_approval_profile_id: "local".to_owned(),
        }));
        let channel_delivery_source_authorization =
            Arc::new(RuntimeChannelDeliverySourceAuthorization::new(
                repos.channel_and_stewardship.stewardship.clone(),
                repos.channel_and_stewardship.autonomy.clone(),
            ));
        let channel = Arc::new(ChannelService::new(ChannelServiceDeps {
            team_identity: if options.team_enforced || options.team_feishu.is_some() {
                options
                    .team_stores
                    .as_ref()
                    .map(|stores| stores.identities.clone())
            } else {
                None
            },
            team_feishu: options.team_feishu.clone(),
            gateway_bindings: repos.channel_and_stewardship.gateway_bindings.clone(),
            channels: repos.channel_and_stewardship.channels.clone(),
            channel_pairings: repos.channel_and_stewardship.channel_pairings.clone(),
            channel_traces: repos.channel_and_stewardship.channel_traces.clone(),
            delivery_governance: repos
                .channel_and_stewardship
                .channel_delivery_governance
                .clone(),
            delivery_source_authorization: channel_delivery_source_authorization,
            credential_pool: options.credential_pool.clone(),
            sessions: session.clone(),
            control_sessions: session.clone(),
            tasks: task.clone(),
            extension_catalog: adapters.extensions.clone(),
            transport_registry: service_ports.channel_transport_registry.clone(),
        }));
        let autonomy = Arc::new(AutonomyService::new(AutonomyServiceDeps {
            autonomy: repos.channel_and_stewardship.autonomy.clone(),
            policy: adapters.policy.clone(),
        }));
        let stewardship = Arc::new(StewardshipService::new(StewardshipServiceDeps {
            stewardship: repos.channel_and_stewardship.stewardship.clone(),
            sessions: session.clone(),
            channels: channel.clone(),
            autonomy: autonomy.clone(),
            prompt_guard: adapters.prompt_guard.clone(),
            tasks: task.clone(),
            experiences: repos.learning_and_skills.experiences.clone(),
            profiles: repos.learning_and_skills.profiles.clone(),
            skill_registry: repos.learning_and_skills.skill_registry.clone(),
        }));
        let memory = Arc::new(MemoryService::new(MemoryServiceDeps {
            prompt_context: prompt_context.clone(),
            memories: repos.memory_and_context.memories.clone(),
            evidence: repos.memory_and_context.memory_evidence.clone(),
            deposition: repos.memory_and_context.memory_deposition.clone(),
            sessions: session.clone(),
            goals: stewardship.clone(),
            goal_links: stewardship.clone(),
            journal: session.clone(),
            background_jobs: repos.core.background_jobs.clone(),
            learning_intents: repos.learning_and_skills.learning_intents.clone(),
            deposition_policy: options.memory_deposition_policy.clone(),
        }));
        let skill_catalog_cache = Arc::new(SkillCatalogProjectionCache::new(
            Duration::from_secs(30),
            256,
        ));
        let skill_effectiveness = Arc::new(
            crate::SkillEffectivenessLearningService::with_skill_sources(
                repos
                    .learning_and_skills
                    .skill_effectiveness_feedback
                    .clone(),
                adapters.extensions.clone(),
                repos.learning_and_skills.skill_registry.clone(),
            ),
        );
        let extensions = Arc::new(ExtensionService::new(ExtensionServiceDeps {
            catalog: adapters.extensions.clone(),
            package_state: repos.learning_and_skills.skill_package_state.clone(),
            skill_semantic_retriever: options.skill_semantic_retriever.clone(),
            skill_registry: repos.learning_and_skills.skill_registry.clone(),
            skill_catalog_cache: skill_catalog_cache.clone(),
            authoring: Arc::new(crate::SkillAuthoringService::new_with_tools(
                workspace_root.clone(),
                Arc::new(zen_agent_adapters::FilesystemSkillPackageWriter::default()),
                adapters.extensions.clone(),
                adapters.tool_registry.clone(),
            )),
            tools: adapters.tool_registry.clone(),
            model_supports_tools: adapters.chat_model.supports_tools(),
            runtime_events: repos.core.runtime_events.clone(),
            tasks: repos.core.tasks.clone(),
            task_graphs: repos.core.task_graphs.clone(),
            workspace_root: workspace_root.clone(),
            mcp_client: options.mcp_client.clone(),
            mcp_operator_store: options.mcp_operator_store.clone(),
            mcp_registry_store: options.mcp_registry_store.clone(),
            mcp_config_store: options.mcp_config_store.clone(),
            mcp_tool_grants: options.mcp_tool_grant_store.clone(),
            mcp_operator_config_catalog: options.mcp_operator_config_catalog_shared.clone(),
            mcp_authorization_store: options.mcp_authorization_store.clone(),
            mcp_oauth_device_authorization_store: options
                .mcp_oauth_device_authorization_store
                .clone(),
            external_source_trust_policy: options.external_source_trust_policy_store.clone(),
            remote_registry_catalog: options.remote_registry_catalog.clone(),
            remote_registry_evidence: options.remote_registry_evidence_store.clone(),
            remote_registry_review: options.remote_registry_review_store.clone(),
            executable_source_lifecycle: options.executable_source_lifecycle_store.clone(),
            skill_effectiveness: skill_effectiveness.clone(),
            sessions: session.clone(),
            session_skill_state: session_skill_state.clone(),
            skill_daily_use_ui_enabled: options.skill_daily_use_ui_enabled,
            skill_proposal_creation_enabled: options.skill_proposal_creation_enabled,
            session_skill_prompt_inheritance_enabled: options
                .session_skill_prompt_inheritance_enabled,
            team_enforced: options.team_enforced || options.team_feishu.is_some(),
            sandbox_process_bridge: options.sandbox_process_bridge.clone(),
        }));
        let learning = Arc::new(LearningService::new(LearningServiceDeps {
            experiences: repos.learning_and_skills.experiences.clone(),
            learning_intents: repos.learning_and_skills.learning_intents.clone(),
            profiles: repos.learning_and_skills.profiles.clone(),
            skill_candidates: repos.learning_and_skills.skill_candidates.clone(),
            skill_registry: repos.learning_and_skills.skill_registry.clone(),
            skill_catalog_cache: skill_catalog_cache.clone(),
            tasks: task.clone(),
            memory_evidence: memory.clone(),
            goal_links: stewardship.clone(),
            extension_catalog: adapters.extensions.clone(),
            journal: session.clone(),
            terminal_projection: stewardship.clone(),
            skill_effectiveness,
        }));
        let side_effects = Arc::new(RuntimeSideEffectBridge::new(RuntimeSideEffectBridgeDeps {
            hook_lifecycle_observer: options.hook_lifecycle_observer.clone(),
        }));
        let tool = Arc::new(
            ToolService::new(ToolServiceDeps {
                remote_bindings: options
                    .result_admission
                    .as_ref()
                    .map(|c| c.bindings.clone()),
                retrieval: Arc::new(
                    crate::retrieval::runtime::RetrievalRuntime::new(
                        knowledge.clone(),
                        adapters.prompt_guard.clone(),
                    )
                    .with_state(options.retrieval_state.clone().unwrap_or_default())
                    .with_web_runtime(options.web_retrieval.clone())
                    .with_knowledge_use_tracker(options.knowledge_use_tracker.clone())
                    .with_knowledge_feedback(options.knowledge_feedback.clone())
                    .with_history(options.history_deps.clone(), repos.core.sessions.clone()),
                ),
                registry: adapters.tool_registry.clone(),
                executor: adapters.tool_executor.clone(),
                memory_recall: memory.clone(),
                skill_discovery: extensions.clone(),
                tool_calls: repos.core.tool_calls.clone(),
                sessions: repos.core.sessions.clone(),
                tasks: repos.core.tasks.clone(),
                policy: adapters.policy.clone(),
                sandbox_profiles: adapters.sandbox_profiles.clone(),
                budget: repos.core.budget.clone(),
                output_compactor: adapters.tool_output_compactor.clone(),
                approval_requests: repos.core.approvals.clone(),
                mcp_tool_grants: options.mcp_tool_grant_store.clone(),
                workspace_root: workspace_root.clone(),
                local_approval_profile_id: "local".to_owned(),
                session_tool_budget_limit: session_tool_budget_limit.clone(),
                model_supports_tools: adapters.chat_model.supports_tools(),
                journal: session.clone(),
                approvals: task.clone(),
                diagnostics_evidence: extensions.clone(),
                mcp_catalog_registry: Some(extensions.clone()),
                side_effects: Some(side_effects.clone()),
                sandbox_process_bridge: options.sandbox_process_bridge.clone(),
                scoped_approval_handoff: options.scoped_approval_handoff.clone(),
                constrained_process_descriptor: options.constrained_process_descriptor.clone(),
                program_registry: options.program_registry.clone(),
                program_session_trust: options
                    .program_session_trust
                    .clone()
                    .unwrap_or_else(|| Arc::new(zen_agent_ports::NoopProgramSessionTrustPort)),
                trust_runtime_epoch: effective_trust_runtime_epoch(
                    options.trust_runtime_epoch.clone(),
                ),
                trust_policy_revision: effective_trust_policy_revision(
                    options.trust_policy_revision.clone(),
                ),
                program_run_store: options.program_run_store.clone(),
                program_output_artifacts: options.program_output_artifacts.clone(),
                execpolicy: options.execpolicy.clone(),
                program_write_locks: options.program_write_locks.clone(),
                program_observer_hub: options.program_observer_hub.clone(),
                program_async_manager: program_async_manager.clone(),
                shell_async_manager: shell_async_manager.clone(),
                team_enforced: options.team_enforced || options.team_feishu.is_some(),
                tool_hooks: options
                    .tool_hooks
                    .clone()
                    .unwrap_or_else(|| Arc::new(crate::app::tool_hooks::ToolHookChain::new())),
                plan_mode: options.plan_mode.clone(),
                interactions: repos.core.interactions.clone(),
            })
            .with_session_workspace(options.session_workspace.clone()),
        );
        let turn = Arc::new(TurnService::new(TurnServiceDeps {
            chat_model: adapters.chat_model.clone(),
            prompt_guard: adapters.prompt_guard.clone(),
            context_projections: repos.memory_and_context.context_projections.clone(),
            runtime_events: repos.core.runtime_events.clone(),
            memories: repos.memory_and_context.memories.clone(),
            memory_evidence: repos.memory_and_context.memory_evidence.clone(),
            profiles: repos.learning_and_skills.profiles.clone(),
            extension_catalog: adapters.extensions.clone(),
            extensions: extensions.clone(),
            tool: tool.clone(),
            context_budget_policy: options.context_budget_policy.clone(),
            context_budget_policy_override: options.context_budget_policy_override.clone(),
            context_sources: Some(prompt_context.clone()),
            provider_cost_estimator: options.provider_cost_estimator.clone(),
            llm_compaction_policy: options.llm_compaction_policy.clone(),
            llm_compaction_breaker_policy: options.llm_compaction_breaker_policy.clone(),
            side_effects: Some(side_effects.clone()),
        }));
        let prompt_execution = Arc::new(PromptExecutionEngine::new(PromptExecutionEngineDeps));
        let readiness_skill_reader = Arc::new(RuntimeReadinessSkillReader {
            extensions: extensions.clone(),
            tool: tool.clone(),
            skill_attachment_policy_source,
        });
        let readiness_session_reader = Arc::new(RuntimeReadinessSessionReader {
            session: session.clone(),
            team_enforced: options.team_enforced,
        });
        let readiness = Arc::new(ReadinessService::new(ReadinessServiceDeps {
            session_reader: readiness_session_reader,
            provider_reader: turn.clone(),
            tool_reader: tool.clone(),
            extension_reader: extensions.clone(),
            skill_reader: readiness_skill_reader.clone(),
            learning_reader: learning.clone(),
            prompt_context_reader: turn.clone(),
            frontier_policy_store: service_ports.frontier_runtime_policy.clone(),
            knowledge: knowledge.clone(),
            session_skill_operations: service_ports.session_skills.operations_store.clone(),
            session_skill_stores_configured: options.session_skill_deps.is_some(),
            options: options.clone(),
            workspace_root: workspace_root.clone(),
            session_tool_budget_limit: session_tool_budget_limit.clone(),
        }));
        let diagnostics = Arc::new(DiagnosticsService::new(DiagnosticsServiceDeps {
            team_enforced: options.team_enforced || options.team_feishu.is_some(),
            session_reader: session.clone(),
            task_reader: task.clone(),
            tool_reader: tool.clone(),
            memory_reader: memory.clone(),
            learning_reader: learning.clone(),
            channel_reader: channel.clone(),
            extension_reader: extensions.clone(),
            prompt_context_reader: turn.clone(),
            stewardship_reader: stewardship.clone(),
            autonomy_reader: autonomy.clone(),
        }));
        let session_skill_maintenance = crate::SessionSkillMaintenanceRunner::new(
            service_ports.session_skills.operations_store.clone(),
            repos.core.runtime_events.clone(),
            options.session_skill_maintenance_policy.clone(),
        )
        .expect("runtime session skill maintenance policy must be validated");
        let session_skill_metrics = crate::SessionSkillMetricsInspector::new(
            service_ports.session_skills.operations_store.clone(),
        );
        let ops_metrics = Arc::new(crate::app::services::ops_metrics::OpsMetricsService::new(
            crate::app::services::ops_metrics::OpsMetricsServiceDeps {
                sessions: repos.core.sessions.clone(),
                runtime_events: repos.core.runtime_events.clone(),
                program_runs: options.program_run_store.clone(),
            },
        ));

        Self {
            session,
            session_skill_state,
            session_skill_maintenance,
            session_skill_metrics,
            turn,
            task,
            tool,
            prompt_execution,
            memory,
            knowledge,
            prompt_context,
            learning,
            channel,
            stewardship,
            autonomy,
            extensions,
            readiness,
            diagnostics,
            ops_metrics,
        }
    }

    pub(crate) fn service_names(&self) -> Vec<&'static str> {
        vec![
            self.session.service_name(),
            self.session_skill_state.service_name(),
            self.turn.service_name(),
            self.task.service_name(),
            self.tool.service_name(),
            self.prompt_execution.service_name(),
            self.memory.service_name(),
            self.knowledge.service_name(),
            self.prompt_context.service_name(),
            self.learning.service_name(),
            self.channel.service_name(),
            self.stewardship.service_name(),
            self.autonomy.service_name(),
            self.extensions.service_name(),
            self.readiness.service_name(),
            self.diagnostics.service_name(),
        ]
    }
}

#[cfg(test)]
mod metadata_tests {
    #[tokio::test]
    async fn service_metadata_does_not_read_extension_configuration() -> anyhow::Result<()> {
        let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;
        let before = app.runtime_architecture_snapshot_for_test();
        app.architecture()
            .services
            .extensions
            .poison_mcp_catalog_for_metadata_test();
        let after = app.runtime_architecture_snapshot_for_test();
        assert_eq!(after.service_names, before.service_names);
        assert!(after.service_names.iter().any(|name| name == "extensions"));
        assert_eq!(after.service_count, before.service_count);
        assert_eq!(after.dependency_identity, before.dependency_identity);
        assert_eq!(after.topology_identity, before.topology_identity);
        Ok(())
    }
}

#[cfg(test)]
mod reader_tests {
    use crate::app::contracts::{
        ReadinessSessionReader, ReadinessSessionResolution, SessionToolEcosystemDiagnosticsInput,
        ToolDiagnosticsReader,
    };
    use crate::mcp::diagnostics::McpRuntimeDiagnosticsInput;
    use crate::session::snapshot::BudgetUsageAppSnapshot;
    use crate::task::snapshot::ToolDiagnosticsSnapshot;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };

    #[derive(Default)]
    struct SessionReader {
        calls: AtomicUsize,
        fail: AtomicBool,
    }
    #[async_trait::async_trait]
    impl ReadinessSessionReader for SessionReader {
        async fn resolve_readiness_session(
            &self,
            _: Option<&str>,
        ) -> anyhow::Result<ReadinessSessionResolution> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            anyhow::ensure!(
                !self.fail.load(Ordering::SeqCst),
                "fixture.session_reader_failed"
            );
            Ok(ReadinessSessionResolution {
                session: None,
                workspace_id: "default".into(),
                session_found: None,
            })
        }
    }

    struct ToolReader {
        calls: AtomicUsize,
        fail: AtomicBool,
        answer: ToolDiagnosticsSnapshot,
    }
    #[async_trait::async_trait]
    impl ToolDiagnosticsReader for ToolReader {
        async fn read_session_budget_usage(
            &self,
            _: &str,
        ) -> anyhow::Result<BudgetUsageAppSnapshot> {
            anyhow::bail!("unexpected budget reader")
        }
        async fn inspect_tool_diagnostics(&self) -> anyhow::Result<ToolDiagnosticsSnapshot> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            anyhow::ensure!(
                !self.fail.load(Ordering::SeqCst),
                "fixture.tool_reader_failed"
            );
            Ok(self.answer.clone())
        }
        async fn inspect_tool_diagnostics_with_mcp_evidence(
            &self,
            _: McpRuntimeDiagnosticsInput,
        ) -> anyhow::Result<ToolDiagnosticsSnapshot> {
            anyhow::bail!("unexpected MCP reader")
        }
        async fn inspect_session_tool_ecosystem_diagnostics(
            &self,
            _: McpRuntimeDiagnosticsInput,
        ) -> anyhow::Result<SessionToolEcosystemDiagnosticsInput> {
            anyhow::bail!("unexpected ecosystem reader")
        }
    }

    #[tokio::test]
    async fn readiness_session_reader_delegates_once_and_preserves_errors() -> anyhow::Result<()> {
        let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;
        let reader = Arc::new(SessionReader::default());
        let service = app
            .architecture()
            .services
            .readiness
            .with_session_reader_for_test(reader.clone());
        let snapshot = service
            .get_readiness(crate::ReadinessRequest::default())
            .await?;
        assert_eq!(reader.calls.load(Ordering::SeqCst), 1);
        assert_eq!(snapshot.side_effects, "none");
        assert!(snapshot
            .checks
            .iter()
            .any(|check| check.check_id == "provider.capabilities"));
        reader.fail.store(true, Ordering::SeqCst);
        assert_eq!(
            service
                .get_readiness(crate::ReadinessRequest::default())
                .await
                .unwrap_err()
                .to_string(),
            "fixture.session_reader_failed"
        );
        assert_eq!(reader.calls.load(Ordering::SeqCst), 2);
        Ok(())
    }

    #[tokio::test]
    async fn diagnostics_tool_reader_delegates_once_and_preserves_payload_and_errors(
    ) -> anyhow::Result<()> {
        let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;
        let answer = app.diagnostics().inspect_tool_diagnostics().await?;
        let reader = Arc::new(ToolReader {
            calls: AtomicUsize::new(0),
            fail: AtomicBool::new(false),
            answer: answer.clone(),
        });
        let service = app
            .architecture()
            .services
            .diagnostics
            .with_tool_reader_for_test(reader.clone());
        assert_eq!(service.inspect_tool_diagnostics().await?, answer);
        assert_eq!(reader.calls.load(Ordering::SeqCst), 1);
        reader.fail.store(true, Ordering::SeqCst);
        assert_eq!(
            service
                .inspect_tool_diagnostics()
                .await
                .unwrap_err()
                .to_string(),
            "fixture.tool_reader_failed"
        );
        assert_eq!(reader.calls.load(Ordering::SeqCst), 2);
        Ok(())
    }
}
