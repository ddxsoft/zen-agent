use super::*;

impl ExtensionService {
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
}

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
        allow_insecure_http: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: vec![],
        allowed_tool_names,
        allowed_mutation_tools: vec![],
        mutation_risk_class: None,
        mutation_scope: None,
        mutation_grant_ttl_secs: 86_400,
        mutation_max_input_bytes: 65_536,
        mutation_max_output_bytes: 131_072,
        allowed_resource_uri_prefixes: vec![],
        read_only: true,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: None,
    })
}
