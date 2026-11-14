use std::{collections::BTreeSet, future::Future, path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::build_mcp_mutation_preview;
use zen_agent_domain::{
    suggested_exact_tool_names, ApprovalRequestId, BudgetChargeId, BudgetChargeRecord,
    BudgetChargedPayload, LocalEcosystemSnapshot, McpApprovalBinding, McpApprovalBindingDigest,
    McpApprovalBindingInput, McpApprovalConsumeOutcome, McpServerId, McpToolRiskClass,
    ModelMessage, ModelToolCall, PersonalBudgetLimit, PolicyDecisionOutcome,
    PolicyDecisionRecordedPayload, RuntimeEventKind, SandboxProfileSelectedPayload, TaskId,
    ToolBackend, ToolCallCompletedPayload, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
    ToolCallRequestedPayload, ToolCallStartedPayload, ToolPermissionLevel, ToolRuntimeContractKind,
    ToolRuntimeOutcome, ToolSource, ToolSpec, WorkspaceId, VISIBLE_TOOL_NAME_LIST_CAP,
};
use zen_agent_ports::{
    BudgetLedgerPort, BudgetUsageQuery, ExecutionCancellationSafety, McpToolGrantStorePort,
    PolicyEvaluatorPort, SandboxProfileCatalogPort, SessionStorePort, ToolCallStorePort,
    ToolExecutionContext, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort,
    ToolOutputCompactorPort, ToolRegistryConflict, ToolRegistryPort, ToolSpecQuery,
    MCP_STDIO_SESSION_CONTEXT_REQUIRED,
};

use crate::{
    app::{
        constrained_process_descriptor::{
            ConstrainedProcessBuildContext, ConstrainedProcessDescriptor,
        },
        contracts::{
            ApprovalCommands, McpCatalogRegistryReader, MemoryRecallToolRuntime,
            ReadinessToolReader, RuntimeEventJournal, RuntimeSideEffects,
            SessionToolEcosystemDiagnosticsInput, SkillDiscoveryToolRuntime,
            ToolDiagnosticsEvidenceReader, ToolRuntime,
        },
        core_types::{
            ApprovedToolContinuationInput, ExecuteToolCallInput, PolicyToolApprovalOutcome,
            PolicyToolApprovalRequest, PromptExecutionMode, RegisteredToolCallAppOutcome,
            RegisteredToolExecutionOutcome, RegisteredToolExecutionResult,
            ScopedProcessApprovalRequest, TaskTransitionRecommendation, ToolCallExecutionOutcome,
            ToolCallFailureOutcome, ToolTaskTransitionIntent,
        },
        opaque_shell_admission::{
            opaque_shell_display_command, prepare_opaque_shell, shell_command_and_repeat_intent,
            OpaqueShellBuildContext,
        },
        sandbox_process_bridge::{McpProcessSessionContext, SandboxProcessBridge},
        scoped_approval_handoff::{
            PreparedSandboxContinuation, ScopedApprovalHandoff, ScopedOutputApprovalAdmission,
            ScopedOutputApprovalHandoffInput,
        },
    },
    autonomy::workflow::audit::{
        extract_mcp_mutation_scope_summary, mcp_mutation_risk_class,
        project_mcp_mutation_failure_output, project_mcp_mutation_success_output,
        McpMutationAuditInput,
    },
    ecosystem::{
        snapshot::{
            EcosystemSourceProjectionInput, EcosystemToolProjectionInput, LocalEcosystemBuildInput,
        },
        workflow::build_local_ecosystem_snapshot,
    },
    mcp::diagnostics::McpRuntimeDiagnosticsInput,
    memory::workflow::on_demand_recall::{
        MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection,
    },
    readiness::{
        snapshot::ReadinessCheckSnapshot,
        workflow::{
            build_ecosystem_readiness_check, build_policy_sandbox_budget_readiness_check,
            build_tool_readiness_check, EcosystemReadinessInput, PolicySandboxBudgetReadinessInput,
            ToolReadinessInput,
        },
    },
    session::{
        cancellation::{TurnExecutionContext, TurnPhase},
        snapshot::BudgetUsageAppSnapshot,
    },
    task::{
        diagnostics::build_tool_diagnostics_snapshot_with_runtime_evidence,
        snapshot::{ToolCallSnapshot, ToolDiagnosticsSnapshot},
        workflow::{
            tool_calls::{
                build_tool_call_snapshot, tool_event_output_projection,
                tool_execution_failure_message, tool_failed_output_json,
                tool_failed_output_json_with_evidence, tool_runtime_contract_output_json,
                ParsedToolPrompt,
            },
            visible_tools::{
                resolve_visible_tools, runtime_visible_tool_sandbox_capabilities,
                VisibleToolPromptMode, VisibleToolResolution, VisibleToolResolverContext,
            },
        },
    },
};

use super::ToolService;

impl ToolService {
    pub(crate) async fn retrieval_visible_capabilities(&self) -> Vec<String> {
        let mut capabilities = runtime_visible_tool_sandbox_capabilities();
        if self
            .deps
            .retrieval
            .availability(&self.deps.workspace_root, None)
            .await
            .0
            == zen_agent_domain::ToolAvailability::Available
        {
            capabilities.push("network".into());
        }
        capabilities
    }

    pub(crate) async fn list_registry_tools_merged(
        &self,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        self.annotate_registered_risks(self.merged_registry_tools_and_conflicts().await?.0).await
    }

    async fn annotate_registered_risks(&self, mut tools: Vec<ToolSpec>) -> Result<Vec<ToolSpec>> {
        for tool in &mut tools {
            if tool.source == ToolSource::Mcp && tool.permission_level != ToolPermissionLevel::Read {
                if let Some(store) = &self.deps.mcp_tool_grants {
                    let (server, _) = super::admission_gate::parse_normalized_mcp_tool_name(&tool.name)?;
                    if let Some(grant) = store.get_mcp_tool_grant(&McpServerId::new(server)?, &tool.name).await? {
                        if matches!(grant.risk_class(), McpToolRiskClass::VcsMutation | McpToolRiskClass::WriteExternal) {
                            tool.risk_class = tool.risk_class.map(|risk| risk.max(zen_agent_domain::ToolRiskClass::ExternalMutation));
                        }
                    }
                }
            }
            tool.risk_class = self.deps.policy.registered_risk_class(tool);
        }
        Ok(tools)
    }

    pub(crate) async fn list_registry_conflicts_merged(&self) -> Result<Vec<ToolRegistryConflict>> {
        Ok(self.merged_registry_tools_and_conflicts().await?.1)
    }

    pub(crate) async fn merged_registry_tools_and_conflicts(
        &self,
    ) -> Result<(Vec<ToolSpec>, Vec<ToolRegistryConflict>)> {
        let mut registry_tools = self.deps.registry.list_tools(ToolSpecQuery::all()).await?;
        let (web, knowledge) = self
            .deps
            .retrieval
            .availability(&self.deps.workspace_root, None)
            .await;
        let history = self.deps.retrieval.history_availability(None).await;
        let shell_ready = self.shell_execution_ready().await;
        for tool in &mut registry_tools {
            match tool.name.as_str() {
                "native.shell.run"
                    if !shell_ready
                        && tool.availability == zen_agent_domain::ToolAvailability::Available =>
                {
                    tool.availability = zen_agent_domain::ToolAvailability::SetupNeeded;
                }
                "native.web.search" | "native.web.fetch" => {
                    tool.availability = web.clone();
                    self.deps.retrieval.configure_web_tool(tool);
                }
                "knowledge.search" | "knowledge.fetch" => tool.availability = knowledge.clone(),
                "knowledge.feedback" | "knowledge.usage_report" => {
                    tool.availability = self.deps.retrieval.feedback_availability()
                }
                "native.history.search" | "native.history.read" => {
                    tool.availability = history.clone()
                }
                _ => {}
            }
        }
        let git_ready = self.session_workspace.is_some();
        for tool in registry_tools
            .iter_mut()
            .filter(|tool| tool.name.starts_with("native.git."))
        {
            tool.availability = if git_ready {
                zen_agent_domain::ToolAvailability::Available
            } else {
                zen_agent_domain::ToolAvailability::SetupNeeded
            };
            tool.requires_approval_hint = true;
        }
        let conflicts = self.deps.registry.list_conflicts().await?;
        let Some(reader) = self.deps.mcp_catalog_registry.as_ref() else {
            return Ok((registry_tools, conflicts));
        };
        if !reader.mcp_catalog_projection_enabled() {
            return Ok((registry_tools, conflicts));
        }
        let mut registry_tools = registry_tools;
        registry_tools.retain(|tool| tool.source != ToolSource::Mcp);
        let projection = reader.project_current_mcp_registry_tools().await?;
        Ok(merge_registry_tools_with_snapshot(
            registry_tools,
            conflicts,
            projection,
        ))
    }

    pub(crate) async fn is_mobile_session(
        &self,
        session: &zen_agent_domain::SessionRecord,
    ) -> Result<bool> {
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&session.session_id)
            .await?;
        Ok(matches!(
            restriction,
            zen_agent_domain::SessionAuthorityRestriction::Restricted(
                zen_agent_domain::ExecutionOrigin::RemoteHttp
                    | zen_agent_domain::ExecutionOrigin::RemoteSse
            )
        ))
    }

    pub(crate) fn mobile_tool_allowed(&self, tool: &ToolSpec) -> Result<bool> {
        let bindings = match &self.deps.remote_bindings {
            Some(b) => b.list()?,
            None => return Ok(false),
        };
        Ok(tool.source == ToolSource::Mcp
            && tool.permission_level == ToolPermissionLevel::Read
            && tool
                .required_sandbox_capabilities
                .iter()
                .any(|c| c == "mcp_http")
            && bindings
                .iter()
                .any(|b| b.normalized_tool_name() == tool.name))
    }

    pub(crate) async fn registered_tools_for_session(
        &self,
        session: &zen_agent_domain::SessionRecord,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<Vec<ToolSpec>> {
        let mut tools = self.list_registry_tools_merged().await?;
        if self.is_mobile_session(session).await? {
            let mut allowed = Vec::new();
            for tool in tools {
                if self.mobile_tool_allowed(&tool)? {
                    allowed.push(tool);
                }
            }
            return Ok(allowed);
        }
        let context = ToolExecutionContext {
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.0.to_string(),
            task_id: "readiness".into(),
            authorization_root: session.authorization_root.clone(),
            working_directory: session.working_directory.clone(),
            sandbox_profile: zen_agent_domain::SandboxProfile::knowledge_configured(),
        };
        let (web, knowledge) = self
            .deps
            .retrieval
            .availability(&session.authorization_root, Some(&context))
            .await;
        let history = self.deps.retrieval.history_availability(turn).await;
        for tool in &mut tools {
            match tool.name.as_str() {
                "native.web.search" | "native.web.fetch" => {
                    tool.availability = web.clone();
                    self.deps.retrieval.configure_web_tool(tool);
                }
                "knowledge.search" | "knowledge.fetch" => tool.availability = knowledge.clone(),
                "knowledge.feedback" | "knowledge.usage_report" => {
                    tool.availability = self.deps.retrieval.feedback_availability()
                }
                "native.history.search" | "native.history.read" => {
                    tool.availability = history.clone()
                }
                _ => {}
            }
        }
        if let Some(reader) = &self.deps.mcp_catalog_registry {
            let configs = reader
                .trusted_stdio_configs(&WorkspaceId(session.workspace_id.clone()))
                .await?;
            if let Some(bridge) = &self
                .deps
                .sandbox_process_bridge
                .as_ref()
                .filter(|_| self.session_workspace.is_none())
            {
                bridge
                    .retain_application_mcp_servers(
                        &session.session_id.0.to_string(),
                        &configs
                            .iter()
                            .map(|(config, _)| config.server_id.clone())
                            .collect::<Vec<_>>(),
                    )
                    .await?;
            }
            for (config, trust) in configs {
                tools.push(crate::app::mcp_stdio_admission::connection_tool(
                    &config, false,
                ));
                tools.push(crate::app::mcp_stdio_admission::connection_tool(
                    &config, true,
                ));
                if self.session_workspace.is_some() {
                    tools.extend(
                        self.ready_session_mcp_tools(session, &config, &trust)
                            .await?,
                    );
                } else if let Some(bridge) = &self.deps.sandbox_process_bridge {
                    let context = McpProcessSessionContext::new(
                        &config.server_id,
                        &session.workspace_id,
                        session.session_id.0.to_string(),
                    )?;
                    if let Ok(descriptor) = crate::app::mcp_stdio_admission::descriptor(
                        &config,
                        &trust,
                        &session.authorization_root,
                    ) {
                        tools.extend(
                            bridge
                                .ready_mcp_stdio_tools(&context, &descriptor.digest)
                                .await?,
                        );
                    } else {
                        bridge.close_mcp_server(&context).await?;
                    }
                }
            }
        }
        self.annotate_registered_risks(tools).await
    }

    pub(crate) async fn resolve_registered_tool(
        &self,
        session: &zen_agent_domain::SessionRecord,
        tool_name: &str,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<Option<ToolSpec>> {
        Ok(self
            .registered_tools_for_session(session, turn)
            .await?
            .into_iter()
            .find(|tool| tool.name == tool_name))
    }

    pub(crate) async fn list_registered_tools(
        &self,
        query: ToolSpecQuery,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        let tools = self.list_registry_tools_merged().await?;
        Ok(filter_tools_by_query(tools, query))
    }

    pub(crate) async fn list_visible_tools_for_model(
        &self,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        Ok(self
            .resolve_visible_tools(PromptExecutionMode::Normal)
            .await?
            .visible_tools)
    }

    pub(crate) async fn resolve_visible_tools(
        &self,
        mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution> {
        let registered_tools = self.list_registry_tools_merged().await?;
        Ok(resolve_visible_tools(
            registered_tools,
            VisibleToolResolverContext {
                prompt_mode: match mode {
                    PromptExecutionMode::Normal => VisibleToolPromptMode::Normal,
                    PromptExecutionMode::DraftOnlyNoTools => {
                        VisibleToolPromptMode::DraftOnlyNoTools
                    }
                },
                model_supports_tools: self.deps.model_supports_tools,
                sandbox_capabilities: self.retrieval_visible_capabilities().await,
                ..VisibleToolResolverContext::default()
            },
        ))
    }

    pub(crate) async fn resolve_visible_tools_for_session(
        &self,
        session: &zen_agent_domain::SessionRecord,
        mode: PromptExecutionMode,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<VisibleToolResolution> {
        Ok(resolve_visible_tools(
            self.registered_tools_for_session(session, turn).await?,
            VisibleToolResolverContext {
                prompt_mode: match mode {
                    PromptExecutionMode::Normal => VisibleToolPromptMode::Normal,
                    PromptExecutionMode::DraftOnlyNoTools => {
                        VisibleToolPromptMode::DraftOnlyNoTools
                    }
                },
                model_supports_tools: self.deps.model_supports_tools,
                sandbox_capabilities: self.retrieval_visible_capabilities().await,
                ..VisibleToolResolverContext::default()
            },
        ))
    }

    pub(crate) async fn list_registry_conflicts(&self) -> Result<Vec<ToolRegistryConflict>> {
        self.list_registry_conflicts_merged().await
    }
}

pub(crate) fn merge_registry_tools_with_snapshot(
    mut registry_tools: Vec<ToolSpec>,
    mut conflicts: Vec<ToolRegistryConflict>,
    projection: crate::mcp::catalog_projection::McpSnapshotRegistryProjection,
) -> (Vec<ToolSpec>, Vec<ToolRegistryConflict>) {
    let registry_names = registry_tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<BTreeSet<_>>();
    let snapshot_names = projection
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<BTreeSet<_>>();
    let cross_conflicts = registry_names
        .intersection(&snapshot_names)
        .cloned()
        .collect::<BTreeSet<_>>();
    for tool_name in &cross_conflicts {
        let mut source_names = registry_tools
            .iter()
            .filter(|tool| tool.name == *tool_name)
            .map(|tool| tool.source.as_str().to_owned())
            .collect::<BTreeSet<_>>();
        source_names.insert("mcp:catalog_snapshot".to_owned());
        conflicts.push(ToolRegistryConflict {
            tool_name: tool_name.clone(),
            source_names: source_names.into_iter().collect(),
            reason: "mcp.catalog.registry_conflict".to_owned(),
        });
    }
    registry_tools.retain(|tool| !cross_conflicts.contains(&tool.name));
    registry_tools.extend(
        projection
            .tools
            .into_iter()
            .filter(|tool| !cross_conflicts.contains(&tool.name)),
    );
    conflicts.extend(projection.conflicts);
    (registry_tools, conflicts)
}

// Use the same current catalog/trust/conflict projection as Agent execution.
#[derive(Clone)]
pub(crate) struct SharedRegisteredToolRegistry(pub(crate) ToolService);
#[async_trait::async_trait]
impl ToolRegistryPort for SharedRegisteredToolRegistry {
    async fn list_tools(&self, query: ToolSpecQuery) -> anyhow::Result<Vec<ToolSpec>> {
        self.0.list_registered_tools(query).await
    }
    async fn get_tool(&self, name: &str) -> anyhow::Result<Option<ToolSpec>> {
        Ok(self
            .0
            .list_registered_tools(ToolSpecQuery::all())
            .await?
            .into_iter()
            .find(|t| t.name == name))
    }
}

pub(crate) fn filter_tools_by_query(
    tools: Vec<zen_agent_domain::ToolSpec>,
    query: ToolSpecQuery,
) -> Vec<zen_agent_domain::ToolSpec> {
    tools
        .into_iter()
        .filter(|tool| !query.high_frequency_only || tool.is_high_frequency)
        .filter(|tool| {
            query
                .toolset
                .as_deref()
                .is_none_or(|toolset| tool.toolset == toolset)
        })
        .filter(|tool| {
            query
                .category
                .as_ref()
                .is_none_or(|category| &tool.category == category)
        })
        .filter(|tool| {
            query
                .scope
                .as_ref()
                .is_none_or(|scope| &tool.scope == scope)
        })
        .filter(|tool| {
            query
                .availability
                .as_ref()
                .is_none_or(|availability| &tool.availability == availability)
        })
        .filter(|tool| {
            query
                .backend
                .as_ref()
                .is_none_or(|backend| &tool.backend == backend)
        })
        .collect()
}
