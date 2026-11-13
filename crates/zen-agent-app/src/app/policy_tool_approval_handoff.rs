//! Server-side handoff for non-process policy tool approvals.
//!
//! The scoped approval request is the single consumption ledger. This module
//! only builds the request from trusted server facts, persists the sealed
//! replay input, and performs the atomic Once consume. Raw tool input never
//! crosses into protocols, projections, or logs.

use std::{collections::BTreeSet, fmt, sync::Arc};

use anyhow::{anyhow, bail, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    canonical_bytes, domain_digest, ApprovalPresentationV1, ApprovalRequestLifecycle,
    ApprovalScope, ApprovalTtlPolicy, BackendKind, CanonicalInteger, CanonicalJsonValue,
    ConsumePolicyToolCommand, ExecutionIdentity, ExecutionOrigin, PolicyToolReplayInput, RiskClass,
    ScopedApprovalRequestId, ScopedApprovalRequestRecord, SecurityDigest,
    POLICY_TOOL_ONCE_REASON_CODE,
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
        }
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

    pub(crate) async fn latest_for_task(
        &self,
        task_id: &zen_agent_domain::TaskId,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        Ok(self
            .authority
            .get_latest_scoped_request_for_task(task_id)
            .await?
            .map(|record| scoped_compatibility_projection(&record)))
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

    pub(crate) async fn admit(
        &self,
        input: PolicyToolApprovalRequest,
    ) -> Result<PolicyToolApprovalAdmission> {
        let now = OffsetDateTime::now_utc();
        let binding = replay_input(&input)?;
        binding.validate()?;
        let descriptor = descriptor_digest(&input.tool_name, &binding)?;
        let execution_plan_digest = execution_plan_digest(&input, &binding, &descriptor)?;
        let request_id = deterministic_request_id(&input, &execution_plan_digest)?;
        let tool_call_id = deterministic_tool_call_id(&input)?;
        let mut summary = ApprovalPresentationV1::from_exact_binding(
            &input.tool_name,
            &execution_plan_digest,
            None,
        )?;
        if input.tool_name == "repository.publish_branch" {
            let raw: serde_json::Value = serde_json::from_str(&binding.input_json)?;
            let c: zen_agent_domain::RepositoryPublishCandidate = serde_json::from_value(
                raw.get("__zen_repository_binding")
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("repository.candidate_not_sealed"))?,
            )?;
            summary.execution_summary=zen_agent_domain::RedactedApprovalSummary::new(
                &input.tool_name,
                serde_json::json!({"execution_plan_digest":execution_plan_digest.as_str(),"remote_url":c.binding.remote_url,"binding_version":c.binding.binding_version,"credential_version":c.credential_version,"branch":c.branch,"head_sha":c.head_sha,"base_sha":c.base_sha,"changes":c.summary,"new_branch":c.expected_remote_sha.is_none(),"expected_remote_sha":c.expected_remote_sha,"bundle_hash":c.bundle_hash,"expires_at":c.expires_at}).to_string(),
                "[]","{\"transport\":\"controlled_https\"}","{}","{}",
            )?;
        }
        let mut record = ScopedApprovalRequestRecord {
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
            tool_name: input.tool_name.clone(),
            tool_descriptor_digest: descriptor,
            risk_classes: risk_classes(&input.tool_name),
            reason_codes: BTreeSet::from([
                POLICY_TOOL_ONCE_REASON_CODE.to_owned(),
                "approval.required".to_owned(),
            ]),
            summary,
            backend: backend_kind(&input.tool_name),
            execution_plan_digest,
            candidate_grant_scope_digest: None,
            candidate_grant_scope_json: None,
            requested_scope: ApprovalScope::Once,
            legal_scopes: BTreeSet::from([ApprovalScope::Once]),
            effective_scope: None,
            policy_revision: POLICY_REVISION.to_owned(),
            state: ApprovalRequestLifecycle::Pending,
            expires_at: now + time::Duration::seconds(self.ttl_policy.request_ttl_seconds() as i64),
            decision_actor: None,
            decision_note: None,
            created_at: now,
            updated_at: now,
        };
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
        }
        record.validate(&self.ttl_policy)?;
        let record = match self
            .authority
            .create_policy_tool_request(record, binding)
            .await?
        {
            CreateScopedApprovalOutcome::Created(record)
            | CreateScopedApprovalOutcome::Duplicate(record) => record,
            CreateScopedApprovalOutcome::Conflict => {
                bail!("approval.policy_tool.request_conflict")
            }
        };
        let snapshot = scoped_compatibility_projection(&record);
        Ok(PolicyToolApprovalAdmission { record, snapshot })
    }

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
        self.authority
            .decide_scoped_request(zen_agent_ports::DecideScopedApprovalCommand {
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
        let expected_breaker_epoch = self.current_breaker_epoch().await?;
        self.authority
            .consume_policy_tool_request(ConsumePolicyToolCommand {
                trusted_actor,
                request_id: request_id.clone(),
                expected_updated_at,
                expected_breaker_epoch,
                now,
            })
            .await
    }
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
        web_approval_binding,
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
    })
}

fn risk_classes(tool_name: &str) -> BTreeSet<RiskClass> {
    if tool_name.starts_with("native.web.")
        || tool_name.contains("mcp")
        || tool_name == "repository.publish_branch"
    {
        BTreeSet::from([RiskClass::Network])
    } else {
        BTreeSet::from([RiskClass::WorkspaceWrite])
    }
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

fn descriptor_digest(tool_name: &str, binding: &PolicyToolReplayInput) -> Result<SecurityDigest> {
    let object = canonical_object(vec![
        (
            "policy_revision",
            CanonicalJsonValue::String(POLICY_REVISION.to_owned()),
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
    let input_digest = domain_digest(
        "zen-agent/policy-tool-input/v1",
        binding.input_json.as_bytes(),
    )?;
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
            CanonicalJsonValue::String(POLICY_REVISION.to_owned()),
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
