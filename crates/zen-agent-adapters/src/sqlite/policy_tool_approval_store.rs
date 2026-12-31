use std::collections::BTreeSet;

use anyhow::{bail, Context, Result};
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_domain::{
    ApprovalGrantState, ApprovalRequestLifecycle, ApprovalScope, GrantCoverage, GrantScope,
    PolicyToolReplayInput, ScopedApprovalRequestId, ScopedApprovalRequestRecord,
    POLICY_TOOL_ONCE_REASON_CODE, POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE,
};
use zen_agent_ports::{
    validate_recovery_candidate_limit, ConsumePolicyToolOutcome, ConsumePromptOutcome,
    CreateScopedApprovalOutcome,
};

use super::approval_authority_store::{
    consume_scoped_once, consume_scoped_once_for_scope, finish_transaction, format_timestamp,
    insert_approval_event, insert_request, load_effect_snapshot, map_grant_row,
    map_scoped_request_row, next_approval_sequence, same_request_binding, update_request_decision,
    ScopedOnceConsumeOutcome, SqliteApprovalAuthorityStore,
};

pub(super) async fn create_policy_tool_request(
    store: &SqliteApprovalAuthorityStore,
    request: ScopedApprovalRequestRecord,
    binding: PolicyToolReplayInput,
) -> Result<CreateScopedApprovalOutcome> {
    validate_pristine_policy_tool_request(store, &request)?;
    let session_program = request
        .reason_codes
        .contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE);
    if !session_program && !request.reason_codes.contains(POLICY_TOOL_ONCE_REASON_CODE) {
        bail!("policy tool request requires the policy_tool_once reason code");
    }
    if !session_program
        && (request.legal_scopes != BTreeSet::from([ApprovalScope::Once])
            || request.candidate_grant_scope_digest.is_some()
            || request.candidate_grant_scope_json.is_some())
    {
        bail!("policy tool request must be Once-only without a candidate grant");
    }
    validate_policy_tool_binding(store, &request, &binding)?;
    if session_program {
        zen_agent_domain::validate_session_program_request(&request, &binding, &store.ttl_policy)?;
    }
    persist_policy_tool_request(store, request, binding).await
}

pub(super) async fn create_policy_tool_workspace_session_request(
    store: &SqliteApprovalAuthorityStore,
    request: ScopedApprovalRequestRecord,
    binding: PolicyToolReplayInput,
) -> Result<CreateScopedApprovalOutcome> {
    validate_pristine_policy_tool_request(store, &request)?;
    validate_workspace_session_request(&request, &binding, &store.ttl_policy)?;
    validate_policy_tool_binding(store, &request, &binding)?;
    persist_policy_tool_request(store, request, binding).await
}

fn validate_pristine_policy_tool_request(
    store: &SqliteApprovalAuthorityStore,
    request: &ScopedApprovalRequestRecord,
) -> Result<()> {
    request.validate(&store.ttl_policy)?;
    if request.state != ApprovalRequestLifecycle::Pending
        || request.effective_scope.is_some()
        || request.decision_actor.is_some()
        || request.decision_note.is_some()
        || request.created_at != request.updated_at
    {
        bail!("new policy tool request must be pristine and pending");
    }
    Ok(())
}

fn validate_policy_tool_binding(
    _store: &SqliteApprovalAuthorityStore,
    request: &ScopedApprovalRequestRecord,
    binding: &PolicyToolReplayInput,
) -> Result<()> {
    binding.validate()?;
    if let Some(continuation) = &binding.continuation {
        continuation.validate_against_request(request, &binding.input_json)?;
    }
    let route = binding.approval_route(&request.tool_name)?;
    anyhow::ensure!(
        route == (request.approver_route, request.target_project_id),
        "approval.route_binding_mismatch"
    );
    if let Some(decision) = &binding.policy_decision {
        anyhow::ensure!(
            decision.tool_name == request.tool_name
                && decision.policy_revision.as_deref() == Some(request.policy_revision.as_str()),
            "approval.policy_tool.policy_binding_mismatch"
        );
    }
    Ok(())
}

fn validate_workspace_session_request(
    request: &ScopedApprovalRequestRecord,
    binding: &PolicyToolReplayInput,
    ttl: &zen_agent_domain::ApprovalTtlPolicy,
) -> Result<()> {
    use zen_agent_domain::{
        ApprovalMode, BackendKind, GrantScope, RiskClass,
        POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION, POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE,
    };

    anyhow::ensure!(
        request
            .reason_codes
            .contains(POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE),
        "workspace session policy tool request requires policy_tool_workspace_session"
    );
    anyhow::ensure!(
        !request
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_ONCE_REASON_CODE)
            && !request
                .reason_codes
                .contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE),
        "workspace session policy tool request cannot mix reason codes"
    );
    anyhow::ensure!(
        request.requested_scope == ApprovalScope::Session
            && request.legal_scopes
                == BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
        "workspace session policy tool request requires Once+Session scopes"
    );
    anyhow::ensure!(
        request.policy_revision == POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION,
        "workspace session policy tool request requires its dedicated policy revision"
    );
    anyhow::ensure!(
        request.risk_classes == BTreeSet::from([RiskClass::WorkspaceWrite]),
        "workspace session policy tool request must remain WorkspaceWrite-only"
    );
    anyhow::ensure!(
        request.backend == BackendKind::BrokeredInProcess,
        "workspace session policy tool request must use the in-process file broker"
    );
    anyhow::ensure!(
        binding.session_program_configuration()?.is_none(),
        "workspace session policy tool request cannot carry a session-program configuration"
    );

    let json = request
        .candidate_grant_scope_json
        .as_deref()
        .context("workspace session candidate grant is required")?;
    let grant = GrantScope::from_persistence_json(json, request.created_at, ttl)?;
    let coverage = grant.coverage_request();
    anyhow::ensure!(
        coverage.scope == ApprovalScope::Session,
        "workspace session candidate must be a Session grant"
    );
    anyhow::ensure!(
        coverage.resolved_decision == ApprovalMode::Approve,
        "workspace session candidate requires an approve ceiling"
    );
    anyhow::ensure!(
        coverage.backend == BackendKind::BrokeredInProcess,
        "workspace session candidate must use the in-process file broker"
    );
    anyhow::ensure!(
        coverage.risk_classes == BTreeSet::from([RiskClass::WorkspaceWrite]),
        "workspace session candidate must remain WorkspaceWrite-only"
    );
    anyhow::ensure!(
        coverage.process_operation.is_none(),
        "workspace session candidate cannot bind a process"
    );
    anyhow::ensure!(
        coverage.allowed_tool_family == request.tool_name
            && coverage.allowed_tool_family_digest == request.tool_descriptor_digest,
        "workspace session candidate tool family does not match the request"
    );
    anyhow::ensure!(
        coverage.policy_revision == request.policy_revision,
        "workspace session candidate policy revision does not match the request"
    );
    let session_id = request.session_id.0.to_string();
    anyhow::ensure!(
        coverage.session_id.as_deref() == Some(session_id.as_str())
            && coverage.workspace_id == binding.workspace_id,
        "workspace session candidate identity does not match the request"
    );
    Ok(())
}

async fn persist_policy_tool_request(
    store: &SqliteApprovalAuthorityStore,
    request: ScopedApprovalRequestRecord,
    binding: PolicyToolReplayInput,
) -> Result<CreateScopedApprovalOutcome> {
    let binding_json = serde_json::to_string(&binding)?;
    let mut connection = store.pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await?;
    let result = async {
        let existing = sqlx::query(
            "SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ? OR (task_id = ? AND session_id = ? AND turn_id = ? AND tool_call_id = ?) LIMIT 1",
        )
        .bind(request.request_id.to_string())
        .bind(request.task_id.0.to_string())
        .bind(request.session_id.0.to_string())
        .bind(&request.turn_id)
        .bind(&request.tool_call_id)
        .fetch_optional(&mut *connection)
        .await?;
        if let Some(row) = existing {
            let existing = map_scoped_request_row(row, &store.ttl_policy)?;
            if !same_request_binding(&existing, &request) {
                return Ok(CreateScopedApprovalOutcome::Conflict);
            }
            let existing_binding: Option<String> = sqlx::query_scalar(
                "SELECT binding_json FROM policy_tool_bindings WHERE request_id = ?",
            )
            .bind(existing.request_id.to_string())
            .fetch_optional(&mut *connection)
            .await?;
            return Ok(
                if existing_binding.as_deref() == Some(binding_json.as_str()) {
                    CreateScopedApprovalOutcome::Duplicate(existing)
                } else {
                    CreateScopedApprovalOutcome::Conflict
                },
            );
        }
        insert_request(&mut connection, &request).await?;
        insert_policy_tool_binding(
            &mut connection,
            &request.request_id,
            &binding_json,
            request.created_at,
        )
        .await?;
        insert_approval_event(
            &mut connection,
            &request.request_id,
            0,
            "REQUESTED",
            request.created_at,
        )
        .await?;
        Ok(CreateScopedApprovalOutcome::Created(request))
    }
    .await;
    finish_transaction(&mut connection, result).await
}

pub(super) async fn get_policy_tool_binding(
    store: &SqliteApprovalAuthorityStore,
    request_id: &ScopedApprovalRequestId,
) -> Result<Option<PolicyToolReplayInput>> {
    let row = sqlx::query("SELECT binding_json FROM policy_tool_bindings WHERE request_id = ?")
        .bind(request_id.to_string())
        .fetch_optional(&store.pool)
        .await?;
    row.map(|row| {
        let raw: String = row.try_get("binding_json")?;
        parse_binding(&raw)
    })
    .transpose()
}

pub(super) async fn consume_policy_tool_request(
    store: &SqliteApprovalAuthorityStore,
    command: zen_agent_domain::ConsumePolicyToolCommand,
) -> Result<ConsumePolicyToolOutcome> {
    consume_policy_tool_request_for_scope(store, command, ApprovalScope::Once).await
}

pub(super) async fn consume_policy_tool_workspace_session_request(
    store: &SqliteApprovalAuthorityStore,
    command: zen_agent_domain::ConsumePolicyToolCommand,
) -> Result<ConsumePolicyToolOutcome> {
    consume_policy_tool_request_for_scope(store, command, ApprovalScope::Session).await
}

async fn consume_policy_tool_request_for_scope(
    store: &SqliteApprovalAuthorityStore,
    command: zen_agent_domain::ConsumePolicyToolCommand,
    expected_scope: ApprovalScope,
) -> Result<ConsumePolicyToolOutcome> {
    let mut connection = store.pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await?;
    let result = async {
        let outcome = consume_scoped_once_for_scope(
            &mut connection,
            &command.request_id,
            command.expected_updated_at,
            command.expected_breaker_epoch,
            command.now,
            &store.ttl_policy,
            true,
            command.trusted_actor.as_ref(),
            expected_scope,
        )
        .await?;
        Ok(match outcome {
            ScopedOnceConsumeOutcome::Consumed => {
                let row = sqlx::query(
                    "SELECT binding_json FROM policy_tool_bindings WHERE request_id = ?",
                )
                .bind(command.request_id.to_string())
                .fetch_optional(&mut *connection)
                .await?;
                let Some(row) = row else {
                    bail!("policy tool binding disappeared during consume");
                };
                let raw: String = row.try_get("binding_json")?;
                let binding = parse_binding(&raw)?;
                if let Some(continuation) = &binding.continuation {
                    let req_row = sqlx::query(
                        "SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?",
                    )
                    .bind(command.request_id.to_string())
                    .fetch_one(&mut *connection)
                    .await?;
                    let current = map_scoped_request_row(req_row, &store.ttl_policy)?;
                    continuation.validate_against_request(&current, &binding.input_json)?;
                }
                super::repository_publish::consume(
                    &mut connection,
                    &command.request_id,
                    &binding,
                    command.now.unix_timestamp(),
                )
                .await?;
                ConsumePolicyToolOutcome::Consumed(binding)
            }
            ScopedOnceConsumeOutcome::AlreadyConsumed => ConsumePolicyToolOutcome::AlreadyConsumed,
            ScopedOnceConsumeOutcome::Expired => ConsumePolicyToolOutcome::Expired,
            ScopedOnceConsumeOutcome::Rejected { reason_code } => {
                ConsumePolicyToolOutcome::Rejected {
                    reason_code: reason_code.to_owned(),
                }
            }
        })
    }
    .await;
    let rejected = !matches!(
        &result,
        Ok(ConsumePolicyToolOutcome::Consumed(_)) | Ok(ConsumePolicyToolOutcome::AlreadyConsumed)
    );
    super::team_audit::finish_approval(
        &mut connection,
        result,
        rejected,
        command.trusted_actor.as_ref(),
        &command.request_id,
        "approval.consume_rejected",
    )
    .await
}

pub(super) async fn authorize_policy_tool_workspace_session_from_grant(
    store: &SqliteApprovalAuthorityStore,
    request_id: &ScopedApprovalRequestId,
    now: OffsetDateTime,
) -> Result<Option<PolicyToolReplayInput>> {
    let mut connection = store.pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await?;
    let result = async {
        let Some(row) =
            sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
                .bind(request_id.to_string())
                .fetch_optional(&mut *connection)
                .await?
        else {
            return Ok(None);
        };
        let current = map_scoped_request_row(row, &store.ttl_policy)?;
        if current.state != ApprovalRequestLifecycle::Pending
            || !current
                .reason_codes
                .contains(POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE)
        {
            return Ok(None);
        }
        let candidate_json = current
            .candidate_grant_scope_json
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("approval.workspace_session.candidate_missing"))?;
        let candidate =
            GrantScope::from_persistence_json(candidate_json, current.created_at, &store.ttl_policy)?;
        let coverage = candidate.coverage_request();
        let rows = sqlx::query(
            "SELECT * FROM approval_grants_v1 WHERE grant_scope_digest=? ORDER BY created_at DESC, grant_id DESC LIMIT 32",
        )
        .bind(candidate.grant_scope_digest().as_str())
        .fetch_all(&mut *connection)
        .await?;
        let mut covered_grant_id = None;
        for row in rows {
            let grant = map_grant_row(row, &store.ttl_policy)?;
            if grant.state != ApprovalGrantState::Active || now >= grant.scope.expires_at() {
                continue;
            }
            if grant.scope.covers(&coverage, now, false) == GrantCoverage::Covered {
                covered_grant_id = Some(grant.grant_id);
                break;
            }
        }
        let Some(grant_id) = covered_grant_id else {
            return Ok(None);
        };

        update_request_decision(
            &mut connection,
            request_id,
            ApprovalRequestLifecycle::Approved,
            Some(ApprovalScope::Session),
            Some("reusable_grant"),
            Some("auto-approved from reusable workspace session grant"),
            now,
        )
        .await?;
        let updated = sqlx::query(
            "UPDATE approval_grants_v1 SET use_count=use_count+1, updated_at=? \
             WHERE grant_id=? AND grant_state='ACTIVE' AND expires_at>?",
        )
        .bind(format_timestamp(now)?)
        .bind(grant_id.to_string())
        .bind(format_timestamp(now)?)
        .execute(&mut *connection)
        .await?;
        anyhow::ensure!(
            updated.rows_affected() == 1,
            "approval.workspace_session.grant_unavailable"
        );
        let sequence = next_approval_sequence(&mut connection, request_id).await?;
        insert_approval_event(&mut connection, request_id, sequence, "APPROVED", now).await?;
        let expected_breaker_epoch = load_effect_snapshot(&mut connection, now).await?.epoch;
        let outcome = consume_scoped_once_for_scope(
            &mut connection,
            request_id,
            now,
            expected_breaker_epoch,
            now,
            &store.ttl_policy,
            true,
            None,
            ApprovalScope::Session,
        )
        .await?;
        match outcome {
            ScopedOnceConsumeOutcome::Consumed => {
                Ok(Some(load_binding(&mut connection, request_id).await?))
            }
            ScopedOnceConsumeOutcome::AlreadyConsumed => {
                anyhow::bail!("approval.workspace_session.already_consumed")
            }
            ScopedOnceConsumeOutcome::Expired => {
                anyhow::bail!("approval.workspace_session.grant_expired")
            }
            ScopedOnceConsumeOutcome::Rejected { reason_code } => {
                anyhow::bail!("{reason_code}")
            }
        }
    }
    .await;
    finish_transaction(&mut connection, result).await
}

pub(super) async fn load_binding(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
) -> Result<PolicyToolReplayInput> {
    let raw: String =
        sqlx::query_scalar("SELECT binding_json FROM policy_tool_bindings WHERE request_id=?")
            .bind(request_id.to_string())
            .fetch_one(&mut **connection)
            .await?;
    parse_binding(&raw)
}

/// A separate, narrow R2 transaction. The generic Once consumer remains strict.
pub(super) async fn consume_session_program_request(
    store: &SqliteApprovalAuthorityStore,
    command: zen_agent_domain::ConsumePolicyToolCommand,
    coverage: zen_agent_domain::GrantCoverageRequest,
) -> Result<ConsumePolicyToolOutcome> {
    use super::approval_authority_store::{
        load_effect_snapshot, map_grant_row, next_approval_sequence,
    };
    use zen_agent_domain::{ApprovalGrantState, AuditBreakerHealth, GrantCoverage};
    let actor = command
        .trusted_actor
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("approval.session_program.actor_required"))?;
    let mut connection = store.pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await?;
    let result = async {
        super::team_execution::authorize_approval(&mut connection, &command.request_id, Some(actor)).await?;
        let row = sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id=?")
            .bind(command.request_id.to_string()).fetch_one(&mut *connection).await?;
        let current = map_scoped_request_row(row, &store.ttl_policy)?;
        if current.state == ApprovalRequestLifecycle::Consumed {
            return Ok(ConsumePolicyToolOutcome::AlreadyConsumed);
        }
        if !matches!(current.state, ApprovalRequestLifecycle::Pending | ApprovalRequestLifecycle::Approved) {
            return Ok(session_rejected("approval.consume.not_approved"));
        }
        if command.now >= current.expires_at { return Ok(ConsumePolicyToolOutcome::Expired) }
        if current.updated_at != command.expected_updated_at {
            return Ok(session_rejected("approval.consume.conflict"));
        }
        let binding = load_binding(&mut connection, &current.request_id).await?;
        let expected = zen_agent_domain::validate_session_program_request(&current, &binding, &store.ttl_policy)?;
        // Compare against the persisted candidate before using any presented
        // coverage. The caller cannot substitute another program or policy.
        let candidate = zen_agent_domain::GrantScope::from_persistence_json(
            current.candidate_grant_scope_json.as_deref().context("candidate missing")?,
            current.created_at, &store.ttl_policy,
        )?;
        if expected.presented_grant_scope_digest != coverage.presented_grant_scope_digest
            || candidate.covers(&coverage, current.created_at, false) != GrantCoverage::Covered
        {
            return Ok(session_rejected("approval.session_program.configuration_changed"));
        }
        let live: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM session_containers WHERE session_id=? AND owner_id=? AND state='Ready' AND needs_attention=0)",
        ).bind(current.session_id.0.to_string()).bind(actor.user_id().0.to_string())
            .fetch_one(&mut *connection).await?;
        if !live { return Ok(session_rejected("approval.session_program.session_unavailable")) }
        let admission = load_effect_snapshot(&mut connection, command.now).await?;
        if admission.health != AuditBreakerHealth::Closed || admission.epoch != command.expected_breaker_epoch {
            return Ok(session_rejected("approval.consume.audit_unavailable"));
        }
        // Explicit Once is still exact-input, never a reusable authorization.
        if current.state == ApprovalRequestLifecycle::Approved && current.effective_scope == Some(ApprovalScope::Once) {
            return Ok(match consume_scoped_once(&mut connection, &current.request_id,
                command.expected_updated_at, command.expected_breaker_epoch, command.now,
                &store.ttl_policy, true, Some(actor)).await? {
                ScopedOnceConsumeOutcome::Consumed => ConsumePolicyToolOutcome::Consumed(binding),
                ScopedOnceConsumeOutcome::AlreadyConsumed => ConsumePolicyToolOutcome::AlreadyConsumed,
                ScopedOnceConsumeOutcome::Expired => ConsumePolicyToolOutcome::Expired,
                ScopedOnceConsumeOutcome::Rejected { reason_code } => session_rejected(reason_code),
            });
        }
        if current.state == ApprovalRequestLifecycle::Approved && current.effective_scope != Some(ApprovalScope::Session) {
            return Ok(session_rejected("approval.session_program.scope_invalid"));
        }
        // The stored grant retains its own TTL/digest; a newly sealed request
        // has a new candidate TTL. Compare structured coverage with the stored
        // digest, not with the fresh candidate's expiry-dependent digest.
        // Include an Approved source for the first consume. A source denied,
        // stale or orphaned can never lend authority to another call.
        let rows = sqlx::query(
            "SELECT g.* FROM approval_grants_v1 g \
             JOIN scoped_approval_requests_v1 source ON source.request_id=g.source_request_id \
             JOIN scoped_approval_requests_v1 current ON current.request_id=?1 \
             WHERE source.owner_id=?2 AND source.owner_id=current.owner_id \
               AND source.project_id IS current.project_id AND source.session_id=current.session_id \
               AND source.lifecycle_state IN ('APPROVED','CONSUMED') \
               AND source.effective_scope='SESSION' AND source.policy_revision=current.policy_revision \
               AND source.tool_descriptor_digest=current.tool_descriptor_digest \
               AND g.grant_state='ACTIVE' ORDER BY g.created_at DESC",
        ).bind(current.request_id.to_string()).bind(actor.user_id().0.to_string())
            .fetch_all(&mut *connection).await?;
        let mut covered = None;
        for row in rows {
            let grant = map_grant_row(row, &store.ttl_policy)?;
            if current.state == ApprovalRequestLifecycle::Approved && grant.source_request_id != current.request_id { continue }
            let mut presented = coverage.clone();
            presented.presented_grant_scope_digest = grant.scope.grant_scope_digest().clone();
            if grant.scope.covers(&presented, command.now, grant.state != ApprovalGrantState::Active) == GrantCoverage::Covered {
                covered = Some(grant);
                break;
            }
        }
        let Some(grant) = covered else { return Ok(session_rejected("approval.session_program.grant_required")) };
        if current.state == ApprovalRequestLifecycle::Pending {
            let changed = sqlx::query(
                "UPDATE scoped_approval_requests_v1 SET lifecycle_state='APPROVED',effective_scope='SESSION',decision_actor=?,decision_note='covered by Session grant',updated_at=? \
                 WHERE request_id=? AND lifecycle_state='PENDING' AND updated_at=?",
            ).bind(actor.user_id().0.to_string()).bind(format_timestamp(command.now)?)
                .bind(current.request_id.to_string()).bind(format_timestamp(current.updated_at)?)
                .execute(&mut *connection).await?;
            anyhow::ensure!(changed.rows_affected()==1, "approval.consume.conflict");
            let sequence = next_approval_sequence(&mut connection, &current.request_id).await?;
            insert_approval_event(&mut connection, &current.request_id, sequence, "APPROVED", command.now).await?;
        }
        let expected_time = if current.state == ApprovalRequestLifecycle::Pending { command.now } else { current.updated_at };
        let changed = sqlx::query(
            "UPDATE scoped_approval_requests_v1 SET lifecycle_state='CONSUMED',updated_at=? \
             WHERE request_id=? AND lifecycle_state='APPROVED' AND effective_scope='SESSION' AND updated_at=?",
        ).bind(format_timestamp(command.now)?).bind(current.request_id.to_string())
            .bind(format_timestamp(expected_time)?).execute(&mut *connection).await?;
        anyhow::ensure!(changed.rows_affected()==1, "approval.consume.conflict");
        sqlx::query("UPDATE approval_grants_v1 SET use_count=use_count+1,updated_at=? WHERE grant_id=? AND grant_state='ACTIVE'")
            .bind(format_timestamp(command.now)?).bind(grant.grant_id.to_string()).execute(&mut *connection).await?;
        let sequence = next_approval_sequence(&mut connection, &current.request_id).await?;
        sqlx::query("INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at) VALUES (?,?,?,'CONSUMED',?,?)")
            .bind(zen_agent_domain::ApprovalAuditEventId::new().to_string())
            .bind(current.request_id.to_string()).bind(sequence)
            .bind(serde_json::json!({"grant_id":grant.grant_id.to_string(),"grant_scope_digest":grant.scope.grant_scope_digest().as_str()}).to_string())
            .bind(format_timestamp(command.now)?).execute(&mut *connection).await?;
        Ok(ConsumePolicyToolOutcome::Consumed(binding))
    }.await;
    let rejected = !matches!(
        &result,
        Ok(ConsumePolicyToolOutcome::Consumed(_)) | Ok(ConsumePolicyToolOutcome::AlreadyConsumed)
    );
    super::team_audit::finish_approval(
        &mut connection,
        result,
        rejected,
        command.trusted_actor.as_ref(),
        &command.request_id,
        "approval.consume_rejected",
    )
    .await
}

fn session_rejected(reason_code: &str) -> ConsumePolicyToolOutcome {
    ConsumePolicyToolOutcome::Rejected {
        reason_code: reason_code.into(),
    }
}

pub(super) async fn consume_prompt_request(
    store: &SqliteApprovalAuthorityStore,
    command: zen_agent_domain::ConsumePolicyToolCommand,
) -> Result<ConsumePromptOutcome> {
    let mut connection = store.pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await?;
    let result = async {
        // A policy binding means this request must go through the sealed
        // replay-input consume path; the prompt path carries no replay input.
        if policy_binding_exists(&mut connection, &command.request_id).await? {
            return Ok(ConsumePromptOutcome::Rejected {
                reason_code: "approval.prompt.binding_present".to_owned(),
            });
        }
        // Only an actual explicit prompt may be consumed through this bindingless
        // path; document/process requests are approved and settled elsewhere.
        let tool_name: Option<String> = sqlx::query_scalar(
            "SELECT tool_name FROM scoped_approval_requests_v1 WHERE request_id = ?",
        )
        .bind(command.request_id.to_string())
        .fetch_optional(&mut *connection)
        .await?;
        if let Some(tool_name) = tool_name {
            if tool_name != "approval.prompt" {
                return Ok(ConsumePromptOutcome::Rejected {
                    reason_code: "approval.prompt.tool_mismatch".to_owned(),
                });
            }
        }
        let outcome = consume_scoped_once(
            &mut connection,
            &command.request_id,
            command.expected_updated_at,
            command.expected_breaker_epoch,
            command.now,
            &store.ttl_policy,
            false,
            command.trusted_actor.as_ref(),
        )
        .await?;
        Ok(match outcome {
            ScopedOnceConsumeOutcome::Consumed => ConsumePromptOutcome::Consumed,
            ScopedOnceConsumeOutcome::AlreadyConsumed => ConsumePromptOutcome::AlreadyConsumed,
            ScopedOnceConsumeOutcome::Expired => ConsumePromptOutcome::Expired,
            ScopedOnceConsumeOutcome::Rejected { reason_code } => ConsumePromptOutcome::Rejected {
                reason_code: reason_code.to_owned(),
            },
        })
    }
    .await;
    let rejected = !matches!(
        &result,
        Ok(ConsumePromptOutcome::Consumed) | Ok(ConsumePromptOutcome::AlreadyConsumed)
    );
    super::team_audit::finish_approval(
        &mut connection,
        result,
        rejected,
        command.trusted_actor.as_ref(),
        &command.request_id,
        "approval.consume_rejected",
    )
    .await
}

pub(super) async fn list_consumed_policy_tool_requests_without_terminal_call(
    store: &SqliteApprovalAuthorityStore,
    limit: usize,
) -> Result<Vec<ScopedApprovalRequestRecord>> {
    validate_recovery_candidate_limit(limit)?;
    // A model turn can pause for another approval after a settled call. The
    // provider id binds the approval to the execution's local UUID. A later
    // pending row alone must never hide an interrupted execution.
    let rows = sqlx::query(
        r#"SELECT r.* FROM scoped_approval_requests_v1 r
         JOIN policy_tool_bindings b ON b.request_id = r.request_id
         JOIN tasks task ON task.task_id = r.task_id
         LEFT JOIN tool_calls t ON t.tool_call_id = r.tool_call_id
         WHERE r.lifecycle_state='CONSUMED'
           AND (t.lifecycle_state IN ('REQUESTED','RUNNING')
                OR task.lifecycle_state IN ('EXECUTING','PLANNED')
                OR (task.lifecycle_state='WAITING_APPROVAL' AND NOT EXISTS (
                    SELECT 1 FROM runtime_events execution
                    JOIN tool_calls settled
                      ON settled.tool_call_id=json_extract(execution.payload_json, '$.tool_call_id')
                    JOIN runtime_events required
                      ON required.session_id=execution.session_id
                     AND required.sequence_no>execution.sequence_no
                     AND required.event_kind='ApprovalRequired'
                    JOIN scoped_approval_requests_v1 later
                      ON later.request_id=json_extract(required.payload_json, '$.approval_request_id')
                    JOIN policy_tool_bindings next_binding ON next_binding.request_id=later.request_id
                    WHERE execution.session_id=r.session_id AND execution.event_kind='ToolCallRequested'
                      AND json_extract(execution.payload_json, '$.task_id')=r.task_id
                      AND json_extract(execution.payload_json, '$.turn_id')=r.turn_id
                      AND json_extract(execution.payload_json, '$.provider_tool_call_id')
                          =json_extract(b.binding_json, '$.provider_tool_call_id')
                      AND settled.session_id=r.session_id AND settled.task_id=r.task_id
                      AND settled.tool_name=r.tool_name AND settled.output_json IS NOT NULL
                      AND settled.lifecycle_state IN ('SUCCEEDED','FAILED','DENIED')
                      AND julianday(settled.created_at)>=julianday(r.updated_at)
                      AND later.lifecycle_state IN ('PENDING','APPROVED')
                      AND later.session_id=r.session_id AND later.task_id=r.task_id AND later.turn_id=r.turn_id
                      AND later.tool_call_id<>r.tool_call_id
                      AND json_extract(required.payload_json, '$.tool_call_id')=later.tool_call_id
                      AND julianday(later.created_at)>=julianday(settled.updated_at)
                )))
         ORDER BY r.updated_at, r.request_id LIMIT ?"#,
    )
    .bind(i64::try_from(limit)?)
    .fetch_all(&store.pool)
    .await?;
    rows.into_iter()
        .map(|row| map_scoped_request_row(row, &store.ttl_policy))
        .collect()
}

pub(super) async fn list_expired_scoped_requests(
    store: &SqliteApprovalAuthorityStore,
    limit: usize,
    now: OffsetDateTime,
) -> Result<Vec<ScopedApprovalRequestRecord>> {
    validate_recovery_candidate_limit(limit)?;
    let rows = sqlx::query(
        "SELECT r.* FROM scoped_approval_requests_v1 r \
         WHERE r.lifecycle_state IN ('PENDING','APPROVED') \
           AND julianday(r.expires_at) <= julianday(?) \
           AND (EXISTS (SELECT 1 FROM policy_tool_bindings b WHERE b.request_id = r.request_id) \
                OR r.tool_name = 'approval.prompt') \
         ORDER BY r.expires_at, r.request_id LIMIT ?",
    )
    .bind(format_timestamp(now)?)
    .bind(i64::try_from(limit)?)
    .fetch_all(&store.pool)
    .await?;
    rows.into_iter()
        .map(|row| map_scoped_request_row(row, &store.ttl_policy))
        .collect()
}

pub(super) async fn list_expired_once_requests_needing_finalization(
    store: &SqliteApprovalAuthorityStore,
    limit: usize,
) -> Result<Vec<ScopedApprovalRequestRecord>> {
    validate_recovery_candidate_limit(limit)?;
    let rows = sqlx::query(
        "SELECT r.* FROM scoped_approval_requests_v1 r \
         JOIN tasks t ON t.task_id = r.task_id \
         WHERE r.lifecycle_state = 'EXPIRED' \
           AND t.lifecycle_state = 'WAITING_APPROVAL' \
           AND (EXISTS (SELECT 1 FROM policy_tool_bindings b WHERE b.request_id = r.request_id) \
                OR r.tool_name = 'approval.prompt') \
         ORDER BY r.expires_at, r.request_id LIMIT ?",
    )
    .bind(i64::try_from(limit)?)
    .fetch_all(&store.pool)
    .await?;
    rows.into_iter()
        .map(|row| map_scoped_request_row(row, &store.ttl_policy))
        .collect()
}

pub(super) async fn policy_binding_exists(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
) -> Result<bool> {
    let exists = sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS(SELECT 1 FROM policy_tool_bindings WHERE request_id = ?)",
    )
    .bind(request_id.to_string())
    .fetch_one(&mut **connection)
    .await?;
    Ok(exists == 1)
}

async fn insert_policy_tool_binding(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
    binding_json: &str,
    created_at: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO policy_tool_bindings(request_id, binding_json, created_at) VALUES (?, ?, ?)",
    )
    .bind(request_id.to_string())
    .bind(binding_json)
    .bind(format_timestamp(created_at)?)
    .execute(&mut **connection)
    .await?;
    Ok(())
}

fn parse_binding(raw: &str) -> Result<PolicyToolReplayInput> {
    let binding: PolicyToolReplayInput =
        serde_json::from_str(raw).context("invalid policy tool replay binding JSON")?;
    binding.validate()?;
    if serde_json::to_string(&binding)? != raw {
        bail!("policy tool replay binding JSON is not canonical");
    }
    Ok(binding)
}
