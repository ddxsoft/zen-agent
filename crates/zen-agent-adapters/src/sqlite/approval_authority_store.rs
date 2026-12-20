use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
};

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use sqlx::{Row, SqlitePool};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalAuditEventId, ApprovalGrantId, ApprovalGrantRecord, ApprovalGrantState,
    ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy, AuditBreakerHealth,
    AuditBreakerIncidentId, BackendGeneration, BackendKind, BrokeredOutputCandidateEvidence,
    ExecutionAuditEventId, ExecutionAuditState, ExecutionIdentity, ExecutionIntentRecord,
    ExecutionOrigin, GrantCoverage, GrantScope, LeaseNonce, LeaseOwnerToken,
    PreparedEvidenceRecord, SandboxArtifactIdentity, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId, ToolCallId,
    MAX_APPROVAL_ACTOR_BYTES, MAX_APPROVAL_NOTE_BYTES, MAX_APPROVAL_REASON_CODE_BYTES,
    MAX_EXACT_RULE_GRANT_TTL_SECONDS, MAX_SESSION_GRANT_TTL_SECONDS,
};
use zen_agent_ports::{
    validate_recovery_candidate_limit, AdvanceExecutionCommand, AdvanceExecutionOutcome,
    ApprovalAuthorityStorePort, ApprovalDecision, BeginExecutionIntentCommand,
    BeginExecutionIntentOutcome, BreakerMutationOutcome, ConsumePolicyToolOutcome,
    ConsumePromptOutcome, CreateScopedApprovalOutcome, DecideScopedApprovalCommand,
    DecideScopedApprovalOutcome, EffectAdmissionOutcome, EffectAdmissionSnapshot,
    GrantRevocationOutcome, OpenAuditBreakerCommand, PendingBrokeredOutputBinding,
    RepairAuditBreakerCommand, ReusableGrantOutcome, ReusableGrantQuery, RevokeGrantCommand,
    TransitionScopedRequestCommand, TransitionScopedRequestOutcome,
};

const LOCAL_AUDIT_HEALTH_UNKNOWN: u8 = 0;
const LOCAL_AUDIT_HEALTH_OPEN: u8 = 1;
const LOCAL_AUDIT_HEALTH_CLOSED: u8 = 2;
const TERMINAL_AUDIT_COMMIT_MARKER: &str = "approval.internal.terminal_audit_breaker_committed";

/// SQLite-backed approval authority storage.
///
/// Test-only construction and admission reset hooks must not be part of the
/// production API:
///
/// ```compile_fail
/// use zen_agent_adapters::SqliteApprovalAuthorityStore;
/// let _ = SqliteApprovalAuthorityStore::from_verified_pool_for_test;
/// ```
///
/// ```compile_fail
/// use zen_agent_adapters::SqliteApprovalAuthorityStore;
/// let _ = SqliteApprovalAuthorityStore::initialize_closed_admission_for_test;
/// ```
#[derive(Debug, Clone)]
pub struct SqliteApprovalAuthorityStore {
    pub(crate) pool: SqlitePool,
    pub(crate) ttl_policy: ApprovalTtlPolicy,
    pub(crate) local_audit_health: Arc<AtomicU8>,
}

impl SqliteApprovalAuthorityStore {
    pub async fn connect_v0200_fenced(
        configured_path: &std::path::Path,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Result<Self> {
        super::approval_migration::connect_fenced_pool(configured_path, &ttl_policy).await
    }

    pub(crate) fn from_fenced_pool(pool: SqlitePool, ttl_policy: ApprovalTtlPolicy) -> Self {
        Self {
            pool,
            ttl_policy,
            local_audit_health: Arc::new(AtomicU8::new(LOCAL_AUDIT_HEALTH_UNKNOWN)),
        }
    }

    /// Test-only in-memory authority used by runtimes that do not own a fenced
    /// database directory. It applies the same v0200 authority schema and
    /// metadata contract as a fenced store, so policy approval tests exercise
    /// the real SQLite adapter instead of a hand-written double.
    #[doc(hidden)]
    pub async fn connect_in_memory_for_test(ttl_policy: ApprovalTtlPolicy) -> Result<Self> {
        Self::connect_in_memory(ttl_policy).await
    }

    /// A fresh volatile authority. Persistent profiles must use connection fencing.
    pub async fn connect_in_memory(ttl_policy: ApprovalTtlPolicy) -> Result<Self> {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await?;
        super::schema::apply_v0200_authority_schema(&pool).await?;
        // The fenced production store also carries runtime tables such as
        // tool_calls; apply them so startup reconciliation queries can run.
        super::schema::apply_schema(&pool).await?;
        let now = format_timestamp(OffsetDateTime::now_utc())?;
        sqlx::query(
            "INSERT OR REPLACE INTO approval_authority_metadata_v1(singleton, schema_revision, runtime_epoch, migration_state, upgraded_at) VALUES (1, 1, ?, 'COMPLETE', ?)",
        )
        .bind(zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH)
        .bind(&now)
        .execute(&pool)
        .await?;
        sqlx::query(
            "INSERT OR REPLACE INTO effect_audit_breaker_v1(singleton, breaker_state, epoch, reason_code, updated_at) VALUES (1, 'CLOSED', 0, NULL, ?)",
        )
        .bind(&now)
        .execute(&pool)
        .await?;
        Ok(Self::from_fenced_pool(pool, ttl_policy))
    }

    /// Test-only: replace the sealed replay input so tests can prove that a
    /// drifted or expired binding is rejected before dispatch.
    #[doc(hidden)]
    pub async fn overwrite_policy_tool_binding_for_test(
        &self,
        request_id: &ScopedApprovalRequestId,
        binding_json: &str,
    ) -> Result<()> {
        let changed =
            sqlx::query("UPDATE policy_tool_bindings SET binding_json = ? WHERE request_id = ?")
                .bind(binding_json)
                .bind(request_id.to_string())
                .execute(&self.pool)
                .await?;
        anyhow::ensure!(
            changed.rows_affected() == 1,
            "policy tool binding not found for test overwrite"
        );
        Ok(())
    }
}

#[async_trait]
impl ApprovalAuthorityStorePort for SqliteApprovalAuthorityStore {
    async fn authorize_approval_decision(
        &self,
        request_id: &ScopedApprovalRequestId,
        actor: Option<&zen_agent_domain::ActorContext>,
        decision: ApprovalDecision,
    ) -> Result<()> {
        let mut connection = self.pool.acquire().await?;
        let result = super::team_execution::authorize_approval_decision(
            &mut connection,
            request_id,
            actor,
            decision,
        )
        .await;
        if result.is_err() {
            super::team_audit::append_approval_rejection(
                &mut connection,
                actor,
                request_id,
                "approval.decision_denied",
            )
            .await?;
        }
        result
    }

    async fn create_scoped_request(
        &self,
        request: ScopedApprovalRequestRecord,
    ) -> Result<CreateScopedApprovalOutcome> {
        anyhow::ensure!(
            request.approver_route == zen_agent_domain::ApproverRoute::SelfApproval,
            "approval.route_requires_sealed_policy_input"
        );
        if request.tool_name == "brokered.output.apply" {
            bail!("brokered output request requires an atomic candidate binding");
        }
        if request
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_ONCE_REASON_CODE)
            || request
                .reason_codes
                .contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE)
            || request
                .reason_codes
                .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE)
        {
            bail!("policy tool request requires an atomic replay-input binding");
        }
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

    async fn create_scoped_process_request(
        &self,
        request: ScopedApprovalRequestRecord,
        continuation: zen_agent_domain::PersistedScopedContinuation,
    ) -> Result<CreateScopedApprovalOutcome> {
        anyhow::ensure!(
            request.approver_route == zen_agent_domain::ApproverRoute::SelfApproval,
            "approval.route_requires_sealed_policy_input"
        );
        if request.tool_name == "brokered.output.apply" {
            bail!("brokered output request requires an atomic candidate binding");
        }
        if request
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_ONCE_REASON_CODE)
            || request
                .reason_codes
                .contains(zen_agent_domain::POLICY_TOOL_SESSION_REASON_CODE)
            || request
                .reason_codes
                .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE)
        {
            bail!("policy tool request requires an atomic replay-input binding");
        }
        request.validate(&self.ttl_policy)?;
        continuation
            .continuation
            .validate_against_request(&request, &continuation.input_json)?;
        if request.state != ApprovalRequestLifecycle::Pending
            || request.effective_scope.is_some()
            || request.decision_actor.is_some()
            || request.decision_note.is_some()
            || request.created_at != request.updated_at
        {
            bail!("new scoped approval request must be pristine and pending");
        }
        let continuation_json = continuation.to_persistence_json()?;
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
                if !same_request_binding(&existing, &request) {
                    return Ok(CreateScopedApprovalOutcome::Conflict);
                }
                let stored: Option<String> = sqlx::query_scalar(
                    "SELECT continuation_json FROM scoped_process_continuations_v1 WHERE request_id = ?",
                )
                .bind(existing.request_id.to_string())
                .fetch_optional(&mut *connection)
                .await?;
                return Ok(if stored.as_deref() == Some(continuation_json.as_str()) {
                    CreateScopedApprovalOutcome::Duplicate(existing)
                } else {
                    CreateScopedApprovalOutcome::Conflict
                });
            }
            insert_request(&mut connection, &request).await?;
            sqlx::query(
                "INSERT INTO scoped_process_continuations_v1(request_id, session_id, turn_id, continuation_json, created_at) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(request.request_id.to_string())
            .bind(request.session_id.0.to_string())
            .bind(&request.turn_id)
            .bind(&continuation_json)
            .bind(format_timestamp(request.created_at)?)
            .execute(&mut *connection)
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

    async fn get_scoped_process_continuation(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<zen_agent_domain::PersistedScopedContinuation>> {
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT continuation_json FROM scoped_process_continuations_v1 WHERE request_id = ?",
        )
        .bind(request_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        raw.map(|json| zen_agent_domain::PersistedScopedContinuation::from_persistence_json(&json))
            .transpose()
    }

    async fn retire_scoped_process_continuation(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<bool> {
        let changed =
            sqlx::query("DELETE FROM scoped_process_continuations_v1 WHERE request_id = ?")
                .bind(request_id.to_string())
                .execute(&self.pool)
                .await?;
        Ok(changed.rows_affected() > 0)
    }

    async fn retire_scoped_process_continuations_for_turn(
        &self,
        session_id: &SessionId,
        turn_id: &str,
    ) -> Result<u64> {
        let changed = sqlx::query(
            "DELETE FROM scoped_process_continuations_v1 WHERE session_id = ? AND turn_id = ?",
        )
        .bind(session_id.0.to_string())
        .bind(turn_id)
        .execute(&self.pool)
        .await?;
        Ok(changed.rows_affected())
    }

    async fn create_scoped_output_request(
        &self,
        request: ScopedApprovalRequestRecord,
        binding: PendingBrokeredOutputBinding,
    ) -> Result<CreateScopedApprovalOutcome> {
        anyhow::ensure!(
            request.approver_route == zen_agent_domain::ApproverRoute::SelfApproval,
            "approval.route_requires_sealed_policy_input"
        );
        request.validate(&self.ttl_policy)?;
        binding.validate_request(&request)?;
        if request.state != ApprovalRequestLifecycle::Pending
            || request.effective_scope.is_some()
            || request.decision_actor.is_some()
            || request.decision_note.is_some()
            || request.created_at != request.updated_at
            || request.backend != BackendKind::BrokeredInProcess
            || request.risk_classes
                != [zen_agent_domain::RiskClass::WorkspaceWrite]
                    .into_iter()
                    .collect()
        {
            bail!("new brokered output request must be pristine and workspace-write only");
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
                let bound = sqlx::query("SELECT * FROM pending_output_bindings_v1 WHERE request_id=?")
                    .bind(existing.request_id.to_string())
                    .fetch_optional(&mut *connection)
                    .await?
                    .map(map_pending_output_binding_row)
                    .transpose()?;
                return Ok(if same_request_binding(&existing, &request) && bound.as_ref() == Some(&binding) {
                    CreateScopedApprovalOutcome::Duplicate(existing)
                } else {
                    CreateScopedApprovalOutcome::Conflict
                });
            }
            insert_request(&mut connection, &request).await?;
            insert_pending_output_binding(&mut connection, &binding).await?;
            insert_approval_event(&mut connection, &request.request_id, 0, "REQUESTED", request.created_at).await?;
            Ok(CreateScopedApprovalOutcome::Created(request))
        }
        .await;
        finish_transaction(&mut connection, result).await
    }

    async fn get_pending_output_binding(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<PendingBrokeredOutputBinding>> {
        let request = self.get_scoped_request(request_id).await?;
        let row = sqlx::query("SELECT * FROM pending_output_bindings_v1 WHERE request_id=?")
            .bind(request_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        match (request, row) {
            (Some(request), Some(row)) => {
                let binding = map_pending_output_binding_row(row)?;
                binding.validate_request(&request)?;
                Ok(Some(binding))
            }
            (Some(request), None)
                if request.tool_name == "brokered.output.apply"
                    && matches!(
                        request.state,
                        ApprovalRequestLifecycle::Pending | ApprovalRequestLifecycle::Approved
                    ) =>
            {
                bail!("brokered output request is missing candidate binding")
            }
            (None, Some(_)) => bail!("orphaned pending output binding"),
            (_, None) => Ok(None),
        }
    }

    async fn list_live_output_bindings(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<PendingBrokeredOutputBinding>> {
        validate_recovery_candidate_limit(limit)?;
        let rows = sqlx::query(
            "SELECT b.* FROM pending_output_bindings_v1 b JOIN scoped_approval_requests_v1 r ON r.request_id=b.request_id WHERE r.lifecycle_state IN ('PENDING','APPROVED') AND julianday(r.expires_at)>julianday(?) AND NOT EXISTS (SELECT 1 FROM execution_intents_v1 e WHERE e.execution_id=r.requested_execution_id AND e.request_id=r.request_id AND e.effect_kind='BROKERED_OUTPUT_APPLY' AND e.lifecycle_state='SUCCEEDED') ORDER BY b.request_id LIMIT ?",
        )
        .bind(format_timestamp(now)?)
        .bind(i64::try_from(limit + 1)?)
        .fetch_all(&self.pool)
        .await?;
        if rows.len() > limit {
            bail!("live output binding inventory exceeds recovery limit");
        }
        let mut bindings = Vec::with_capacity(rows.len());
        for row in rows {
            let binding = map_pending_output_binding_row(row)?;
            let request = self
                .get_scoped_request(binding.request_id())
                .await?
                .context("live output binding request is missing")?;
            binding.validate_request(&request)?;
            bindings.push(binding);
        }
        Ok(bindings)
    }

    async fn list_expired_pending_output_requests(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        validate_recovery_candidate_limit(limit)?;
        let rows = sqlx::query(
            "SELECT r.* FROM scoped_approval_requests_v1 r JOIN pending_output_bindings_v1 b ON b.request_id=r.request_id WHERE r.tool_name='brokered.output.apply' AND r.lifecycle_state IN ('PENDING','EXPIRED') AND julianday(r.expires_at)<=julianday(?) ORDER BY r.expires_at, r.request_id LIMIT ?",
        )
        .bind(format_timestamp(now)?)
        .bind(i64::try_from(limit)?)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| map_scoped_request_row(row, &self.ttl_policy))
            .collect()
    }

    async fn retire_expired_output_binding(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<bool> {
        let result = sqlx::query(
            "DELETE FROM pending_output_bindings_v1 WHERE request_id=? AND EXISTS (SELECT 1 FROM scoped_approval_requests_v1 WHERE request_id=? AND lifecycle_state='EXPIRED')",
        )
        .bind(request_id.to_string())
        .bind(request_id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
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

    async fn get_latest_scoped_request_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        let row = sqlx::query(
            "SELECT * FROM scoped_approval_requests_v1 WHERE task_id = ? ORDER BY created_at DESC, request_id DESC LIMIT 1",
        )
        .bind(task_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| map_scoped_request_row(row, &self.ttl_policy))
            .transpose()
    }

    async fn get_latest_scoped_request_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        let row = sqlx::query(
            "SELECT * FROM scoped_approval_requests_v1 WHERE session_id = ? ORDER BY created_at DESC, request_id DESC LIMIT 1",
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| map_scoped_request_row(row, &self.ttl_policy))
            .transpose()
    }

    async fn create_policy_tool_request(
        &self,
        request: ScopedApprovalRequestRecord,
        binding: zen_agent_domain::PolicyToolReplayInput,
    ) -> Result<CreateScopedApprovalOutcome> {
        super::policy_tool_approval_store::create_policy_tool_request(self, request, binding).await
    }

    async fn get_policy_tool_binding(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<zen_agent_domain::PolicyToolReplayInput>> {
        super::policy_tool_approval_store::get_policy_tool_binding(self, request_id).await
    }

    async fn create_policy_tool_workspace_session_request(
        &self,
        request: ScopedApprovalRequestRecord,
        binding: zen_agent_domain::PolicyToolReplayInput,
    ) -> Result<CreateScopedApprovalOutcome> {
        super::policy_tool_approval_store::create_policy_tool_workspace_session_request(
            self, request, binding,
        )
        .await
    }

    async fn consume_policy_tool_request(
        &self,
        command: zen_agent_domain::ConsumePolicyToolCommand,
    ) -> Result<ConsumePolicyToolOutcome> {
        super::policy_tool_approval_store::consume_policy_tool_request(self, command).await
    }

    async fn authorize_policy_tool_workspace_session_from_grant(
        &self,
        request_id: &ScopedApprovalRequestId,
        now: OffsetDateTime,
    ) -> Result<Option<zen_agent_domain::PolicyToolReplayInput>> {
        super::policy_tool_approval_store::authorize_policy_tool_workspace_session_from_grant(
            self, request_id, now,
        )
        .await
    }

    async fn consume_policy_tool_workspace_session_request(
        &self,
        command: zen_agent_domain::ConsumePolicyToolCommand,
    ) -> Result<ConsumePolicyToolOutcome> {
        super::policy_tool_approval_store::consume_policy_tool_workspace_session_request(
            self, command,
        )
        .await
    }

    async fn consume_session_program_request(
        &self,
        command: zen_agent_domain::ConsumePolicyToolCommand,
        coverage: zen_agent_domain::GrantCoverageRequest,
    ) -> Result<ConsumePolicyToolOutcome> {
        super::policy_tool_approval_store::consume_session_program_request(self, command, coverage)
            .await
    }

    async fn consume_prompt_request(
        &self,
        command: zen_agent_domain::ConsumePolicyToolCommand,
    ) -> Result<ConsumePromptOutcome> {
        super::policy_tool_approval_store::consume_prompt_request(self, command).await
    }

    async fn list_consumed_policy_tool_requests_without_terminal_call(
        &self,
        limit: usize,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        super::policy_tool_approval_store::list_consumed_policy_tool_requests_without_terminal_call(
            self, limit,
        )
        .await
    }

    async fn list_expired_scoped_requests(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        super::policy_tool_approval_store::list_expired_scoped_requests(self, limit, now).await
    }

    async fn list_expired_once_requests_needing_finalization(
        &self,
        limit: usize,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        super::policy_tool_approval_store::list_expired_once_requests_needing_finalization(
            self, limit,
        )
        .await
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
            super::team_execution::authorize_approval_decision(
                &mut *connection,
                &command.request_id,
                command.trusted_actor.as_ref(),
                command.decision,
            )
            .await?;
            let Some(row) =
                sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
                    .bind(command.request_id.to_string())
                    .fetch_optional(&mut *connection)
                    .await?
            else {
                return Ok(DecideScopedApprovalOutcome::ScopeUnavailable);
            };
            let current = map_scoped_request_row(row, &command.ttl_policy)?;
            if command.trusted_actor.is_some() && command.selected_scope != ApprovalScope::Once {
                anyhow::ensure!(
                    command.selected_scope == ApprovalScope::Session,
                    "team.approval.once_required"
                );
                let binding = super::policy_tool_approval_store::load_binding(
                    &mut connection,
                    &current.request_id,
                )
                .await?;
                zen_agent_domain::validate_session_program_request(
                    &current,
                    &binding,
                    &command.ttl_policy,
                )?;
            }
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
                    let selected = command.selected_scope;
                    if !current.legal_scopes.contains(&selected) {
                        return Ok(DecideScopedApprovalOutcome::ScopeUnavailable);
                    }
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
                Some(
                    &command
                        .trusted_actor
                        .as_ref()
                        .map(|actor| actor.user_id().0.to_string())
                        .unwrap_or_else(|| command.actor.clone()),
                ),
                Some(&command.note),
                command.now,
            )
            .await?;
            // A `trusted_session` auto-approval persists its typed binding with
            // the decision. Human/team decisions pass `None` and the additive
            // column stays NULL.
            if let (ApprovalRequestLifecycle::Approved, Some(binding)) =
                (next_state, command.trust_binding.as_ref())
            {
                sqlx::query(
                    "UPDATE scoped_approval_requests_v1 SET trust_binding_json=? WHERE request_id=?",
                )
                .bind(binding.to_persistence_json()?)
                .bind(current.request_id.to_string())
                .execute(&mut *connection)
                .await?;
            }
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
            if let Some(actor) = command.trusted_actor.as_ref() {
                let mut audit =
                    zen_agent_domain::TeamAuditEvent::new(Some(actor), "approval.decision")?;
                audit.approval_request_id = Some(current.request_id.to_string());
                audit.on_behalf_of_user_id = sqlx::query_scalar(
                    "SELECT owner_id FROM scoped_approval_requests_v1 WHERE request_id=?",
                )
                .bind(current.request_id.to_string())
                .fetch_one(&mut *connection)
                .await?;
                audit.project_id = current.target_project_id.map(|p| p.0.to_string());
                audit.tool_name = Some(current.tool_name.clone());
                audit.policy_outcome = Some(event_kind.to_ascii_lowercase());
                audit.approved_by_user_id = if event_kind == "APPROVED" {
                    Some(actor.user_id().0.to_string())
                } else {
                    None
                };
                audit.dedup_key = Some(format!("decision:{}", current.request_id));
                super::team_audit::append_team_audit_in_tx(&mut connection, &audit).await?;
            }
            Ok(DecideScopedApprovalOutcome::Resolved(
                map_scoped_request_row(row, &command.ttl_policy)?,
            ))
        }
        .await;
        let rejected = !matches!(
            &result,
            Ok(DecideScopedApprovalOutcome::Resolved(_))
                | Ok(DecideScopedApprovalOutcome::AlreadyResolved(_))
        );
        super::team_audit::finish_approval(
            &mut connection,
            result,
            rejected,
            command.trusted_actor.as_ref(),
            &command.request_id,
            "approval.decision_rejected",
        )
        .await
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

    async fn get_grant(&self, grant_id: &ApprovalGrantId) -> Result<Option<ApprovalGrantRecord>> {
        let row = sqlx::query("SELECT * FROM approval_grants_v1 WHERE grant_id = ?")
            .bind(grant_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| map_grant_row(row, &self.ttl_policy)).transpose()
    }

    async fn list_active_grants(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<ApprovalGrantRecord>> {
        let limit = limit.clamp(1, 200) as i64;
        let rows = sqlx::query(
            "SELECT * FROM approval_grants_v1 WHERE grant_state = 'ACTIVE' AND expires_at > ? ORDER BY created_at DESC, grant_id DESC LIMIT ?",
        )
        .bind(format_timestamp(now)?)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| map_grant_row(row, &self.ttl_policy))
            .collect()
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
        command: BeginExecutionIntentCommand,
    ) -> Result<BeginExecutionIntentOutcome> {
        match (&command.authority, &command.reusable_coverage) {
            (zen_agent_ports::ExecutionAuthority::Once { .. }, None) => {}
            (zen_agent_ports::ExecutionAuthority::Reusable { .. }, Some(coverage))
                if command.expected_grant_scope_digest.as_ref()
                    == Some(&coverage.presented_grant_scope_digest) => {}
            _ => return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable),
        }
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = async {
            let (request_id, _) = execution_authority_ids(&command.authority);
            super::team_execution::authorize_approval(&mut connection, request_id, command.trusted_actor.as_ref()).await?;
            anyhow::ensure!(command.trusted_actor.is_none() || matches!(command.authority, zen_agent_ports::ExecutionAuthority::Once { .. }), "team.approval.once_required");

            let metadata = sqlx::query("SELECT schema_revision, runtime_epoch, migration_state FROM approval_authority_metadata_v1 WHERE singleton=1")
                .fetch_optional(&mut *connection).await?;
            let Some(metadata) = metadata else {
                return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
            };
            if metadata.get::<i64, _>("schema_revision") != 1
                || metadata.get::<String, _>("runtime_epoch") != zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH
                || metadata.get::<String, _>("migration_state") != "COMPLETE" {
                return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
            }
            if let Some(row) = sqlx::query("SELECT * FROM execution_intents_v1 WHERE execution_id=?")
                .bind(command.execution_id.to_string())
                .fetch_optional(&mut *connection)
                .await?
            {
                let existing = map_execution_intent_row(row)?;
                if existing.execution_plan_digest != command.execution_plan_digest
                    || existing.grant_scope_digest != command.expected_grant_scope_digest
                    || existing.effect_kind != command.effect_kind
                {
                    return Ok(BeginExecutionIntentOutcome::DigestMismatch);
                }
                let (request_id, grant_id) = execution_authority_ids(&command.authority);
                if existing.request_id == *request_id
                    && existing.grant_id.as_ref() == grant_id
                    && existing.lease_nonce == command.lease_nonce
                    && existing.owner_token == command.owner_token
                {
                    return Ok(BeginExecutionIntentOutcome::Duplicate(existing));
                }
                return Ok(BeginExecutionIntentOutcome::Conflict);
            }

            let admission = load_effect_snapshot(&mut connection, command.now).await?;
            if self.local_audit_health.load(Ordering::Acquire) != LOCAL_AUDIT_HEALTH_CLOSED {
                return Ok(BeginExecutionIntentOutcome::AdmissionDenied(
                    EffectAdmissionSnapshot {
                        health: AuditBreakerHealth::Unknown,
                        ..admission
                    },
                ));
            }
            if admission.health != AuditBreakerHealth::Closed
                || admission.epoch != command.expected_breaker_epoch
            {
                return Ok(BeginExecutionIntentOutcome::AdmissionDenied(admission));
            }

            let (request_id, grant_id) = execution_authority_ids(&command.authority);
            let Some(request_row) = sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id=?")
                .bind(request_id.to_string())
                .fetch_optional(&mut *connection)
                .await?
            else {
                return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
            };
            let request = map_scoped_request_row(request_row, &command.ttl_policy)?;
            if request.state != ApprovalRequestLifecycle::Approved {
                return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
            }
            match (&command.authority, grant_id) {
                (zen_agent_ports::ExecutionAuthority::Once { .. }, None) => {
                    if request.effective_scope != Some(ApprovalScope::Once)
                        || request.requested_execution_id != command.execution_id
                    {
                        return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
                    }
                    if command.now >= request.expires_at {
                        return Ok(BeginExecutionIntentOutcome::Expired);
                    }
                    if command.expected_grant_scope_digest.is_some() {
                        return Ok(BeginExecutionIntentOutcome::DigestMismatch);
                    }
                    if request.execution_plan_digest != command.execution_plan_digest {
                        return Ok(BeginExecutionIntentOutcome::DigestMismatch);
                    }
                }
                (zen_agent_ports::ExecutionAuthority::Reusable { .. }, Some(grant_id)) => {
                    if request.effective_scope == Some(ApprovalScope::Once) {
                        return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
                    }
                    let Some(grant_row) = sqlx::query("SELECT * FROM approval_grants_v1 WHERE grant_id=?")
                        .bind(grant_id.to_string())
                        .fetch_optional(&mut *connection)
                        .await?
                    else {
                        return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
                    };
                    let grant = map_grant_row(grant_row, &command.ttl_policy)?;
                    if grant.source_request_id != request.request_id {
                        return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
                    }
                    if grant.state == ApprovalGrantState::Revoked {
                        return Ok(BeginExecutionIntentOutcome::Revoked);
                    }
                    if grant.state == ApprovalGrantState::Expired || command.now >= grant.scope.expires_at() {
                        return Ok(BeginExecutionIntentOutcome::Expired);
                    }
                    if command.expected_grant_scope_digest.as_ref() != Some(grant.scope.grant_scope_digest()) {
                        return Ok(BeginExecutionIntentOutcome::DigestMismatch);
                    }
                    let coverage = command.reusable_coverage.as_ref()
                        .context("reusable coverage required")?;
                    if grant.scope.covers(coverage, command.now, false)
                        != zen_agent_domain::GrantCoverage::Covered {
                        return Ok(BeginExecutionIntentOutcome::AuthorityUnavailable);
                    }
                }
                _ => return Ok(BeginExecutionIntentOutcome::Conflict),
            }

            insert_execution_intent(&mut connection, &command, request_id, grant_id).await?;
            insert_execution_event(&mut connection, &command.execution_id, 0, "INTENT_RECORDED", command.now).await?;
            match &command.authority {
                zen_agent_ports::ExecutionAuthority::Once { .. } => {
                    let changed = sqlx::query("UPDATE scoped_approval_requests_v1 SET lifecycle_state='CONSUMED', updated_at=? WHERE request_id=? AND lifecycle_state='APPROVED'")
                        .bind(format_timestamp(command.now)?)
                        .bind(request_id.to_string())
                        .execute(&mut *connection)
                        .await?;
                    if changed.rows_affected() != 1 { return Ok(BeginExecutionIntentOutcome::Conflict); }
                    let sequence = next_approval_sequence(&mut connection, request_id).await?;
                    insert_approval_event(&mut connection, request_id, sequence, "CONSUMED", command.now).await?;
                }
                zen_agent_ports::ExecutionAuthority::Reusable { .. } => {
                    let changed = sqlx::query("UPDATE approval_grants_v1 SET use_count=use_count+1, updated_at=? WHERE grant_id=? AND grant_state='ACTIVE' AND expires_at>?")
                        .bind(format_timestamp(command.now)?)
                        .bind(grant_id.expect("reusable authority has grant").to_string())
                        .bind(format_timestamp(command.now)?)
                        .execute(&mut *connection)
                        .await?;
                    if changed.rows_affected() != 1 { return Ok(BeginExecutionIntentOutcome::Conflict); }
                }
            }
            let row = sqlx::query("SELECT * FROM execution_intents_v1 WHERE execution_id=?")
                .bind(command.execution_id.to_string())
                .fetch_one(&mut *connection)
                .await?;
            Ok(BeginExecutionIntentOutcome::Created(map_execution_intent_row(row)?))
        }.await;
        finish_transaction(&mut connection, result).await
    }

    async fn get_execution_intent(
        &self,
        execution_id: &ExecutionIdentity,
    ) -> Result<Option<ExecutionIntentRecord>> {
        let row = sqlx::query("SELECT * FROM execution_intents_v1 WHERE execution_id=?")
            .bind(execution_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_execution_intent_row).transpose()
    }

    async fn advance_execution(
        &self,
        command: AdvanceExecutionCommand,
    ) -> Result<AdvanceExecutionOutcome> {
        if command.validate_activation_admission().is_err() {
            return Ok(AdvanceExecutionOutcome::IllegalTransition);
        }
        if command.next_state.is_terminal() {
            if let Some(reason) = command.reason_code.as_deref() {
                validate_operator_text(
                    "execution reason code",
                    reason,
                    MAX_APPROVAL_REASON_CODE_BYTES,
                )?;
            }
        } else if command.reason_code.is_some() {
            return Ok(AdvanceExecutionOutcome::IllegalTransition);
        }
        if command.next_state == ExecutionAuditState::Prepared {
            if command.prepared_evidence.is_none() {
                return Ok(AdvanceExecutionOutcome::IllegalTransition);
            }
        } else if command.prepared_evidence.is_some() {
            return Ok(AdvanceExecutionOutcome::IllegalTransition);
        }

        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = async {
            let Some(row) = sqlx::query("SELECT * FROM execution_intents_v1 WHERE execution_id=?")
                .bind(command.execution_id.to_string())
                .fetch_optional(&mut *connection)
                .await?
            else {
                return Ok(AdvanceExecutionOutcome::Conflict);
            };
            let current = map_execution_intent_row(row)?;
            if current.state == command.next_state {
                if command.next_state == ExecutionAuditState::Starting {
                    let admission = load_effect_snapshot(&mut connection, command.now).await?;
                    if admission.health != AuditBreakerHealth::Closed
                        || Some(admission.epoch) != command.activation_admission_epoch
                    {
                        return Ok(AdvanceExecutionOutcome::Conflict);
                    }
                }
                return Ok(if exact_execution_retry(&current, &command) {
                    AdvanceExecutionOutcome::AlreadyApplied(current)
                } else {
                    AdvanceExecutionOutcome::Conflict
                });
            }
            if current.state != command.expected_state
                || current.state_revision != command.expected_revision
            {
                return Ok(AdvanceExecutionOutcome::Conflict);
            }
            if !current.state.can_transition_to(command.next_state) {
                return Ok(AdvanceExecutionOutcome::IllegalTransition);
            }

            if command.next_state.is_terminal() {
                sqlx::query("SAVEPOINT terminal_audit")
                    .execute(&mut *connection)
                    .await?;
            }

            let next_revision = current
                .state_revision
                .checked_add(1)
                .context("execution state revision overflow")?;
            let changed = match command.next_state {
                ExecutionAuditState::Prepared => {
                    let evidence = command
                        .prepared_evidence
                        .as_ref()
                        .expect("prepared transition checked above");
                    sqlx::query("UPDATE execution_intents_v1 SET lifecycle_state='PREPARED', state_revision=?, prepared_evidence_bytes=?, prepared_evidence_digest=?, updated_at=? WHERE execution_id=? AND lifecycle_state='INTENT' AND state_revision=?")
                        .bind(i64::try_from(next_revision)?)
                        .bind(evidence.bytes())
                        .bind(evidence.persistence_digest().as_str())
                        .bind(format_timestamp(command.now)?)
                        .bind(command.execution_id.to_string())
                        .bind(i64::try_from(command.expected_revision)?)
                        .execute(&mut *connection)
                        .await?
                }
                ExecutionAuditState::Starting => {
                    let admission = load_effect_snapshot(&mut connection, command.now).await?;
                    if admission.health != AuditBreakerHealth::Closed
                        || Some(admission.epoch) != command.activation_admission_epoch
                    {
                        return Ok(AdvanceExecutionOutcome::Conflict);
                    }
                    sqlx::query("UPDATE execution_intents_v1 SET lifecycle_state='STARTING', state_revision=?, activation_attempted_at=?, updated_at=? WHERE execution_id=? AND lifecycle_state='PREPARED' AND state_revision=? AND activation_attempted_at IS NULL")
                        .bind(i64::try_from(next_revision)?)
                        .bind(format_timestamp(command.now)?)
                        .bind(format_timestamp(command.now)?)
                        .bind(command.execution_id.to_string())
                        .bind(i64::try_from(command.expected_revision)?)
                        .execute(&mut *connection)
                        .await?
                }
                state if state.is_terminal() => {
                    sqlx::query("UPDATE execution_intents_v1 SET lifecycle_state=?, state_revision=?, final_reason_code=?, updated_at=? WHERE execution_id=? AND lifecycle_state=? AND state_revision=?")
                        .bind(execution_state_label(state))
                        .bind(i64::try_from(next_revision)?)
                        .bind(command.reason_code.as_deref())
                        .bind(format_timestamp(command.now)?)
                        .bind(command.execution_id.to_string())
                        .bind(execution_state_label(command.expected_state))
                        .bind(i64::try_from(command.expected_revision)?)
                        .execute(&mut *connection)
                        .await?
                }
                state => {
                    sqlx::query("UPDATE execution_intents_v1 SET lifecycle_state=?, state_revision=?, updated_at=? WHERE execution_id=? AND lifecycle_state=? AND state_revision=?")
                        .bind(execution_state_label(state))
                        .bind(i64::try_from(next_revision)?)
                        .bind(format_timestamp(command.now)?)
                        .bind(command.execution_id.to_string())
                        .bind(execution_state_label(command.expected_state))
                        .bind(i64::try_from(command.expected_revision)?)
                        .execute(&mut *connection)
                        .await?
                }
            };
            if changed.rows_affected() != 1 {
                return Ok(AdvanceExecutionOutcome::Conflict);
            }
            let sequence = next_execution_sequence(&mut connection, &command.execution_id).await?;
            let audit_result = insert_execution_event(
                &mut connection,
                &command.execution_id,
                sequence,
                execution_event_label(command.next_state)?,
                command.now,
            )
            .await;
            if let Err(error) = audit_result {
                if !command.next_state.is_terminal() {
                    return Err(error);
                }
                sqlx::query("ROLLBACK TO terminal_audit")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("RELEASE terminal_audit")
                    .execute(&mut *connection)
                    .await?;
                self.local_audit_health
                    .store(LOCAL_AUDIT_HEALTH_OPEN, Ordering::Release);
                insert_incident(
                    &mut connection,
                    &command.execution_id,
                    command.next_state,
                    "approval.terminal_audit_failed",
                    command.now,
                )
                .await?;
                let snapshot = load_effect_snapshot(&mut connection, command.now).await?;
                if snapshot.health != AuditBreakerHealth::Open {
                    persist_breaker_open(
                        &mut connection,
                        snapshot.epoch,
                        "approval.terminal_audit_failed",
                        command.now,
                    )
                    .await?;
                }
                bail!(TERMINAL_AUDIT_COMMIT_MARKER);
            }
            if command.next_state.is_terminal() {
                sqlx::query("UPDATE audit_breaker_incidents_v1 SET incident_state='RESOLVED', resolved_at=?, resolution_actor='runtime', resolution_note='terminal audit recovered' WHERE execution_id=? AND incident_state='UNRESOLVED'")
                    .bind(format_timestamp(command.now)?)
                    .bind(command.execution_id.to_string())
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("RELEASE terminal_audit")
                    .execute(&mut *connection)
                    .await?;
            }
            let row = sqlx::query("SELECT * FROM execution_intents_v1 WHERE execution_id=?")
                .bind(command.execution_id.to_string())
                .fetch_one(&mut *connection)
                .await?;
            Ok(AdvanceExecutionOutcome::Advanced(map_execution_intent_row(row)?))
        }
        .await;
        match result {
            Err(error) if error.to_string() == TERMINAL_AUDIT_COMMIT_MARKER => {
                sqlx::query("COMMIT").execute(&mut *connection).await?;
                bail!("approval.terminal_audit_failed")
            }
            other => finish_transaction(&mut connection, other).await,
        }
    }

    async fn list_recovery_candidates(&self, limit: usize) -> Result<Vec<ExecutionIntentRecord>> {
        validate_recovery_candidate_limit(limit)?;
        let rows = sqlx::query("SELECT * FROM execution_intents_v1 WHERE lifecycle_state IN ('INTENT','PREPARED','STARTING','RUNNING') ORDER BY updated_at, execution_id LIMIT ?")
            .bind(i64::try_from(limit)?)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(map_execution_intent_row).collect()
    }

    async fn load_effect_admission(&self) -> Result<EffectAdmissionSnapshot> {
        let mut connection = self.pool.acquire().await?;
        load_effect_snapshot(&mut connection, OffsetDateTime::now_utc()).await
    }

    async fn verify_startup_audit_health(
        &self,
        expected_epoch: u64,
        now: OffsetDateTime,
    ) -> Result<BreakerMutationOutcome> {
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = async {
            let snapshot = load_effect_snapshot(&mut connection, now).await?;
            if snapshot.epoch != expected_epoch {
                return Ok((BreakerMutationOutcome::Conflict(snapshot), None));
            }
            let inconsistent = snapshot.unresolved_incidents > 0
                || execution_audit_inconsistency_count(&mut connection).await? > 0
                || activated_nonterminal_count(&mut connection).await? > 0;
            if inconsistent {
                if snapshot.health == AuditBreakerHealth::Open {
                    return Ok((
                        BreakerMutationOutcome::AlreadyApplied(snapshot),
                        Some(LOCAL_AUDIT_HEALTH_OPEN),
                    ));
                }
                let updated = persist_breaker_open(
                    &mut connection,
                    expected_epoch,
                    "approval.audit_integrity_failed",
                    now,
                )
                .await?;
                return Ok((
                    BreakerMutationOutcome::Updated(updated),
                    Some(LOCAL_AUDIT_HEALTH_OPEN),
                ));
            }
            match snapshot.health {
                AuditBreakerHealth::Closed => Ok((
                    BreakerMutationOutcome::AlreadyApplied(snapshot),
                    Some(LOCAL_AUDIT_HEALTH_CLOSED),
                )),
                AuditBreakerHealth::Open => Ok((
                    BreakerMutationOutcome::AlreadyApplied(snapshot),
                    Some(LOCAL_AUDIT_HEALTH_OPEN),
                )),
                AuditBreakerHealth::Unknown => {
                    Ok((BreakerMutationOutcome::Conflict(snapshot), None))
                }
            }
        }
        .await;
        let (outcome, local_state) = finish_transaction(&mut connection, result).await?;
        if let Some(local_state) = local_state {
            self.local_audit_health
                .store(local_state, Ordering::Release);
        }
        Ok(outcome)
    }

    async fn check_effect_admission(
        &self,
        expected_epoch: u64,
        now: OffsetDateTime,
    ) -> Result<EffectAdmissionOutcome> {
        let mut connection = self.pool.acquire().await?;
        let snapshot = load_effect_snapshot(&mut connection, now).await?;
        match self.local_audit_health.load(Ordering::Acquire) {
            LOCAL_AUDIT_HEALTH_UNKNOWN => {
                Ok(EffectAdmissionOutcome::Unknown(EffectAdmissionSnapshot {
                    health: AuditBreakerHealth::Unknown,
                    ..snapshot
                }))
            }
            LOCAL_AUDIT_HEALTH_OPEN => Ok(EffectAdmissionOutcome::Open(snapshot)),
            _ if snapshot.epoch != expected_epoch => {
                Ok(EffectAdmissionOutcome::EpochChanged(snapshot))
            }
            _ if snapshot.health == AuditBreakerHealth::Closed => {
                Ok(EffectAdmissionOutcome::Admitted {
                    epoch: snapshot.epoch,
                })
            }
            _ if snapshot.health == AuditBreakerHealth::Unknown => {
                Ok(EffectAdmissionOutcome::Unknown(snapshot))
            }
            _ => Ok(EffectAdmissionOutcome::Open(snapshot)),
        }
    }

    async fn open_audit_breaker(
        &self,
        command: OpenAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome> {
        command.validate()?;
        self.local_audit_health
            .store(LOCAL_AUDIT_HEALTH_OPEN, Ordering::Release);
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = async {
            let before = load_effect_snapshot(&mut connection, command.now).await?;
            if before.epoch != command.expected_epoch {
                return Ok(BreakerMutationOutcome::Conflict(before));
            }
            if let (Some(execution_id), Some(terminal_state)) =
                (&command.execution_id, command.attempted_terminal_state)
            {
                insert_incident(
                    &mut connection,
                    execution_id,
                    terminal_state,
                    &command.reason_code,
                    command.now,
                )
                .await?;
            }
            if before.health == AuditBreakerHealth::Open {
                return Ok(BreakerMutationOutcome::AlreadyApplied(
                    load_effect_snapshot(&mut connection, command.now).await?,
                ));
            }
            Ok(BreakerMutationOutcome::Updated(
                persist_breaker_open(
                    &mut connection,
                    command.expected_epoch,
                    &command.reason_code,
                    command.now,
                )
                .await?,
            ))
        }
        .await;
        finish_transaction(&mut connection, result).await
    }

    async fn repair_audit_breaker(
        &self,
        command: RepairAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome> {
        validate_operator_text("repair actor", &command.actor, MAX_APPROVAL_ACTOR_BYTES)?;
        validate_operator_text("repair note", &command.note, MAX_APPROVAL_NOTE_BYTES)?;
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = async {
            let before = load_effect_snapshot(&mut connection, command.now).await?;
            if before.epoch != command.expected_epoch {
                return Ok((BreakerMutationOutcome::Conflict(before), false));
            }
            if before.unresolved_incidents != 0 {
                return Ok((BreakerMutationOutcome::UnresolvedIncidents(before), false));
            }
            if activated_nonterminal_count(&mut connection).await? != 0
                || execution_audit_inconsistency_count(&mut connection).await? != 0
            {
                return Ok((BreakerMutationOutcome::Conflict(before), false));
            }
            if before.health == AuditBreakerHealth::Closed {
                return Ok((BreakerMutationOutcome::AlreadyApplied(before), true));
            }
            if before.health != AuditBreakerHealth::Open {
                return Ok((BreakerMutationOutcome::Conflict(before), false));
            }
            sqlx::query("UPDATE effect_audit_breaker_v1 SET breaker_state='CLOSED', epoch=epoch+1, reason_code=NULL, updated_at=? WHERE singleton=1 AND breaker_state='OPEN' AND epoch=?")
                .bind(format_timestamp(command.now)?)
                .bind(i64::try_from(command.expected_epoch)?)
                .execute(&mut *connection).await?;
            let after = load_effect_snapshot(&mut connection, command.now).await?;
            Ok((BreakerMutationOutcome::Updated(after), true))
        }.await;
        let (outcome, close_local) = finish_transaction(&mut connection, result).await?;
        if close_local {
            self.local_audit_health
                .store(LOCAL_AUDIT_HEALTH_CLOSED, Ordering::Release);
        }
        Ok(outcome)
    }
}

pub(super) enum ScopedOnceConsumeOutcome {
    Consumed,
    AlreadyConsumed,
    Expired,
    Rejected { reason_code: &'static str },
}

/// Atomically consumes an approved Once scoped request inside an existing
/// `BEGIN IMMEDIATE` transaction. Both the policy-tool consume path and the
/// bindingless explicit-approval-prompt path reuse this helper so the expiry,
/// compare-and-swap, and audit sequence can never diverge.
#[allow(clippy::too_many_arguments)]
pub(super) async fn consume_scoped_once(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
    expected_updated_at: OffsetDateTime,
    expected_breaker_epoch: u64,
    now: OffsetDateTime,
    ttl_policy: &ApprovalTtlPolicy,
    require_policy_binding: bool,
    trusted_actor: Option<&zen_agent_domain::ActorContext>,
) -> Result<ScopedOnceConsumeOutcome> {
    consume_scoped_once_for_scope(
        connection,
        request_id,
        expected_updated_at,
        expected_breaker_epoch,
        now,
        ttl_policy,
        require_policy_binding,
        trusted_actor,
        ApprovalScope::Once,
    )
    .await
}

pub(super) async fn consume_scoped_once_for_scope(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
    expected_updated_at: OffsetDateTime,
    expected_breaker_epoch: u64,
    now: OffsetDateTime,
    ttl_policy: &ApprovalTtlPolicy,
    require_policy_binding: bool,
    trusted_actor: Option<&zen_agent_domain::ActorContext>,
    expected_scope: ApprovalScope,
) -> Result<ScopedOnceConsumeOutcome> {
    super::team_execution::authorize_approval(&mut **connection, request_id, trusted_actor).await?;
    let Some(row) = sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
        .bind(request_id.to_string())
        .fetch_optional(&mut **connection)
        .await?
    else {
        return Ok(ScopedOnceConsumeOutcome::Rejected {
            reason_code: "approval.consume.request_missing",
        });
    };
    let current = map_scoped_request_row(row, ttl_policy)?;
    if current.state == ApprovalRequestLifecycle::Consumed {
        return Ok(ScopedOnceConsumeOutcome::AlreadyConsumed);
    }
    if current.state != ApprovalRequestLifecycle::Approved {
        return Ok(ScopedOnceConsumeOutcome::Rejected {
            reason_code: "approval.consume.not_approved",
        });
    }
    if current.effective_scope != Some(expected_scope) {
        return Ok(ScopedOnceConsumeOutcome::Rejected {
            reason_code: "approval.consume.once_required",
        });
    }
    if require_policy_binding
        && !super::policy_tool_approval_store::policy_binding_exists(connection, request_id).await?
    {
        return Ok(ScopedOnceConsumeOutcome::Rejected {
            reason_code: "approval.policy_tool.binding_missing",
        });
    }
    if now >= current.expires_at {
        return Ok(ScopedOnceConsumeOutcome::Expired);
    }
    if current.updated_at != expected_updated_at {
        return Ok(ScopedOnceConsumeOutcome::Rejected {
            reason_code: "approval.consume.conflict",
        });
    }
    let admission = load_effect_snapshot(connection, now).await?;
    if admission.health != AuditBreakerHealth::Closed || admission.epoch != expected_breaker_epoch {
        return Ok(ScopedOnceConsumeOutcome::Rejected {
            reason_code: "approval.consume.audit_unavailable",
        });
    }
    let changed = sqlx::query(
        "UPDATE scoped_approval_requests_v1 SET lifecycle_state='CONSUMED', updated_at=? \
         WHERE request_id=? AND lifecycle_state='APPROVED' AND updated_at=?",
    )
    .bind(format_timestamp(now)?)
    .bind(request_id.to_string())
    .bind(format_timestamp(expected_updated_at)?)
    .execute(&mut **connection)
    .await?;
    if changed.rows_affected() != 1 {
        return Ok(ScopedOnceConsumeOutcome::Rejected {
            reason_code: "approval.consume.conflict",
        });
    }
    let sequence = next_approval_sequence(connection, request_id).await?;
    insert_approval_event(connection, request_id, sequence, "CONSUMED", now).await?;
    Ok(ScopedOnceConsumeOutcome::Consumed)
}

fn execution_authority_ids(
    authority: &zen_agent_ports::ExecutionAuthority,
) -> (&ScopedApprovalRequestId, Option<&ApprovalGrantId>) {
    match authority {
        zen_agent_ports::ExecutionAuthority::Once { request_id } => (request_id, None),
        zen_agent_ports::ExecutionAuthority::Reusable {
            request_id,
            grant_id,
        } => (request_id, Some(grant_id)),
    }
}

pub(super) async fn load_effect_snapshot(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    now: OffsetDateTime,
) -> Result<EffectAdmissionSnapshot> {
    let unresolved = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM audit_breaker_incidents_v1 WHERE incident_state='UNRESOLVED'",
    )
    .fetch_one(&mut **connection)
    .await?;
    let Some(row) = sqlx::query("SELECT * FROM effect_audit_breaker_v1 WHERE singleton=1")
        .fetch_optional(&mut **connection)
        .await?
    else {
        return Ok(EffectAdmissionSnapshot {
            health: AuditBreakerHealth::Unknown,
            epoch: 0,
            unresolved_incidents: u64::try_from(unresolved)?,
            reason_code: Some("approval.audit_state_missing".to_owned()),
            updated_at: now,
        });
    };
    map_effect_admission_row(row, u64::try_from(unresolved)?)
}

async fn execution_audit_inconsistency_count(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
) -> Result<i64> {
    let execution_rows = sqlx::query("SELECT * FROM execution_intents_v1 ORDER BY execution_id")
        .fetch_all(&mut **connection)
        .await?;
    let mut inconsistent = 0_i64;
    for row in execution_rows {
        let raw_execution_id = row.try_get::<String, _>("execution_id");
        let record = map_execution_intent_row(row);
        let (Ok(raw_execution_id), Ok(record)) = (raw_execution_id, record) else {
            inconsistent += 1;
            continue;
        };
        let events = sqlx::query(
            "SELECT sequence_no, event_kind, recorded_at FROM execution_audit_events_v1 \
             WHERE execution_id=? ORDER BY sequence_no, recorded_at",
        )
        .bind(raw_execution_id)
        .fetch_all(&mut **connection)
        .await?;
        if !execution_audit_prefix_is_consistent(&record, &events) {
            inconsistent += 1;
        }
    }
    Ok(inconsistent)
}

fn execution_audit_prefix_is_consistent(
    record: &ExecutionIntentRecord,
    events: &[sqlx::sqlite::SqliteRow],
) -> bool {
    let Some(expected_event_count) = record
        .state_revision
        .checked_add(1)
        .and_then(|value| usize::try_from(value).ok())
    else {
        return false;
    };
    if events.len() != expected_event_count {
        return false;
    }

    let mut previous_state: Option<ExecutionAuditState> = None;
    let mut previous_timestamp: Option<OffsetDateTime> = None;
    let mut passed_prepared = false;
    let mut passed_starting = false;
    for (index, event) in events.iter().enumerate() {
        let Ok(sequence_no) = event.try_get::<i64, _>("sequence_no") else {
            return false;
        };
        if sequence_no < 0 || usize::try_from(sequence_no).ok() != Some(index) {
            return false;
        }
        let Ok(event_kind) = event.try_get::<&str, _>("event_kind") else {
            return false;
        };
        let Ok(state) = execution_state_reached_by_event(event_kind) else {
            return false;
        };
        let Ok(timestamp_text) = event.try_get::<&str, _>("recorded_at") else {
            return false;
        };
        let Ok(timestamp) = parse_timestamp(timestamp_text) else {
            return false;
        };
        if previous_timestamp.is_some_and(|previous| timestamp < previous) {
            return false;
        }
        match previous_state {
            None if index == 0 && state == ExecutionAuditState::Intent => {}
            Some(previous) if previous.can_transition_to(state) => {}
            _ => return false,
        }
        passed_prepared |= state == ExecutionAuditState::Prepared;
        passed_starting |= state == ExecutionAuditState::Starting;
        previous_state = Some(state);
        previous_timestamp = Some(timestamp);
    }

    previous_state == Some(record.state)
        && record.prepared_evidence.is_some() == passed_prepared
        && record.activation_attempted_at.is_some() == passed_starting
}

fn execution_state_reached_by_event(event_kind: &str) -> Result<ExecutionAuditState> {
    match event_kind {
        "INTENT_RECORDED" => Ok(ExecutionAuditState::Intent),
        "PREPARED_RECORDED" => Ok(ExecutionAuditState::Prepared),
        "STARTING_RECORDED" => Ok(ExecutionAuditState::Starting),
        "RUNNING_RECORDED" => Ok(ExecutionAuditState::Running),
        "SUCCEEDED" => Ok(ExecutionAuditState::Succeeded),
        "FAILED" => Ok(ExecutionAuditState::Failed),
        "ABORTED" => Ok(ExecutionAuditState::Aborted),
        "START_AMBIGUOUS" => Ok(ExecutionAuditState::StartAmbiguous),
        _ => bail!("unknown execution audit event kind: {event_kind}"),
    }
}

async fn activated_nonterminal_count(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM execution_intents_v1 WHERE lifecycle_state IN ('STARTING','RUNNING')",
    )
    .fetch_one(&mut **connection)
    .await?)
}

async fn persist_breaker_open(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    expected_epoch: u64,
    reason_code: &str,
    now: OffsetDateTime,
) -> Result<EffectAdmissionSnapshot> {
    let changed = sqlx::query("UPDATE effect_audit_breaker_v1 SET breaker_state='OPEN', epoch=epoch+1, reason_code=?, updated_at=? WHERE singleton=1 AND epoch=? AND breaker_state!='OPEN'")
        .bind(reason_code)
        .bind(format_timestamp(now)?)
        .bind(i64::try_from(expected_epoch)?)
        .execute(&mut **connection)
        .await?;
    if changed.rows_affected() != 1 {
        bail!("audit breaker open CAS failed");
    }
    load_effect_snapshot(connection, now).await
}

async fn insert_incident(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    execution_id: &ExecutionIdentity,
    attempted_terminal_state: ExecutionAuditState,
    reason_code: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query("INSERT INTO audit_breaker_incidents_v1(incident_id, execution_id, attempted_terminal_state, reason_code, incident_state, created_at, resolved_at, resolution_actor, resolution_note) VALUES (?, ?, ?, ?, 'UNRESOLVED', ?, NULL, NULL, NULL) ON CONFLICT(execution_id) DO NOTHING")
        .bind(AuditBreakerIncidentId::new().to_string())
        .bind(execution_id.to_string())
        .bind(execution_state_label(attempted_terminal_state))
        .bind(reason_code)
        .bind(format_timestamp(now)?)
        .execute(&mut **connection)
        .await?;
    Ok(())
}

async fn insert_execution_intent(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    command: &BeginExecutionIntentCommand,
    request_id: &ScopedApprovalRequestId,
    grant_id: Option<&ApprovalGrantId>,
) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO execution_intents_v1(
            execution_id, effect_kind, request_id, grant_id, execution_plan_digest, grant_scope_digest,
            lifecycle_state, state_revision, lease_nonce, owner_token_secret,
            prepared_evidence_bytes, prepared_evidence_digest, activation_attempted_at,
            final_reason_code, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, 'INTENT', 0, ?, ?, NULL, NULL, NULL, NULL, ?, ?)"#,
    )
    .bind(command.execution_id.to_string())
    .bind(command.effect_kind.as_sql_label())
    .bind(request_id.to_string())
    .bind(grant_id.map(ToString::to_string))
    .bind(command.execution_plan_digest.as_str())
    .bind(
        command
            .expected_grant_scope_digest
            .as_ref()
            .map(SecurityDigest::as_str),
    )
    .bind(command.lease_nonce.as_str())
    .bind(command.owner_token.as_str())
    .bind(format_timestamp(command.now)?)
    .bind(format_timestamp(command.now)?)
    .execute(&mut **connection)
    .await?;
    Ok(())
}

async fn insert_execution_event(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    execution_id: &ExecutionIdentity,
    sequence_no: i64,
    event_kind: &str,
    recorded_at: OffsetDateTime,
) -> Result<()> {
    sqlx::query("INSERT INTO execution_audit_events_v1(audit_event_id, execution_id, sequence_no, event_kind, redacted_payload_json, recorded_at) VALUES (?, ?, ?, ?, '{}', ?)")
        .bind(ExecutionAuditEventId::new().to_string())
        .bind(execution_id.to_string())
        .bind(sequence_no)
        .bind(event_kind)
        .bind(format_timestamp(recorded_at)?)
        .execute(&mut **connection)
        .await?;
    Ok(())
}

async fn next_execution_sequence(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    execution_id: &ExecutionIdentity,
) -> Result<i64> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT COALESCE(MAX(sequence_no), -1) + 1 FROM execution_audit_events_v1 WHERE execution_id=?",
    )
    .bind(execution_id.to_string())
    .fetch_one(&mut **connection)
    .await?)
}

fn exact_execution_retry(
    current: &ExecutionIntentRecord,
    command: &AdvanceExecutionCommand,
) -> bool {
    if current.updated_at != command.now || current.final_reason_code != command.reason_code {
        return false;
    }
    match command.next_state {
        ExecutionAuditState::Prepared => {
            current.prepared_evidence.as_ref() == command.prepared_evidence.as_ref()
        }
        ExecutionAuditState::Starting => current.activation_attempted_at == Some(command.now),
        _ => true,
    }
}

fn execution_state_label(value: ExecutionAuditState) -> &'static str {
    match value {
        ExecutionAuditState::Intent => "INTENT",
        ExecutionAuditState::Prepared => "PREPARED",
        ExecutionAuditState::Starting => "STARTING",
        ExecutionAuditState::Running => "RUNNING",
        ExecutionAuditState::Succeeded => "SUCCEEDED",
        ExecutionAuditState::Failed => "FAILED",
        ExecutionAuditState::Aborted => "ABORTED",
        ExecutionAuditState::StartAmbiguous => "START_AMBIGUOUS",
    }
}

fn execution_event_label(value: ExecutionAuditState) -> Result<&'static str> {
    match value {
        ExecutionAuditState::Intent => bail!("INTENT event is emitted only by begin"),
        ExecutionAuditState::Prepared => Ok("PREPARED_RECORDED"),
        ExecutionAuditState::Starting => Ok("STARTING_RECORDED"),
        ExecutionAuditState::Running => Ok("RUNNING_RECORDED"),
        ExecutionAuditState::Succeeded => Ok("SUCCEEDED"),
        ExecutionAuditState::Failed => Ok("FAILED"),
        ExecutionAuditState::Aborted => Ok("ABORTED"),
        ExecutionAuditState::StartAmbiguous => Ok("START_AMBIGUOUS"),
    }
}

pub(super) async fn finish_transaction<T>(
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

pub(super) async fn insert_request(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request: &ScopedApprovalRequestRecord,
) -> Result<()> {
    // Legacy standalone fixtures may lack sessions; a known team session must have
    // an exact, persisted Task parent. Never downgrade that session to local trust.
    let valid: bool = sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM sessions s WHERE s.session_id=?1 AND s.owner_id!='00000000-0000-0000-0000-000000000000' AND NOT EXISTS(SELECT 1 FROM tasks t JOIN team_users u ON u.user_id=t.owner_id WHERE t.task_id=?2 AND t.session_id=s.session_id AND t.turn_id=?3 AND t.owner_id=s.owner_id AND t.project_id IS s.project_id AND t.workspace_id=s.workspace_id AND u.enabled=1 AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=t.project_id AND p.enabled=1 AND m.user_id=t.owner_id))))")
        .bind(request.session_id.0.to_string()).bind(request.task_id.0.to_string()).bind(&request.turn_id).fetch_one(&mut **connection).await?;
    anyhow::ensure!(valid, "team.approval.task_required");
    if request.approver_route == zen_agent_domain::ApproverRoute::ProjectMaintainer {
        let owned: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tasks t JOIN sessions s ON s.session_id=t.session_id JOIN team_users u ON u.user_id=t.owner_id JOIN team_project_members m ON m.user_id=t.owner_id JOIN team_projects p ON p.project_id=m.project_id WHERE t.task_id=? AND t.owner_id=s.owner_id AND t.owner_id!='00000000-0000-0000-0000-000000000000' AND u.enabled=1 AND p.project_id=? AND p.enabled=1)")
            .bind(request.task_id.0.to_string())
            .bind(request.target_project_id.map(|project| project.0.to_string()))
            .fetch_one(&mut **connection).await?;
        anyhow::ensure!(owned, "team.approval.task_required");
    }
    sqlx::query(
        r#"INSERT INTO scoped_approval_requests_v1(
            request_id, requested_execution_id, task_id, session_id, turn_id, tool_call_id,
            origin, operator_routing_identity, tool_name, tool_descriptor_digest,
            risk_classes_json, reason_codes_json, redacted_summary_json, backend_kind,
            execution_plan_digest, candidate_grant_scope_digest, candidate_grant_scope_json,
            requested_scope, legal_scopes_json, effective_scope, policy_revision,
            lifecycle_state, expires_at, decision_actor, decision_note, created_at, updated_at,owner_id,project_id,approver_route,target_project_id
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,COALESCE((SELECT owner_id FROM tasks WHERE task_id=?),'00000000-0000-0000-0000-000000000000'),(SELECT project_id FROM tasks WHERE task_id=?),?,?)"#,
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
    .bind(request.task_id.0.to_string())
    .bind(request.task_id.0.to_string())
    .bind(request.approver_route.as_str())
    .bind(request.target_project_id.map(|project| project.0.to_string()))
    .execute(&mut **connection)
    .await?;
    Ok(())
}

async fn insert_pending_output_binding(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    binding: &PendingBrokeredOutputBinding,
) -> Result<()> {
    let candidate = binding.candidate();
    let workspace_root = binding
        .workspace_root()
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("pending output workspace root is not UTF-8"))?;
    sqlx::query(
        "INSERT INTO pending_output_bindings_v1(request_id,workspace_id,workspace_root,session_id,task_id,process_tool_call_id,provider_tool_call_id,completion_mode,source_execution_id,candidate_digest,opaque_locator,service_root_authority_digest,backend_generation,max_entries,max_total_bytes,evidence_digest,expires_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(binding.request_id().to_string())
    .bind(binding.workspace_id())
    .bind(workspace_root)
    .bind(binding.session_id().0.to_string())
    .bind(binding.task_id().0.to_string())
    .bind(binding.process_tool_call_id().0.to_string())
    .bind(binding.provider_tool_call_id())
    .bind(binding.completion_mode())
    .bind(candidate.source_execution_id().to_string())
    .bind(candidate.candidate_digest().as_str())
    .bind(candidate.opaque_locator().as_str())
    .bind(candidate.service_root_authority_digest().as_str())
    .bind(i64::try_from(candidate.backend_generation().value())?)
    .bind(i64::try_from(candidate.max_entries())?)
    .bind(i64::try_from(candidate.max_total_bytes())?)
    .bind(candidate.evidence_digest().as_str())
    .bind(format_timestamp(binding.expires_at())?)
    .execute(&mut **connection)
    .await?;
    Ok(())
}

fn map_pending_output_binding_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<PendingBrokeredOutputBinding> {
    let source_execution_id =
        ExecutionIdentity::parse(&row.try_get::<String, _>("source_execution_id")?)?;
    let candidate = BrokeredOutputCandidateEvidence::new(
        source_execution_id,
        SecurityDigest::parse(row.try_get::<String, _>("candidate_digest")?)?,
        SandboxArtifactIdentity::parse(row.try_get::<String, _>("opaque_locator")?)?,
        SecurityDigest::parse(row.try_get::<String, _>("service_root_authority_digest")?)?,
        BackendGeneration::new(u64::try_from(row.try_get::<i64, _>("backend_generation")?)?)?,
        u64::try_from(row.try_get::<i64, _>("max_entries")?)?,
        u64::try_from(row.try_get::<i64, _>("max_total_bytes")?)?,
    )?;
    if candidate.evidence_digest().as_str() != row.try_get::<String, _>("evidence_digest")? {
        bail!("pending output candidate evidence digest mismatch");
    }
    PendingBrokeredOutputBinding::new(
        ScopedApprovalRequestId::parse(&row.try_get::<String, _>("request_id")?)?,
        candidate,
        row.try_get("workspace_id")?,
        PathBuf::from(row.try_get::<String, _>("workspace_root")?),
        SessionId(Uuid::parse_str(&row.try_get::<String, _>("session_id")?)?),
        TaskId(Uuid::parse_str(&row.try_get::<String, _>("task_id")?)?),
        ToolCallId(Uuid::parse_str(
            &row.try_get::<String, _>("process_tool_call_id")?,
        )?),
        row.try_get("provider_tool_call_id")?,
        row.try_get("completion_mode")?,
        OffsetDateTime::parse(&row.try_get::<String, _>("expires_at")?, &Rfc3339)?,
    )
}

pub(super) async fn insert_approval_event(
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

pub(super) async fn next_approval_sequence(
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

pub(super) async fn load_request_row(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    request_id: &ScopedApprovalRequestId,
) -> Result<sqlx::sqlite::SqliteRow> {
    sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
        .bind(request_id.to_string())
        .fetch_one(&mut **connection)
        .await
        .map_err(Into::into)
}

pub(super) async fn update_request_decision(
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

pub(super) fn same_request_binding(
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
        && existing.approver_route == request.approver_route
        && existing.target_project_id == request.target_project_id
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

pub(super) fn format_timestamp(value: OffsetDateTime) -> Result<String> {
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
    if summary_json.len() > zen_agent_domain::MAX_APPROVAL_PRESENTATION_BYTES {
        bail!("approval presentation exceeds aggregate ceiling");
    }
    let summary: zen_agent_domain::ApprovalPresentationV1 =
        canonical_json(&summary_json, "approval presentation")?;
    summary.validate()?;
    let trust_binding = row
        .try_get::<Option<String>, _>("trust_binding_json")?
        .map(|raw| zen_agent_domain::TrustedSessionApprovalBinding::from_persistence_json(&raw))
        .transpose()?;
    let record = ScopedApprovalRequestRecord {
        trust_binding,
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
        approver_route: zen_agent_domain::ApproverRoute::from_persistence(
            row.try_get("approver_route")?,
        )?,
        target_project_id: row
            .try_get::<Option<&str>, _>("target_project_id")?
            .map(|value| {
                parse_uuid(value, "target project identity").map(zen_agent_domain::ProjectId)
            })
            .transpose()?,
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
        effect_kind: zen_agent_domain::ExecutionEffectKind::parse_sql_label(
            row.try_get::<&str, _>("effect_kind")?,
        )?,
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
    let canonical = parsed.format(&Rfc3339)?;
    let normalized = value
        .strip_suffix('Z')
        .and_then(|stem| {
            let (head, frac) = stem.split_once('.')?;
            let trimmed = frac.trim_end_matches('0');
            if trimmed.is_empty() {
                Some(format!("{head}Z"))
            } else {
                Some(format!("{head}.{trimmed}Z"))
            }
        })
        .unwrap_or_else(|| value.to_owned());
    if canonical != normalized {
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
