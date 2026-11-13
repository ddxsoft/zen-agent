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
    if !request.reason_codes.contains(POLICY_TOOL_ONCE_REASON_CODE) {
        bail!("policy tool request requires the policy_tool_once reason code");
    }
    if request.legal_scopes != BTreeSet::from([ApprovalScope::Once])
        || request.candidate_grant_scope_digest.is_some()
        || request.candidate_grant_scope_json.is_some()
    {
        bail!("policy tool request must be Once-only without a candidate grant");
    }
    binding.validate()?;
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
    finish_transaction(&mut connection, result).await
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
    finish_transaction(&mut connection, result).await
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
