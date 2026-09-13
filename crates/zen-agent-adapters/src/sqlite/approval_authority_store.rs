use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use sqlx::{Row, SqlitePool};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalAuditEventId, ApprovalGrantId, ApprovalGrantRecord, ApprovalGrantState,
    ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy, AuditBreakerHealth,
    AuditBreakerIncidentId, AuditBreakerIncidentRecord, AuditIncidentState, BackendKind,
    ExecutionAuditState, ExecutionIdentity, ExecutionIntentRecord, ExecutionOrigin, GrantCoverage,
    GrantScope, LeaseNonce, LeaseOwnerToken, PreparedEvidenceRecord, RedactedApprovalSummary,
    ScopedApprovalRequestId, ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId,
    MAX_APPROVAL_ACTOR_BYTES, MAX_APPROVAL_NOTE_BYTES, MAX_APPROVAL_REASON_CODE_BYTES,
    MAX_EXACT_RULE_GRANT_TTL_SECONDS, MAX_SESSION_GRANT_TTL_SECONDS,
};
use zen_agent_ports::{
    AdvanceExecutionCommand, AdvanceExecutionOutcome, ApprovalAuthorityStorePort, ApprovalDecision,
    BeginExecutionIntentCommand, BeginExecutionIntentOutcome, BreakerMutationOutcome,
    CreateScopedApprovalOutcome, DecideScopedApprovalCommand, DecideScopedApprovalOutcome,
    EffectAdmissionOutcome, EffectAdmissionSnapshot, GrantRevocationOutcome,
    OpenAuditBreakerCommand, RepairAuditBreakerCommand, ReusableGrantOutcome, ReusableGrantQuery,
    RevokeGrantCommand, TransitionScopedRequestCommand, TransitionScopedRequestOutcome,
};

use super::schema;

const LOCAL_AUDIT_HEALTH_UNKNOWN: u8 = 0;

#[derive(Clone)]
pub struct SqliteApprovalAuthorityStore {
    pub(crate) pool: SqlitePool,
    pub(crate) ttl_policy: ApprovalTtlPolicy,
    pub(crate) local_audit_health: Arc<AtomicU8>,
}

impl SqliteApprovalAuthorityStore {
    #[doc(hidden)]
    pub async fn from_verified_pool_for_test(
        pool: SqlitePool,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Result<Self> {
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await?;
        if foreign_keys != 1 {
            bail!("approval authority requires PRAGMA foreign_keys=1");
        }
        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await?;
        if !journal_mode.eq_ignore_ascii_case("wal") {
            bail!("approval authority requires WAL journal mode");
        }
        schema::apply_v0200_authority_schema(&pool).await?;
        Ok(Self {
            pool,
            ttl_policy,
            local_audit_health: Arc::new(AtomicU8::new(LOCAL_AUDIT_HEALTH_UNKNOWN)),
        })
    }

    #[doc(hidden)]
    pub async fn load_scoped_request_row_for_test(
        &self,
        request_id: &str,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        let row = sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| map_scoped_request_row(row, &self.ttl_policy))
            .transpose()
    }

    #[doc(hidden)]
    pub async fn load_grant_row_for_test(
        &self,
        grant_id: &str,
    ) -> Result<Option<ApprovalGrantRecord>> {
        let row = sqlx::query("SELECT * FROM approval_grants_v1 WHERE grant_id = ?")
            .bind(grant_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| map_grant_row(row, &self.ttl_policy))
            .transpose()
    }

    #[doc(hidden)]
    pub async fn load_execution_intent_row_for_test(
        &self,
        execution_id: &str,
    ) -> Result<Option<ExecutionIntentRecord>> {
        let row = sqlx::query("SELECT * FROM execution_intents_v1 WHERE execution_id = ?")
            .bind(execution_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_execution_intent_row).transpose()
    }

    #[doc(hidden)]
    pub async fn load_incident_row_for_test(
        &self,
        incident_id: &str,
    ) -> Result<Option<AuditBreakerIncidentRecord>> {
        let row = sqlx::query("SELECT * FROM audit_breaker_incidents_v1 WHERE incident_id = ?")
            .bind(incident_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_incident_row).transpose()
    }

    #[doc(hidden)]
    pub async fn load_effect_admission_row_for_test(
        &self,
    ) -> Result<Option<EffectAdmissionSnapshot>> {
        let row = sqlx::query("SELECT * FROM effect_audit_breaker_v1 WHERE singleton = 1")
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| map_effect_admission_row(row, 0)).transpose()
    }

    #[doc(hidden)]
    pub fn local_audit_health_for_test(&self) -> u8 {
        self.local_audit_health.load(Ordering::Acquire)
    }
}

#[async_trait]
impl ApprovalAuthorityStorePort for SqliteApprovalAuthorityStore {
    async fn create_scoped_request(
        &self,
        request: ScopedApprovalRequestRecord,
    ) -> Result<CreateScopedApprovalOutcome> {
        request.validate(&self.ttl_policy)?;
        if request.state != ApprovalRequestLifecycle::Pending
            || request.effective_scope.is_some()
            || request.decision_actor.is_some()
            || request.decision_note.is_some()
            || request.created_at != request.updated_at
        {
            bail!("new scoped approval request must be pristine and pending");
        }
        let mut connection = self.pool.acquire().await?;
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
                let existing = map_scoped_request_row(row, &self.ttl_policy)?;
                return Ok(if same_request_binding(&existing, &request) {
                    CreateScopedApprovalOutcome::Duplicate(existing)
                } else {
                    CreateScopedApprovalOutcome::Conflict
                });
            }
            insert_request(&mut connection, &request).await?;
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

    async fn get_scoped_request(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        let row = sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
            .bind(request_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| map_scoped_request_row(row, &self.ttl_policy))
            .transpose()
    }

    async fn decide_scoped_request(
        &self,
        command: DecideScopedApprovalCommand,
    ) -> Result<DecideScopedApprovalOutcome> {
        validate_operator_text("decision actor", &command.actor, MAX_APPROVAL_ACTOR_BYTES)?;
        validate_operator_text("decision note", &command.note, MAX_APPROVAL_NOTE_BYTES)?;
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = async {
            let Some(row) =
                sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
                    .bind(command.request_id.to_string())
                    .fetch_optional(&mut *connection)
                    .await?
            else {
                return Ok(DecideScopedApprovalOutcome::ScopeUnavailable);
            };
            let current = map_scoped_request_row(row, &command.ttl_policy)?;
            if current.state != ApprovalRequestLifecycle::Pending {
                return Ok(DecideScopedApprovalOutcome::AlreadyResolved(current));
            }
            if current.updated_at != command.expected_updated_at {
                return Ok(DecideScopedApprovalOutcome::Conflict);
            }
            if command.now >= current.expires_at {
                update_request_decision(
                    &mut connection,
                    &current.request_id,
                    ApprovalRequestLifecycle::Expired,
                    None,
                    None,
                    None,
                    command.now,
                )
                .await?;
                let sequence = next_approval_sequence(&mut connection, &current.request_id).await?;
                insert_approval_event(
                    &mut connection,
                    &current.request_id,
                    sequence,
                    "EXPIRED",
                    command.now,
                )
                .await?;
                let row = load_request_row(&mut connection, &current.request_id).await?;
                return Ok(DecideScopedApprovalOutcome::Expired(
                    map_scoped_request_row(row, &command.ttl_policy)?,
                ));
            }
            let next_state;
            let effective_scope;
            let event_kind;
            match command.decision {
                ApprovalDecision::Deny => {
                    next_state = ApprovalRequestLifecycle::Denied;
                    effective_scope = None;
                    event_kind = "DENIED";
                }
                ApprovalDecision::Approve => {
                    let selected = if current.legal_scopes.contains(&current.requested_scope) {
                        Some(current.requested_scope)
                    } else if current.legal_scopes.contains(&ApprovalScope::Once) {
                        Some(ApprovalScope::Once)
                    } else {
                        None
                    };
                    let Some(selected) = selected else {
                        return Ok(DecideScopedApprovalOutcome::ScopeUnavailable);
                    };
                    if selected != ApprovalScope::Once {
                        let json = current
                            .candidate_grant_scope_json
                            .as_deref()
                            .context("reusable approval candidate is unavailable")?;
                        let scope = GrantScope::from_persistence_json(
                            json,
                            current.created_at,
                            &command.ttl_policy,
                        )?;
                        if scope.scope() != selected {
                            return Ok(DecideScopedApprovalOutcome::ScopeUnavailable);
                        }
                        insert_grant(&mut connection, &current, &scope, json, command.now).await?;
                    }
                    next_state = ApprovalRequestLifecycle::Approved;
                    effective_scope = Some(selected);
                    event_kind = "APPROVED";
                }
            }
            update_request_decision(
                &mut connection,
                &current.request_id,
                next_state,
                effective_scope,
                Some(&command.actor),
                Some(&command.note),
                command.now,
            )
            .await?;
            let sequence = next_approval_sequence(&mut connection, &current.request_id).await?;
            insert_approval_event(
                &mut connection,
                &current.request_id,
                sequence,
                event_kind,
                command.now,
            )
            .await?;
            let row = load_request_row(&mut connection, &current.request_id).await?;
            Ok(DecideScopedApprovalOutcome::Resolved(
                map_scoped_request_row(row, &command.ttl_policy)?,
            ))
        }
        .await;
        finish_transaction(&mut connection, result).await
    }

    async fn transition_scoped_request(
        &self,
        command: TransitionScopedRequestCommand,
    ) -> Result<TransitionScopedRequestOutcome> {
        validate_operator_text(
            "transition reason code",
            &command.reason_code,
            MAX_APPROVAL_REASON_CODE_BYTES,
        )?;
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = async {
            let row = load_request_row(&mut connection, &command.request_id).await?;
            let current = map_scoped_request_row(row, &self.ttl_policy)?;
            if current.state == command.next_state {
                return Ok(TransitionScopedRequestOutcome::AlreadyApplied(current));
            }
            if current.state != command.expected_state
                || current.updated_at != command.expected_updated_at
            {
                return Ok(TransitionScopedRequestOutcome::Conflict);
            }
            if command.next_state == ApprovalRequestLifecycle::Consumed {
                return Ok(TransitionScopedRequestOutcome::IllegalTransition);
            }
            if !current.state.can_transition_to(command.next_state) {
                return Ok(TransitionScopedRequestOutcome::IllegalTransition);
            }
            sqlx::query("UPDATE scoped_approval_requests_v1 SET lifecycle_state=?, updated_at=? WHERE request_id=?")
                .bind(request_state_label(command.next_state))
                .bind(format_timestamp(command.now)?)
                .bind(command.request_id.to_string())
                .execute(&mut *connection)
                .await?;
            let sequence = next_approval_sequence(&mut connection, &command.request_id).await?;
            insert_approval_event(
                &mut connection,
                &command.request_id,
                sequence,
                request_event_label(command.next_state)?,
                command.now,
            )
            .await?;
            let row = load_request_row(&mut connection, &command.request_id).await?;
            Ok(TransitionScopedRequestOutcome::Transitioned(
                map_scoped_request_row(row, &self.ttl_policy)?,
            ))
        }
        .await;
        finish_transaction(&mut connection, result).await
    }

    async fn find_reusable_grant(&self, query: ReusableGrantQuery) -> Result<ReusableGrantOutcome> {
        if query.coverage.presented_grant_scope_digest != query.grant_scope_digest {
            return Ok(ReusableGrantOutcome::DigestMismatch);
        }
        let rows = sqlx::query(
            "SELECT * FROM approval_grants_v1 WHERE grant_scope_digest=? ORDER BY created_at DESC, grant_id DESC LIMIT 32",
        )
        .bind(query.grant_scope_digest.as_str())
        .fetch_all(&self.pool)
        .await?;
        if rows.is_empty() {
            return Ok(ReusableGrantOutcome::NotFound);
        }
        let mut last_outcome = ReusableGrantOutcome::NotFound;
        for row in rows {
            let grant_id: String = row.try_get("grant_id")?;
            let grant = match map_grant_row(row, &query.ttl_policy) {
                Ok(grant) => grant,
                Err(current_error) => {
                    let hard_policy = ApprovalTtlPolicy::new(
                        600,
                        MAX_SESSION_GRANT_TTL_SECONDS,
                        MAX_EXACT_RULE_GRANT_TTL_SECONDS,
                    )?;
                    let hard_row = sqlx::query("SELECT * FROM approval_grants_v1 WHERE grant_id=?")
                        .bind(&grant_id)
                        .fetch_one(&self.pool)
                        .await?;
                    if map_grant_row(hard_row, &hard_policy).is_ok() {
                        sqlx::query("UPDATE approval_grants_v1 SET grant_state='EXPIRED', updated_at=? WHERE grant_id=? AND grant_state='ACTIVE'")
                            .bind(format_timestamp(query.now)?)
                            .bind(&grant_id)
                            .execute(&self.pool)
                            .await?;
                        last_outcome = ReusableGrantOutcome::Expired;
                        continue;
                    }
                    return Err(current_error);
                }
            };
            if grant.state == ApprovalGrantState::Revoked {
                last_outcome = ReusableGrantOutcome::Revoked;
                continue;
            }
            if grant.state == ApprovalGrantState::Expired || query.now >= grant.scope.expires_at() {
                sqlx::query("UPDATE approval_grants_v1 SET grant_state='EXPIRED', updated_at=? WHERE grant_id=? AND grant_state='ACTIVE'")
                    .bind(format_timestamp(query.now)?)
                    .bind(grant.grant_id.to_string())
                    .execute(&self.pool)
                    .await?;
                last_outcome = ReusableGrantOutcome::Expired;
                continue;
            }
            last_outcome = match grant.scope.covers(&query.coverage, query.now, false) {
                GrantCoverage::Covered => return Ok(ReusableGrantOutcome::Covered(grant)),
                GrantCoverage::Expired => ReusableGrantOutcome::Expired,
                GrantCoverage::Revoked => ReusableGrantOutcome::Revoked,
                GrantCoverage::DigestMismatch => ReusableGrantOutcome::DigestMismatch,
                GrantCoverage::StructuredScopeMismatch => {
                    ReusableGrantOutcome::StructuredScopeMismatch
                }
                GrantCoverage::AuthorityWidening => ReusableGrantOutcome::AuthorityWidening,
            };
        }
        Ok(last_outcome)
    }

    async fn revoke_grant(&self, command: RevokeGrantCommand) -> Result<GrantRevocationOutcome> {
        validate_operator_text("revocation actor", &command.actor, MAX_APPROVAL_ACTOR_BYTES)?;
        validate_operator_text("revocation note", &command.note, MAX_APPROVAL_NOTE_BYTES)?;
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = async {
            let Some(row) = sqlx::query("SELECT * FROM approval_grants_v1 WHERE grant_id=?")
                .bind(command.grant_id.to_string())
                .fetch_optional(&mut *connection)
                .await?
            else {
                return Ok(GrantRevocationOutcome::Conflict);
            };
            let grant = map_grant_row(row, &self.ttl_policy)?;
            if grant.state == ApprovalGrantState::Revoked {
                return Ok(GrantRevocationOutcome::AlreadyRevoked(grant));
            }
            if grant.state == ApprovalGrantState::Expired || command.now >= grant.scope.expires_at()
            {
                sqlx::query("UPDATE approval_grants_v1 SET grant_state='EXPIRED', updated_at=? WHERE grant_id=? AND grant_state='ACTIVE'")
                    .bind(format_timestamp(command.now)?)
                    .bind(command.grant_id.to_string())
                    .execute(&mut *connection)
                    .await?;
                let row = sqlx::query("SELECT * FROM approval_grants_v1 WHERE grant_id=?")
                    .bind(command.grant_id.to_string())
                    .fetch_one(&mut *connection)
                    .await?;
                return Ok(GrantRevocationOutcome::Expired(map_grant_row(
                    row,
                    &self.ttl_policy,
                )?));
            }
            if grant.updated_at != command.expected_updated_at {
                return Ok(GrantRevocationOutcome::Conflict);
            }
            let updated = sqlx::query("UPDATE approval_grants_v1 SET grant_state='REVOKED', revoked_at=?, revocation_actor=?, revocation_note=?, updated_at=? WHERE grant_id=? AND grant_state='ACTIVE' AND updated_at=?")
                .bind(format_timestamp(command.now)?)
                .bind(&command.actor)
                .bind(&command.note)
                .bind(format_timestamp(command.now)?)
                .bind(command.grant_id.to_string())
                .bind(format_timestamp(command.expected_updated_at)?)
                .execute(&mut *connection)
                .await?;
            if updated.rows_affected() != 1 {
                return Ok(GrantRevocationOutcome::Conflict);
            }
            let sequence =
                next_approval_sequence(&mut connection, &grant.source_request_id).await?;
            insert_approval_event(
                &mut connection,
                &grant.source_request_id,
                sequence,
                "GRANT_REVOKED",
                command.now,
            )
            .await?;
            let row = sqlx::query("SELECT * FROM approval_grants_v1 WHERE grant_id=?")
                .bind(command.grant_id.to_string())
                .fetch_one(&mut *connection)
                .await?;
            Ok(GrantRevocationOutcome::Revoked(map_grant_row(
                row,
                &self.ttl_policy,
            )?))
        }
        .await;
        finish_transaction(&mut connection, result).await
    }

    async fn begin_execution_intent(
        &self,
        _command: BeginExecutionIntentCommand,
    ) -> Result<BeginExecutionIntentOutcome> {
        bail!("approval execution intent is not implemented")
    }

    async fn get_execution_intent(
        &self,
        _execution_id: &ExecutionIdentity,
    ) -> Result<Option<ExecutionIntentRecord>> {
        bail!("approval execution intent is not implemented")
    }

    async fn advance_execution(
        &self,
        _command: AdvanceExecutionCommand,
    ) -> Result<AdvanceExecutionOutcome> {
        bail!("approval execution lifecycle is not implemented")
    }

    async fn list_recovery_candidates(&self, _limit: usize) -> Result<Vec<ExecutionIntentRecord>> {
        bail!("approval execution recovery is not implemented")
    }

    async fn load_effect_admission(&self) -> Result<EffectAdmissionSnapshot> {
        bail!("approval audit breaker is not implemented")
    }

    async fn verify_startup_audit_health(
        &self,
        _expected_epoch: u64,
        _now: OffsetDateTime,
    ) -> Result<BreakerMutationOutcome> {
        bail!("approval audit breaker is not implemented")
    }

    async fn check_effect_admission(
        &self,
        _expected_epoch: u64,
        _now: OffsetDateTime,
    ) -> Result<EffectAdmissionOutcome> {
        bail!("approval audit breaker is not implemented")
    }

    async fn open_audit_breaker(
        &self,
        _command: OpenAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome> {
        bail!("approval audit breaker is not implemented")
    }

    async fn repair_audit_breaker(
        &self,
        _command: RepairAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome> {
        bail!("approval audit breaker is not implemented")
    }
}

async fn finish_transaction<T>(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    result: Result<T>,
) -> Result<T> {
    match result {
        Ok(value) => {
            sqlx::query("COMMIT").execute(&mut **connection).await?;
            Ok(value)
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut **connection).await;
            Err(error)
        }
    }
}

async fn insert_request(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request: &ScopedApprovalRequestRecord,
) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO scoped_approval_requests_v1(
            request_id, requested_execution_id, task_id, session_id, turn_id, tool_call_id,
            origin, operator_routing_identity, tool_name, tool_descriptor_digest,
            risk_classes_json, reason_codes_json, redacted_summary_json, backend_kind,
            execution_plan_digest, candidate_grant_scope_digest, candidate_grant_scope_json,
            requested_scope, legal_scopes_json, effective_scope, policy_revision,
            lifecycle_state, expires_at, decision_actor, decision_note, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(request.request_id.to_string())
    .bind(request.requested_execution_id.to_string())
    .bind(request.task_id.0.to_string())
    .bind(request.session_id.0.to_string())
    .bind(&request.turn_id)
    .bind(&request.tool_call_id)
    .bind(origin_label(request.origin))
    .bind(&request.operator_routing_identity)
    .bind(&request.tool_name)
    .bind(request.tool_descriptor_digest.as_str())
    .bind(serde_json::to_string(&request.risk_classes)?)
    .bind(serde_json::to_string(&request.reason_codes)?)
    .bind(serde_json::to_string(&request.summary)?)
    .bind(backend_label(request.backend))
    .bind(request.execution_plan_digest.as_str())
    .bind(
        request
            .candidate_grant_scope_digest
            .as_ref()
            .map(SecurityDigest::as_str),
    )
    .bind(request.candidate_grant_scope_json.as_deref())
    .bind(scope_label(request.requested_scope))
    .bind(serde_json::to_string(&request.legal_scopes)?)
    .bind(request.effective_scope.map(scope_label))
    .bind(&request.policy_revision)
    .bind(request_state_label(request.state))
    .bind(format_timestamp(request.expires_at)?)
    .bind(request.decision_actor.as_deref())
    .bind(request.decision_note.as_deref())
    .bind(format_timestamp(request.created_at)?)
    .bind(format_timestamp(request.updated_at)?)
    .execute(&mut **connection)
    .await?;
    Ok(())
}

async fn insert_approval_event(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
    sequence_no: i64,
    event_kind: &str,
    recorded_at: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO approval_audit_events_v1(audit_event_id, request_id, sequence_no, event_kind, redacted_payload_json, recorded_at) VALUES (?, ?, ?, ?, '{}', ?)",
    )
    .bind(ApprovalAuditEventId::new().to_string())
    .bind(request_id.to_string())
    .bind(sequence_no)
    .bind(event_kind)
    .bind(format_timestamp(recorded_at)?)
    .execute(&mut **connection)
    .await?;
    Ok(())
}

async fn next_approval_sequence(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
) -> Result<i64> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT COALESCE(MAX(sequence_no), -1) + 1 FROM approval_audit_events_v1 WHERE request_id = ?",
    )
    .bind(request_id.to_string())
    .fetch_one(&mut **connection)
    .await?)
}

async fn load_request_row(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
) -> Result<sqlx::sqlite::SqliteRow> {
    sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
        .bind(request_id.to_string())
        .fetch_one(&mut **connection)
        .await
        .map_err(Into::into)
}

async fn update_request_decision(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
    state: ApprovalRequestLifecycle,
    effective_scope: Option<ApprovalScope>,
    actor: Option<&str>,
    note: Option<&str>,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query("UPDATE scoped_approval_requests_v1 SET lifecycle_state=?, effective_scope=?, decision_actor=?, decision_note=?, updated_at=? WHERE request_id=?")
        .bind(request_state_label(state))
        .bind(effective_scope.map(scope_label))
        .bind(actor)
        .bind(note)
        .bind(format_timestamp(now)?)
        .bind(request_id.to_string())
        .execute(&mut **connection)
        .await?;
    Ok(())
}

async fn insert_grant(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request: &ScopedApprovalRequestRecord,
    scope: &GrantScope,
    canonical_scope_json: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO approval_grants_v1(
            grant_id, source_request_id, grant_scope_digest, canonical_scope_json, grant_state,
            use_count, expires_at, revoked_at, revocation_actor, revocation_note, created_at, updated_at
        ) VALUES (?, ?, ?, ?, 'ACTIVE', 0, ?, NULL, NULL, NULL, ?, ?)"#,
    )
    .bind(ApprovalGrantId::new().to_string())
    .bind(request.request_id.to_string())
    .bind(scope.grant_scope_digest().as_str())
    .bind(canonical_scope_json)
    .bind(format_timestamp(scope.expires_at())?)
    .bind(format_timestamp(now)?)
    .bind(format_timestamp(now)?)
    .execute(&mut **connection)
    .await?;
    Ok(())
}

fn same_request_binding(
    existing: &ScopedApprovalRequestRecord,
    request: &ScopedApprovalRequestRecord,
) -> bool {
    existing.request_id == request.request_id
        && existing.requested_execution_id == request.requested_execution_id
        && existing.task_id == request.task_id
        && existing.session_id == request.session_id
        && existing.turn_id == request.turn_id
        && existing.tool_call_id == request.tool_call_id
        && existing.origin == request.origin
        && existing.operator_routing_identity == request.operator_routing_identity
        && existing.tool_name == request.tool_name
        && existing.tool_descriptor_digest == request.tool_descriptor_digest
        && existing.risk_classes == request.risk_classes
        && existing.reason_codes == request.reason_codes
        && existing.summary == request.summary
        && existing.backend == request.backend
        && existing.execution_plan_digest == request.execution_plan_digest
        && existing.candidate_grant_scope_digest == request.candidate_grant_scope_digest
        && existing.candidate_grant_scope_json == request.candidate_grant_scope_json
        && existing.requested_scope == request.requested_scope
        && existing.legal_scopes == request.legal_scopes
        && existing.policy_revision == request.policy_revision
        && existing.expires_at == request.expires_at
        && existing.created_at == request.created_at
}

fn validate_operator_text(label: &str, value: &str, max_bytes: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max_bytes
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        bail!("{label} must be trimmed, control-free, and 1..={max_bytes} bytes");
    }
    Ok(())
}

fn format_timestamp(value: OffsetDateTime) -> Result<String> {
    Ok(value.format(&Rfc3339)?)
}

fn scope_label(value: ApprovalScope) -> &'static str {
    match value {
        ApprovalScope::Once => "ONCE",
        ApprovalScope::Session => "SESSION",
        ApprovalScope::ExactRule => "EXACT_RULE",
    }
}

fn request_state_label(value: ApprovalRequestLifecycle) -> &'static str {
    match value {
        ApprovalRequestLifecycle::Pending => "PENDING",
        ApprovalRequestLifecycle::Approved => "APPROVED",
        ApprovalRequestLifecycle::Denied => "DENIED",
        ApprovalRequestLifecycle::Expired => "EXPIRED",
        ApprovalRequestLifecycle::Stale => "STALE",
        ApprovalRequestLifecycle::Orphaned => "ORPHANED",
        ApprovalRequestLifecycle::Consumed => "CONSUMED",
    }
}

fn request_event_label(value: ApprovalRequestLifecycle) -> Result<&'static str> {
    match value {
        ApprovalRequestLifecycle::Approved => Ok("APPROVED"),
        ApprovalRequestLifecycle::Denied => Ok("DENIED"),
        ApprovalRequestLifecycle::Expired => Ok("EXPIRED"),
        ApprovalRequestLifecycle::Stale => Ok("STALE"),
        ApprovalRequestLifecycle::Orphaned => Ok("ORPHANED"),
        ApprovalRequestLifecycle::Consumed => Ok("CONSUMED"),
        ApprovalRequestLifecycle::Pending => bail!("pending is not a transition event"),
    }
}

fn origin_label(value: ExecutionOrigin) -> &'static str {
    match value {
        ExecutionOrigin::LocalInteractive => "LOCAL_INTERACTIVE",
        ExecutionOrigin::Acp => "ACP",
        ExecutionOrigin::Channel => "CHANNEL",
        ExecutionOrigin::Scheduler => "SCHEDULER",
        ExecutionOrigin::LocalExecutable => "LOCAL_EXECUTABLE",
        ExecutionOrigin::McpStdio => "MCP_STDIO",
        ExecutionOrigin::RemoteHttp => "REMOTE_HTTP",
        ExecutionOrigin::RemoteSse => "REMOTE_SSE",
    }
}

fn backend_label(value: BackendKind) -> &'static str {
    match value {
        BackendKind::BrokeredInProcess => "BROKERED_IN_PROCESS",
        BackendKind::RemoteEgress => "REMOTE_EGRESS",
        BackendKind::Docker => "DOCKER",
        BackendKind::WindowsNative => "WINDOWS_NATIVE",
        BackendKind::LinuxNative => "LINUX_NATIVE",
        BackendKind::HostElevated => "HOST_ELEVATED",
    }
}

pub(crate) fn map_scoped_request_row(
    row: sqlx::sqlite::SqliteRow,
    ttl_policy: &ApprovalTtlPolicy,
) -> Result<ScopedApprovalRequestRecord> {
    let summary_json = row.try_get::<String, _>("redacted_summary_json")?;
    let summary_wire: RedactedApprovalSummary = canonical_json(&summary_json, "approval summary")?;
    let summary = RedactedApprovalSummary::new(
        summary_wire.safe_action,
        summary_wire.argument_shape_json,
        summary_wire.mount_summary_json,
        summary_wire.network_summary_json,
        summary_wire.resource_summary_json,
        summary_wire.environment_names_json,
    )?;
    let record = ScopedApprovalRequestRecord {
        request_id: ScopedApprovalRequestId::parse(row.try_get::<&str, _>("request_id")?)?,
        requested_execution_id: ExecutionIdentity::parse(
            row.try_get::<&str, _>("requested_execution_id")?,
        )?,
        task_id: TaskId(parse_uuid(
            row.try_get::<&str, _>("task_id")?,
            "task identity",
        )?),
        session_id: SessionId(parse_uuid(
            row.try_get::<&str, _>("session_id")?,
            "session identity",
        )?),
        turn_id: row.try_get("turn_id")?,
        tool_call_id: row.try_get("tool_call_id")?,
        origin: parse_origin(row.try_get::<&str, _>("origin")?)?,
        operator_routing_identity: row.try_get("operator_routing_identity")?,
        tool_name: row.try_get("tool_name")?,
        tool_descriptor_digest: parse_digest(&row, "tool_descriptor_digest")?,
        risk_classes: canonical_json(row.try_get::<&str, _>("risk_classes_json")?, "risk classes")?,
        reason_codes: canonical_json(row.try_get::<&str, _>("reason_codes_json")?, "reason codes")?,
        summary,
        backend: parse_backend(row.try_get::<&str, _>("backend_kind")?)?,
        execution_plan_digest: parse_digest(&row, "execution_plan_digest")?,
        candidate_grant_scope_digest: optional_digest(&row, "candidate_grant_scope_digest")?,
        candidate_grant_scope_json: row.try_get("candidate_grant_scope_json")?,
        requested_scope: parse_scope(row.try_get::<&str, _>("requested_scope")?)?,
        legal_scopes: canonical_json(row.try_get::<&str, _>("legal_scopes_json")?, "legal scopes")?,
        effective_scope: row
            .try_get::<Option<String>, _>("effective_scope")?
            .map(|value| parse_scope(&value))
            .transpose()?,
        policy_revision: row.try_get("policy_revision")?,
        state: parse_request_state(row.try_get::<&str, _>("lifecycle_state")?)?,
        expires_at: parse_timestamp(row.try_get::<&str, _>("expires_at")?)?,
        decision_actor: row.try_get("decision_actor")?,
        decision_note: row.try_get("decision_note")?,
        created_at: parse_timestamp(row.try_get::<&str, _>("created_at")?)?,
        updated_at: parse_timestamp(row.try_get::<&str, _>("updated_at")?)?,
    };
    if let Some(candidate_json) = &record.candidate_grant_scope_json {
        let restored =
            GrantScope::from_persistence_json(candidate_json, record.created_at, ttl_policy)?;
        if restored.to_persistence_json()? != *candidate_json {
            bail!("candidate grant scope JSON is not canonical");
        }
    }
    record.validate(ttl_policy)?;
    Ok(record)
}

pub(crate) fn map_grant_row(
    row: sqlx::sqlite::SqliteRow,
    ttl_policy: &ApprovalTtlPolicy,
) -> Result<ApprovalGrantRecord> {
    let created_at = parse_timestamp(row.try_get::<&str, _>("created_at")?)?;
    let updated_at = parse_timestamp(row.try_get::<&str, _>("updated_at")?)?;
    if created_at > updated_at {
        bail!("grant timestamps are invalid");
    }
    let canonical_scope_json: String = row.try_get("canonical_scope_json")?;
    let scope = GrantScope::from_persistence_json(&canonical_scope_json, created_at, ttl_policy)?;
    if scope.to_persistence_json()? != canonical_scope_json {
        bail!("grant scope JSON is not canonical");
    }
    let dedicated_digest = parse_digest(&row, "grant_scope_digest")?;
    if scope.grant_scope_digest() != &dedicated_digest {
        bail!("grant scope digest column mismatch");
    }
    let expires_at = parse_timestamp(row.try_get::<&str, _>("expires_at")?)?;
    if scope.expires_at() != expires_at {
        bail!("grant expiry column mismatch");
    }
    let state = parse_grant_state(row.try_get::<&str, _>("grant_state")?)?;
    let revoked_at = optional_timestamp(&row, "revoked_at")?;
    let revocation_actor: Option<String> = row.try_get("revocation_actor")?;
    let revocation_note: Option<String> = row.try_get("revocation_note")?;
    validate_optional_text(
        "revocation actor",
        revocation_actor.as_deref(),
        MAX_APPROVAL_ACTOR_BYTES,
    )?;
    validate_optional_text(
        "revocation note",
        revocation_note.as_deref(),
        MAX_APPROVAL_NOTE_BYTES,
    )?;
    if (state == ApprovalGrantState::Revoked)
        != (revoked_at.is_some() && revocation_actor.is_some() && revocation_note.is_some())
    {
        bail!("grant revocation fields do not match state");
    }
    Ok(ApprovalGrantRecord {
        grant_id: ApprovalGrantId::parse(row.try_get::<&str, _>("grant_id")?)?,
        source_request_id: ScopedApprovalRequestId::parse(
            row.try_get::<&str, _>("source_request_id")?,
        )?,
        scope,
        state,
        use_count: nonnegative_u64(&row, "use_count")?,
        revoked_at,
        revocation_actor,
        revocation_note,
        created_at,
        updated_at,
    })
}

pub(crate) fn map_execution_intent_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<ExecutionIntentRecord> {
    let prepared_bytes: Option<Vec<u8>> = row.try_get("prepared_evidence_bytes")?;
    let prepared_digest = optional_digest(&row, "prepared_evidence_digest")?;
    let prepared_evidence = match (prepared_bytes, prepared_digest) {
        (None, None) => None,
        (Some(bytes), Some(digest)) => Some(PreparedEvidenceRecord::from_persisted_parts(
            bytes, &digest,
        )?),
        _ => bail!("prepared evidence bytes and digest must be present together"),
    };
    let grant_id = row
        .try_get::<Option<String>, _>("grant_id")?
        .map(|value| ApprovalGrantId::parse(&value))
        .transpose()?;
    let grant_scope_digest = optional_digest(&row, "grant_scope_digest")?;
    if grant_id.is_some() != grant_scope_digest.is_some() {
        bail!("execution grant identity and digest must be present together");
    }
    let state = parse_execution_state(row.try_get::<&str, _>("lifecycle_state")?)?;
    let created_at = parse_timestamp(row.try_get::<&str, _>("created_at")?)?;
    let updated_at = parse_timestamp(row.try_get::<&str, _>("updated_at")?)?;
    if created_at > updated_at {
        bail!("execution timestamps are invalid");
    }
    let final_reason_code: Option<String> = row.try_get("final_reason_code")?;
    validate_optional_text(
        "final reason code",
        final_reason_code.as_deref(),
        MAX_APPROVAL_REASON_CODE_BYTES,
    )?;
    if final_reason_code.is_some() && !state.is_terminal() {
        bail!("nonterminal execution cannot have a final reason code");
    }
    Ok(ExecutionIntentRecord {
        execution_id: ExecutionIdentity::parse(row.try_get::<&str, _>("execution_id")?)?,
        request_id: ScopedApprovalRequestId::parse(row.try_get::<&str, _>("request_id")?)?,
        grant_id,
        execution_plan_digest: parse_digest(&row, "execution_plan_digest")?,
        grant_scope_digest,
        state,
        state_revision: nonnegative_u64(&row, "state_revision")?,
        lease_nonce: LeaseNonce::parse(row.try_get::<String, _>("lease_nonce")?)?,
        owner_token: LeaseOwnerToken::parse(row.try_get::<String, _>("owner_token_secret")?)?,
        prepared_evidence,
        activation_attempted_at: optional_timestamp(&row, "activation_attempted_at")?,
        final_reason_code,
        created_at,
        updated_at,
    })
}

pub(crate) fn map_incident_row(row: sqlx::sqlite::SqliteRow) -> Result<AuditBreakerIncidentRecord> {
    let attempted_terminal_state =
        parse_execution_state(row.try_get::<&str, _>("attempted_terminal_state")?)?;
    if !attempted_terminal_state.is_terminal() {
        bail!("audit incident attempted state must be terminal");
    }
    let state = parse_incident_state(row.try_get::<&str, _>("incident_state")?)?;
    let resolved_at = optional_timestamp(&row, "resolved_at")?;
    let resolution_actor: Option<String> = row.try_get("resolution_actor")?;
    let resolution_note: Option<String> = row.try_get("resolution_note")?;
    let reason_code: String = row.try_get("reason_code")?;
    validate_text(
        "audit incident reason code",
        &reason_code,
        MAX_APPROVAL_REASON_CODE_BYTES,
    )?;
    validate_optional_text(
        "resolution actor",
        resolution_actor.as_deref(),
        MAX_APPROVAL_ACTOR_BYTES,
    )?;
    validate_optional_text(
        "resolution note",
        resolution_note.as_deref(),
        MAX_APPROVAL_NOTE_BYTES,
    )?;
    if (state == AuditIncidentState::Resolved)
        != (resolved_at.is_some() && resolution_actor.is_some() && resolution_note.is_some())
    {
        bail!("audit incident resolution fields do not match state");
    }
    Ok(AuditBreakerIncidentRecord {
        incident_id: AuditBreakerIncidentId::parse(row.try_get::<&str, _>("incident_id")?)?,
        execution_id: ExecutionIdentity::parse(row.try_get::<&str, _>("execution_id")?)?,
        attempted_terminal_state,
        reason_code,
        state,
        created_at: parse_timestamp(row.try_get::<&str, _>("created_at")?)?,
        resolved_at,
        resolution_actor,
        resolution_note,
    })
}

pub(crate) fn map_effect_admission_row(
    row: sqlx::sqlite::SqliteRow,
    unresolved_incidents: u64,
) -> Result<EffectAdmissionSnapshot> {
    let reason_code: Option<String> = row.try_get("reason_code")?;
    validate_optional_text(
        "audit breaker reason code",
        reason_code.as_deref(),
        MAX_APPROVAL_REASON_CODE_BYTES,
    )?;
    Ok(EffectAdmissionSnapshot {
        health: parse_breaker_health(row.try_get::<&str, _>("breaker_state")?)?,
        epoch: nonnegative_u64(&row, "epoch")?,
        unresolved_incidents,
        reason_code,
        updated_at: parse_timestamp(row.try_get::<&str, _>("updated_at")?)?,
    })
}

fn canonical_json<T>(value: &str, label: &str) -> Result<T>
where
    T: serde::de::DeserializeOwned + serde::Serialize,
{
    let parsed =
        serde_json::from_str::<T>(value).with_context(|| format!("invalid {label} JSON"))?;
    if serde_json::to_string(&parsed)? != value {
        bail!("{label} JSON is not canonical");
    }
    Ok(parsed)
}

fn validate_text(label: &str, value: &str, max_bytes: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max_bytes
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        bail!("{label} must be trimmed, control-free, and 1..={max_bytes} bytes");
    }
    Ok(())
}

fn validate_optional_text(label: &str, value: Option<&str>, max_bytes: usize) -> Result<()> {
    if let Some(value) = value {
        validate_text(label, value, max_bytes)?;
    }
    Ok(())
}

fn parse_uuid(value: &str, label: &str) -> Result<Uuid> {
    let parsed = Uuid::parse_str(value).with_context(|| format!("invalid {label} UUID"))?;
    if parsed.hyphenated().to_string() != value {
        bail!("{label} must be a lowercase hyphenated UUID");
    }
    Ok(parsed)
}

fn parse_digest(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<SecurityDigest> {
    SecurityDigest::parse(row.try_get::<String, _>(column)?)
}

fn optional_digest(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<Option<SecurityDigest>> {
    row.try_get::<Option<String>, _>(column)?
        .map(SecurityDigest::parse)
        .transpose()
}

fn parse_timestamp(value: &str) -> Result<OffsetDateTime> {
    let parsed = OffsetDateTime::parse(value, &Rfc3339)?;
    if parsed.format(&Rfc3339)? != value {
        bail!("timestamp is not canonical RFC3339 UTC text");
    }
    Ok(parsed)
}

fn optional_timestamp(
    row: &sqlx::sqlite::SqliteRow,
    column: &str,
) -> Result<Option<OffsetDateTime>> {
    row.try_get::<Option<String>, _>(column)?
        .map(|value| parse_timestamp(&value))
        .transpose()
}

fn nonnegative_u64(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<u64> {
    let value = row.try_get::<i64, _>(column)?;
    u64::try_from(value).with_context(|| format!("{column} must not be negative"))
}

fn parse_scope(value: &str) -> Result<ApprovalScope> {
    match value {
        "ONCE" => Ok(ApprovalScope::Once),
        "SESSION" => Ok(ApprovalScope::Session),
        "EXACT_RULE" => Ok(ApprovalScope::ExactRule),
        _ => bail!("unknown approval scope: {value}"),
    }
}

fn parse_request_state(value: &str) -> Result<ApprovalRequestLifecycle> {
    match value {
        "PENDING" => Ok(ApprovalRequestLifecycle::Pending),
        "APPROVED" => Ok(ApprovalRequestLifecycle::Approved),
        "DENIED" => Ok(ApprovalRequestLifecycle::Denied),
        "EXPIRED" => Ok(ApprovalRequestLifecycle::Expired),
        "STALE" => Ok(ApprovalRequestLifecycle::Stale),
        "ORPHANED" => Ok(ApprovalRequestLifecycle::Orphaned),
        "CONSUMED" => Ok(ApprovalRequestLifecycle::Consumed),
        _ => bail!("unknown approval request state: {value}"),
    }
}

fn parse_grant_state(value: &str) -> Result<ApprovalGrantState> {
    match value {
        "ACTIVE" => Ok(ApprovalGrantState::Active),
        "REVOKED" => Ok(ApprovalGrantState::Revoked),
        "EXPIRED" => Ok(ApprovalGrantState::Expired),
        _ => bail!("unknown approval grant state: {value}"),
    }
}

fn parse_execution_state(value: &str) -> Result<ExecutionAuditState> {
    match value {
        "INTENT" => Ok(ExecutionAuditState::Intent),
        "PREPARED" => Ok(ExecutionAuditState::Prepared),
        "STARTING" => Ok(ExecutionAuditState::Starting),
        "RUNNING" => Ok(ExecutionAuditState::Running),
        "SUCCEEDED" => Ok(ExecutionAuditState::Succeeded),
        "FAILED" => Ok(ExecutionAuditState::Failed),
        "ABORTED" => Ok(ExecutionAuditState::Aborted),
        "START_AMBIGUOUS" => Ok(ExecutionAuditState::StartAmbiguous),
        _ => bail!("unknown execution audit state: {value}"),
    }
}

fn parse_incident_state(value: &str) -> Result<AuditIncidentState> {
    match value {
        "UNRESOLVED" => Ok(AuditIncidentState::Unresolved),
        "RESOLVED" => Ok(AuditIncidentState::Resolved),
        _ => bail!("unknown audit incident state: {value}"),
    }
}

fn parse_breaker_health(value: &str) -> Result<AuditBreakerHealth> {
    match value {
        "UNKNOWN" => Ok(AuditBreakerHealth::Unknown),
        "OPEN" => Ok(AuditBreakerHealth::Open),
        "CLOSED" => Ok(AuditBreakerHealth::Closed),
        _ => bail!("unknown audit breaker state: {value}"),
    }
}

fn parse_origin(value: &str) -> Result<ExecutionOrigin> {
    match value {
        "LOCAL_INTERACTIVE" => Ok(ExecutionOrigin::LocalInteractive),
        "ACP" => Ok(ExecutionOrigin::Acp),
        "CHANNEL" => Ok(ExecutionOrigin::Channel),
        "SCHEDULER" => Ok(ExecutionOrigin::Scheduler),
        "LOCAL_EXECUTABLE" => Ok(ExecutionOrigin::LocalExecutable),
        "MCP_STDIO" => Ok(ExecutionOrigin::McpStdio),
        "REMOTE_HTTP" => Ok(ExecutionOrigin::RemoteHttp),
        "REMOTE_SSE" => Ok(ExecutionOrigin::RemoteSse),
        _ => bail!("unknown execution origin: {value}"),
    }
}

fn parse_backend(value: &str) -> Result<BackendKind> {
    match value {
        "BROKERED_IN_PROCESS" => Ok(BackendKind::BrokeredInProcess),
        "REMOTE_EGRESS" => Ok(BackendKind::RemoteEgress),
        "DOCKER" => Ok(BackendKind::Docker),
        "WINDOWS_NATIVE" => Ok(BackendKind::WindowsNative),
        "LINUX_NATIVE" => Ok(BackendKind::LinuxNative),
        "HOST_ELEVATED" => Ok(BackendKind::HostElevated),
        _ => bail!("unknown backend kind: {value}"),
    }
}
