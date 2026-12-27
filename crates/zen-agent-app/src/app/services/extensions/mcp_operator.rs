use super::*;

impl ExtensionService {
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
        if config.read_only {
            self.purge_mcp_tool_grants_for_server(server_id).await?;
        }
        if !effective_enabled {
            self.purge_mcp_tool_grants_for_server(server_id).await?;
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

        if config.transport == "stdio" && !config.read_only {
            return self
                .check_stdio_write_mcp_server_for_operator(&config, store)
                .await;
        }

        if is_remote_mcp_transport(&config.transport) && !config.read_only {
            return self
                .check_remote_write_mcp_server_for_operator(&config, store)
                .await;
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

    async fn check_stdio_write_mcp_server_for_operator(
        &self,
        config: &McpOperatorConfigInput,
        store: &dyn McpOperatorStorePort,
    ) -> Result<McpServerCheckEvidence> {
        if self.deps.team_enforced {
            return self
                .record_mcp_write_blocked_check(
                    config,
                    "mcp.mutation.personal_edition_required".to_owned(),
                    "MCP stdio write mode is personal-edition only".to_owned(),
                    "edition_blocked".to_owned(),
                    "blocked_edition",
                    None,
                )
                .await;
        }
        if let Some(reason_code) = self.mcp_check_stdio_trust_block_reason(config).await? {
            return self
                .record_mcp_write_blocked_check(
                    config,
                    reason_code,
                    "MCP stdio write check is blocked by trust policy".to_owned(),
                    "trust_blocked".to_owned(),
                    "blocked_trust",
                    None,
                )
                .await;
        }
        if let Err(reason_code) = validate_write_mutation_config(config) {
            return self
                .record_mcp_write_blocked_check(
                    config,
                    reason_code,
                    "MCP stdio write configuration is invalid".to_owned(),
                    "config_invalid".to_owned(),
                    "missing",
                    None,
                )
                .await;
        }
        let Some(raw_scope) = config.mutation_scope.as_deref() else {
            return self
                .record_mcp_write_blocked_check(
                    config,
                    "mcp.config.invalid_mutation_scope".to_owned(),
                    "MCP mutation_scope is missing or invalid".to_owned(),
                    "scope_invalid".to_owned(),
                    "missing",
                    None,
                )
                .await;
        };
        let normalized_scope = match zen_agent_domain::normalize_mcp_mutation_scope(raw_scope) {
            Ok(scope) => scope,
            Err(_) => {
                return self
                    .record_mcp_write_blocked_check(
                        config,
                        "mcp.config.invalid_mutation_scope".to_owned(),
                        "MCP mutation_scope is missing or invalid".to_owned(),
                        "scope_invalid".to_owned(),
                        "missing",
                        None,
                    )
                    .await;
            }
        };
        if let Err(reason_code) =
            self.resolve_write_bundle_and_validate_scope(config, &normalized_scope)
        {
            let startup_result = if reason_code == "mcp.config.invalid_mutation_scope" {
                "scope_invalid"
            } else {
                "bundle_setup_needed"
            };
            return self
                .record_mcp_write_blocked_check(
                    config,
                    reason_code,
                    "MCP stdio write scope or bundle preflight failed".to_owned(),
                    startup_result.to_owned(),
                    "missing",
                    None,
                )
                .await;
        }

        let server_id = McpServerId::new(config.server_id.clone())?;
        let grant_store = self
            .deps
            .mcp_tool_grants
            .as_deref()
            .ok_or_else(|| anyhow!("MCP tool grant store is not configured"))?;
        let now = OffsetDateTime::now_utc();
        let expires_at = (now + time::Duration::seconds(config.mutation_grant_ttl_secs as i64))
            .format(&time::format_description::well_known::Rfc3339)?;
        let config_digest = digest_mcp_config(config);
        let mut desired = Vec::with_capacity(config.allowed_mutation_tools.len());
        for tool_name in &config.allowed_mutation_tools {
            let grant = McpToolGrant::mutation(
                server_id.clone(),
                format!("mcp.{}.{}", config.server_id, tool_name),
                zen_agent_domain::McpToolRiskClass::WriteWorkspace,
                Some("docker-stdio-write-workspace-v1".to_owned()),
                normalized_scope.clone(),
                "none",
                config.mutation_max_input_bytes as usize,
                config.mutation_max_output_bytes as usize,
                "once_or_session",
                Some(expires_at.clone()),
                "v0.32.0-mcp-stdio-write",
            )?
            .with_config_digest(config_digest.clone())?;
            desired.push(grant);
        }
        let active_count = grant_store
            .reconcile_server_mcp_tool_grants(&server_id, desired)
            .await? as u32;
        let evidence = self
            .build_mcp_check_evidence_with_grants(
                config,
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
                Some("ready".to_owned()),
                active_count,
                Some(normalized_scope),
                Vec::new(),
            )
            .await?;
        store
            .record_mcp_server_check_evidence(evidence.clone())
            .await?;
        Ok(evidence)
    }

    async fn check_remote_write_mcp_server_for_operator(
        &self,
        config: &McpOperatorConfigInput,
        store: &dyn McpOperatorStorePort,
    ) -> Result<McpServerCheckEvidence> {
        if self.deps.team_enforced {
            return self
                .record_mcp_write_blocked_check(
                    config,
                    "mcp.mutation.personal_edition_required".to_owned(),
                    "MCP remote write mode is personal-edition only".to_owned(),
                    "edition_blocked".to_owned(),
                    "blocked_edition",
                    None,
                )
                .await;
        }
        if let Some(reason_code) = self.mcp_check_trust_block_reason(config).await? {
            return self
                .record_mcp_write_blocked_check(
                    config,
                    reason_code,
                    "MCP remote write check is blocked by trust policy".to_owned(),
                    "trust_blocked".to_owned(),
                    "blocked_trust",
                    None,
                )
                .await;
        }
        let (risk_class, canonical_origin) = match validate_remote_write_mutation_config(config) {
            Ok(validated) => validated,
            Err(reason_code) => {
                return self
                    .record_mcp_write_blocked_check(
                        config,
                        reason_code,
                        "MCP remote write configuration is invalid".to_owned(),
                        "config_invalid".to_owned(),
                        "missing",
                        None,
                    )
                    .await;
            }
        };

        let mcp_client = self
            .deps
            .mcp_client
            .clone()
            .ok_or_else(|| anyhow!("MCP client is not configured"))?;
        let timeout_ms = config.timeout_secs.saturating_mul(1000);
        let init_result = mcp_client
            .initialize(McpInitializeRequest {
                server_id: config.server_id.clone(),
            })
            .await;
        let (status_message, sanitized) = match init_result {
            Ok(status) => {
                let tools = mcp_client
                    .list_tools(McpListToolsRequest {
                        server_id: config.server_id.clone(),
                    })
                    .await;
                let resources = mcp_client
                    .list_resources(McpListResourcesRequest {
                        server_id: config.server_id.clone(),
                    })
                    .await;
                match (tools, resources) {
                    (Ok(tools), Ok(resources)) => (
                        status.message,
                        sanitize_mcp_catalog_for_snapshot(tools, resources),
                    ),
                    (tools, resources) => {
                        self.purge_mcp_tool_grants_for_server(&config.server_id)
                            .await?;
                        let evidence = self
                            .build_mcp_check_evidence_with_grants(
                                config,
                                McpOperatorServerRuntimeState::Degraded,
                                McpOperatorReasonCode::CatalogDegraded.as_str().to_owned(),
                                format!(
                                    "MCP catalog check failed after initialize: tools={} resources={}",
                                    error_message(tools.err()),
                                    error_message(resources.err())
                                ),
                                "initialized_catalog_degraded".to_owned(),
                                timeout_ms,
                                None,
                                0,
                                0,
                                0,
                                0,
                                Some("missing".to_owned()),
                                0,
                                None,
                                Vec::new(),
                            )
                            .await?;
                        store
                            .record_mcp_server_check_evidence(evidence.clone())
                            .await?;
                        return Ok(evidence);
                    }
                }
            }
            Err(error) => {
                self.purge_mcp_tool_grants_for_server(&config.server_id)
                    .await?;
                let (reason_code, transport_error_category) =
                    classify_mcp_operator_transport_error(&error);
                let evidence = self
                    .build_mcp_check_evidence_with_grants(
                        config,
                        McpOperatorServerRuntimeState::Degraded,
                        reason_code.as_str().to_owned(),
                        format!("MCP initialize failed: {error}"),
                        "failed".to_owned(),
                        timeout_ms,
                        Some(transport_error_category),
                        0,
                        0,
                        0,
                        0,
                        Some("missing".to_owned()),
                        0,
                        None,
                        Vec::new(),
                    )
                    .await?;
                store
                    .record_mcp_server_check_evidence(evidence.clone())
                    .await?;
                return Ok(evidence);
            }
        };

        let server_id = McpServerId::new(config.server_id.clone())?;
        let grant_store = self
            .deps
            .mcp_tool_grants
            .as_deref()
            .ok_or_else(|| anyhow!("MCP tool grant store is not configured"))?;
        let now = OffsetDateTime::now_utc();
        let expires_at = (now + time::Duration::seconds(config.mutation_grant_ttl_secs as i64))
            .format(&time::format_description::well_known::Rfc3339)?;
        let config_digest = digest_mcp_config(config);

        let live_tools_by_name = sanitized
            .tools
            .iter()
            .map(|tool| (tool.name.as_str(), tool))
            .collect::<std::collections::HashMap<_, _>>();
        let mut desired = Vec::new();
        let mut descriptor_hint_conflicts = Vec::new();
        for tool_name in &config.allowed_mutation_tools {
            let Some(live_tool) = live_tools_by_name.get(tool_name.as_str()) else {
                continue;
            };
            if live_tool.read_only_hint == Some(true) {
                descriptor_hint_conflicts.push(tool_name.clone());
                continue;
            }
            let grant = McpToolGrant::remote_mutation(
                server_id.clone(),
                format!("mcp.{}.{}", config.server_id, tool_name),
                risk_class,
                canonical_origin.clone(),
                config.mutation_max_input_bytes as usize,
                config.mutation_max_output_bytes as usize,
                Some(expires_at.clone()),
                "v0.34.0-mcp-remote-write",
            )?
            .with_config_digest(config_digest.clone())?;
            desired.push(grant);
        }
        descriptor_hint_conflicts.sort();
        descriptor_hint_conflicts.dedup();

        let active_count = grant_store
            .reconcile_server_mcp_tool_grants(&server_id, desired)
            .await? as u32;
        let grant_status = if active_count == 0 {
            "missing"
        } else if active_count as usize == config.allowed_mutation_tools.len() {
            "ready"
        } else {
            "partial"
        };

        let tool_count = sanitized.tools.len() as u32;
        let resource_count = sanitized.resources.len() as u32;
        let evidence = self
            .build_mcp_check_evidence_with_grants(
                config,
                McpOperatorServerRuntimeState::Ready,
                McpOperatorReasonCode::CheckSucceeded.as_str().to_owned(),
                status_message,
                "initialized".to_owned(),
                timeout_ms,
                None,
                tool_count,
                resource_count,
                sanitized.degraded_resource_count,
                sanitized.degraded_tool_count,
                Some(grant_status.to_owned()),
                active_count,
                None,
                descriptor_hint_conflicts,
            )
            .await?;
        store
            .record_mcp_server_check_evidence(evidence.clone())
            .await?;

        let workspace_id = build_bootstrap_workspace();
        let trust_policy = self.mcp_trust_policy_for_config(config).await?;
        let snapshot = McpCatalogSnapshot {
            workspace_id: workspace_id.0.clone(),
            server_id: config.server_id.clone(),
            config_digest,
            policy_revision: catalog_snapshot_query_for_config(
                config,
                &workspace_id.0,
                trust_policy.as_ref(),
            )
            .policy_revision,
            tools: sanitized.tools,
            resources: sanitized.resources,
            tool_count,
            resource_count,
            degraded_tool_count: sanitized.degraded_tool_count,
            degraded_resource_count: sanitized.degraded_resource_count,
            captured_at: evidence.checked_at.clone(),
        };
        store.replace_catalog_snapshot(snapshot).await?;
        Ok(evidence)
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_mcp_write_blocked_check(
        &self,
        config: &McpOperatorConfigInput,
        reason_code: String,
        message: String,
        startup_result: String,
        grant_status: &str,
        mutation_scope: Option<String>,
    ) -> Result<McpServerCheckEvidence> {
        self.purge_mcp_tool_grants_for_server(&config.server_id)
            .await?;
        let evidence = self
            .build_mcp_check_evidence_with_grants(
                config,
                McpOperatorServerRuntimeState::Blocked,
                reason_code,
                message,
                startup_result,
                config.timeout_secs.saturating_mul(1000),
                None,
                0,
                0,
                0,
                0,
                Some(grant_status.to_owned()),
                0,
                mutation_scope,
                Vec::new(),
            )
            .await?;
        self.mcp_operator_store()?
            .record_mcp_server_check_evidence(evidence.clone())
            .await?;
        Ok(evidence)
    }

    async fn purge_mcp_tool_grants_for_server(&self, server_id: &str) -> Result<()> {
        let Some(store) = self.deps.mcp_tool_grants.as_deref() else {
            return Ok(());
        };
        let server_id = McpServerId::new(server_id.to_owned())?;
        store
            .reconcile_server_mcp_tool_grants(&server_id, Vec::new())
            .await?;
        Ok(())
    }

    pub(crate) async fn list_mcp_tool_grants_for_server(
        &self,
        server_id: &str,
    ) -> Result<Vec<McpToolGrant>> {
        if self.mcp_operator_config(server_id).is_none() {
            return Err(anyhow!("unknown MCP server: {server_id}"));
        }
        let store = self
            .deps
            .mcp_tool_grants
            .as_deref()
            .ok_or_else(|| anyhow!("MCP tool grant store is not configured"))?;
        let server_id = McpServerId::new(server_id.to_owned())?;
        store.list_mcp_tool_grants_for_server(&server_id).await
    }

    pub(crate) async fn revoke_mcp_tool_grants_for_server(&self, server_id: &str) -> Result<usize> {
        if self.deps.team_enforced {
            return Err(anyhow!("mcp.mutation.personal_edition_required"));
        }
        if self.mcp_operator_config(server_id).is_none() {
            return Err(anyhow!("unknown MCP server: {server_id}"));
        }
        let store = self
            .deps
            .mcp_tool_grants
            .as_deref()
            .ok_or_else(|| anyhow!("MCP tool grant store is not configured"))?;
        let server_id = McpServerId::new(server_id.to_owned())?;
        let existing = store.list_mcp_tool_grants_for_server(&server_id).await?;
        let count = existing.len();
        store
            .reconcile_server_mcp_tool_grants(&server_id, Vec::new())
            .await?;
        Ok(count)
    }

    pub(crate) async fn revoke_mcp_tool_grant(
        &self,
        server_id: &str,
        normalized_tool_name: &str,
    ) -> Result<bool> {
        if self.deps.team_enforced {
            return Err(anyhow!("mcp.mutation.personal_edition_required"));
        }
        if self.mcp_operator_config(server_id).is_none() {
            return Err(anyhow!("unknown MCP server: {server_id}"));
        }
        let store = self
            .deps
            .mcp_tool_grants
            .as_deref()
            .ok_or_else(|| anyhow!("MCP tool grant store is not configured"))?;
        let server_id = McpServerId::new(server_id.to_owned())?;
        store
            .delete_mcp_tool_grant(&server_id, normalized_tool_name)
            .await
    }

    pub(super) async fn mcp_check_stdio_trust_block_reason(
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
        Ok(stdio_trust_block_reason(&policy))
    }

    fn resolve_write_bundle_and_validate_scope(
        &self,
        config: &McpOperatorConfigInput,
        normalized_scope: &str,
    ) -> std::result::Result<(), String> {
        let workspace_root = std::fs::canonicalize(&self.deps.workspace_root)
            .map_err(|_| "mcp.config.invalid_mutation_scope".to_owned())?;
        let scope_dir =
            validate_workspace_mutation_scope_on_disk(&workspace_root, normalized_scope)?;
        let command = config
            .command
            .as_deref()
            .ok_or_else(|| "mcp.stdio.bundle_setup_needed".to_owned())?;
        let executable = workspace_root.join(command);
        let metadata = std::fs::symlink_metadata(&executable)
            .map_err(|_| "mcp.stdio.bundle_setup_needed".to_owned())?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || crate::app::sandbox_process_bootstrap::is_windows_reparse(&metadata)
        {
            return Err("mcp.stdio.bundle_setup_needed".to_owned());
        }
        let executable = std::fs::canonicalize(&executable)
            .map_err(|_| "mcp.stdio.bundle_setup_needed".to_owned())?;
        if !executable.starts_with(&workspace_root) {
            return Err("mcp.stdio.bundle_setup_needed".to_owned());
        }
        let bundle_dir = executable
            .parent()
            .ok_or_else(|| "mcp.stdio.bundle_setup_needed".to_owned())?
            .to_path_buf();
        let manifest =
            zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
                &bundle_dir,
                "linux/amd64",
            )
            .map_err(|_| "mcp.stdio.bundle_setup_needed".to_owned())?;
        if executable.file_name().and_then(|value| value.to_str())
            != Some(manifest.entry.as_str())
        {
            return Err("mcp.stdio.bundle_setup_needed".to_owned());
        }
        let canonical_bundle = std::fs::canonicalize(&bundle_dir)
            .map_err(|_| "mcp.stdio.bundle_setup_needed".to_owned())?;
        let bundle_relative = canonical_bundle
            .strip_prefix(&workspace_root)
            .map_err(|_| "mcp.stdio.executable_out_of_scope".to_owned())?
            .to_string_lossy()
            .replace('\\', "/");
        if bundle_relative.is_empty()
            || zen_agent_domain::normalize_mcp_mutation_scope(&bundle_relative)
                .ok()
                .as_deref()
                != Some(bundle_relative.as_str())
        {
            return Err("mcp.stdio.executable_out_of_scope".to_owned());
        }
        if canonical_bundle.starts_with(&scope_dir) || scope_dir.starts_with(&canonical_bundle) {
            return Err("mcp.config.invalid_mutation_scope".to_owned());
        }
        crate::app::mcp_stdio_admission::stdio_snapshot_digest(&canonical_bundle)
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    async fn project_mcp_grant_status(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<McpGrantStatusProjection> {
        let is_stdio_write = config.transport == "stdio" && !config.read_only;
        let is_remote_write = is_remote_mcp_transport(&config.transport) && !config.read_only;
        if !is_stdio_write && !is_remote_write {
            return Ok(McpGrantStatusProjection {
                grant_status: Some("not_applicable".to_owned()),
                active_mutation_grant_count: 0,
                mutation_scope: None,
            });
        }
        let normalized_scope = if is_stdio_write {
            config
                .mutation_scope
                .as_deref()
                .and_then(|raw| zen_agent_domain::normalize_mcp_mutation_scope(raw).ok())
        } else {
            None
        };
        if self.deps.team_enforced {
            return Ok(McpGrantStatusProjection {
                grant_status: Some("blocked_edition".to_owned()),
                active_mutation_grant_count: 0,
                mutation_scope: normalized_scope,
            });
        }
        let trust_blocked = if is_stdio_write {
            self.mcp_check_stdio_trust_block_reason(config)
                .await?
                .is_some()
        } else {
            self.mcp_check_trust_block_reason(config).await?.is_some()
        };
        if trust_blocked {
            return Ok(McpGrantStatusProjection {
                grant_status: Some("blocked_trust".to_owned()),
                active_mutation_grant_count: 0,
                mutation_scope: normalized_scope,
            });
        }

        let Some(store) = self.deps.mcp_tool_grants.as_deref() else {
            return Ok(McpGrantStatusProjection {
                grant_status: Some("missing".to_owned()),
                active_mutation_grant_count: 0,
                mutation_scope: normalized_scope,
            });
        };
        let server_id = McpServerId::new(config.server_id.clone())?;
        let grants = store.list_mcp_tool_grants_for_server(&server_id).await?;
        let expected_digest = digest_mcp_config(config);
        let now = OffsetDateTime::now_utc();
        let expected_names = config
            .allowed_mutation_tools
            .iter()
            .map(|tool| format!("mcp.{}.{}", config.server_id, tool))
            .collect::<BTreeSet<_>>();

        let active_grants = if is_stdio_write {
            let Some(scope) = normalized_scope.as_deref() else {
                return Ok(McpGrantStatusProjection {
                    grant_status: Some("missing".to_owned()),
                    active_mutation_grant_count: 0,
                    mutation_scope: None,
                });
            };
            if grants.is_empty() {
                return Ok(McpGrantStatusProjection {
                    grant_status: Some("missing".to_owned()),
                    active_mutation_grant_count: 0,
                    mutation_scope: Some(scope.to_owned()),
                });
            }
            if grants.iter().any(|grant| {
                grant.risk_class() != zen_agent_domain::McpToolRiskClass::WriteWorkspace
                    || grant.config_digest() != Some(expected_digest.as_str())
                    || grant.workspace_scope() != Some(scope)
            }) {
                return Ok(McpGrantStatusProjection {
                    grant_status: Some("stale_config_digest".to_owned()),
                    active_mutation_grant_count: 0,
                    mutation_scope: Some(scope.to_owned()),
                });
            }
            grants
                .iter()
                .filter(|grant| grant.is_active_for(now, &expected_digest, scope))
                .collect::<Vec<_>>()
        } else {
            let Ok((expected_risk_class, canonical_origin)) =
                validate_remote_write_mutation_config(config)
            else {
                return Ok(McpGrantStatusProjection {
                    grant_status: Some("missing".to_owned()),
                    active_mutation_grant_count: 0,
                    mutation_scope: None,
                });
            };
            if grants.is_empty() {
                return Ok(McpGrantStatusProjection {
                    grant_status: Some("missing".to_owned()),
                    active_mutation_grant_count: 0,
                    mutation_scope: None,
                });
            }
            if grants.iter().any(|grant| {
                grant.risk_class() != expected_risk_class
                    || grant.config_digest() != Some(expected_digest.as_str())
                    || grant.network_scope() != Some(canonical_origin.as_str())
            }) {
                return Ok(McpGrantStatusProjection {
                    grant_status: Some("stale_config_digest".to_owned()),
                    active_mutation_grant_count: 0,
                    mutation_scope: None,
                });
            }
            grants
                .iter()
                .filter(|grant| {
                    grant.is_active_for_remote(now, &expected_digest, &canonical_origin)
                })
                .collect::<Vec<_>>()
        };

        let active_mutation_grant_count = active_grants.len() as u32;
        if active_grants.len() != grants.len() || active_mutation_grant_count == 0 {
            return Ok(McpGrantStatusProjection {
                grant_status: Some("expired".to_owned()),
                active_mutation_grant_count,
                mutation_scope: normalized_scope,
            });
        }
        let active_names = active_grants
            .iter()
            .map(|grant| grant.normalized_tool_name())
            .collect::<BTreeSet<_>>();
        if !active_names.iter().all(|name| expected_names.contains(*name)) {
            return Ok(McpGrantStatusProjection {
                grant_status: Some("stale_config_digest".to_owned()),
                active_mutation_grant_count: 0,
                mutation_scope: normalized_scope,
            });
        }
        let status = if active_names.len() == expected_names.len() && !expected_names.is_empty() {
            "ready"
        } else if active_mutation_grant_count > 0 {
            "partial"
        } else {
            "missing"
        };
        Ok(McpGrantStatusProjection {
            grant_status: Some(status.to_owned()),
            active_mutation_grant_count,
            mutation_scope: normalized_scope,
        })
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

    async fn current_persisted_mcp_catalog_snapshot(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<Option<McpCatalogSnapshot>> {
        let Some(store) = self.deps.mcp_operator_store.as_ref() else {
            return Ok(None);
        };
        let workspace_id = build_bootstrap_workspace();
        let trust_policy = self.mcp_trust_policy_for_config(config).await?;
        let query =
            catalog_snapshot_query_for_config(config, &workspace_id.0, trust_policy.as_ref());
        store.current_catalog_snapshot(query).await
    }

    pub(crate) async fn persist_approved_stdio_catalog_snapshot(
        &self,
        config: &McpOperatorConfigInput,
        raw_tools: Vec<zen_agent_ports::McpToolDescriptor>,
    ) -> Result<()> {
        let Some(store) = self.deps.mcp_operator_store.as_ref() else {
            return Ok(());
        };
        let sanitized =
            crate::mcp::catalog_snapshot::sanitize_mcp_catalog_for_snapshot(raw_tools, Vec::new());
        let tool_count = sanitized.tools.len() as u32;
        let resource_count = sanitized.resources.len() as u32;
        let degraded_tool_count = sanitized.degraded_tool_count;
        let degraded_resource_count = sanitized.degraded_resource_count;
        let workspace_id = build_bootstrap_workspace();
        let trust_policy = self.mcp_trust_policy_for_config(config).await?;
        let query =
            catalog_snapshot_query_for_config(config, &workspace_id.0, trust_policy.as_ref());
        let snapshot = McpCatalogSnapshot {
            workspace_id: workspace_id.0,
            server_id: config.server_id.clone(),
            config_digest: digest_mcp_config(config),
            policy_revision: query.policy_revision,
            tools: sanitized.tools,
            resources: sanitized.resources,
            tool_count,
            resource_count,
            degraded_tool_count,
            degraded_resource_count,
            captured_at: now_rfc3339()?,
        };
        store.replace_catalog_snapshot(snapshot).await?;
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) async fn record_approved_stdio_catalog_snapshot_for_test(
        &self,
        server_id: &str,
        raw_tools: Vec<zen_agent_ports::McpToolDescriptor>,
    ) -> Result<()> {
        let config = self
            .mcp_operator_config(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))?;
        self.persist_approved_stdio_catalog_snapshot(&config, raw_tools)
            .await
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
            if self.deps.team_enforced && !config.read_only {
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
            let trust_state = effective_mcp_trust_state(trust_policy.as_ref(), config);
            let (grants, canonical_origin) = if !config.read_only
                && is_remote_mcp_transport(&config.transport)
                && !config.allow_insecure_http
            {
                let origin = config.endpoint_url.as_deref().and_then(|url| {
                    zen_agent_domain::normalize_mcp_network_scope(url, config.allow_localhost).ok()
                });
                let grants = if let (Some(grant_store), Ok(server_id)) = (
                    self.deps.mcp_tool_grants.as_deref(),
                    McpServerId::new(config.server_id.clone()),
                ) {
                    grant_store
                        .list_mcp_tool_grants_for_server(&server_id)
                        .await
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                (grants, origin)
            } else {
                (Vec::new(), None)
            };
            let scope_target = match canonical_origin.as_deref() {
                Some(origin) => crate::mcp::catalog_projection::McpMutationScopeTarget::Network(origin),
                None => crate::mcp::catalog_projection::McpMutationScopeTarget::None,
            };
            let (server_tools, _conflicts) = project_snapshot_tools_for_config(
                config,
                &snapshot.tools,
                trust_state.as_deref(),
                &grants,
                OffsetDateTime::now_utc(),
                &digest_mcp_config(config),
                scope_target,
            )?;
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

    pub(super) async fn mcp_server_effective_enabled(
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

    pub(super) async fn mcp_trust_policy_for_config(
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

    async fn resolve_effective_trust_state(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<Option<String>> {
        let policy = self.mcp_trust_policy_for_config(config).await?;
        Ok(effective_mcp_trust_state(policy.as_ref(), config))
    }

    pub(super) fn mcp_operator_config_catalog(&self) -> McpOperatorConfigCatalogInput {
        self.deps
            .mcp_operator_config_catalog
            .read()
            .expect("mcp operator config catalog lock")
            .clone()
    }

    pub(super) fn reload_mcp_operator_config(&self, config: McpOperatorConfigInput) {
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

    pub(super) fn mcp_operator_config(&self, server_id: &str) -> Option<McpOperatorConfigInput> {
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

    pub(super) fn mcp_registry_store(&self) -> Result<&dyn McpRegistryStorePort> {
        self.deps
            .mcp_registry_store
            .as_deref()
            .ok_or_else(|| anyhow!("MCP registry store is not configured"))
    }

    pub(super) fn mcp_config_store(&self) -> Result<&dyn McpConfigStorePort> {
        self.deps
            .mcp_config_store
            .as_deref()
            .ok_or_else(|| anyhow!("MCP config store is not configured"))
    }

    pub(super) async fn mcp_check_trust_block_reason(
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
        let catalog = self
            .current_persisted_mcp_catalog_snapshot(config)
            .await
            .ok()
            .flatten();
        let grant_projection = self.project_mcp_grant_status(config).await?;
        let descriptor_hint_conflicts = if !config.read_only
            && (config.transport == "stdio" || is_remote_mcp_transport(&config.transport))
        {
            let mut conflicts = catalog
                .as_ref()
                .map(|snapshot| {
                    snapshot
                        .tools
                        .iter()
                        .filter(|tool| {
                            config.allowed_mutation_tools.contains(&tool.name)
                                && tool.read_only_hint == Some(true)
                        })
                        .map(|tool| tool.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            conflicts.sort();
            conflicts.dedup();
            conflicts
        } else {
            Vec::new()
        };
        let next_action = authorization
            .as_ref()
            .and_then(|authorization| authorization.next_action.clone())
            .unwrap_or_else(|| {
                if enabled
                    && !config.read_only
                    && (config.transport == "stdio" || is_remote_mcp_transport(&config.transport))
                    && matches!(
                        grant_projection.grant_status.as_deref(),
                        Some("stale_config_digest" | "expired" | "missing" | "partial")
                    )
                {
                    "check".to_owned()
                } else {
                    mcp_operator_next_action(config, enabled, &reason_code)
                }
            });
        let latest_check = latest_check.map(|mut check| {
            check.grant_status = grant_projection.grant_status.clone();
            check.active_mutation_grant_count = grant_projection.active_mutation_grant_count;
            check.mutation_scope = grant_projection.mutation_scope.clone();
            check.descriptor_hint_conflicts = descriptor_hint_conflicts.clone();
            check
        });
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
            catalog_digest: catalog
                .as_ref()
                .map(|snapshot| crate::mcp::catalog_snapshot::digest_mcp_catalog(&snapshot.tools))
                .unwrap_or_default(),
            startup_policy: config.startup_policy.clone(),
            read_only: config.read_only,
            operator_attest_read_only: config.operator_attest_read_only,
            read_only_source: Some(read_only_source),
            credential_refs: if config.transport == "stdio" {
                config.env_keys.clone()
            } else {
                mcp_credential_refs(config)
            },
            trust_state: self.resolve_effective_trust_state(config).await?,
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
            grant_status: grant_projection.grant_status,
            active_mutation_grant_count: grant_projection.active_mutation_grant_count,
            mutation_scope: grant_projection.mutation_scope,
            descriptor_hint_conflicts,
            mutation_risk_class: config.mutation_risk_class.clone(),
            network_scope: if !config.read_only
                && !config.allow_insecure_http
                && matches!(config.transport.as_str(), "http" | "sse")
            {
                config.endpoint_url.as_deref().and_then(|url| {
                    zen_agent_domain::normalize_mcp_network_scope(url, config.allow_localhost).ok()
                })
            } else {
                None
            },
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

    pub(super) async fn mcp_authorization_lifecycle_for_loaded_config(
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
            allow_insecure_http: config.allow_insecure_http,
            startup_policy: config.startup_policy.clone(),
            allowed_tool_name_prefixes: config.allowed_tool_name_prefixes.clone(),
            allowed_tool_names: config.allowed_tool_names.clone(),
            allowed_mutation_tools: config.allowed_mutation_tools.clone(),
            mutation_risk_class: config.mutation_risk_class.clone(),
            mutation_scope: config.mutation_scope.clone(),
            mutation_grant_ttl_secs: config.mutation_grant_ttl_secs,
            mutation_max_input_bytes: config.mutation_max_input_bytes,
            mutation_max_output_bytes: config.mutation_max_output_bytes,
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
        self.build_mcp_check_evidence_with_grants(
            config,
            runtime_state,
            reason_code,
            message,
            startup_result,
            timeout_ms,
            transport_error_category,
            tool_count,
            resource_count,
            degraded_resource_count,
            degraded_tool_count,
            None,
            0,
            None,
            Vec::new(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_mcp_check_evidence_with_grants(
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
        grant_status: Option<String>,
        active_mutation_grant_count: u32,
        mutation_scope: Option<String>,
        descriptor_hint_conflicts: Vec<String>,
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
            trust_state: self.resolve_effective_trust_state(config).await?,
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
            grant_status,
            active_mutation_grant_count,
            mutation_scope,
            descriptor_hint_conflicts,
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
        let allow_scoped_lazy_init = status.state == McpConnectionState::NotStarted.as_str()
            && zen_agent_ports::current_mcp_session_scope().is_some();
        if status.state != McpConnectionState::Ready.as_str() && !allow_scoped_lazy_init {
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
}

struct McpGrantStatusProjection {
    grant_status: Option<String>,
    active_mutation_grant_count: u32,
    mutation_scope: Option<String>,
}

pub(crate) fn validate_workspace_mutation_scope_on_disk(
    workspace_root: &Path,
    normalized_scope: &str,
) -> std::result::Result<PathBuf, String> {    let invalid = || "mcp.config.invalid_mutation_scope".to_owned();
    let root = std::fs::canonicalize(workspace_root).map_err(|_| invalid())?;
    if !root.is_dir() {
        return Err(invalid());
    }
    let mut current = root.clone();
    let mut exists_all = true;
    for component in normalized_scope.split('/') {
        current.push(component);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink()
                    || crate::app::sandbox_process_bootstrap::is_windows_reparse(&metadata)
                    || !metadata.is_dir()
                {
                    return Err(invalid());
                }
                let canonical = std::fs::canonicalize(&current).map_err(|_| invalid())?;
                if canonical == root || !canonical.starts_with(&root) {
                    return Err(invalid());
                }
                current = canonical;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                exists_all = false;
                break;
            }
            Err(_) => return Err(invalid()),
        }
    }
    if exists_all {
        return Ok(current);
    }
    let candidate = root.join(normalized_scope);
    if candidate == root || !candidate.starts_with(&root) {
        return Err(invalid());
    }
    Ok(candidate)
}

fn validate_remote_write_mutation_config(
    config: &McpOperatorConfigInput,
) -> std::result::Result<(zen_agent_domain::McpToolRiskClass, String), String> {
    let risk_class = match config.mutation_risk_class.as_deref().map(str::trim) {
        Some("write_external") => zen_agent_domain::McpToolRiskClass::WriteExternal,
        Some("vcs_mutation") => zen_agent_domain::McpToolRiskClass::VcsMutation,
        _ => return Err("mcp.config.unsupported_mutation_risk_class".to_owned()),
    };
    if config.mutation_scope.is_some() {
        return Err("mcp.config.invalid_mutation_scope".to_owned());
    }
    if config.allow_insecure_http {
        return Err("mcp.config.write_requires_tls".to_owned());
    }
    let endpoint_url = config
        .endpoint_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "mcp.transport.endpoint.invalid".to_owned())?;
    let canonical_origin =
        zen_agent_domain::normalize_mcp_network_scope(endpoint_url, config.allow_localhost)
            .map_err(|err| {
                if err.to_string().contains("mcp.config.write_requires_tls") {
                    "mcp.config.write_requires_tls".to_owned()
                } else {
                    "mcp.transport.endpoint.invalid".to_owned()
                }
            })?;
    if config.allowed_mutation_tools.is_empty() {
        return Err("mcp.config.mutation_tools_required".to_owned());
    }
    let allowed = config
        .allowed_tool_names
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    for tool in &config.allowed_mutation_tools {
        if !allowed.contains(tool.as_str())
            || matches!(tool.as_str(), "__connect" | "__disconnect")
            || !seen.insert(tool.as_str())
        {
            return Err("mcp.config.mutation_tools_not_in_allowlist".to_owned());
        }
    }
    if !(60..=604_800).contains(&config.mutation_grant_ttl_secs) {
        return Err("mcp.config.invalid_mutation_grant_ttl".to_owned());
    }
    if !(1_024..=1_048_576).contains(&config.mutation_max_input_bytes)
        || !(1_024..=131_072).contains(&config.mutation_max_output_bytes)
    {
        return Err("mcp.config.invalid_mutation_budget".to_owned());
    }
    Ok((risk_class, canonical_origin))
}

fn validate_write_mutation_config(
    config: &McpOperatorConfigInput,
) -> std::result::Result<(), String> {
    if config.mutation_risk_class.as_deref().map(str::trim) != Some("write_workspace") {
        return Err("mcp.config.unsupported_mutation_risk_class".to_owned());
    }
    if config.allowed_mutation_tools.is_empty() {
        return Err("mcp.config.mutation_tools_required".to_owned());
    }
    let allowed = config
        .allowed_tool_names
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    for tool in &config.allowed_mutation_tools {
        if !allowed.contains(tool.as_str())
            || matches!(tool.as_str(), "__connect" | "__disconnect")
            || !seen.insert(tool.as_str())
        {
            return Err("mcp.config.mutation_tools_not_in_allowlist".to_owned());
        }
    }
    if !(60..=604_800).contains(&config.mutation_grant_ttl_secs) {
        return Err("mcp.config.invalid_mutation_grant_ttl".to_owned());
    }
    if !(1_024..=1_048_576).contains(&config.mutation_max_input_bytes)
        || !(1_024..=131_072).contains(&config.mutation_max_output_bytes)
    {
        return Err("mcp.config.invalid_mutation_budget".to_owned());
    }
    Ok(())
}

fn config_digest_without_prefix(config: &McpOperatorConfigInput) -> String {
    let digest = digest_mcp_config(config);
    digest
        .strip_prefix("sha256:")
        .unwrap_or(digest.as_str())
        .to_owned()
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

fn effective_mcp_trust_state(
    policy: Option<&zen_agent_domain::ExternalSourceTrustPolicy>,
    config: &McpOperatorConfigInput,
) -> Option<String> {
    policy
        .map(|record| record.readiness_state.as_str().to_owned())
        .or_else(|| config.trust_state.clone())
}
