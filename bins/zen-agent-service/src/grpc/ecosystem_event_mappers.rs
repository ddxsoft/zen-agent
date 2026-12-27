#[allow(unused_imports)]
use super::*;

pub(super) fn map_tool_call_snapshot(call: zen_agent_app::ToolCallSnapshot) -> ToolCallSnapshot {
    ToolCallSnapshot {
        tool_call_id: call.tool_call_id,
        task_id: call.task_id,
        tool_name: call.tool_name,
        lifecycle_state: call.lifecycle_state,
        output_json: call.output_json.unwrap_or_default(),
    }
}

pub(super) fn map_tool_diagnostics_snapshot(
    snapshot: zen_agent_app::ToolDiagnosticsSnapshot,
) -> ToolDiagnosticsSnapshot {
    ToolDiagnosticsSnapshot {
        registered_tool_count: snapshot.registered_tool_count,
        visible_tool_count: snapshot.visible_tool_count,
        conflict_count: snapshot.conflict_count,
        toolsets: snapshot.toolsets,
        tools: snapshot
            .tools
            .into_iter()
            .map(|tool| ToolDiagnosticsEntrySnapshot {
                name: tool.name,
                description: tool.description,
                source: tool.source,
                category: tool.category,
                scope: tool.scope,
                permission_level: tool.permission_level,
                toolset: tool.toolset,
                required_sandbox_capabilities: tool.required_sandbox_capabilities,
                requires_approval_hint: tool.requires_approval_hint,
                availability: tool.availability,
                is_high_frequency: tool.is_high_frequency,
                max_result_bytes: tool.max_result_bytes.unwrap_or_default(),
                default_compaction_rule: tool.default_compaction_rule,
                concurrency_safe: tool.concurrency_safe,
                model_visible: tool.model_visible,
                visibility_reason_code: tool.visibility_reason_code,
                visibility_reason: tool.visibility_reason,
            })
            .collect(),
        conflicts: snapshot
            .conflicts
            .into_iter()
            .map(|conflict| ToolRegistryConflictSnapshot {
                tool_name: conflict.tool_name,
                source_names: conflict.source_names,
                reason: conflict.reason,
            })
            .collect(),
        executable_sources: snapshot
            .executable_sources
            .into_iter()
            .map(|source| ExecutableSourceDiagnosticsSnapshot {
                source_kind: source.source_kind,
                source_id: source.source_id,
                source_version: source.source_version,
                display_name: source.display_name,
                enabled: source.enabled,
                state: source.state,
                reason_code: source.reason_code,
                trust_policy_ref: source.trust_policy_ref,
                required_sandbox_capabilities: source.required_sandbox_capabilities,
                requires_approval_count: source.requires_approval_count,
                tool_count: source.tool_count,
                normalized_tool_names: source.normalized_tool_names,
                required_env_names: source.required_env_names,
                required_config_keys: source.required_config_keys,
                conflict_tool_names: source.conflict_tool_names,
                conflict_source_names: source.conflict_source_names,
                next_action: source.next_action,
                lifecycle_state: source.lifecycle_state.unwrap_or_default(),
                latest_lifecycle_reason_code: source
                    .latest_lifecycle_reason_code
                    .unwrap_or_default(),
                latest_lifecycle_reason: source.latest_lifecycle_reason.unwrap_or_default(),
                recoverable: source.recoverable,
                rollback_posture: source.rollback_posture,
                latest_runtime_kind: source.latest_runtime_kind.unwrap_or_default(),
                latest_runtime_source: source.latest_runtime_source.unwrap_or_default(),
                latest_runtime_state: source.latest_runtime_state.unwrap_or_default(),
                latest_runtime_version: source.latest_runtime_version.unwrap_or_default(),
                latest_runtime_path_label: source.latest_runtime_path_label.unwrap_or_default(),
                latest_runtime_reason_code: source.latest_runtime_reason_code.unwrap_or_default(),
            })
            .collect(),
        mcp_runtime: snapshot
            .mcp_runtime
            .map(map_mcp_runtime_diagnostics_snapshot),
    }
}

pub(super) fn map_remote_registry_refresh_snapshot(
    snapshot: zen_agent_app::RemoteRegistryRefreshSnapshot,
) -> RemoteRegistryRefreshSnapshot {
    RemoteRegistryRefreshSnapshot {
        evidence_id: snapshot.evidence_id,
        registry_id: snapshot.registry_id,
        transport: snapshot.transport,
        reason_code: snapshot.reason_code,
        index_url_summary: snapshot.index_url_summary,
        entry_count: snapshot.entry_count as u64,
        blocked_entry_count: snapshot.blocked_entry_count as u64,
        degraded_entry_count: snapshot.degraded_entry_count as u64,
        redaction_marker: snapshot.redaction_marker,
        refreshed_at: snapshot.refreshed_at,
    }
}

pub(super) fn map_feishu_check_snapshot(
    snapshot: zen_agent_app::FeishuTransportCheckSnapshot,
) -> zen_agent_proto::control::FeishuChannelCheckEvidenceSnapshot {
    zen_agent_proto::control::FeishuChannelCheckEvidenceSnapshot {
        adapter_id: snapshot.adapter_id,
        state: snapshot.state,
        reason_code: snapshot.reason_code,
        transport: snapshot.transport,
        endpoint_host_summary: snapshot.endpoint_host_summary,
        credential_ref_summary: snapshot.credential_ref_summary,
        trust_posture: snapshot.trust_posture,
        network_egress_posture: snapshot.network_egress_posture,
        redaction_marker: snapshot.redaction_marker,
        message: snapshot.message,
        checked_at: snapshot.checked_at,
    }
}

pub(super) fn map_remote_registry_source_operator_snapshot(
    snapshot: zen_agent_app::RemoteRegistrySourceOperatorSnapshot,
) -> RemoteRegistrySourceOperatorSnapshot {
    RemoteRegistrySourceOperatorSnapshot {
        registry_id: snapshot.registry_id,
        display_name: snapshot.display_name,
        enabled: snapshot.enabled,
        transport: snapshot.transport,
        index_url_summary: snapshot.index_url_summary,
        trust_policy_ref: snapshot.trust_policy_ref,
        credential_ref: snapshot.credential_ref,
        latest_refresh_reason_code: snapshot.latest_refresh_reason_code,
        latest_refresh_entry_count: snapshot.latest_refresh_entry_count as u64,
        latest_refresh_blocked_entry_count: snapshot.latest_refresh_blocked_entry_count as u64,
        redaction_marker: snapshot.redaction_marker,
        next_action: snapshot.next_action,
    }
}

pub(super) fn map_remote_catalog_entry_operator_snapshot(
    snapshot: zen_agent_app::RemoteCatalogEntryOperatorSnapshot,
) -> RemoteCatalogEntryOperatorSnapshot {
    RemoteCatalogEntryOperatorSnapshot {
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        kind: snapshot.kind,
        state: snapshot.state,
        name: snapshot.name,
        summary: snapshot.summary,
        publisher: snapshot.publisher,
        version: snapshot.version,
        digest_algorithm: snapshot.digest_algorithm,
        digest: snapshot.digest,
        license: snapshot.license,
        capability_declarations: snapshot.capability_declarations,
        required_credentials: snapshot.required_credentials,
        required_transports: snapshot.required_transports,
        declared_tools: snapshot.declared_tools,
        declared_resources: snapshot.declared_resources,
        sandbox_projection: snapshot.sandbox_projection,
        approval_projection: snapshot.approval_projection,
        budget_projection: snapshot.budget_projection,
        compatibility_warnings: snapshot.compatibility_warnings,
        reason_code: snapshot.reason_code,
        redaction_marker: snapshot.redaction_marker,
    }
}

pub(super) fn map_remote_registry_install_review_snapshot(
    snapshot: zen_agent_app::RemoteRegistryInstallReviewSnapshot,
) -> RemoteRegistryInstallReviewSnapshot {
    RemoteRegistryInstallReviewSnapshot {
        review_id: snapshot.review_id,
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        entry_kind: snapshot.entry_kind,
        entry_name: snapshot.entry_name,
        entry_version: snapshot.entry_version,
        publisher: snapshot.publisher,
        digest_algorithm: snapshot.digest_algorithm,
        digest: snapshot.digest,
        license: snapshot.license,
        capability_declarations: snapshot.capability_declarations,
        required_credentials: snapshot.required_credentials,
        required_transports: snapshot.required_transports,
        sandbox_projection: snapshot.sandbox_projection,
        approval_projection: snapshot.approval_projection,
        budget_projection: snapshot.budget_projection,
        compatibility_warnings: snapshot.compatibility_warnings,
        target_kind: snapshot.target_kind,
        target_summary: snapshot.target_summary,
        stageable: snapshot.stageable,
        decision: snapshot.decision,
        reason_code: snapshot.reason_code,
        reviewed_by: snapshot.reviewed_by,
        review_note: snapshot.review_note,
        created_at: snapshot.created_at,
        decided_at: snapshot.decided_at,
        redaction_marker: snapshot.redaction_marker,
    }
}

pub(super) fn map_remote_registry_staged_proposal_snapshot(
    snapshot: zen_agent_app::RemoteRegistryStagedProposalSnapshot,
) -> RemoteRegistryStagedProposalSnapshot {
    RemoteRegistryStagedProposalSnapshot {
        proposal_id: snapshot.proposal_id,
        review_id: snapshot.review_id,
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        source_digest_algorithm: snapshot.source_digest_algorithm,
        source_digest: snapshot.source_digest,
        target_kind: snapshot.target_kind,
        target_summary: snapshot.target_summary,
        state: snapshot.state,
        next_action: snapshot.next_action,
        created_at: snapshot.created_at,
        redaction_marker: snapshot.redaction_marker,
    }
}

pub(super) fn map_mcp_server_check_evidence(
    evidence: zen_agent_domain::McpServerCheckEvidence,
) -> McpServerCheckEvidence {
    let runtime_resolution = evidence.runtime_resolution.as_ref();
    McpServerCheckEvidence {
        evidence_id: evidence.evidence_id,
        workspace_id: evidence.workspace_id,
        server_id: evidence.server_id,
        config_digest: evidence.config_digest,
        runtime_state: evidence.runtime_state,
        reason_code: evidence.reason_code,
        message: evidence.message,
        credential_refs: evidence.credential_refs,
        trust_state: evidence.trust_state.unwrap_or_default(),
        startup_result: evidence.startup_result,
        timeout_ms: evidence.timeout_ms,
        tool_count: evidence.tool_count,
        resource_count: evidence.resource_count,
        degraded_resource_count: evidence.degraded_resource_count,
        degraded_tool_count: evidence.degraded_tool_count,
        redaction_marker: evidence.redaction_marker,
        checked_at: evidence.checked_at,
        transport: evidence.transport,
        endpoint_summary: evidence.endpoint_summary.unwrap_or_default(),
        network_egress_posture: evidence.network_egress_posture,
        tls_policy: evidence.tls_policy,
        response_byte_bound: evidence.response_byte_bound,
        transport_error_category: evidence.transport_error_category.unwrap_or_default(),
        runtime_kind: runtime_resolution
            .map(|runtime| runtime.runtime_kind.as_str().to_owned())
            .unwrap_or_default(),
        runtime_source: runtime_resolution
            .map(|runtime| runtime.source.as_str().to_owned())
            .unwrap_or_default(),
        runtime_resolution_state: runtime_resolution
            .map(|runtime| runtime.state.as_str().to_owned())
            .unwrap_or_default(),
        runtime_version: runtime_resolution
            .and_then(|runtime| runtime.resolved_version.clone())
            .unwrap_or_default(),
        runtime_path_label: runtime_resolution
            .and_then(|runtime| runtime.path_label.clone())
            .unwrap_or_default(),
        runtime_reason_code: runtime_resolution
            .map(|runtime| runtime.reason_code.as_str().to_owned())
            .unwrap_or_default(),
        grant_status: evidence.grant_status,
        active_mutation_grant_count: evidence.active_mutation_grant_count,
        mutation_scope: evidence.mutation_scope,
        descriptor_hint_conflicts: evidence.descriptor_hint_conflicts,
    }
}

pub(super) fn map_mcp_server_operator_snapshot(
    snapshot: zen_agent_domain::McpServerOperatorSnapshot,
) -> McpServerOperatorSnapshot {
    let runtime_resolution = snapshot.runtime_resolution.as_ref();
    McpServerOperatorSnapshot {
        server_id: snapshot.server_id,
        display_name: snapshot.display_name,
        enabled: snapshot.enabled,
        transport: snapshot.transport,
        endpoint_summary: snapshot.endpoint_summary.unwrap_or_default(),
        network_egress_posture: snapshot.network_egress_posture,
        tls_policy: snapshot.tls_policy,
        runtime_state: snapshot.runtime_state,
        reason_code: snapshot.reason_code,
        config_digest: snapshot.config_digest,
        catalog_digest: snapshot.catalog_digest,
        startup_policy: snapshot.startup_policy,
        read_only: snapshot.read_only,
        operator_attest_read_only: snapshot.operator_attest_read_only,
        read_only_source: snapshot.read_only_source.unwrap_or_default(),
        credential_refs: snapshot.credential_refs,
        trust_state: snapshot.trust_state.unwrap_or_default(),
        allowed_tool_name_prefixes: snapshot.allowed_tool_name_prefixes,
        allowed_resource_uri_prefixes: snapshot.allowed_resource_uri_prefixes,
        latest_check: snapshot.latest_check.map(map_mcp_server_check_evidence),
        next_action: snapshot.next_action.unwrap_or_default(),
        runtime_kind: runtime_resolution
            .map(|runtime| runtime.runtime_kind.as_str().to_owned())
            .unwrap_or_default(),
        runtime_source: runtime_resolution
            .map(|runtime| runtime.source.as_str().to_owned())
            .unwrap_or_default(),
        runtime_resolution_state: runtime_resolution
            .map(|runtime| runtime.state.as_str().to_owned())
            .unwrap_or_default(),
        runtime_version: runtime_resolution
            .and_then(|runtime| runtime.resolved_version.clone())
            .unwrap_or_default(),
        runtime_path_label: runtime_resolution
            .and_then(|runtime| runtime.path_label.clone())
            .unwrap_or_default(),
        runtime_reason_code: runtime_resolution
            .map(|runtime| runtime.reason_code.as_str().to_owned())
            .unwrap_or_default(),
        authorization_state: snapshot.authorization_state,
        authorization_reason_code: snapshot.authorization_reason_code,
        authorization_expiry: snapshot.authorization_expiry,
        authorization_redaction_marker: snapshot.authorization_redaction_marker,
        grant_status: snapshot.grant_status,
        active_mutation_grant_count: snapshot.active_mutation_grant_count,
        mutation_scope: snapshot.mutation_scope,
        descriptor_hint_conflicts: snapshot.descriptor_hint_conflicts,
        mutation_risk_class: snapshot.mutation_risk_class,
        network_scope: snapshot.network_scope,
    }
}

pub(super) fn map_mcp_authorization_start(
    started: zen_agent_app::McpAuthorizationStartOperatorResult,
) -> Result<McpServerAuthorizationStartSnapshot, tonic::Status> {
    Ok(McpServerAuthorizationStartSnapshot {
        server_id: started.server_id,
        job_id: started.job_id.as_str().to_owned(),
        verification_uri: started.verification_uri,
        user_code: started.user_code.unwrap_or_default(),
        expires_at: started
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| internal_error(anyhow::anyhow!(error)))?,
        poll_interval_secs: started.poll_interval_secs,
        state: mcp_device_authorization_job_state(started.state).to_owned(),
        reason_code: started.reason_code,
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "device_authorization".to_owned(),
        authorization_url: String::new(),
        redirect_uri: String::new(),
        callback_address: String::new(),
        binding_digest: String::new(),
    })
}

pub(super) fn map_mcp_pkce_authorization_start(
    started: zen_agent_app::McpPkceAuthorizationStartOperatorResult,
) -> Result<McpServerAuthorizationStartSnapshot, tonic::Status> {
    Ok(McpServerAuthorizationStartSnapshot {
        server_id: started.server_id,
        job_id: started.job_id.as_str().to_owned(),
        verification_uri: String::new(),
        user_code: String::new(),
        expires_at: started
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| internal_error(anyhow::anyhow!(error)))?,
        poll_interval_secs: 0,
        state: mcp_pkce_authorization_job_state(started.state).to_owned(),
        reason_code: started.reason_code,
        redaction_marker: started.redaction_marker,
        grant_type: started.grant_type.as_str().to_owned(),
        authorization_url: started.authorization_url,
        redirect_uri: started.redirect_uri,
        callback_address: started.callback_address,
        binding_digest: started.binding_digest,
    })
}

pub(super) fn map_mcp_authorization_status(
    status: zen_agent_app::McpAuthorizationStatusSnapshot,
) -> McpAuthorizationSnapshot {
    let state = status
        .authorization_state
        .map(|state| state.as_str().to_owned())
        .unwrap_or_default();
    let job_id = status
        .job
        .as_ref()
        .map(|job| job.job_id.as_str().to_owned())
        .or_else(|| {
            status
                .pkce_job
                .as_ref()
                .map(|job| job.job_id.as_str().to_owned())
        })
        .unwrap_or_default();
    let job_state = status
        .job
        .as_ref()
        .map(|job| mcp_device_authorization_job_state(job.state).to_owned())
        .or_else(|| {
            status
                .pkce_job
                .as_ref()
                .map(|job| mcp_pkce_authorization_job_state(job.state).to_owned())
        })
        .unwrap_or_default();
    let grant_type = status.grant_type.unwrap_or_default();
    let next_action = mcp_authorization_next_action(&status.server_id, &state, &grant_type);
    McpAuthorizationSnapshot {
        server_id: status.server_id,
        state,
        reason_code: status.reason_code,
        job_id,
        job_state,
        next_action,
        redaction_marker: status.redaction_marker,
        grant_type,
        binding_digest: status.binding_digest.unwrap_or_default(),
    }
}

pub(super) fn map_mcp_authorization_revoke(
    revoked: zen_agent_app::McpAuthorizationRevokeOperatorResult,
) -> McpAuthorizationSnapshot {
    let state = revoked.state.as_str().to_owned();
    let next_action = mcp_authorization_next_action(&revoked.server_id, &state, "");
    McpAuthorizationSnapshot {
        server_id: revoked.server_id,
        state,
        reason_code: revoked.reason_code,
        job_id: String::new(),
        job_state: String::new(),
        next_action,
        redaction_marker: revoked.redaction_marker,
        grant_type: String::new(),
        binding_digest: String::new(),
    }
}

pub(super) fn mcp_authorization_next_action(
    server_id: &str,
    state: &str,
    grant_type: &str,
) -> String {
    match state {
        "authorized" => format!("mcp check {server_id}"),
        "device_pending" => format!("mcp authorization-status {server_id}"),
        "authorization_required" | "expired" | "denied" | "revoked" | "stale" | "failed" => {
            if grant_type == "authorization_code_pkce" {
                format!("mcp authorize --pkce {server_id}")
            } else {
                format!("mcp authorize {server_id}")
            }
        }
        _ => String::new(),
    }
}

pub(super) fn mcp_device_authorization_job_state(
    state: zen_agent_domain::McpOAuthDeviceAuthorizationJobState,
) -> &'static str {
    match state {
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::Pending => "pending",
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::SlowDown => "slow_down",
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::Authorized => "authorized",
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::Denied => "denied",
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::Expired => "expired",
    }
}

pub(super) fn mcp_pkce_authorization_job_state(
    state: zen_agent_domain::McpOAuthPkceAuthorizationJobState,
) -> &'static str {
    match state {
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Pending => "pending",
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Authorized => "authorized",
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Denied => "denied",
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Expired => "expired",
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Failed => "failed",
    }
}

pub(super) fn map_executable_source_lifecycle_evidence(
    evidence: zen_agent_domain::ExecutableSourceLifecycleEvidence,
) -> ExecutableSourceLifecycleEvidence {
    ExecutableSourceLifecycleEvidence {
        evidence_id: evidence.evidence_id,
        workspace_id: evidence.workspace_id,
        source_kind: evidence.source_kind,
        source_id: evidence.source_id,
        tool_names: evidence.tool_names,
        action: evidence.action,
        previous_state: evidence.previous_state,
        next_state: evidence.next_state,
        reason_code: evidence.reason_code,
        reason: evidence.reason,
        operator_intent_id: evidence.operator_intent_id.unwrap_or_default(),
        trust_state: evidence.trust_state.unwrap_or_default(),
        credential_refs: evidence.credential_refs,
        manifest_digest: evidence.manifest_digest,
        tool_metadata_digest: evidence.tool_metadata_digest,
        rollback_posture: evidence.rollback_posture,
        next_action: evidence.next_action.unwrap_or_default(),
        recorded_at: evidence.recorded_at,
    }
}

pub(super) fn map_executable_source_lifecycle_snapshot(
    snapshot: zen_agent_domain::ExecutableSourceLifecycleSnapshot,
) -> ExecutableSourceLifecycleSnapshot {
    ExecutableSourceLifecycleSnapshot {
        source_kind: snapshot.source_kind,
        source_id: snapshot.source_id,
        state: snapshot.state,
        recoverable: snapshot.recoverable,
        rollback_posture: snapshot.rollback_posture,
        latest_transition: snapshot
            .latest_transition
            .map(map_executable_source_lifecycle_evidence),
        next_action: snapshot.next_action.unwrap_or_default(),
    }
}

pub(super) fn map_local_ecosystem_snapshot(
    snapshot: zen_agent_domain::LocalEcosystemSnapshot,
) -> LocalEcosystemSnapshot {
    LocalEcosystemSnapshot {
        ecosystem_ready: snapshot.ecosystem_ready,
        source_count: snapshot.source_count,
        visible_tool_count: snapshot.visible_tool_count,
        hidden_tool_count: snapshot.hidden_tool_count,
        mcp_server_count: snapshot.mcp_server_count,
        skill_package_count: snapshot.skill_package_count,
        plugin_source_count: snapshot.plugin_source_count,
        invalid_count: snapshot.invalid_count,
        trust_blocked_count: snapshot.trust_blocked_count,
        credential_missing_count: snapshot.credential_missing_count,
        degraded_count: snapshot.degraded_count,
        conflicted_count: snapshot.conflicted_count,
        side_effects: snapshot.side_effects,
        next_actions: snapshot.next_actions,
        sources: snapshot
            .sources
            .into_iter()
            .map(|source| EcosystemSourceSnapshot {
                source_id: source.source_id,
                display_name: source.display_name,
                source_kind: source.source_kind,
                state: source.state,
                reason_code: source.reason_code,
                original_reason_code: source.original_reason_code.unwrap_or_default(),
                trust_state: source.trust_state.unwrap_or_default(),
                credential_refs: source.credential_refs,
                lifecycle_state: source.lifecycle_state.unwrap_or_default(),
                rollback_posture: source.rollback_posture,
                latest_evidence: source.latest_evidence.unwrap_or_default(),
                next_actions: source.next_actions,
                recoverable: source.recoverable,
            })
            .collect(),
        tools: snapshot
            .tools
            .into_iter()
            .map(|tool| EcosystemToolSnapshot {
                tool_name: tool.tool_name,
                source_id: tool.source_id,
                visibility: tool.visibility,
                reason_code: tool.reason_code,
                original_reason_code: tool.original_reason_code.unwrap_or_default(),
                requires_approval: tool.requires_approval,
                required_sandbox_capabilities: tool.required_sandbox_capabilities,
                next_actions: tool.next_actions,
            })
            .collect(),
    }
}

pub(super) fn credential_pool_from_config(
    config: &ResolvedServiceConfig,
    mcp_configs: &[McpServerConfig],
) -> Result<LocalCredentialPool> {
    let mut definitions = Vec::new();
    if let ResolvedChatModelConfig::OpenAiCompatible { api_key_env, .. } = &config.chat_model {
        definitions.push(CredentialDefinition::env(
            CredentialReference::new("provider.openai-compatible.default")?,
            CredentialScope::Provider,
            CredentialKind::ApiKey,
            api_key_env.clone(),
        ));
    }
    let mut mcp_env_keys = BTreeMap::new();
    for mcp in mcp_configs {
        for definition in &mcp.credential_definitions {
            match mcp_env_keys.insert(
                definition.credential_ref.clone(),
                definition.env_key.clone(),
            ) {
                Some(existing) if existing != definition.env_key => {
                    anyhow::bail!(
                        "MCP credential reference {} has conflicting env_key definitions",
                        definition.credential_ref
                    );
                }
                _ => {}
            }
        }
    }
    for (credential_ref, env_key) in mcp_env_keys {
        definitions.push(CredentialDefinition::env(
            CredentialReference::new(credential_ref)?,
            CredentialScope::Mcp,
            CredentialKind::ApiKey,
            env_key,
        ));
    }
    if let Some(web) = config.web_retrieval.as_ref().filter(|web| web.enabled) {
        let reference = CredentialReference::new(web.credential_ref.clone())?;
        if definitions
            .iter()
            .any(|definition| definition.credential_ref == reference)
            || mcp_configs.iter().any(|mcp| {
                mcp.oauth_registration.is_some()
                    && reference.as_str() == format!("mcp.oauth.{}", mcp.server_id)
            })
        {
            anyhow::bail!("web.credential_reference_conflict");
        }
        definitions.push(CredentialDefinition::env(
            reference,
            CredentialScope::Provider,
            CredentialKind::ApiKey,
            "TAVILY_API_KEY",
        ));
    }
    let knowledge_definitions =
        zen_agent_adapters::load_knowledge_credential_definitions(&config.profile_dir)?;
    let knowledge_refs = knowledge_definitions
        .iter()
        .map(|d| d.credential_ref.clone())
        .collect::<Vec<_>>();
    for definition in knowledge_definitions {
        if definitions
            .iter()
            .any(|d| d.credential_ref == definition.credential_ref)
            || mcp_configs.iter().any(|mcp| {
                mcp.oauth_registration.is_some()
                    && definition.credential_ref.as_str() == format!("mcp.oauth.{}", mcp.server_id)
            })
        {
            anyhow::bail!("knowledge.credential_reference_conflict");
        }
        definitions.push(definition);
    }
    // Cross-source collisions must not select whichever definition happened to be first.
    let mut unique_refs = std::collections::BTreeSet::new();
    for definition in &definitions {
        if !unique_refs.insert(definition.credential_ref.as_str()) {
            anyhow::bail!("credential.reference_conflict");
        }
    }
    let mut pool = LocalCredentialPool::new(definitions);
    for reference in knowledge_refs {
        pool = pool.with_knowledge_env_bearer_token(reference)?;
    }
    if let Some(web) = config.web_retrieval.as_ref().filter(|web| web.enabled) {
        pool =
            pool.with_provider_env_api_key(CredentialReference::new(web.credential_ref.clone())?)?;
    }
    Ok(pool)
}

pub(super) fn map_mcp_runtime_diagnostics_snapshot(
    snapshot: zen_agent_app::McpRuntimeDiagnosticsSnapshot,
) -> McpRuntimeDiagnosticsSnapshot {
    McpRuntimeDiagnosticsSnapshot {
        configured_server_count: snapshot.configured_server_count,
        active_connection_count: snapshot.active_connection_count,
        degraded_connection_count: snapshot.degraded_connection_count,
        conflict_count: snapshot.conflict_count,
        servers: snapshot
            .servers
            .into_iter()
            .map(|server| McpServerDiagnosticsSnapshot {
                server_id: server.server_id,
                transport: server.transport.unwrap_or_default(),
                endpoint_summary: server.endpoint_summary.unwrap_or_default(),
                network_egress_posture: server.network_egress_posture.unwrap_or_default(),
                tls_policy: server.tls_policy.unwrap_or_default(),
                connection_state: server.connection_state,
                tool_count: server.tool_count,
                resource_count: server.resource_count,
                catalog_state: server.catalog_state,
                trust_state: server.trust_state.unwrap_or_default(),
                read_only: server.read_only,
                conflict_owners: server.conflict_owners,
                reason_code: server.reason_code.unwrap_or_default(),
                degraded_reason: server.degraded_reason.unwrap_or_default(),
                latest_check_reason_code: server.latest_check_reason_code.unwrap_or_default(),
                latest_check_message: server.latest_check_message.unwrap_or_default(),
                latest_check_checked_at: server.latest_check_checked_at.unwrap_or_default(),
                latest_check_transport: server.latest_check_transport.unwrap_or_default(),
                latest_check_network_egress_posture: server
                    .latest_check_network_egress_posture
                    .unwrap_or_default(),
                latest_check_tls_policy: server.latest_check_tls_policy.unwrap_or_default(),
                latest_runtime_kind: server.latest_runtime_kind.unwrap_or_default(),
                latest_runtime_source: server.latest_runtime_source.unwrap_or_default(),
                latest_runtime_state: server.latest_runtime_state.unwrap_or_default(),
                latest_runtime_version: server.latest_runtime_version.unwrap_or_default(),
                latest_runtime_path_label: server.latest_runtime_path_label.unwrap_or_default(),
                latest_runtime_reason_code: server.latest_runtime_reason_code.unwrap_or_default(),
            })
            .collect(),
        latest_resource_read: snapshot.latest_resource_read.map(|read| {
            McpResourceReadOutcomeSnapshot {
                server_id: read.server_id,
                transport: read.transport.unwrap_or_default(),
                normalized_resource_uri: read.normalized_resource_uri,
                outcome: read.outcome,
                returned_bytes: read.returned_bytes,
                truncated: read.truncated,
                reason_code: read.reason_code,
                original_bytes: read.original_bytes,
                truncation_reason_code: read.truncation_reason_code.unwrap_or_default(),
            }
        }),
        latest_tool_invoke: snapshot.latest_tool_invoke.map(|invoke| {
            McpToolInvokeOutcomeSnapshot {
                server_id: invoke.server_id,
                transport: invoke.transport.unwrap_or_default(),
                normalized_tool_name: invoke.normalized_tool_name,
                raw_tool_name: invoke.raw_tool_name,
                outcome: invoke.outcome,
                returned_bytes: invoke.returned_bytes,
                truncated: invoke.truncated,
                reason_code: invoke.reason_code,
                original_bytes: invoke.original_bytes,
                truncation_reason_code: invoke.truncation_reason_code.unwrap_or_default(),
            }
        }),
    }
}

pub(super) fn map_runtime_event_snapshot(
    event: zen_agent_app::RuntimeEventDeltaSnapshot,
) -> RuntimeEventSnapshot {
    let payload_json = redact_approval_event_payload(&event.event_kind, &event.payload_json);
    RuntimeEventSnapshot {
        sequence_no: event.sequence_no as u64,
        event_type: event.event_kind,
        payload_json,
        recorded_at: event.recorded_at,
    }
}

pub(super) fn redact_approval_event_payload(event_kind: &str, payload_json: &str) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(payload_json) else {
        return if matches!(event_kind, "ApprovalRequired" | "ApprovalResolved") {
            "{}".to_owned()
        } else {
            payload_json.to_owned()
        };
    };
    let string = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match event_kind {
        "ApprovalRequired" => serde_json::json!({
            "approval_request_id": string("approval_request_id"),
            "task_id": string("task_id"),
            "session_id": string("session_id"),
            "turn_id": string("turn_id"),
            "tool_call_id": string("tool_call_id"),
            "approval_state": string("approval_state"),
            "expires_at": value.get("expires_at").cloned().unwrap_or(serde_json::Value::Null),
            "requested_action": if string("requested_action").is_empty() { "" } else { "legacy approval" },
            "reason": "legacy approval details unavailable",
            "command": null,
            "path": null,
            "workspace_root": null,
            "sandbox_profile_name": "",
            "estimated_tool_units": 0,
            "risk_reason": "legacy approval details unavailable",
            "pattern_key": "",
            "operator_explanation": "Legacy approval; raw details are storage-only.",
        })
        .to_string(),
        "ApprovalResolved" => serde_json::json!({
            "approval_request_id": string("approval_request_id"),
            "task_id": string("task_id"),
            "session_id": string("session_id"),
            "turn_id": string("turn_id"),
            "tool_call_id": string("tool_call_id"),
            "approval_state": string("approval_state"),
            "expires_at": value.get("expires_at").cloned().unwrap_or(serde_json::Value::Null),
            "decision": string("decision"),
            "note": "",
        })
        .to_string(),
        _ => payload_json.to_owned(),
    }
}

pub(super) fn project_model_reliability_snapshots(
    policy: &ModelReliabilityPolicy,
    events: &[zen_agent_app::RuntimeEventDeltaSnapshot],
) -> (ModelReliabilitySnapshot, Option<AssistantTerminalSnapshot>) {
    let mut reliability = ModelReliabilitySnapshot {
        transient_recovery_enabled: policy.transient_recovery_enabled,
        max_attempts_per_provider: policy.max_attempts_per_provider,
        max_total_attempts: policy.max_total_attempts,
        base_delay_ms: policy.base_delay_ms,
        max_delay_ms: policy.max_delay_ms,
        client_rebuild_after_failures: policy.client_rebuild_after_failures,
        fallback_enabled: policy.fallback_enabled,
        active_attempt_id: String::new(),
        provider_generation: 0,
        recovery_path: String::new(),
    };
    let mut terminal = None;

    for event in events {
        match event.event_kind.as_str() {
            "ModelCallStarted" => {
                if let Ok(payload) =
                    serde_json::from_str::<ModelCallStartedPayload>(&event.payload_json)
                {
                    reliability.active_attempt_id = payload.attempt_id;
                    reliability.provider_generation = payload.provider_generation;
                    reliability.recovery_path.clear();
                    terminal = None;
                }
            }
            "ModelRetryScheduled" => {
                if serde_json::from_str::<ModelRetryScheduledPayload>(&event.payload_json).is_ok() {
                    reliability.recovery_path = "retry_scheduled".to_owned();
                }
            }
            "ProviderClientRebuilt" => {
                if let Ok(payload) =
                    serde_json::from_str::<ProviderClientRebuiltPayload>(&event.payload_json)
                {
                    reliability.provider_generation = payload.new_generation;
                    reliability.recovery_path = "client_rebuilt".to_owned();
                }
            }
            "ModelFallbackSelected" => {
                if serde_json::from_str::<ModelFallbackSelectedPayload>(&event.payload_json).is_ok()
                {
                    reliability.recovery_path = "fallback_selected".to_owned();
                }
            }
            "AssistantTurnCompleted" => {
                if serde_json::from_str::<AssistantTurnCompletedPayload>(&event.payload_json)
                    .is_ok()
                {
                    reliability.active_attempt_id.clear();
                    reliability.recovery_path = "completed".to_owned();
                    terminal = Some(AssistantTerminalSnapshot {
                        category: "completed".to_owned(),
                        display_message: String::new(),
                        partial_output_preserved: false,
                    });
                }
            }
            "AssistantTurnInterrupted" => {
                if let Ok(payload) =
                    serde_json::from_str::<AssistantTurnInterruptedPayload>(&event.payload_json)
                {
                    reliability.active_attempt_id.clear();
                    reliability.recovery_path = payload.recovery_path;
                    terminal = Some(AssistantTerminalSnapshot {
                        category: payload.category,
                        display_message: payload.display_message,
                        partial_output_preserved: payload.partial_output_preserved,
                    });
                }
            }
            "AssistantTurnFailed" => {
                if let Ok(payload) =
                    serde_json::from_str::<AssistantTurnFailedPayload>(&event.payload_json)
                {
                    reliability.active_attempt_id.clear();
                    reliability.recovery_path = payload.recovery_path;
                    terminal = Some(AssistantTerminalSnapshot {
                        category: payload.category,
                        display_message: payload.display_message,
                        partial_output_preserved: false,
                    });
                }
            }
            "TurnCancelled" => {
                if let Ok(payload) =
                    serde_json::from_str::<TurnCancelledPayload>(&event.payload_json)
                {
                    reliability.active_attempt_id.clear();
                    reliability.recovery_path = "cancelled".to_owned();
                    terminal = Some(AssistantTerminalSnapshot {
                        category: "cancelled".to_owned(),
                        display_message: payload.reason,
                        partial_output_preserved: false,
                    });
                }
            }
            _ => {}
        }
    }

    (reliability, terminal)
}

#[cfg(test)]
mod model_reliability_projection_tests {
    use super::*;

    macro_rules! event {
        ($sequence_no:expr, $event_kind:expr, $payload:expr $(,)?) => {
            zen_agent_app::RuntimeEventDeltaSnapshot {
                sequence_no: $sequence_no,
                event_kind: $event_kind.to_owned(),
                payload_json: serde_json::to_string(&$payload).expect("serialize event payload"),
                recorded_at: String::new(),
            }
        };
    }

    #[test]
    fn switchable_primary_route_uses_reliability_timeouts_not_status_hardcode() {
        let status = ResolvedProviderStatus {
            provider: "openai-compatible".to_owned(),
            api_format: "openai_compatible".to_owned(),
            configured_tool_name_policy: ToolNamePolicy::Auto,
            effective_tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
            provider_family: Some("openai".to_owned()),
            api_version: None,
            active_model: "deepseek-ai/DeepSeek-V4-Flash".to_owned(),
            base_url: Some("https://api.siliconflow.cn/v1".to_owned()),
            api_key_env: Some("SILICONFLOW_API_KEY".to_owned()),
            // Profile projection historically hardcoded 30s; reliability is the SSOT.
            timeout_secs: 30,
            stream_idle_timeout_secs: 30,
            streaming: true,
            tool_calls: true,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
            unsupported_feature_reason: None,
            models: Vec::new(),
        };
        let reliability = ResolvedModelReliabilityConfig {
            policy: ModelReliabilityPolicy::default(),
            request_timeout_secs: 120,
            stream_idle_timeout_secs: 90,
            fallback_routes: Vec::new(),
        };
        let model = SwitchableChatModel::new(
            ConfiguredChatModel::Stub(StubChatModel),
            status,
            reliability,
        );
        let route = ChatModelPort::primary_route(&model);
        assert_eq!(
            route.request_timeout,
            StdDuration::from_secs(120),
            "request_timeout must follow service reliability, not profile default 30s"
        );
        assert_eq!(
            route.stream_idle_timeout,
            StdDuration::from_secs(90),
            "stream_idle_timeout must follow service reliability, not profile default 30s"
        );
    }

    #[test]
    fn model_reliability_projection_respects_retry_rebuild_retry_failed_order() {
        let events = vec![
            event!(
                1,
                "ModelCallStarted",
                ModelCallStartedPayload {
                    task_id: "task-1".to_owned(),
                    provider: "provider-a".to_owned(),
                    model: "model-a".to_owned(),
                    streaming_state: String::new(),
                    model_call_id: "call-1".to_owned(),
                    attempt_id: "attempt-1".to_owned(),
                    attempt_no: 1,
                    provider_generation: 0,
                    is_fallback: false,
                    streaming_unsupported_reason: None,
                    tool_calls_state: String::new(),
                    tool_calls_unsupported_reason: None,
                    max_context_units: None,
                    global_planner_shadow_state: String::new(),
                    global_planner_shadow_reason: None,
                    global_planner_candidate_count: 0,
                    global_planner_decision_count: 0,
                    global_planner_estimated_input_units: None,
                    global_planner_rendered_input_units: None,
                    global_planner_estimate_drift_units: None,
                    global_planner_requires_reduction: false,
                    context_request_source: String::new(),
                    context_policy_source: String::new(),
                    context_policy_normalization_reason: None,
                    global_planner_selected_candidate_count: 0,
                    global_planner_dropped_candidate_count: 0,
                    global_planner_planning_latency_micros: None,
                    calibration_configured_mode: None,
                    calibration_production_path: None,
                    calibration_reason: None,
                    calibration_canary_bucket: None,
                    calibration_raw_estimated_input_units: None,
                    calibration_effective_estimated_input_units: None,
                    context_control_evidence_v2: None,
                    context_evidence_projection_degraded_reason: None,
                },
            ),
            event!(
                2,
                "ModelRetryScheduled",
                ModelRetryScheduledPayload {
                    task_id: "task-1".to_owned(),
                    turn_id: "turn-1".to_owned(),
                    model_call_id: "call-1".to_owned(),
                    next_attempt_no: 2,
                    delay_ms: 500,
                    category: "timeout".to_owned(),
                    remaining_total_attempts: 3,
                },
            ),
            event!(
                3,
                "ProviderClientRebuilt",
                ProviderClientRebuiltPayload {
                    task_id: "task-1".to_owned(),
                    model_call_id: "call-1".to_owned(),
                    old_generation: 0,
                    new_generation: 1,
                    reason: "timeout".to_owned(),
                },
            ),
            event!(
                4,
                "ModelRetryScheduled",
                ModelRetryScheduledPayload {
                    task_id: "task-1".to_owned(),
                    turn_id: "turn-1".to_owned(),
                    model_call_id: "call-1".to_owned(),
                    next_attempt_no: 3,
                    delay_ms: 1_000,
                    category: "unavailable".to_owned(),
                    remaining_total_attempts: 2,
                },
            ),
            event!(
                5,
                "AssistantTurnFailed",
                AssistantTurnFailedPayload {
                    task_id: "task-1".to_owned(),
                    turn_id: "turn-1".to_owned(),
                    category: "unavailable".to_owned(),
                    exhausted: true,
                    recovery_path: "retry_exhausted".to_owned(),
                    provider: "provider-a".to_owned(),
                    model: "model-a".to_owned(),
                    display_message: "The model is temporarily unavailable.".to_owned(),
                },
            ),
        ];

        let (reliability, terminal) =
            project_model_reliability_snapshots(&ModelReliabilityPolicy::default(), &events);

        assert_eq!(reliability.provider_generation, 1);
        assert!(reliability.active_attempt_id.is_empty());
        assert_eq!(reliability.recovery_path, "retry_exhausted");
        let terminal = terminal.expect("failed terminal snapshot");
        assert_eq!(terminal.category, "unavailable");
        assert_eq!(
            terminal.display_message,
            "The model is temporarily unavailable."
        );
        assert!(!terminal.partial_output_preserved);
    }
}

pub(super) fn map_task_event_snapshot(
    event: zen_agent_app::TaskEventDeltaSnapshot,
) -> TaskEventSnapshot {
    TaskEventSnapshot {
        sequence_no: event.sequence_no as u64,
        event_type: event.event_kind,
        payload_json: event.payload_json,
        recorded_at: event.recorded_at,
    }
}

pub(super) fn map_task_control_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    match message.as_str() {
        "subagent.not_found_or_forbidden" => tonic::Status::not_found(message),
        "task not found" => tonic::Status::not_found("task not found"),
        "task already terminal" => tonic::Status::failed_precondition("task already terminal"),
        "task cannot be canceled while executing" => {
            tonic::Status::failed_precondition("task cannot be canceled while executing")
        }
        _ if message.contains("task not found")
            || message.contains("task graph edge not found")
            || message.contains("delegated task plan not found") =>
        {
            tonic::Status::not_found(message)
        }
        _ if message.contains("cannot widen")
            || message.contains("already reviewed")
            || message.contains("operator reason is required") =>
        {
            tonic::Status::failed_precondition(message)
        }
        _ => internal_error(anyhow::anyhow!(message)),
    }
}

#[cfg(test)]
mod taiyi_bridge_wiring_tests {
    use super::*;
    use std::sync::{LazyLock, Mutex};

    static ENV_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    #[test]
    fn taiyi_flag_builds_taiyi_model_and_legacy_flag_keeps_existing_adapter() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        std::env::set_var("ZEN_AGENT_TEST_OPENAI_API_KEY", "sk-test-service");

        let status = ResolvedProviderStatus {
            provider: "openai-compatible".to_owned(),
            api_format: "openai_compatible".to_owned(),
            configured_tool_name_policy: ToolNamePolicy::Auto,
            effective_tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
            provider_family: Some("openai".to_owned()),
            api_version: None,
            active_model: "gpt-test".to_owned(),
            base_url: Some("https://api.example.test/v1".to_owned()),
            api_key_env: Some("ZEN_AGENT_TEST_OPENAI_API_KEY".to_owned()),
            stream_idle_timeout_secs: 30,
            timeout_secs: 30,
            streaming: false,
            tool_calls: true,
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("provider_runtime.streaming_not_enabled".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(128_000),
            unsupported_feature_reason: None,
            models: vec![ResolvedModelEntry {
                model: "gpt-test".to_owned(),
                display_name: "GPT Test".to_owned(),
                max_context_units: Some(128_000),
                supports_tools: true,
                timeout_secs: None,
                stream_idle_timeout_secs: None,
                supports_streaming: false,
                tool_calls_state: "supported".to_owned(),
                tool_calls_unsupported_reason: None,
                streaming_state: "unsupported".to_owned(),
                streaming_unsupported_reason: Some(
                    "provider_runtime.streaming_not_enabled".to_owned(),
                ),
            }],
        };

        std::env::set_var("ZEN_AGENT_LLM_PROVIDER_IMPL", "taiyi");
        assert_eq!(
            build_chat_model_from_provider_status(&status)
                .expect("taiyi model")
                .implementation_label(),
            "taiyi"
        );

        std::env::set_var("ZEN_AGENT_LLM_PROVIDER_IMPL", "legacy");
        assert_eq!(
            build_chat_model_from_provider_status(&status)
                .expect("legacy model")
                .implementation_label(),
            "openai_compatible"
        );

        std::env::remove_var("ZEN_AGENT_LLM_PROVIDER_IMPL");
        assert_eq!(
            build_chat_model_from_provider_status(&status)
                .expect("unset defaults taiyi for Task 11")
                .implementation_label(),
            "taiyi"
        );

        std::env::remove_var("ZEN_AGENT_TEST_OPENAI_API_KEY");
    }

    #[test]
    fn taiyi_model_receives_status_timeout_secs_as_request_timeout_ms() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        std::env::set_var("ZEN_AGENT_TEST_OPENAI_TIMEOUT_KEY", "sk-test-timeout");
        std::env::set_var("ZEN_AGENT_LLM_PROVIDER_IMPL", "taiyi");

        let status = ResolvedProviderStatus {
            provider: "openai-compatible".to_owned(),
            api_format: "openai_compatible".to_owned(),
            configured_tool_name_policy: ToolNamePolicy::Auto,
            effective_tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
            provider_family: Some("openai".to_owned()),
            api_version: None,
            active_model: "gpt-test".to_owned(),
            base_url: Some("https://api.example.test/v1".to_owned()),
            api_key_env: Some("ZEN_AGENT_TEST_OPENAI_TIMEOUT_KEY".to_owned()),
            stream_idle_timeout_secs: 90,
            timeout_secs: 120,
            streaming: true,
            tool_calls: true,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
            unsupported_feature_reason: None,
            models: Vec::new(),
        };

        let model = build_chat_model_from_provider_status(&status).expect("taiyi model");
        match model {
            ConfiguredChatModel::Taiyi(taiyi) => {
                assert_eq!(
                    taiyi.request_timeout_ms(),
                    120_000,
                    "taiyi driver must honor status.timeout_secs, not the 30s factory default"
                );
            }
            other => panic!("expected taiyi model, got {}", other.implementation_label()),
        }

        std::env::remove_var("ZEN_AGENT_TEST_OPENAI_TIMEOUT_KEY");
        std::env::remove_var("ZEN_AGENT_LLM_PROVIDER_IMPL");
    }
}

pub(super) fn team_resource_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "team.resource.not_found" => tonic::Status::not_found("resource not found"),
        "team.admin.required" | "team.resource.denied" => {
            tonic::Status::permission_denied("resource not permitted")
        }
        _ => tonic::Status::internal("resource unavailable"),
    }
}

#[cfg(test)]
mod ecosystem_tests {
    use super::map_local_ecosystem_snapshot;

    #[test]
    fn ecosystem_mapping_preserves_unknown_metadata_and_optional_absence() {
        let snapshot = zen_agent_domain::LocalEcosystemSnapshot {
            sources: vec![zen_agent_domain::EcosystemSourceSnapshot {
                source_id: "future-source".into(),
                display_name: "Future source".into(),
                source_kind: "future.transport".into(),
                state: "future_state".into(),
                reason_code: "future_reason".into(),
                original_reason_code: None,
                trust_state: Some("future_trust".into()),
                credential_refs: vec!["credential.reference.only".into()],
                lifecycle_state: None,
                recoverable: true,
                rollback_posture: "evidence_only".into(),
                latest_evidence: None,
                next_actions: vec!["inspect".into()],
            }],
            tools: vec![zen_agent_domain::EcosystemToolSnapshot {
                tool_name: "future.tool".into(),
                source_id: "future-source".into(),
                visibility: "future_visibility".into(),
                reason_code: "future_tool_reason".into(),
                original_reason_code: Some("upstream.future".into()),
                requires_approval: true,
                required_sandbox_capabilities: vec![
                    "workspace.fs.read".into(),
                    "network.none".into(),
                ],
                next_actions: vec!["inspect".into()],
            }],
            ..zen_agent_domain::LocalEcosystemSnapshot::default()
        };
        let proto = map_local_ecosystem_snapshot(snapshot);
        let source = &proto.sources[0];
        assert_eq!(source.source_kind, "future.transport");
        assert_eq!(source.state, "future_state");
        assert_eq!(source.reason_code, "future_reason");
        assert_eq!(source.original_reason_code, "");
        assert_eq!(source.trust_state, "future_trust");
        assert_eq!(source.lifecycle_state, "");
        assert_eq!(source.latest_evidence, "");
        assert_eq!(source.credential_refs, ["credential.reference.only"]);
        let tool = &proto.tools[0];
        assert_eq!(tool.visibility, "future_visibility");
        assert_eq!(tool.original_reason_code, "upstream.future");
        assert!(tool.requires_approval);
        assert_eq!(
            tool.required_sandbox_capabilities,
            ["workspace.fs.read", "network.none"]
        );
    }

    #[test]
    fn grpc_maps_local_ecosystem_snapshot_without_client_side_truth() {
        let app_snapshot = zen_agent_domain::LocalEcosystemSnapshot {
            side_effects: "none".to_owned(),
            source_count: 1,
            ..zen_agent_domain::LocalEcosystemSnapshot::default()
        };

        let proto = map_local_ecosystem_snapshot(app_snapshot);

        assert_eq!(proto.side_effects, "none");
        assert_eq!(proto.source_count, 1);
    }
}

#[cfg(test)]
mod mcp_grant_mapping_tests {
    use super::{map_mcp_server_check_evidence, map_mcp_server_operator_snapshot};

    #[test]
    fn mcp_operator_mappers_preserve_grant_status_fields() {
        let evidence = zen_agent_domain::McpServerCheckEvidence {
            evidence_id: "evidence-1".to_owned(),
            workspace_id: "default".to_owned(),
            server_id: "doc_writer".to_owned(),
            config_digest: "sha256:config".to_owned(),
            runtime_state: "blocked".to_owned(),
            reason_code: "mcp.stdio_session_context_required".to_owned(),
            message: "ready".to_owned(),
            credential_refs: vec!["DOCS_TOKEN".to_owned()],
            trust_state: Some("trusted".to_owned()),
            startup_result: "session_context_required".to_owned(),
            timeout_ms: 5_000,
            tool_count: 0,
            resource_count: 0,
            degraded_resource_count: 0,
            degraded_tool_count: 0,
            transport: "stdio".to_owned(),
            endpoint_summary: None,
            network_egress_posture: "not_required".to_owned(),
            tls_policy: "not_applicable".to_owned(),
            response_byte_bound: 65_536,
            transport_error_category: None,
            redaction_marker: "credential_refs_only".to_owned(),
            checked_at: "2026-12-23T00:00:00Z".to_owned(),
            runtime_resolution: None,
            grant_status: Some("ready".to_owned()),
            active_mutation_grant_count: 1,
            mutation_scope: Some("docs/out".to_owned()),
            descriptor_hint_conflicts: vec!["write_doc".to_owned()],
        };
        let proto_evidence = map_mcp_server_check_evidence(evidence.clone());
        assert_eq!(proto_evidence.grant_status.as_deref(), Some("ready"));
        assert_eq!(proto_evidence.active_mutation_grant_count, 1);
        assert_eq!(proto_evidence.mutation_scope.as_deref(), Some("docs/out"));
        assert_eq!(
            proto_evidence.descriptor_hint_conflicts,
            vec!["write_doc".to_owned()]
        );

        let snapshot = zen_agent_domain::McpServerOperatorSnapshot {
            server_id: "doc_writer".to_owned(),
            display_name: "Workspace Doc Writer".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            runtime_state: "blocked".to_owned(),
            reason_code: "mcp.stdio_session_context_required".to_owned(),
            config_digest: "sha256:config".to_owned(),
            latest_check: Some(evidence),
            grant_status: Some("ready".to_owned()),
            active_mutation_grant_count: 1,
            mutation_scope: Some("docs/out".to_owned()),
            descriptor_hint_conflicts: vec!["write_doc".to_owned()],
            ..Default::default()
        };
        let proto_snapshot = map_mcp_server_operator_snapshot(snapshot);
        assert_eq!(proto_snapshot.grant_status.as_deref(), Some("ready"));
        assert_eq!(proto_snapshot.active_mutation_grant_count, 1);
        assert_eq!(proto_snapshot.mutation_scope.as_deref(), Some("docs/out"));
        assert_eq!(
            proto_snapshot.descriptor_hint_conflicts,
            vec!["write_doc".to_owned()]
        );
        let latest = proto_snapshot.latest_check.expect("latest check");
        assert_eq!(latest.grant_status.as_deref(), Some("ready"));
        assert_eq!(latest.active_mutation_grant_count, 1);
    }
}
