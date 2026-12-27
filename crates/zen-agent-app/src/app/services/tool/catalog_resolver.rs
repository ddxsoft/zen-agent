use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use zen_agent_domain::{
    McpServerId, McpToolRiskClass, ToolPermissionLevel, ToolSource, ToolSpec, WorkspaceId,
};
use zen_agent_ports::{
    ToolExecutionContext, ToolRegistryConflict, ToolRegistryPort, ToolSpecQuery,
};

use crate::{
    app::{core_types::PromptExecutionMode, sandbox_process_bridge::McpProcessSessionContext},
    mcp::operator::{digest_mcp_config, McpOperatorConfigInput},
    session::cancellation::TurnExecutionContext,
    task::workflow::visible_tools::{
        resolve_visible_tools, runtime_visible_tool_sandbox_capabilities, VisibleToolPromptMode,
        VisibleToolResolution, VisibleToolResolverContext,
    },
};

use super::ToolService;

impl ToolService {
    pub(crate) async fn delegated_research_tools(&self,scope:&zen_agent_domain::DelegatedTaskScope)->Result<Vec<ToolSpec>>{
        use zen_agent_domain::{SubagentPreset,ToolAvailability,ToolBackend,SUBAGENT_WEB_RESEARCH_TOOLS};
        anyhow::ensure!(scope.preset==SubagentPreset::WebResearch && scope.allowed_tools.len()==2 &&
            SUBAGENT_WEB_RESEARCH_TOOLS.iter().all(|name|scope.allowed_tools.iter().any(|tool|tool==*name)),
            "subagent.invalid_scope");
        let mut tools=Vec::new();
        let (catalog,_)=self.merged_registry_tools_and_conflicts().await?;
        for name in SUBAGENT_WEB_RESEARCH_TOOLS{
            let tool=catalog.iter().find(|tool|tool.name==name && tool.source==ToolSource::StaticBuiltin
                && tool.backend==ToolBackend::NativeBuiltin && tool.permission_level==ToolPermissionLevel::Read
                && tool.availability==ToolAvailability::Available).cloned()
                .ok_or_else(||anyhow::anyhow!("subagent.research_tool_unavailable"))?;
            tools.push(tool);
        }
        Ok(tools)
    }
    pub(crate) async fn delegated_readonly_tools(&self, scope: &zen_agent_domain::DelegatedTaskScope) -> Result<Vec<ToolSpec>> {
        use zen_agent_domain::{SubagentPreset, ToolAvailability, ToolBackend, SUBAGENT_READONLY_TOOLS};
        anyhow::ensure!(scope.preset == SubagentPreset::Readonly, "subagent.invalid_scope");
        let mut tools = Vec::new();
        for name in SUBAGENT_READONLY_TOOLS {
            if !scope.allowed_tools.iter().any(|allowed| allowed == name) {
                continue;
            }
            if let Some(tool) = self.deps.registry.get_tool(name).await?.filter(|tool| {
                tool.name == name
                    && tool.source == ToolSource::StaticBuiltin
                    && tool.backend == ToolBackend::NativeBuiltin
                    && tool.permission_level == ToolPermissionLevel::Read
                    && tool.availability == ToolAvailability::Available
            }) {
                tools.push(tool);
            }
        }
        Ok(tools)
    }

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
        self.annotate_registered_risks(self.merged_registry_tools_and_conflicts().await?.0)
            .await
    }

    async fn annotate_registered_risks(&self, mut tools: Vec<ToolSpec>) -> Result<Vec<ToolSpec>> {
        for tool in &mut tools {
            if tool.source == ToolSource::Mcp && tool.permission_level != ToolPermissionLevel::Read
            {
                if let Some(store) = &self.deps.mcp_tool_grants {
                    let (server, _) =
                        super::admission_gate::parse_normalized_mcp_tool_name(&tool.name)?;
                    if let Some(grant) = store
                        .get_mcp_tool_grant(&McpServerId::new(server)?, &tool.name)
                        .await?
                    {
                        if matches!(
                            grant.risk_class(),
                            McpToolRiskClass::VcsMutation | McpToolRiskClass::WriteExternal
                        ) {
                            tool.risk_class = tool.risk_class.map(|risk| {
                                risk.max(zen_agent_domain::ToolRiskClass::ExternalMutation)
                            });
                        } else if grant.risk_class() == McpToolRiskClass::WriteWorkspace {
                            tool.risk_class = Some(
                                tool.risk_class
                                    .unwrap_or(zen_agent_domain::ToolRiskClass::WriteWorkspace)
                                    .max(zen_agent_domain::ToolRiskClass::WriteWorkspace),
                            );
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
        if registry_tools
            .iter()
            .any(|tool| tool.source == ToolSource::SkillPackage)
        {
            if let Ok(dynamic_availability) = self
                .deps
                .skill_discovery
                .dynamic_skill_tool_availability()
                .await
            {
                for tool in registry_tools
                    .iter_mut()
                    .filter(|tool| tool.source == ToolSource::SkillPackage)
                {
                    if let Some(live_availability) = dynamic_availability.get(&tool.name) {
                        tool.availability = live_availability.clone();
                    }
                }
            }
        }
        if !self.deps.team_enforced
            && self.session_workspace.is_none()
            && self.deps.scoped_approval_handoff.is_some()
        {
            if let (Some(program_registry), Some(bridge)) = (
                self.deps.program_registry.as_ref(),
                self.deps.sandbox_process_bridge.as_ref(),
            ) {
                if bridge.is_ready()
                    && matches!(
                        bridge.backend_health().await,
                        zen_agent_domain::BackendHealth::Ready(attestation)
                            if matches!(
                                attestation.backend(),
                                zen_agent_domain::BackendKind::LinuxNative
                                    | zen_agent_domain::BackendKind::WindowsNative
                            )
                    )
                {
                    let snapshot = program_registry.snapshot().await?;
                    if !snapshot.programs.is_empty() {
                        let programs: Vec<_> = snapshot.programs.into_values().collect();
                        registry_tools
                            .extend(zen_agent_adapters::fixed_program_tools(&programs).tools);
                    }
                }
            }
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
        // Legacy mobile-HTTP restriction applies only to local single-user mobile sessions;
        // team sessions enforce actor/workspace/project/container & team-risk-policy governance instead.
        if session.owner_id != zen_agent_domain::UserId::local_single_user() {
            return Ok(false);
        }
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
        let mut trusted_configs = BTreeMap::<String, McpOperatorConfigInput>::new();
        let mobile_session = self.is_mobile_session(session).await?;
        if mobile_session {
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
            let remote_configs = reader
                .trusted_remote_configs(&WorkspaceId(session.workspace_id.clone()))
                .await?;
            for (config, _) in &remote_configs {
                trusted_configs.insert(config.server_id.clone(), config.clone());
            }
            let configs = reader
                .trusted_stdio_configs(&WorkspaceId(session.workspace_id.clone()))
                .await?;
            for (config, _) in &configs {
                trusted_configs.insert(config.server_id.clone(), config.clone());
            }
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
        let shell_run_available = tools.iter().any(|tool| {
            tool.name == "native.shell.run"
                && tool.availability == zen_agent_domain::ToolAvailability::Available
        });
        let origin_allowed = self.fixed_program_origin_allowed(&session.session_id).await;
        if self.session_workspace.is_none()
            && !self.deps.team_enforced
            && self.deps.program_output_artifacts.is_some()
            && shell_run_available
            && origin_allowed
        {
            tools.push(zen_agent_adapters::shell_output_read_tool());
        }
        // Background shell controls share the managed-async exposure gate:
        // personal edition (no team session workspace), native local backend,
        // local-capable origin, and an available `native.shell.run`. Plan Mode
        // hides the mutating cancel.
        if self.session_workspace.is_none()
            && !self.deps.team_enforced
            && shell_run_available
            && origin_allowed
            && self.fixed_program_backend_is_native_local().await
        {
            tools.push(zen_agent_adapters::shell_poll_tool());
            if !self.session_plan_mode(&session.session_id).await? {
                tools.push(zen_agent_adapters::shell_cancel_tool());
            }
        }
        if !origin_allowed {
            tools.retain(|tool| {
                tool.name != "native.program.run"
                    && tool.name != "native.program.output_read"
                    && tool.name != "native.program.poll"
                    && tool.name != "native.program.cancel"
                    && tool.name != "native.shell.poll"
                    && tool.name != "native.shell.cancel"
            });
        }
        let include_write_mcp = mcp_write_tools_allowed_for_session(
            self.deps.team_enforced,
            self.session_workspace.is_some(),
            mobile_session,
        );
        let now = time::OffsetDateTime::now_utc();
        tools = filter_write_mcp_tools_for_registration(
            tools,
            include_write_mcp,
            &trusted_configs,
            self.deps.mcp_tool_grants.as_deref(),
            now,
        )
        .await?;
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
        let mut registered_tools = self.list_registry_tools_merged().await?;
        registered_tools.retain(|tool| !tool.name.starts_with(zen_agent_domain::SUBAGENT_PARENT_TOOL_PREFIX));
        registered_tools.retain(|tool| zen_agent_domain::InteractionKind::for_tool(&tool.name).is_none());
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
        model_supports_tools: bool,
        subagent_parent: bool,
    ) -> Result<VisibleToolResolution> {
        let mut tools = self.registered_tools_for_session(session, turn).await?;
        if turn.is_some_and(|turn| turn.research_resume().is_some()) {
            tools.retain(|tool| crate::task::subagent::resume::resume_tool(&tool.name));
        } else {
            tools.retain(|tool| subagent_parent || !tool.name.starts_with(zen_agent_domain::SUBAGENT_PARENT_TOOL_PREFIX));
        }
        let plan_mode = self.session_plan_mode(&session.session_id).await?;
        retain_plan_mode_visible_mcp_tools(&mut tools, plan_mode);
        tools.retain(|tool| {
            !plan_mode
                || (tool.name != "todo.write"
                    && tool.name != crate::app::fixed_program_admission::FIXED_PROGRAM_TOOL_NAME
                    && tool.name != "native.program.output_read"
                    && tool.name != "native.program.poll"
                    && tool.name != "native.program.cancel"
                    && tool.name != "native.shell.cancel")
        });
        tools.retain(|tool| zen_agent_domain::InteractionKind::for_tool(&tool.name).is_none_or(|kind| {
            (kind != zen_agent_domain::InteractionKind::PlanReview || plan_mode)
                && turn.and_then(TurnExecutionContext::interactions).is_some_and(|(_, capabilities)| capabilities.contains(&kind))
        }));
        Ok(resolve_visible_tools(
            tools,
            VisibleToolResolverContext {
                prompt_mode: match mode {
                    PromptExecutionMode::Normal => VisibleToolPromptMode::Normal,
                    PromptExecutionMode::DraftOnlyNoTools => {
                        VisibleToolPromptMode::DraftOnlyNoTools
                    }
                },
                model_supports_tools,
                sandbox_capabilities: self.retrieval_visible_capabilities().await,
                ..VisibleToolResolverContext::default()
            },
        ))
    }

    pub(crate) async fn list_registry_conflicts(&self) -> Result<Vec<ToolRegistryConflict>> {
        self.list_registry_conflicts_merged().await
    }
}

fn is_mcp_write_tool(tool: &ToolSpec) -> bool {
    tool.source == ToolSource::Mcp && tool.permission_level != ToolPermissionLevel::Read
}

fn mcp_write_tools_allowed_for_session(
    team_enforced: bool,
    session_workspace_present: bool,
    mobile_session: bool,
) -> bool {
    !team_enforced && !session_workspace_present && !mobile_session
}

fn retain_plan_mode_visible_mcp_tools(tools: &mut Vec<ToolSpec>, plan_mode: bool) {
    if plan_mode {
        tools.retain(|tool| !is_mcp_write_tool(tool));
    }
}

async fn filter_write_mcp_tools_for_registration(
    tools: Vec<ToolSpec>,
    include_write_mcp: bool,
    trusted_configs: &BTreeMap<String, McpOperatorConfigInput>,
    grant_store: Option<&dyn zen_agent_ports::McpToolGrantStorePort>,
    now: time::OffsetDateTime,
) -> Result<Vec<ToolSpec>> {
    if !include_write_mcp {
        return Ok(tools
            .into_iter()
            .filter(|tool| !is_mcp_write_tool(tool))
            .collect());
    }
    let mut kept = Vec::with_capacity(tools.len());
    for tool in tools {
        if !is_mcp_write_tool(&tool)
            || mcp_write_tool_has_active_grant(&tool.name, trusted_configs, grant_store, now).await?
        {
            kept.push(tool);
        }
    }
    Ok(kept)
}

async fn mcp_write_tool_has_active_grant(
    tool_name: &str,
    trusted_configs: &BTreeMap<String, McpOperatorConfigInput>,
    grant_store: Option<&dyn zen_agent_ports::McpToolGrantStorePort>,
    now: time::OffsetDateTime,
) -> Result<bool> {
    let Ok((server_id, raw_tool_name)) =
        super::admission_gate::parse_normalized_mcp_tool_name(tool_name)
    else {
        return Ok(false);
    };
    let Some(config) = trusted_configs.get(&server_id) else {
        return Ok(false);
    };
    if config.read_only
        || !config
            .allowed_mutation_tools
            .iter()
            .any(|tool| tool == &raw_tool_name)
    {
        return Ok(false);
    }
    let Some(store) = grant_store else {
        return Ok(false);
    };
    let Some(grant) = store
        .get_mcp_tool_grant(&McpServerId::new(server_id)?, tool_name)
        .await?
    else {
        return Ok(false);
    };
    let expected_digest = digest_mcp_config(config);
    match config.transport.as_str() {
        "stdio" => {
            let Some(scope) = config.mutation_scope.as_deref() else {
                return Ok(false);
            };
            if grant.risk_class() != McpToolRiskClass::WriteWorkspace {
                return Ok(false);
            }
            Ok(grant.is_active_for(now, &expected_digest, scope))
        }
        "http" | "sse" => {
            if config.allow_insecure_http {
                return Ok(false);
            }
            let expected_risk = match config.mutation_risk_class.as_deref() {
                Some("write_external") => McpToolRiskClass::WriteExternal,
                Some("vcs_mutation") => McpToolRiskClass::VcsMutation,
                _ => return Ok(false),
            };
            let Some(endpoint_url) = config.endpoint_url.as_deref() else {
                return Ok(false);
            };
            let Ok(canonical_origin) =
                zen_agent_domain::normalize_mcp_network_scope(endpoint_url, config.allow_localhost)
            else {
                return Ok(false);
            };
            if grant.risk_class() != expected_risk {
                return Ok(false);
            }
            Ok(grant.is_active_for_remote(now, &expected_digest, &canonical_origin))
        }
        _ => Ok(false),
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

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{
        ApprovalTtlPolicy, McpToolGrant, ToolBackend, ToolInputSchema,
    };
    use zen_agent_ports::McpToolGrantStorePort;

    fn tool(name: &str, source: ToolSource, permission: ToolPermissionLevel) -> ToolSpec {
        let mut tool = ToolSpec::native(name, "test", ToolInputSchema::object(vec![]))
            .with_backend(ToolBackend::McpStdio)
            .with_permission_level(permission);
        tool.source = source;
        tool
    }

    fn write_mcp_tool(name: &str) -> ToolSpec {
        tool(name, ToolSource::Mcp, ToolPermissionLevel::Write)
    }

    #[test]
    fn mcp_write_tools_are_hidden_in_team_session_workspace_and_mobile_sessions() {
        assert!(mcp_write_tools_allowed_for_session(false, false, false));
        assert!(!mcp_write_tools_allowed_for_session(true, false, false));
        assert!(!mcp_write_tools_allowed_for_session(false, true, false));
        assert!(!mcp_write_tools_allowed_for_session(false, false, true));
    }

    #[test]
    fn plan_mode_hides_only_mcp_write_tools() {
        let mcp_read = tool("mcp.docs.read_doc", ToolSource::Mcp, ToolPermissionLevel::Read);
        let mcp_write = write_mcp_tool("mcp.docs.write_doc");
        let native_write = tool(
            "native.fs.write",
            ToolSource::StaticBuiltin,
            ToolPermissionLevel::Write,
        );
        let mut tools = vec![mcp_read.clone(), mcp_write.clone(), native_write.clone()];
        retain_plan_mode_visible_mcp_tools(&mut tools, true);
        assert_eq!(
            tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(),
            vec!["mcp.docs.read_doc", "native.fs.write"]
        );

        let mut tools = vec![mcp_read, mcp_write, native_write];
        retain_plan_mode_visible_mcp_tools(&mut tools, false);
        assert_eq!(tools.len(), 3);
    }

    #[tokio::test]
    async fn grant_recheck_rejects_missing_expired_stale_and_mismatched_tools() -> Result<()> {
        let mut config = McpOperatorConfigInput::default();
        config.server_id = "docs".to_owned();
        config.display_name = "Docs".to_owned();
        config.transport = "stdio".to_owned();
        config.read_only = false;
        config.allowed_tool_names = vec!["read_doc".to_owned(), "write_doc".to_owned()];
        config.allowed_mutation_tools = vec!["write_doc".to_owned()];
        config.mutation_risk_class = Some("write_workspace".to_owned());
        config.mutation_scope = Some("docs/out".to_owned());
        let configs = BTreeMap::from([("docs".to_owned(), config.clone())]);
        let now = time::OffsetDateTime::parse(
            "2029-01-01T00:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect_in_memory_with_authority(
            ApprovalTtlPolicy::new(600, 3_600, 3_600)?,
        )
        .await?;
        assert!(
            !mcp_write_tool_has_active_grant(
                "mcp.docs.write_doc",
                &configs,
                Some(&store),
                now
            )
            .await?
        );
        assert!(
            !mcp_write_tool_has_active_grant(
                "mcp.docs.read_doc",
                &configs,
                Some(&store),
                now
            )
            .await?
        );
        let expected_digest = digest_mcp_config(&config);
        let grant = McpToolGrant::mutation(
            McpServerId::new("docs")?,
            "mcp.docs.write_doc".to_owned(),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/out",
            "none",
            65_536,
            65_536,
            "once_or_session",
            Some("2030-01-01T00:00:00Z".to_owned()),
            "v0.32.0-mcp-stdio-write",
        )?
        .with_config_digest(expected_digest.clone())?;
        store.upsert_mcp_tool_grant(grant.clone()).await?;
        assert!(mcp_write_tool_has_active_grant(
            "mcp.docs.write_doc",
            &configs,
            Some(&store),
            now
        )
        .await?);

        let expired = McpToolGrant::mutation(
            McpServerId::new("docs")?,
            "mcp.docs.write_doc".to_owned(),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/out",
            "none",
            65_536,
            65_536,
            "once_or_session",
            Some("2028-01-01T00:00:00Z".to_owned()),
            "v0.32.0-mcp-stdio-write",
        )?
        .with_config_digest(expected_digest.clone())?;
        store.upsert_mcp_tool_grant(expired).await?;
        assert!(!mcp_write_tool_has_active_grant(
            "mcp.docs.write_doc",
            &configs,
            Some(&store),
            now
        )
        .await?);

        let stale = McpToolGrant::mutation(
            McpServerId::new("docs")?,
            "mcp.docs.write_doc".to_owned(),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/out",
            "none",
            65_536,
            65_536,
            "once_or_session",
            Some("2030-01-01T00:00:00Z".to_owned()),
            "v0.32.0-mcp-stdio-write",
        )?
        .with_config_digest(
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        )?;
        store.upsert_mcp_tool_grant(stale).await?;
        assert!(!mcp_write_tool_has_active_grant(
            "mcp.docs.write_doc",
            &configs,
            Some(&store),
            now
        )
        .await?);

        let wrong_scope = McpToolGrant::mutation(
            McpServerId::new("docs")?,
            "mcp.docs.write_doc".to_owned(),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/other",
            "none",
            65_536,
            65_536,
            "once_or_session",
            Some("2030-01-01T00:00:00Z".to_owned()),
            "v0.32.0-mcp-stdio-write",
        )?
        .with_config_digest(expected_digest)?;
        store.upsert_mcp_tool_grant(wrong_scope).await?;
        assert!(!mcp_write_tool_has_active_grant(
            "mcp.docs.write_doc",
            &configs,
            Some(&store),
            now
        )
        .await?);
        Ok(())
    }

    #[tokio::test]
    async fn filter_registration_gates_write_mcp_tools_by_session_and_grant() -> Result<()> {
        let mut config = McpOperatorConfigInput::default();
        config.server_id = "docs".to_owned();
        config.transport = "stdio".to_owned();
        config.read_only = false;
        config.allowed_tool_names = vec!["read_doc".to_owned(), "write_doc".to_owned()];
        config.allowed_mutation_tools = vec!["write_doc".to_owned()];
        config.mutation_risk_class = Some("write_workspace".to_owned());
        config.mutation_scope = Some("docs/out".to_owned());
        let configs = BTreeMap::from([("docs".to_owned(), config.clone())]);
        let now = time::OffsetDateTime::parse(
            "2029-01-01T00:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect_in_memory_with_authority(
            ApprovalTtlPolicy::new(600, 3_600, 3_600)?,
        )
        .await?;
        let grant = McpToolGrant::mutation(
            McpServerId::new("docs")?,
            "mcp.docs.write_doc".to_owned(),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/out",
            "none",
            65_536,
            65_536,
            "once_or_session",
            Some("2030-01-01T00:00:00Z".to_owned()),
            "v0.32.0-mcp-stdio-write",
        )?
        .with_config_digest(digest_mcp_config(&config))?;
        store.upsert_mcp_tool_grant(grant).await?;
        let tools = || {
            vec![
                tool("mcp.docs.read_doc", ToolSource::Mcp, ToolPermissionLevel::Read),
                write_mcp_tool("mcp.docs.write_doc"),
                tool(
                    "native.fs.write",
                    ToolSource::StaticBuiltin,
                    ToolPermissionLevel::Write,
                ),
            ]
        };

        let filtered = filter_write_mcp_tools_for_registration(
            tools(),
            true,
            &configs,
            Some(&store),
            now,
        )
        .await?;
        assert_eq!(
            filtered
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.docs.read_doc", "mcp.docs.write_doc", "native.fs.write"]
        );

        let no_session_write = filter_write_mcp_tools_for_registration(
            tools(),
            false,
            &configs,
            Some(&store),
            now,
        )
        .await?;
        assert_eq!(
            no_session_write
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.docs.read_doc", "native.fs.write"]
        );

        let missing_grant = filter_write_mcp_tools_for_registration(
            tools(),
            true,
            &configs,
            None,
            now,
        )
        .await?;
        assert_eq!(
            missing_grant
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.docs.read_doc", "native.fs.write"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn remote_write_mcp_tools_require_active_remote_grant_and_hide_in_plan_mode() -> Result<()>
    {
        let mut config = McpOperatorConfigInput::default();
        config.server_id = "github_remote".to_owned();
        config.transport = "http".to_owned();
        config.endpoint_url = Some("https://mcp.example.com/rpc".to_owned());
        config.read_only = false;
        config.allowed_tool_names = vec!["list_issues".to_owned(), "create_issue".to_owned()];
        config.allowed_mutation_tools = vec!["create_issue".to_owned()];
        config.mutation_risk_class = Some("write_external".to_owned());
        config.mutation_scope = None;

        let configs = BTreeMap::from([("github_remote".to_owned(), config.clone())]);
        let now = time::OffsetDateTime::parse(
            "2029-01-01T00:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect_in_memory_with_authority(
            ApprovalTtlPolicy::new(600, 3_600, 3_600)?,
        )
        .await?;
        let server_id = McpServerId::new("github_remote")?;
        let grant = McpToolGrant::remote_mutation(
            server_id.clone(),
            "mcp.github_remote.create_issue".to_owned(),
            McpToolRiskClass::WriteExternal,
            "https://mcp.example.com",
            65_536,
            65_536,
            Some("2030-01-01T00:00:00Z".to_owned()),
            "v0.34.0-mcp-remote-write",
        )?
        .with_config_digest(digest_mcp_config(&config))?;
        store.upsert_mcp_tool_grant(grant).await?;

        let tools = || {
            vec![
                tool(
                    "mcp.github_remote.list_issues",
                    ToolSource::Mcp,
                    ToolPermissionLevel::Read,
                ),
                write_mcp_tool("mcp.github_remote.create_issue"),
            ]
        };

        let mut filtered =
            filter_write_mcp_tools_for_registration(tools(), true, &configs, Some(&store), now)
                .await?;
        assert_eq!(
            filtered
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec![
                "mcp.github_remote.list_issues",
                "mcp.github_remote.create_issue"
            ]
        );

        // Plan Mode hides remote write tool.
        retain_plan_mode_visible_mcp_tools(&mut filtered, true);
        assert_eq!(
            filtered
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.github_remote.list_issues"]
        );

        // Team edition / include_write_mcp = false drops remote write tool.
        let team_filtered =
            filter_write_mcp_tools_for_registration(tools(), false, &configs, Some(&store), now)
                .await?;
        assert_eq!(
            team_filtered
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.github_remote.list_issues"]
        );

        // Revoking grant drops remote write tool immediately.
        assert!(
            store
                .delete_mcp_tool_grant(&server_id, "mcp.github_remote.create_issue")
                .await?
        );
        let revoked_filtered =
            filter_write_mcp_tools_for_registration(tools(), true, &configs, Some(&store), now)
                .await?;
        assert_eq!(
            revoked_filtered
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.github_remote.list_issues"]
        );
        Ok(())
    }
}
