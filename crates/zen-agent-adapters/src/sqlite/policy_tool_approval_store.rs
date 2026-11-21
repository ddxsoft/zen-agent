use std::collections::BTreeSet;

use anyhow::{bail, Context, Result};
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_domain::{
    ApprovalRequestLifecycle, ApprovalScope, PolicyToolReplayInput, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, POLICY_TOOL_ONCE_REASON_CODE,
};
use zen_agent_ports::{
    validate_recovery_candidate_limit, ConsumePolicyToolOutcome, ConsumePromptOutcome,
    CreateScopedApprovalOutcome,
};

use super::approval_authority_store::{
    consume_scoped_once, finish_transaction, format_timestamp, insert_approval_event,
    insert_request, map_scoped_request_row, same_request_binding, ScopedOnceConsumeOutcome,
    SqliteApprovalAuthorityStore,
};

pub(super) async fn create_policy_tool_request(
    store: &SqliteApprovalAuthorityStore,
    request: ScopedApprovalRequestRecord,
    binding: PolicyToolReplayInput,
) -> Result<CreateScopedApprovalOutcome> {
    request.validate(&store.ttl_policy)?;
    if request.state != ApprovalRequestLifecycle::Pending
        || request.effective_scope.is_some()
        || request.decision_actor.is_some()
        || request.decision_note.is_some()
        || request.created_at != request.updated_at
    {
        bail!("new policy tool request must be pristine and pending");
    }
    let session_program = request.reason_codes.contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE);
    if !session_program && !request.reason_codes.contains(POLICY_TOOL_ONCE_REASON_CODE) {
        bail!("policy tool request requires the policy_tool_once reason code");
    }
    if !session_program && (request.legal_scopes != BTreeSet::from([ApprovalScope::Once])
        || request.candidate_grant_scope_digest.is_some()
        || request.candidate_grant_scope_json.is_some())
    {
        bail!("policy tool request must be Once-only without a candidate grant");
    }
    binding.validate()?;
    if let Some(continuation) = &binding.continuation {
        continuation.validate_against_request(&request, &binding.input_json)?;
    }
    let route = binding.approval_route(&request.tool_name)?;
    anyhow::ensure!(route == (request.approver_route, request.target_project_id),
        "approval.route_binding_mismatch");
    if session_program {
        zen_agent_domain::validate_session_program_request(&request, &binding, &store.ttl_policy)?;
    }
    if let Some(decision) = &binding.policy_decision {
        anyhow::ensure!(
            decision.tool_name == request.tool_name
                && decision.policy_revision.as_deref() == Some(request.policy_revision.as_str()),
            "approval.policy_tool.policy_binding_mismatch"
        );
    }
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
            let existing_binding: Option<String> =
                sqlx::query_scalar("SELECT binding_json FROM policy_tool_bindings WHERE request_id = ?")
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
    let mut connection = store.pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await?;
    let result = async {
        let outcome = consume_scoped_once(
            &mut connection,
            &command.request_id,
            command.expected_updated_at,
            command.expected_breaker_epoch,
            command.now,
            &store.ttl_policy,
            true,
            command.trusted_actor.as_ref(),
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
    let rejected=!matches!(&result,Ok(ConsumePolicyToolOutcome::Consumed(_)) | Ok(ConsumePolicyToolOutcome::AlreadyConsumed));
    super::team_audit::finish_approval(&mut connection,result,rejected,command.trusted_actor.as_ref(),&command.request_id,"approval.consume_rejected").await
}

pub(super) async fn load_binding(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
) -> Result<PolicyToolReplayInput> {
    let raw: String = sqlx::query_scalar("SELECT binding_json FROM policy_tool_bindings WHERE request_id=?")
        .bind(request_id.to_string()).fetch_one(&mut **connection).await?;
    parse_binding(&raw)
}

/// A separate, narrow R2 transaction. The generic Once consumer remains strict.
pub(super) async fn consume_session_program_request(
    store: &SqliteApprovalAuthorityStore,
    command: zen_agent_domain::ConsumePolicyToolCommand,
    coverage: zen_agent_domain::GrantCoverageRequest,
) -> Result<ConsumePolicyToolOutcome> {
    use super::approval_authority_store::{load_effect_snapshot, map_grant_row, next_approval_sequence};
    use zen_agent_domain::{ApprovalGrantState, AuditBreakerHealth, GrantCoverage};
    let actor = command.trusted_actor.as_ref()
        .ok_or_else(|| anyhow::anyhow!("approval.session_program.actor_required"))?;
    let mut connection = store.pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE").execute(&mut *connection).await?;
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
    let rejected=!matches!(&result,Ok(ConsumePolicyToolOutcome::Consumed(_)) | Ok(ConsumePolicyToolOutcome::AlreadyConsumed));
    super::team_audit::finish_approval(&mut connection,result,rejected,command.trusted_actor.as_ref(),&command.request_id,"approval.consume_rejected").await
}

fn session_rejected(reason_code: &str) -> ConsumePolicyToolOutcome {
    ConsumePolicyToolOutcome::Rejected { reason_code: reason_code.into() }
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
    let rejected=!matches!(&result,Ok(ConsumePromptOutcome::Consumed) | Ok(ConsumePromptOutcome::AlreadyConsumed));
    super::team_audit::finish_approval(&mut connection,result,rejected,command.trusted_actor.as_ref(),&command.request_id,"approval.consume_rejected").await
}

pub(super) async fn list_consumed_policy_tool_requests_without_terminal_call(
    store: &SqliteApprovalAuthorityStore,
    limit: usize,
) -> Result<Vec<ScopedApprovalRequestRecord>> {
    validate_recovery_candidate_limit(limit)?;
    let rows = sqlx::query(
        "SELECT r.* FROM scoped_approval_requests_v1 r \
         JOIN policy_tool_bindings b ON b.request_id = r.request_id \
         JOIN tasks task ON task.task_id = r.task_id \
         LEFT JOIN tool_calls t ON t.tool_call_id = r.tool_call_id \
         WHERE r.lifecycle_state='CONSUMED' \
           AND (t.lifecycle_state IN ('REQUESTED','RUNNING') \
                OR task.lifecycle_state IN ('WAITING_APPROVAL','EXECUTING','PLANNED')) \
         ORDER BY r.updated_at, r.request_id LIMIT ?",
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
