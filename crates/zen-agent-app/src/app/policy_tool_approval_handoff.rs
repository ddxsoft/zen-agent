//! Server-side handoff for non-process policy tool approvals.
//!
//! The scoped approval request is the single consumption ledger. This module
//! only builds the request from trusted server facts, persists the sealed
//! replay input, and performs the atomic Once consume. Raw tool input never
//! crosses into protocols, projections, or logs.

use std::{collections::BTreeSet, fmt, sync::Arc};

use anyhow::{anyhow, bail, Context, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{current_host_native_backend, inspect_native_resource_identity};
use zen_agent_domain::{
    canonical_bytes, domain_digest, ApprovalMode, ApprovalPresentationV1, ApprovalRequestLifecycle,
    ApprovalScope, ApprovalTtlPolicy, BackendKind, CanonicalInteger, CanonicalJsonValue,
    ConsumePolicyToolCommand, EnvironmentPolicy, ExecutionIdentity, ExecutionOrigin, GrantScope,
    GrantScopeInput, NetworkMode, PolicyToolReplayInput, ResourceBinding, ResourceLimits,
    RiskClass, ScopedApprovalRequestId, ScopedApprovalRequestRecord, SecurityDigest,
    POLICY_TOOL_ONCE_REASON_CODE, POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION,
    POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ConsumePolicyToolOutcome, CreateScopedApprovalOutcome,
};

use crate::{
    app::core_types::PolicyToolApprovalRequest,
    app::scoped_approval_handoff::scoped_compatibility_projection,
    task::snapshot::ApprovalRequestSnapshot,
};

const REQUEST_ID_NAMESPACE: Uuid = Uuid::from_u128(0x9f4b1d2a_6c3e_5a71_8d40_2b7c9e1f3a56);
const TOOL_CALL_ID_NAMESPACE: Uuid = Uuid::from_u128(0x4c8e2a91_7d5b_5f30_a6c2_9e1d8b3f7a40);
const POLICY_REVISION: &str = "policy-tool-once-v1";

#[derive(Clone)]
pub(crate) struct PolicyToolApprovalHandoff {
    authority: Arc<dyn ApprovalAuthorityStorePort>,
    ttl_policy: ApprovalTtlPolicy,
    policy_revision: String,
}

impl fmt::Debug for PolicyToolApprovalHandoff {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PolicyToolApprovalHandoff")
            .field("authority", &"[OPAQUE]")
            .field("ttl_policy", &self.ttl_policy)
            .finish()
    }
}

pub(crate) struct PolicyToolApprovalAdmission {
    pub record: ScopedApprovalRequestRecord,
    pub snapshot: ApprovalRequestSnapshot,
}

impl PolicyToolApprovalHandoff {
    pub(crate) fn new(
        authority: Arc<dyn ApprovalAuthorityStorePort>,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Self {
        Self {
            authority,
            ttl_policy,
            policy_revision: POLICY_REVISION.to_owned(),
        }
    }

    pub(crate) fn with_policy_revision(mut self, revision: &str) -> Self {
        self.policy_revision = revision.to_owned();
        self
    }

    fn verify_policy_revision(&self, record: &ScopedApprovalRequestRecord) -> Result<()> {
        let expected = if record
            .reason_codes
            .contains(POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE)
        {
            POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION
        } else {
            self.policy_revision.as_str()
        };
        anyhow::ensure!(
            record.policy_revision == expected,
            "approval.policy_tool.policy_changed"
        );
        Ok(())
    }

    pub(crate) fn ttl_policy(&self) -> &ApprovalTtlPolicy {
        &self.ttl_policy
    }

    pub(crate) fn authority(&self) -> Arc<dyn ApprovalAuthorityStorePort> {
        self.authority.clone()
    }

    pub(crate) async fn get_request(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        self.authority.get_scoped_request(request_id).await
    }

    pub(crate) async fn list_without_terminal_call(
        &self,
        limit: usize,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        self.authority
            .list_consumed_policy_tool_requests_without_terminal_call(limit)
            .await
    }

    pub(crate) async fn current_breaker_epoch(&self) -> Result<u64> {
        Ok(self.authority.load_effect_admission().await?.epoch)
    }

    pub(crate) async fn get_binding(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<PolicyToolReplayInput>> {
        self.authority.get_policy_tool_binding(request_id).await
    }

    /// If an active reusable workspace-session grant still covers this pending
    /// request, atomically approve and consume it without operator interaction.
    pub(crate) async fn reuse_workspace_session(
        &self,
        record: &ScopedApprovalRequestRecord,
    ) -> Result<Option<PolicyToolReplayInput>> {
        if record.effective_scope.is_some()
            || !record
                .reason_codes
                .contains(POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE)
        {
            return Ok(None);
        }
        self.authority
            .authorize_policy_tool_workspace_session_from_grant(
                &record.request_id,
                OffsetDateTime::now_utc(),
            )
            .await
    }

    pub(crate) async fn admit(
        &self,
        input: PolicyToolApprovalRequest,
    ) -> Result<PolicyToolApprovalAdmission> {
        anyhow::ensure!(
            input
                .policy_decision
                .policy_revision
                .as_deref()
                .unwrap_or(POLICY_REVISION)
                == self.policy_revision,
            "approval.policy_tool.policy_changed"
        );
        let semantics = input.policy_decision.approval_semantics()?;
        anyhow::ensure!(
            semantics.policy_decision == zen_agent_domain::PolicyDecisionOutcome::RequireApproval,
            "approval.policy_tool.policy_denied"
        );
        let now = OffsetDateTime::now_utc();
        let mut binding = replay_input(&input)?;
        binding.validate()?;
        let (approver_route, target_project_id) = binding.approval_route(&input.tool_name)?;
        anyhow::ensure!(
            approver_route.authority_level() == semantics.approver_authority,
            "approval.route_policy_invalid"
        );
        let configuration = binding.session_program_configuration()?;
        let derived_risk_classes = if candidate_risk_is_session(&configuration) {
            BTreeSet::from([RiskClass::ProcessExecute])
        } else {
            risk_classes(&input.tool_name, &input.policy_decision)
        };
        if derived_risk_classes.contains(&RiskClass::CredentialAccess) {
            bail!("approval.credential_access_denied");
        }
        if derived_risk_classes.contains(&RiskClass::HostElevation) {
            bail!("sandbox.host_elevation.unavailable_v0200");
        }
        if configuration.is_some()
            || approver_route == zen_agent_domain::ApproverRoute::ProjectMaintainer
        {
            anyhow::ensure!(
                input
                    .ingress
                    .actor()
                    .is_some_and(|actor| actor.user_id() == input.session.owner_id
                        && actor.on_behalf_of().is_none()),
                "approval.session_program.actor_required"
            );
        }
        let workspace_session = configuration.is_none()
            && !input.ingress.is_local_workbench()
            && workspace_session_allowed(
                input.ingress.approval_source(),
                input.ingress.actor().is_some(),
                input.session.project_id.is_some(),
                &input.tool_name,
                &derived_risk_classes,
            );
        let policy_revision = if workspace_session {
            POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION.to_owned()
        } else {
            self.policy_revision.clone()
        };
        let descriptor = match &configuration {
            Some(config) => domain_digest(
                "zen-agent/session-program-family/v1",
                &serde_json::to_vec(&(
                    zen_agent_domain::session_program_family(&input.tool_name),
                    config,
                    &policy_revision,
                ))?,
            )?,
            None => descriptor_digest(&input.tool_name, &binding, &policy_revision)?,
        };
        let execution_plan_digest = execution_plan_digest(&input, &binding, &descriptor)?;
        let request_id = deterministic_request_id(&input, &execution_plan_digest)?;
        let tool_call_id = deterministic_tool_call_id(&input)?;
        let candidate = if workspace_session {
            Some(workspace_write_session_grant(
                &input,
                descriptor.clone(),
                now,
                &self.ttl_policy,
            )?)
        } else {
            configuration
                .map(|configuration| {
                    session_program_grant(
                        &input,
                        configuration,
                        descriptor.clone(),
                        now,
                        &self.ttl_policy,
                    )
                })
                .transpose()?
        };
        let mut summary = ApprovalPresentationV1::from_exact_binding(
            &input.tool_name,
            &execution_plan_digest,
            candidate.as_ref(),
        )?;
        if let Some(grant) = &candidate {
            summary.execution_summary =
                zen_agent_domain::RedactedApprovalSummary::from_reusable_grant(grant)?;
            summary.execution_summary.safe_action = input.tool_name.clone();
            if workspace_session {
                // Reusable summaries describe the grant envelope, not the exact
                // execution digest. The exact-binding presentation still requires
                // the digest, so bind it explicitly here.
                let mut shape: serde_json::Value =
                    serde_json::from_str(&summary.execution_summary.argument_shape_json)?;
                shape["execution_plan_digest"] =
                    serde_json::to_value(execution_plan_digest.as_str())?;
                summary.execution_summary.argument_shape_json = serde_json::to_string(&shape)?;
            }
        }
        if input.tool_name == "repository.publish_branch" {
            let c = match &binding.sealed_binding {
                Some(zen_agent_domain::SealedToolBinding::RepositoryPublish { candidate }) => {
                    candidate.as_ref()
                }
                _ => bail!("repository.candidate_not_sealed"),
            };
            summary.execution_summary=zen_agent_domain::RedactedApprovalSummary::new(
                &input.tool_name,
                serde_json::json!({"execution_plan_digest":execution_plan_digest.as_str(),"remote_url":c.binding.remote_url,"binding_version":c.binding.binding_version,"credential_version":c.credential_version,"branch":c.branch,"head_sha":c.head_sha,"base_sha":c.base_sha,"changes":c.summary,"new_branch":c.expected_remote_sha.is_none(),"expected_remote_sha":c.expected_remote_sha,"bundle_hash":c.bundle_hash,"expires_at":c.expires_at}).to_string(),
                "[]","{\"transport\":\"controlled_https\"}","{}","{}",
            )?;
        }
        if let Some(decision) = binding.policy_decision.as_ref() {
            let mut shape: serde_json::Value =
                serde_json::from_str(&summary.execution_summary.argument_shape_json)?;
            shape["execution_plan_digest"] = serde_json::to_value(execution_plan_digest.as_str())?;
            shape["risk_class"] = serde_json::to_value(decision.risk_class)?;
            shape["approval_mode"] = serde_json::to_value(decision.approval_mode)?;
            shape["policy_revision"] = serde_json::to_value(&decision.policy_revision)?;
            if approver_route == zen_agent_domain::ApproverRoute::ProjectMaintainer {
                shape["approver_route"] = serde_json::to_value(approver_route.as_str())?;
                shape["target_project_id"] = serde_json::to_value(target_project_id)?;
                if input.tool_name == "workspace.publish_document" {
                    let raw: serde_json::Value = serde_json::from_str(&binding.input_json)?;
                    if let Some(zen_agent_domain::SealedToolBinding::WorkspaceArtifact {
                        sha256,
                        size,
                        ..
                    }) = &binding.sealed_binding
                    {
                        shape["document_path"] = raw["document_path"].clone();
                        shape["sha256"] = serde_json::to_value(sha256)?;
                        shape["size"] = serde_json::to_value(size)?;
                    }
                }
            }
            summary.execution_summary.argument_shape_json = serde_json::to_string(&shape)?;
        }
        if matches!(
            input.tool_name.as_str(),
            "native.web.search" | "native.web.fetch"
        ) {
            use crate::retrieval::{
                admission::{extract_credits, search_preview},
                contract::{parse_retrieval_input, RetrievalToolInput},
            };
            let preview = match parse_retrieval_input(&input.tool_name, &binding.input_json) {
                Ok(RetrievalToolInput::WebSearch(search)) => {
                    let (count, credits) = search_preview(&search);
                    Some(("query_count", count, credits))
                }
                Ok(RetrievalToolInput::WebFetch(zen_agent_domain::WebFetchInput::Initial {
                    extract,
                    ..
                })) => Some(("url_count", extract.urls.len(), extract_credits(&extract))),
                _ => None,
            };
            if let Some((count_field, count, credits)) = preview {
                let mut shape: serde_json::Value =
                    serde_json::from_str(&summary.execution_summary.argument_shape_json)?;
                shape[count_field] = serde_json::to_value(count)?;
                if let Some(search) = input.web_approval_binding.as_ref().and_then(|binding| binding.search_route.as_ref()) {
                    shape["search_provider"] = serde_json::to_value(search.provider)?;
                    shape["estimated_dispatch_units"] = serde_json::to_value(search.max_dispatch_units)?;
                    if search.provider == zen_agent_domain::WebSearchProvider::Brave {
                        shape["provider_destination"] = serde_json::json!("https://api.search.brave.com/res/v1/web/search");
                        shape["provider_fields"] = serde_json::json!(["q", "count", "country", "search_lang", "result_filter", "spellcheck", "text_decorations", "freshness (when present)"]);
                    } else {
                        shape["provider_destination"] = serde_json::json!("https://api.tavily.com/search");
                        shape["estimated_credits"] = serde_json::to_value(credits)?;
                    }
                } else {
                    shape["estimated_credits"] = serde_json::to_value(credits)?;
                }
                summary.execution_summary.argument_shape_json = serde_json::to_string(&shape)?;
            }
        }
        let reason_code = if workspace_session {
            POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE
        } else if candidate.is_some() {
            zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE
        } else {
            POLICY_TOOL_ONCE_REASON_CODE
        };
        let mut record = ScopedApprovalRequestRecord {
            trust_binding: None,
            request_id,
            requested_execution_id: ExecutionIdentity::new(),
            task_id: input.task.task_id.clone(),
            session_id: input.session.session_id.clone(),
            turn_id: input.task.turn_id.clone(),
            tool_call_id,
            origin: input
                .ingress
                .origin()
                .unwrap_or(ExecutionOrigin::LocalInteractive),
            operator_routing_identity: input.ingress.approval_source().as_str().to_owned(),
            approver_route,
            target_project_id,
            tool_name: input.tool_name.clone(),
            tool_descriptor_digest: descriptor,
            risk_classes: derived_risk_classes,
            reason_codes: BTreeSet::from([reason_code.to_owned(), "approval.required".to_owned()]),
            summary,
            backend: if workspace_session {
                BackendKind::BrokeredInProcess
            } else if candidate.is_some() {
                BackendKind::Docker
            } else {
                backend_kind(&input.tool_name)
            },
            execution_plan_digest,
            candidate_grant_scope_digest: candidate
                .as_ref()
                .map(|grant| grant.grant_scope_digest().clone()),
            candidate_grant_scope_json: candidate
                .as_ref()
                .map(|grant| grant.to_persistence_json())
                .transpose()?,
            requested_scope: if candidate.is_some() {
                ApprovalScope::Session
            } else {
                ApprovalScope::Once
            },
            legal_scopes: if candidate.is_some() {
                BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session])
            } else {
                BTreeSet::from([ApprovalScope::Once])
            },
            effective_scope: None,
            policy_revision: policy_revision.clone(),
            state: ApprovalRequestLifecycle::Pending,
            expires_at: now + time::Duration::seconds(self.ttl_policy.request_ttl_seconds() as i64),
            decision_actor: None,
            decision_note: None,
            created_at: now,
            updated_at: now,
        };
        let mut expected_breaker_epoch = self.current_breaker_epoch().await?;
        // Re-admission keeps the original identity and TTL; it must not extend
        // approval lifetime or conflict because a retry generated new times.
        if let Some(existing) = self
            .authority
            .get_scoped_request(&record.request_id)
            .await?
        {
            record.requested_execution_id = existing.requested_execution_id;
            record.tool_call_id = existing.tool_call_id;
            record.created_at = existing.created_at;
            record.updated_at = existing.created_at;
            record.expires_at = existing.expires_at;
            record.candidate_grant_scope_digest = existing.candidate_grant_scope_digest;
            record.candidate_grant_scope_json = existing.candidate_grant_scope_json;
            record.summary = existing.summary;
            if let Some(existing_binding) = self.get_binding(&record.request_id).await? {
                if let Some(existing_cont) = existing_binding.continuation {
                    expected_breaker_epoch = existing_cont.expected_breaker_epoch;
                }
            }
        }
        let sealed_binding = binding.sealed_binding.clone();
        binding.seal_server_continuation(
            input.session.owner_id,
            input.session.project_id,
            record.session_id.clone(),
            record.task_id.clone(),
            &record.turn_id,
            &record.tool_call_id,
            record.origin,
            &record.tool_name,
            record.tool_descriptor_digest.clone(),
            record.execution_plan_digest.clone(),
            record.risk_classes.clone(),
            record.backend,
            record.requested_scope,
            record.legal_scopes.clone(),
            record.approver_route,
            record.target_project_id,
            &record.policy_revision,
            record.expires_at,
            expected_breaker_epoch,
            sealed_binding,
        )?;
        record.validate(&self.ttl_policy)?;
        let record = match if workspace_session {
            self.authority
                .create_policy_tool_workspace_session_request(record, binding)
                .await?
        } else {
            self.authority
                .create_policy_tool_request(record, binding)
                .await?
        } {
            CreateScopedApprovalOutcome::Created(record)
            | CreateScopedApprovalOutcome::Duplicate(record) => record,
            CreateScopedApprovalOutcome::Conflict => {
                bail!("approval.policy_tool.request_conflict")
            }
        };
        let snapshot = scoped_compatibility_projection(&record);
        Ok(PolicyToolApprovalAdmission { record, snapshot })
    }

    #[cfg(test)]
    pub(crate) async fn decide(
        &self,
        record: &ScopedApprovalRequestRecord,
        decision: zen_agent_ports::ApprovalDecision,
        selected_scope: ApprovalScope,
        actor: String,
        note: String,
        now: OffsetDateTime,
    ) -> Result<zen_agent_ports::DecideScopedApprovalOutcome> {
        self.decide_for_actor(None, record, decision, selected_scope, actor, note, now)
            .await
    }
    pub(crate) async fn decide_for_actor(
        &self,
        trusted_actor: Option<zen_agent_domain::ActorContext>,
        record: &ScopedApprovalRequestRecord,
        decision: zen_agent_ports::ApprovalDecision,
        selected_scope: ApprovalScope,
        actor: String,
        note: String,
        now: OffsetDateTime,
    ) -> Result<zen_agent_ports::DecideScopedApprovalOutcome> {
        if decision == zen_agent_ports::ApprovalDecision::Approve {
            self.verify_policy_revision(record)?;
        }
        self.authority
            .decide_scoped_request(zen_agent_ports::DecideScopedApprovalCommand {
                trust_binding: None,
                trusted_actor,
                request_id: record.request_id.clone(),
                expected_updated_at: record.updated_at,
                decision,
                selected_scope,
                actor,
                note,
                ttl_policy: self.ttl_policy.clone(),
                now,
            })
            .await
    }

    #[cfg(test)]
    pub(crate) async fn consume(
        &self,
        request_id: &ScopedApprovalRequestId,
        expected_updated_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<ConsumePolicyToolOutcome> {
        self.consume_for_actor(None, request_id, expected_updated_at, now)
            .await
    }
    pub(crate) async fn consume_for_actor(
        &self,
        trusted_actor: Option<zen_agent_domain::ActorContext>,
        request_id: &ScopedApprovalRequestId,
        expected_updated_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<ConsumePolicyToolOutcome> {
        let record = self
            .get_request(request_id)
            .await?
            .ok_or_else(|| anyhow!("approval.request.not_found"))?;
        self.verify_policy_revision(&record)?;
        let expected_breaker_epoch = self.current_breaker_epoch().await?;
        let command = ConsumePolicyToolCommand {
            trusted_actor,
            request_id: request_id.clone(),
            expected_updated_at,
            expected_breaker_epoch,
            now,
        };
        if record
            .reason_codes
            .contains(POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE)
            && record.effective_scope == Some(ApprovalScope::Session)
        {
            self.authority
                .consume_policy_tool_workspace_session_request(command)
                .await
        } else if record
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE)
        {
            let binding = self
                .get_binding(request_id)
                .await?
                .ok_or_else(|| anyhow!("approval.policy_tool.binding_missing"))?;
            let coverage = zen_agent_domain::validate_session_program_request(
                &record,
                &binding,
                &self.ttl_policy,
            )?;
            self.authority
                .consume_session_program_request(command, coverage)
                .await
        } else {
            self.authority.consume_policy_tool_request(command).await
        }
    }
}

fn session_program_grant(
    input: &PolicyToolApprovalRequest,
    configuration: SecurityDigest,
    descriptor: SecurityDigest,
    now: OffsetDateTime,
    ttl: &ApprovalTtlPolicy,
) -> Result<zen_agent_domain::GrantScope> {
    use zen_agent_domain::*;
    let identity = ResourceIdentity::session_container(configuration.clone());
    GrantScope::new(
        GrantScopeInput {
            schema_revision: 1,
            policy_revision: input
                .policy_decision
                .policy_revision
                .clone()
                .ok_or_else(|| anyhow!("approval.session_program.policy_required"))?,
            scope: ApprovalScope::Session,
            session_id: Some(input.session.session_id.0.to_string()),
            workspace_id: input.session.workspace_id.clone(),
            allowed_tool_family: session_program_family(&input.tool_name),
            allowed_tool_family_digest: descriptor,
            process_operation: Some(ProcessOperationKind::SessionContainerProgram),
            process_executable: Some(ResourceBinding::new(
                "/opt/zen-agent/session-worker",
                identity.clone(),
            )?),
            process_contract_digest: Some(configuration),
            allowed_risk_classes: BTreeSet::from([RiskClass::ProcessExecute]),
            approval_ceiling: ApprovalMode::Approve,
            backend: BackendKind::Docker,
            backend_trust_revision: "private-session-v0.23".into(),
            authorization_root: ResourceBinding::new("/workspace", identity)?,
            // These are configuration-bound Session mounts, not snapshot grants.
            mount_ceiling: vec![],
            network_ceiling: NetworkMode::None,
            environment_ceiling: EnvironmentPolicy::new([], [])?,
            // The container's full resource/mount/env contract is sealed in its
            // identity. Generic one-shot scratch/writeback limits grant no authority.
            resource_ceiling: ResourceLimits::new(
                2000,
                4 * 1024 * 1024 * 1024,
                256,
                512 * 1024 * 1024,
                1024 * 1024,
                1024 * 1024,
                1024 * 1024,
                60_000,
                1024 * 1024,
                1024 * 1024,
            )?,
            brokered_writeback: false,
            normalized_action_digest: None,
            expires_at: now
                + time::Duration::seconds(
                    ttl.max_grant_ttl_seconds(ApprovalScope::Session)
                        .ok_or_else(|| anyhow!("approval.session_program.ttl_required"))?
                        as i64,
                ),
        },
        now,
        ttl,
    )
}

fn workspace_session_allowed(
    approval_source: zen_agent_domain::ApprovalSource,
    actor_present: bool,
    project_present: bool,
    tool_name: &str,
    risk_classes: &BTreeSet<RiskClass>,
) -> bool {
    approval_source == zen_agent_domain::ApprovalSource::ExistingClient
        && !actor_present
        && !project_present
        && is_workspace_write_tool(tool_name)
        && *risk_classes == BTreeSet::from([RiskClass::WorkspaceWrite])
}

fn is_workspace_write_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "native.fs.write" | "native.fs.edit" | "native.fs.patch"
    )
}

fn workspace_root_binding(path: &std::path::Path) -> Result<ResourceBinding> {
    let canonical = std::fs::canonicalize(path).with_context(|| {
        format!(
            "canonicalize workspace authorization root {}",
            path.display()
        )
    })?;
    let identity = inspect_native_resource_identity(&canonical, current_host_native_backend())?;
    let mut display = canonical.to_string_lossy().replace('\\', "/");
    if let Some(stripped) = display.strip_prefix("//?/") {
        display = stripped.to_owned();
    }
    ResourceBinding::new(display, identity)
}

fn workspace_write_session_grant(
    input: &PolicyToolApprovalRequest,
    descriptor: SecurityDigest,
    now: OffsetDateTime,
    ttl: &ApprovalTtlPolicy,
) -> Result<GrantScope> {
    let authorization_root = workspace_root_binding(&input.session.authorization_root)?;
    let resources = ResourceLimits::new(
        2000,
        4 * 1024 * 1024 * 1024,
        256,
        512 * 1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        60_000,
        1024 * 1024,
        1024 * 1024,
    )?;
    GrantScope::new(
        GrantScopeInput {
            schema_revision: 1,
            policy_revision: POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION.to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some(input.session.session_id.0.to_string()),
            workspace_id: input.session.workspace_id.clone(),
            allowed_tool_family: input.tool_name.clone(),
            allowed_tool_family_digest: descriptor,
            process_operation: None,
            process_executable: None,
            process_contract_digest: None,
            allowed_risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
            approval_ceiling: ApprovalMode::Approve,
            backend: BackendKind::BrokeredInProcess,
            backend_trust_revision: "personal-workspace-v1".to_owned(),
            authorization_root,
            mount_ceiling: vec![],
            network_ceiling: NetworkMode::None,
            environment_ceiling: EnvironmentPolicy::empty(),
            resource_ceiling: resources,
            brokered_writeback: false,
            normalized_action_digest: None,
            expires_at: now
                + time::Duration::seconds(
                    ttl.max_grant_ttl_seconds(ApprovalScope::Session)
                        .ok_or_else(|| anyhow!("workspace session grant TTL is unavailable"))?
                        as i64,
                ),
        },
        now,
        ttl,
    )
}

pub(crate) fn policy_tool_action(
    record: &ScopedApprovalRequestRecord,
    binding: &PolicyToolReplayInput,
) -> Result<crate::app::core_types::ApprovalPolicyToolAction> {
    let web_approval_binding = binding
        .web_binding_json
        .as_deref()
        .map(serde_json::from_str::<crate::retrieval::admission::WebApprovalBinding>)
        .transpose()
        .map_err(|_| anyhow!("approval.policy_tool.web_binding_mismatch"))?;
    Ok(crate::app::core_types::ApprovalPolicyToolAction {
        policy_decision: binding.policy_decision.clone(),
        web_approval_binding,
        sealed_binding: binding.sealed_binding.clone(),
        tool_name: record.tool_name.clone(),
        input_json: binding.input_json.clone(),
        estimated_tool_units: binding.estimated_tool_units,
        sandbox_profile_name: binding.sandbox_profile_name.clone(),
        completion_mode: binding.completion_mode.clone(),
        provider_tool_call_id: binding.provider_tool_call_id.clone(),
        mcp_approval_binding_digest: binding.mcp_approval_binding_digest.clone(),
    })
}

fn replay_input(input: &PolicyToolApprovalRequest) -> Result<PolicyToolReplayInput> {
    let web_binding_json = input
        .web_approval_binding
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    Ok(PolicyToolReplayInput {
        workspace_id: input.session.workspace_id.clone(),
        authorization_root: input.session.authorization_root.clone(),
        working_directory: input.session.working_directory.clone(),
        sandbox_profile_name: input.policy_decision.sandbox_profile_name.clone(),
        estimated_tool_units: input.policy_decision.estimated_tool_units,
        completion_mode: input.completion_mode.clone(),
        input_json: input.input_json.clone(),
        provider_tool_call_id: input.provider_tool_call_id.clone(),
        web_binding_json,
        mcp_binding_json: None,
        mcp_approval_binding_digest: input.mcp_approval_binding_digest.clone(),
        policy_decision: input
            .policy_decision
            .policy_revision
            .as_ref()
            .map(|_| input.policy_decision.clone()),
        sealed_binding: input.sealed_binding.clone(),
        continuation: None,
    })
}

fn candidate_risk_is_session(configuration: &Option<SecurityDigest>) -> bool {
    configuration.is_some()
}

fn risk_classes(
    tool_name: &str,
    decision: &zen_agent_domain::PolicyDecision,
) -> BTreeSet<RiskClass> {
    let mut classes = BTreeSet::new();
    if tool_name.contains("credential") || tool_name.contains("secret") {
        classes.insert(RiskClass::CredentialAccess);
    }
    if tool_name.contains("elevat") || tool_name.contains("host_admin") {
        classes.insert(RiskClass::HostElevation);
    }
    if tool_name.contains("install") {
        classes.insert(RiskClass::Install);
    }
    if tool_name.contains("delete") || tool_name.contains("destroy") || tool_name.contains("wipe") {
        classes.insert(RiskClass::Destructive);
    }
    if tool_name.starts_with("native.web.")
        || tool_name.contains("mcp")
        || tool_name == "repository.publish_branch"
    {
        classes.insert(RiskClass::Network);
    }
    if classes.is_empty() {
        if let Some(risk) = decision.risk_class {
            match risk {
                zen_agent_domain::ToolRiskClass::ExternalMutation
                | zen_agent_domain::ToolRiskClass::SensitiveShared
                    if tool_name == "workspace.publish_document" =>
                {
                    classes.insert(RiskClass::WorkspaceWrite);
                }
                other => classes.extend(other.default_security_risk_classes()),
            }
        } else {
            classes.insert(RiskClass::WorkspaceWrite);
        }
    }
    classes
}

fn backend_kind(tool_name: &str) -> BackendKind {
    if tool_name.starts_with("native.web.") || tool_name == "repository.publish_branch" {
        BackendKind::RemoteEgress
    } else {
        BackendKind::BrokeredInProcess
    }
}

fn deterministic_request_id(
    input: &PolicyToolApprovalRequest,
    execution_plan_digest: &SecurityDigest,
) -> Result<ScopedApprovalRequestId> {
    let material = format!(
        "v1\n{}\n{}\n{}\n{}\n{}",
        input.session.session_id.0,
        input.task.task_id.0,
        input.task.turn_id,
        input.tool_name,
        execution_plan_digest.as_str()
    );
    ScopedApprovalRequestId::parse(
        &Uuid::new_v5(&REQUEST_ID_NAMESPACE, material.as_bytes()).to_string(),
    )
}

fn deterministic_tool_call_id(input: &PolicyToolApprovalRequest) -> Result<String> {
    let material = format!(
        "v2\n{}\n{}\n{}\n{}\n{}\n{}",
        input.session.session_id.0,
        input.task.task_id.0,
        input.task.turn_id,
        input.tool_name,
        input.input_json,
        input.provider_tool_call_id.as_deref().unwrap_or_default()
    );
    Ok(Uuid::new_v5(&TOOL_CALL_ID_NAMESPACE, material.as_bytes()).to_string())
}

fn descriptor_digest(
    tool_name: &str,
    binding: &PolicyToolReplayInput,
    revision: &str,
) -> Result<SecurityDigest> {
    let object = canonical_object(vec![
        (
            "policy_revision",
            CanonicalJsonValue::String(revision.to_owned()),
        ),
        (
            "sandbox_profile_name",
            CanonicalJsonValue::String(binding.sandbox_profile_name.clone()),
        ),
        (
            "tool_name",
            CanonicalJsonValue::String(tool_name.to_owned()),
        ),
    ]);
    domain_digest(
        "zen-agent/policy-tool-descriptor/v1",
        &canonical_bytes(&object)?,
    )
}

fn execution_plan_digest(
    input: &PolicyToolApprovalRequest,
    binding: &PolicyToolReplayInput,
    descriptor: &SecurityDigest,
) -> Result<SecurityDigest> {
    let (route, target) = binding.approval_route(&input.tool_name)?;
    let input_digest = if route == zen_agent_domain::ApproverRoute::ProjectMaintainer {
        domain_digest(
            "zen-agent/routed-policy-tool-input/v1",
            &serde_json::to_vec(&(
                &binding.input_json,
                route.as_str(),
                target,
                input.policy_decision.risk_class,
            ))?,
        )?
    } else {
        domain_digest(
            "zen-agent/policy-tool-input/v1",
            binding.input_json.as_bytes(),
        )?
    };
    let mut fields = vec![
        (
            "session_id",
            CanonicalJsonValue::String(input.session.session_id.0.to_string()),
        ),
        (
            "task_id",
            CanonicalJsonValue::String(input.task.task_id.0.to_string()),
        ),
        (
            "turn_id",
            CanonicalJsonValue::String(input.task.turn_id.clone()),
        ),
        (
            "tool_name",
            CanonicalJsonValue::String(input.tool_name.clone()),
        ),
        (
            "input_digest",
            CanonicalJsonValue::String(input_digest.as_str().to_owned()),
        ),
        (
            "tool_descriptor_digest",
            CanonicalJsonValue::String(descriptor.as_str().to_owned()),
        ),
        (
            "policy_revision",
            CanonicalJsonValue::String(
                input
                    .policy_decision
                    .policy_revision
                    .as_deref()
                    .unwrap_or(POLICY_REVISION)
                    .to_owned(),
            ),
        ),
        (
            "workspace_id",
            CanonicalJsonValue::String(binding.workspace_id.clone()),
        ),
        (
            "authorization_root",
            CanonicalJsonValue::String(
                binding
                    .authorization_root
                    .to_str()
                    .ok_or_else(|| anyhow!("approval.policy_tool.path_not_utf8"))?
                    .to_owned(),
            ),
        ),
        (
            "working_directory",
            CanonicalJsonValue::String(
                binding
                    .working_directory
                    .to_str()
                    .ok_or_else(|| anyhow!("approval.policy_tool.path_not_utf8"))?
                    .to_owned(),
            ),
        ),
        (
            "completion_mode",
            CanonicalJsonValue::String(binding.completion_mode.clone()),
        ),
        (
            "sandbox_profile_name",
            CanonicalJsonValue::String(binding.sandbox_profile_name.clone()),
        ),
        (
            "estimated_tool_units",
            CanonicalJsonValue::Integer(CanonicalInteger::new(i64::from(
                binding.estimated_tool_units,
            ))?),
        ),
        (
            "provider_tool_call_id",
            CanonicalJsonValue::String(binding.provider_tool_call_id.clone().unwrap_or_default()),
        ),
        (
            "web_binding_json",
            CanonicalJsonValue::String(binding.web_binding_json.clone().unwrap_or_default()),
        ),
        (
            "mcp_approval_binding_digest",
            CanonicalJsonValue::String(
                binding
                    .mcp_approval_binding_digest
                    .clone()
                    .unwrap_or_default(),
            ),
        ),
    ];
    if let Some(mcp_binding) = &binding.mcp_binding_json {
        fields.push((
            "mcp_binding_json",
            CanonicalJsonValue::String(mcp_binding.clone()),
        ));
    }
    if let Some(decision) = &binding.policy_decision {
        fields.push((
            "policy_decision",
            CanonicalJsonValue::String(serde_json::to_string(decision)?),
        ));
    }
    if let Some(sealed) = &binding.sealed_binding {
        fields.push((
            "sealed_binding",
            CanonicalJsonValue::String(serde_json::to_string(sealed)?),
        ));
    }
    let object = canonical_object(fields);
    domain_digest(
        "zen-agent/policy-tool-execution-plan/v1",
        &canonical_bytes(&object)?,
    )
}

fn canonical_object(mut fields: Vec<(&str, CanonicalJsonValue)>) -> CanonicalJsonValue {
    fields.sort_by(|left, right| left.0.cmp(right.0));
    CanonicalJsonValue::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}
