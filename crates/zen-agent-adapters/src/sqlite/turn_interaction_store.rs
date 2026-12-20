use anyhow::{anyhow, ensure, Context, Result};
use async_trait::async_trait;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExecutionTodo, InteractionBinding, InteractionId, InteractionKind, InteractionState,
    NewTurnInteraction, PlanReview, PlanSubmission, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, TaskEventKind, TaskId, TaskLifecycleState,
    TaskStateChangedPayload, TaskTransitionedPayload, TodoWriteInput, TodoWriteOutcome,
    TurnCancelledPayload, TurnInteraction, UserId,
};
use zen_agent_ports::{InteractionClaim, InteractionRecoveryStage, TurnInteractionStorePort};

use super::{session_store::format_timestamp, RuntimeEventNotice, SqliteRuntimeStateStore};

const MAX_CHECKPOINT_BYTES: usize = 2 * 1024 * 1024;
const MAX_PAYLOAD_BYTES: usize = 128 * 1024;

impl SqliteRuntimeStateStore {
    pub async fn interaction_reserves_session(&self, session: &SessionId) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM interaction_session_reservations WHERE session_id = ?1)",
        )
        .bind(session.0.to_string())
        .fetch_one(&self.read_pool)
        .await?)
    }
}

fn micros(time: OffsetDateTime) -> Result<i64> {
    Ok(i64::try_from(
        time.unix_timestamp_nanos().div_euclid(1_000),
    )?)
}

fn uuid(row: &SqliteRow, column: &str) -> Result<Uuid> {
    Ok(Uuid::parse_str(row.try_get(column)?)?)
}

fn map_interaction(row: &SqliteRow) -> Result<TurnInteraction> {
    let kind = match row.try_get("kind")? {
        "question" => InteractionKind::Question,
        "plan_review" => InteractionKind::PlanReview,
        _ => return Err(anyhow!("interaction.invalid_stored_kind")),
    };
    let state = match row.try_get("state")? {
        "pending" => InteractionState::Pending,
        "resolved" => InteractionState::Resolved,
        "cancelled" => InteractionState::Cancelled,
        "expired" => InteractionState::Expired,
        _ => return Err(anyhow!("interaction.invalid_stored_state")),
    };
    let expiry: i64 = row.try_get("expires_at_us")?;
    Ok(TurnInteraction {
        interaction_id: InteractionId(uuid(row, "interaction_id")?),
        binding: InteractionBinding {
            owner_id: UserId(uuid(row, "owner_id")?),
            workspace_id: row.try_get("workspace_id")?,
            session_id: SessionId(uuid(row, "session_id")?),
            task_id: TaskId(uuid(row, "task_id")?),
            turn_id: row.try_get("turn_id")?,
            tool_call_id: row.try_get("tool_call_id")?,
        },
        kind,
        state,
        revision: u64::try_from(row.try_get::<i64, _>("revision")?)?,
        payload: serde_json::from_str(row.try_get("payload_json")?)?,
        expires_at: OffsetDateTime::from_unix_timestamp_nanos(i128::from(expiry) * 1_000)?,
    })
}

fn encode_bounded(value: &Value, max: usize) -> Result<String> {
    let encoded = serde_json::to_string(value)?;
    ensure!(encoded.len() <= max, "interaction.payload_too_large");
    Ok(encoded)
}

async fn write_plan_mode(
    connection: &mut SqliteConnection,
    session: &str,
    enabled: bool,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO session_plan_mode(session_id, enabled) VALUES (?1, ?2)
        ON CONFLICT(session_id) DO UPDATE SET enabled = excluded.enabled",
    )
    .bind(session)
    .bind(enabled)
    .execute(connection)
    .await?;
    Ok(())
}

async fn prepare_plan(
    connection: &mut SqliteConnection,
    session: &str,
    interaction: &NewTurnInteraction,
) -> Result<PlanReview> {
    let submission: PlanSubmission = serde_json::from_value(interaction.payload.clone())?;
    submission.validate()?;
    let enabled: Option<bool> =
        sqlx::query_scalar("SELECT enabled FROM session_plan_mode WHERE session_id = ?1")
            .bind(session)
            .fetch_optional(&mut *connection)
            .await?;
    ensure!(
        enabled.unwrap_or(interaction.plan_mode_default),
        "interaction.plan_mode_inactive"
    );
    let (current_revision, pending): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(MAX(plan_revision), 0), COALESCE(MAX(status = 'pending'), 0)
        FROM interaction_plans WHERE session_id = ?1",
    )
    .bind(session)
    .fetch_one(connection)
    .await?;
    ensure!(pending == 0, "interaction.plan_review_pending");
    let current_revision = u64::try_from(current_revision)?;
    ensure!(
        submission.expected_revision.unwrap_or(0) == current_revision,
        "interaction.revision_conflict"
    );
    Ok(PlanReview {
        plan_id: Uuid::new_v4().to_string(),
        plan_revision: current_revision + 1,
        digest: format!("{:x}", Sha256::digest(submission.markdown.as_bytes())),
        markdown: submission.markdown,
    })
}

async fn append_task_transition(
    connection: &mut SqliteConnection,
    task: &TaskId,
    from: TaskLifecycleState,
    to: TaskLifecycleState,
    reason: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let payload = serde_json::to_string(&TaskTransitionedPayload {
        from_state: from.as_str().to_owned(),
        to_state: to.as_str().to_owned(),
        reason: reason.to_owned(),
    })?;
    sqlx::query(
        r#"INSERT INTO task_events (event_id, task_id, sequence_no, event_kind, payload_json, recorded_at)
        SELECT ?1, ?2, COALESCE(MAX(sequence_no), 0) + 1, ?3, ?4, ?5
        FROM task_events WHERE task_id = ?2"#,
    )
    .bind(Uuid::new_v4().to_string())
    .bind(task.0.to_string())
    .bind(TaskEventKind::TaskTransitioned.as_str())
    .bind(payload)
    .bind(format_timestamp(now)?)
    .execute(connection)
    .await?;
    Ok(())
}

async fn append_session_transition(
    connection: &mut SqliteConnection,
    binding: &InteractionBinding,
    from: TaskLifecycleState,
    to: TaskLifecycleState,
    reason: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let payload = serde_json::to_string(&TaskStateChangedPayload {
        task_id: binding.task_id.0.to_string(),
        from_state: from.as_str().to_owned(),
        to_state: to.as_str().to_owned(),
        reason: reason.to_owned(),
    })?;
    sqlx::query(
        r#"INSERT INTO runtime_events (event_id, session_id, sequence_no, event_kind, payload_json, recorded_at)
        SELECT ?1, ?2, COALESCE(MAX(sequence_no), 0) + 1, ?3, ?4, ?5
        FROM runtime_events WHERE session_id = ?2"#,
    )
    .bind(Uuid::new_v4().to_string())
    .bind(binding.session_id.0.to_string())
    .bind(RuntimeEventKind::TaskStateChanged.as_str())
    .bind(payload)
    .bind(format_timestamp(now)?)
    .execute(connection)
    .await?;
    Ok(())
}

async fn finish_waiting_task(
    connection: &mut SqliteConnection,
    task: &TaskId,
    to: TaskLifecycleState,
    reason: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE tasks SET lifecycle_state = ?1, updated_at = ?2 WHERE task_id = ?3 AND lifecycle_state = 'WAITING_INTERACTION'",
    )
    .bind(to.as_str())
    .bind(format_timestamp(now)?)
    .bind(task.0.to_string())
    .execute(&mut *connection)
    .await?
    .rows_affected();
    ensure!(changed == 1, "interaction.task_binding_conflict");
    append_task_transition(
        connection,
        task,
        TaskLifecycleState::WaitingInteraction,
        to,
        reason,
        now,
    )
    .await
}

#[async_trait]
impl TurnInteractionStorePort for SqliteRuntimeStateStore {
    async fn plan_mode(&self, session: &SessionId, default_enabled: bool) -> Result<bool> {
        let enabled: Option<bool> =
            sqlx::query_scalar("SELECT enabled FROM session_plan_mode WHERE session_id = ?1")
                .bind(session.0.to_string())
                .fetch_optional(&self.read_pool)
                .await?;
        Ok(enabled.unwrap_or(default_enabled))
    }

    async fn set_plan_mode(&self, session: &SessionId, enabled: bool) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let session = session.0.to_string();
        if !enabled {
            let pending: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM interaction_plans WHERE session_id = ?1 AND status = 'pending')",
            )
            .bind(&session)
            .fetch_one(&mut *tx)
            .await?;
            ensure!(!pending, "interaction.plan_review_pending");
        }
        write_plan_mode(&mut tx, &session, enabled).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn execution_todo(&self, session: &SessionId) -> Result<Option<ExecutionTodo>> {
        let row: Option<(i64, String)> = sqlx::query_as(
            "SELECT revision, items_json FROM session_execution_todo WHERE session_id = ?1",
        )
        .bind(session.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        row.map(|(revision, items)| {
            Ok(ExecutionTodo {
                revision: u64::try_from(revision)?,
                items: serde_json::from_str(&items)?,
            })
        })
        .transpose()
    }

    async fn write_execution_todo(
        &self,
        session: &SessionId,
        input: TodoWriteInput,
        default_plan_mode: bool,
    ) -> Result<TodoWriteOutcome> {
        input.validate()?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let session_id = session.0.to_string();
        let enabled: Option<bool> =
            sqlx::query_scalar("SELECT enabled FROM session_plan_mode WHERE session_id = ?1")
                .bind(&session_id)
                .fetch_optional(&mut *tx)
                .await?;
        ensure!(
            !enabled.unwrap_or(default_plan_mode),
            "plan_mode.mutation_blocked"
        );
        let current: Option<(i64, String)> = sqlx::query_as(
            "SELECT revision, items_json FROM session_execution_todo WHERE session_id = ?1",
        )
        .bind(&session_id)
        .fetch_optional(&mut *tx)
        .await?;
        let current_revision =
            u64::try_from(current.as_ref().map_or(0, |(revision, _)| *revision))?;
        if input.expected_revision != current_revision {
            let items = current
                .map(|(_, items)| serde_json::from_str(&items))
                .transpose()?
                .unwrap_or_default();
            tx.rollback().await?;
            return Ok(TodoWriteOutcome::Conflict(ExecutionTodo {
                revision: current_revision,
                items,
            }));
        }
        let snapshot = ExecutionTodo {
            revision: current_revision + 1,
            items: input.items,
        };
        sqlx::query(
            "INSERT INTO session_execution_todo (session_id, revision, items_json) VALUES (?1, ?2, ?3)
            ON CONFLICT(session_id) DO UPDATE SET revision = excluded.revision, items_json = excluded.items_json",
        )
        .bind(session_id)
        .bind(i64::try_from(snapshot.revision)?)
        .bind(serde_json::to_string(&snapshot.items)?)
        .execute(&mut *tx)
        .await?;
        super::runtime_event_store::append_runtime_event_on(
            &mut tx,
            RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::ExecutionTodoChanged,
                payload_json: serde_json::to_string(&snapshot)?,
                recorded_at: OffsetDateTime::now_utc(),
            },
        )
        .await?;
        tx.commit().await?;
        self.notify_runtime_event(RuntimeEventNotice::Session(session.clone()));
        Ok(TodoWriteOutcome::Updated(snapshot))
    }

    async fn pause_for_interaction(
        &self,
        interaction: &NewTurnInteraction,
        previous_claim: Option<&InteractionClaim>,
        now: OffsetDateTime,
    ) -> Result<()> {
        let binding = &interaction.binding;
        let expiry = micros(interaction.expires_at)?;
        ensure!(expiry > micros(now)?, "interaction.invalid_expiration");
        ensure!(
            !binding.turn_id.is_empty() && !binding.tool_call_id.is_empty(),
            "interaction.invalid_call_binding"
        );
        interaction
            .checkpoint
            .batch(interaction.kind, &binding.tool_call_id)?;
        let checkpoint = serde_json::to_string(&interaction.checkpoint)?;
        ensure!(
            checkpoint.len() <= MAX_CHECKPOINT_BYTES,
            "interaction.checkpoint_too_large"
        );
        let kind = match interaction.kind {
            InteractionKind::Question => "question",
            InteractionKind::PlanReview => "plan_review",
        };

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(claim) = previous_claim {
            let previous = &claim.interaction.binding;
            ensure!(
                previous.session_id == binding.session_id
                    && previous.task_id == binding.task_id
                    && previous.turn_id == binding.turn_id,
                "interaction.task_binding_conflict"
            );
            close_claim(&mut tx, claim, now).await?;
        }
        let session = binding.session_id.0.to_string();
        let task = binding.task_id.0.to_string();
        let owner = binding.owner_id.0.to_string();
        let plan = match interaction.kind {
            InteractionKind::PlanReview => {
                Some(prepare_plan(&mut tx, &session, interaction).await?)
            }
            InteractionKind::Question => None,
        };
        let payload = match &plan {
            Some(plan) => encode_bounded(&serde_json::to_value(plan)?, MAX_PAYLOAD_BYTES)?,
            None => encode_bounded(&interaction.payload, MAX_PAYLOAD_BYTES)?,
        };
        let changed = sqlx::query(
            r#"UPDATE tasks SET lifecycle_state = 'WAITING_INTERACTION', updated_at = ?1
            WHERE task_id = ?2 AND session_id = ?3 AND turn_id = ?4 AND workspace_id = ?5
            AND lifecycle_state = 'EXECUTING' AND EXISTS (
                SELECT 1 FROM sessions s WHERE s.session_id = ?3 AND s.owner_id = ?6
                AND s.workspace_id = ?5 AND s.governance_stop_required = 0
            )"#,
        )
        .bind(format_timestamp(now)?)
        .bind(&task)
        .bind(&session)
        .bind(&binding.turn_id)
        .bind(&binding.workspace_id)
        .bind(&owner)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        ensure!(changed == 1, "interaction.task_binding_conflict");

        sqlx::query(
            r#"INSERT INTO turn_interactions (
                interaction_id, session_id, task_id, workspace_id, owner_id, turn_id,
                tool_call_id, kind, state, payload_json, checkpoint_json, expires_at_us
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?10, ?11)"#,
        )
        .bind(interaction.interaction_id.0.to_string())
        .bind(&session)
        .bind(&task)
        .bind(&binding.workspace_id)
        .bind(&owner)
        .bind(&binding.turn_id)
        .bind(&binding.tool_call_id)
        .bind(kind)
        .bind(payload)
        .bind(checkpoint)
        .bind(expiry)
        .execute(&mut *tx)
        .await?;
        if let Some(plan) = plan {
            write_plan_mode(&mut tx, &session, true).await?;
            sqlx::query(
                "INSERT INTO interaction_plans
                (plan_id, session_id, interaction_id, plan_revision, digest, markdown, status)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending')",
            )
            .bind(plan.plan_id)
            .bind(&session)
            .bind(interaction.interaction_id.0.to_string())
            .bind(i64::try_from(plan.plan_revision)?)
            .bind(plan.digest)
            .bind(plan.markdown)
            .execute(&mut *tx)
            .await?;
        }
        append_task_transition(
            &mut tx,
            &binding.task_id,
            TaskLifecycleState::Executing,
            TaskLifecycleState::WaitingInteraction,
            "interaction.waiting",
            now,
        )
        .await?;
        append_session_transition(
            &mut tx,
            binding,
            TaskLifecycleState::Executing,
            TaskLifecycleState::WaitingInteraction,
            "interaction.waiting",
            now,
        )
        .await?;
        tx.commit().await?;
        self.notify_runtime_event(RuntimeEventNotice::Task(binding.task_id.clone()));
        self.notify_runtime_event(RuntimeEventNotice::Session(binding.session_id.clone()));
        Ok(())
    }

    async fn pending_interaction(
        &self,
        session: &SessionId,
        owner: UserId,
    ) -> Result<Option<TurnInteraction>> {
        sqlx::query(
            r#"SELECT i.interaction_id, i.session_id, i.task_id, i.workspace_id, i.owner_id,
                i.turn_id, i.tool_call_id, i.kind, i.state, i.revision, i.payload_json, i.expires_at_us
            FROM turn_interactions i JOIN sessions s ON i.session_id = s.session_id
            WHERE i.session_id = ?1 AND i.owner_id = ?2 AND s.owner_id = ?2
                AND s.workspace_id = i.workspace_id AND s.governance_stop_required = 0
                AND i.state = 'pending' AND i.closed = 0"#,
        )
        .bind(session.0.to_string())
        .bind(owner.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?
        .as_ref()
        .map(map_interaction)
        .transpose()
    }

    async fn get_interaction(
        &self,
        session: &SessionId,
        owner: UserId,
        id: &InteractionId,
    ) -> Result<Option<TurnInteraction>> {
        sqlx::query(
            r#"SELECT i.* FROM turn_interactions i JOIN sessions s ON i.session_id = s.session_id
            WHERE i.session_id = ?1 AND i.owner_id = ?2 AND s.owner_id = ?2
                AND s.workspace_id = i.workspace_id AND s.governance_stop_required = 0
                AND i.interaction_id = ?3"#,
        )
        .bind(session.0.to_string())
        .bind(owner.0.to_string())
        .bind(id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?
        .as_ref()
        .map(map_interaction)
        .transpose()
    }

    async fn resolve_interaction(
        &self,
        session: &SessionId,
        owner: UserId,
        id: &InteractionId,
        expected_revision: u64,
        state: InteractionState,
        decision: &Value,
        now: OffsetDateTime,
    ) -> Result<()> {
        ensure!(
            matches!(
                state,
                InteractionState::Resolved | InteractionState::Cancelled
            ),
            "interaction.invalid_decision_state"
        );
        let encoded_decision = encode_bounded(decision, MAX_PAYLOAD_BYTES)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let session = session.0.to_string();
        let owner = owner.0.to_string();
        let id = id.0.to_string();
        let kind: String = sqlx::query_scalar(
            r#"SELECT i.kind FROM turn_interactions i
            JOIN sessions s ON i.session_id = s.session_id
            WHERE i.interaction_id = ?1 AND i.session_id = ?2 AND i.owner_id = ?3
                AND s.owner_id = ?3 AND s.workspace_id = i.workspace_id
                AND s.governance_stop_required = 0"#,
        )
        .bind(&id)
        .bind(&session)
        .bind(&owner)
        .fetch_optional(&mut *tx)
        .await?
        .context("team.resource.not_found")?;

        let changed = sqlx::query(
            r#"UPDATE turn_interactions SET state = ?1, revision = revision + 1, decision_json = ?2
            WHERE interaction_id = ?3 AND state = 'pending' AND closed = 0
                AND revision = ?4 AND expires_at_us > ?5"#,
        )
        .bind(state.as_str())
        .bind(encoded_decision)
        .bind(&id)
        .bind(i64::try_from(expected_revision).context("interaction.revision_conflict")?)
        .bind(micros(now)?)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        ensure!(changed == 1, "interaction.revision_conflict");
        if kind == "plan_review" {
            let status = decision["status"]
                .as_str()
                .context("interaction.invalid_decision")?;
            let changed = if state == InteractionState::Cancelled {
                sqlx::query(
                    "UPDATE interaction_plans SET status = 'cancelled' WHERE interaction_id = ?1 AND status = 'pending'",
                )
                .bind(&id)
                .execute(&mut *tx)
                .await?
                .rows_affected()
            } else {
                ensure!(
                    matches!(status, "approved" | "returned"),
                    "interaction.invalid_decision"
                );
                let revision = decision["plan_revision"]
                    .as_i64()
                    .context("interaction.revision_conflict")?;
                sqlx::query(
                    "UPDATE interaction_plans SET status = ?1, feedback = ?2
                    WHERE interaction_id = ?3 AND status = 'pending'
                        AND plan_id = ?4 AND plan_revision = ?5 AND digest = ?6",
                )
                .bind(status)
                .bind(decision["feedback"].as_str())
                .bind(&id)
                .bind(decision["plan_id"].as_str())
                .bind(revision)
                .bind(decision["digest"].as_str())
                .execute(&mut *tx)
                .await?
                .rows_affected()
            };
            ensure!(changed == 1, "interaction.revision_conflict");
            if state == InteractionState::Resolved && status == "approved" {
                write_plan_mode(&mut tx, &session, false).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    async fn claim_interaction(
        &self,
        now: OffsetDateTime,
        lease_until: OffsetDateTime,
    ) -> Result<Option<InteractionClaim>> {
        let now = micros(now)?;
        let until = micros(lease_until)?;
        ensure!(until > now, "interaction.invalid_lease");
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            r#"UPDATE turn_interactions SET state = 'expired', revision = revision + 1,
                decision_json = '{"status":"expired"}'
            WHERE interaction_id IN (
                SELECT interaction_id FROM turn_interactions
                WHERE state = 'pending' AND closed = 0 AND expires_at_us <= ?1
                ORDER BY expires_at_us, interaction_id LIMIT 32
            )"#,
        )
        .bind(now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE interaction_plans SET status = 'expired' WHERE status = 'pending'
            AND interaction_id IN (SELECT interaction_id FROM turn_interactions WHERE state = 'expired')",
        )
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query(
            r#"UPDATE turn_interactions SET lease_until_us = ?1, lease_generation = lease_generation + 1
            WHERE interaction_id = (
                SELECT interaction_id FROM turn_interactions WHERE decision_json IS NOT NULL
                    AND closed = 0 AND (lease_until_us IS NULL OR lease_until_us <= ?2)
                ORDER BY lease_until_us, expires_at_us, interaction_id LIMIT 1
            ) RETURNING *"#,
        )
        .bind(until)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        let claim = row.as_ref().map(map_claim).transpose()?;
        tx.commit().await?;
        Ok(claim)
    }

    async fn claim_interaction_by_id(
        &self,
        session: &SessionId,
        id: &InteractionId,
        now: OffsetDateTime,
        lease_until: OffsetDateTime,
    ) -> Result<Option<InteractionClaim>> {
        ensure!(lease_until > now, "interaction.invalid_lease");
        let now = micros(now)?;
        let until = micros(lease_until)?;
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            r#"UPDATE turn_interactions SET lease_until_us = ?1, lease_generation = lease_generation + 1
            WHERE interaction_id = ?3 AND session_id = ?4 AND decision_json IS NOT NULL
                AND closed = 0 AND (lease_until_us IS NULL OR lease_until_us <= ?2)
            RETURNING *"#,
        )
        .bind(until)
        .bind(now)
        .bind(id.0.to_string())
        .bind(session.0.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let claim = row.as_ref().map(map_claim).transpose()?;
        tx.commit().await?;
        Ok(claim)
    }

    async fn renew_interaction_claim(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
        lease_until: OffsetDateTime,
    ) -> Result<()> {
        ensure!(lease_until > now, "interaction.invalid_lease");
        let changed = sqlx::query(
            r#"UPDATE turn_interactions SET lease_until_us = MAX(lease_until_us, ?1)
            WHERE interaction_id = ?2 AND lease_generation = ?3 AND lease_until_us > ?4 AND closed = 0"#,
        )
        .bind(micros(lease_until)?)
        .bind(claim.interaction.interaction_id.0.to_string())
        .bind(i64::try_from(claim.generation)?)
        .bind(micros(now)?)
        .execute(&self.pool)
        .await?
        .rows_affected();
        ensure!(changed == 1, "interaction.lease_lost");
        Ok(())
    }

    async fn record_interaction_result(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<Value> {
        let result: String = sqlx::query_scalar(
            r#"UPDATE turn_interactions SET result_json = COALESCE(result_json, decision_json)
            WHERE interaction_id = ?1 AND lease_generation = ?2 AND lease_until_us > ?3
                AND closed = 0 AND model_start_generation IS NULL
            RETURNING result_json"#,
        )
        .bind(claim.interaction.interaction_id.0.to_string())
        .bind(i64::try_from(claim.generation)?)
        .bind(micros(now)?)
        .fetch_optional(&self.pool)
        .await?
        .context("interaction.lease_lost_or_model_started")?;
        Ok(serde_json::from_str(&result)?)
    }

    async fn mark_interaction_model_started(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let changed = sqlx::query(
            r#"UPDATE turn_interactions SET model_start_generation = lease_generation
            WHERE interaction_id = ?1 AND lease_generation = ?2 AND lease_until_us > ?3
                AND closed = 0 AND model_start_generation IS NULL AND result_json IS NOT NULL"#,
        )
        .bind(claim.interaction.interaction_id.0.to_string())
        .bind(i64::try_from(claim.generation)?)
        .bind(micros(now)?)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        ensure!(changed == 1, "interaction.lease_lost_or_model_started");
        let binding = &claim.interaction.binding;
        finish_waiting_task(
            &mut tx,
            &binding.task_id,
            TaskLifecycleState::Executing,
            "interaction.resuming",
            now,
        )
        .await?;
        append_session_transition(
            &mut tx,
            binding,
            TaskLifecycleState::WaitingInteraction,
            TaskLifecycleState::Executing,
            "interaction.resuming",
            now,
        )
        .await?;
        tx.commit().await?;
        self.notify_runtime_event(RuntimeEventNotice::Task(binding.task_id.clone()));
        self.notify_runtime_event(RuntimeEventNotice::Session(binding.session_id.clone()));
        Ok(())
    }

    async fn fail_ambiguous_interaction(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let task: String = sqlx::query_scalar(
            r#"UPDATE turn_interactions SET closed = 1, checkpoint_json = '{}', lease_until_us = NULL
            WHERE interaction_id = ?1 AND lease_generation = ?2 AND lease_until_us > ?3
                AND closed = 0 AND lease_generation > model_start_generation
            RETURNING task_id"#,
        )
        .bind(claim.interaction.interaction_id.0.to_string())
        .bind(i64::try_from(claim.generation)?)
        .bind(micros(now)?)
        .fetch_optional(&mut *tx)
        .await?
        .context("interaction.lease_lost_or_model_not_abandoned")?;
        let task = TaskId(Uuid::parse_str(&task)?);
        let previous: String =
            sqlx::query_scalar("SELECT lifecycle_state FROM tasks WHERE task_id = ?1")
                .bind(task.0.to_string())
                .fetch_one(&mut *tx)
                .await?;
        if matches!(previous.as_str(), "EXECUTING" | "WAITING_TOOL") {
            let from = if previous == "EXECUTING" {
                TaskLifecycleState::Executing
            } else {
                TaskLifecycleState::WaitingTool
            };
            let reason = "interaction.model_outcome_unknown";
            sqlx::query(
                "UPDATE tasks SET lifecycle_state = 'FAILED', updated_at = ?1 WHERE task_id = ?2",
            )
            .bind(format_timestamp(now)?)
            .bind(task.0.to_string())
            .execute(&mut *tx)
            .await?;
            append_task_transition(
                &mut tx,
                &task,
                from.clone(),
                TaskLifecycleState::Failed,
                reason,
                now,
            )
            .await?;
            append_session_transition(
                &mut tx,
                &claim.interaction.binding,
                from,
                TaskLifecycleState::Failed,
                reason,
                now,
            )
            .await?;
        }
        tx.commit().await?;
        self.notify_runtime_event(RuntimeEventNotice::Task(task));
        self.notify_runtime_event(RuntimeEventNotice::Session(
            claim.interaction.binding.session_id.clone(),
        ));
        Ok(())
    }

    async fn finish_interaction_claim(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        close_claim(&mut tx, claim, now).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn fail_waiting_interaction(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<()> {
        let binding = &claim.interaction.binding;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        close_claim(&mut tx, claim, now).await?;
        let reason = "interaction.resume_authority_unavailable";
        finish_waiting_task(
            &mut tx,
            &binding.task_id,
            TaskLifecycleState::Failed,
            reason,
            now,
        )
        .await?;
        append_session_transition(
            &mut tx,
            binding,
            TaskLifecycleState::WaitingInteraction,
            TaskLifecycleState::Failed,
            reason,
            now,
        )
        .await?;
        tx.commit().await?;
        self.notify_runtime_event(RuntimeEventNotice::Task(binding.task_id.clone()));
        self.notify_runtime_event(RuntimeEventNotice::Session(binding.session_id.clone()));
        Ok(())
    }

    async fn cancel_interaction_turn(
        &self,
        session: &SessionId,
        owner: UserId,
        turn_id: &str,
        request_id: &str,
        reason: &str,
        now: OffsetDateTime,
    ) -> Result<Option<u64>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let cancelled: Option<(String, String)> = sqlx::query_as(
            r#"UPDATE turn_interactions SET closed = 1, checkpoint_json = '{}', lease_until_us = NULL,
                revision = revision + CASE WHEN state = 'pending' THEN 1 ELSE 0 END,
                state = CASE WHEN state = 'pending' THEN 'cancelled' ELSE state END
            WHERE session_id = ?1 AND owner_id = ?2 AND turn_id = ?3 AND closed = 0
                AND model_start_generation IS NULL AND EXISTS (
                    SELECT 1 FROM sessions s WHERE s.session_id = ?1 AND s.owner_id = ?2
                )
            RETURNING task_id, interaction_id"#,
        )
        .bind(session.0.to_string())
        .bind(owner.0.to_string())
        .bind(turn_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((task, interaction)) = cancelled else {
            return Ok(None);
        };
        sqlx::query(
            "UPDATE interaction_plans SET status = 'cancelled' WHERE interaction_id = ?1 AND status = 'pending'",
        )
        .bind(interaction)
        .execute(&mut *tx)
        .await?;
        let task = TaskId(Uuid::parse_str(&task)?);
        finish_waiting_task(
            &mut tx,
            &task,
            TaskLifecycleState::Canceled,
            "interaction.turn_cancelled",
            now,
        )
        .await?;
        append_session_transition(
            &mut tx,
            &InteractionBinding {
                owner_id: owner,
                workspace_id: String::new(),
                session_id: session.clone(),
                task_id: task.clone(),
                turn_id: turn_id.to_owned(),
                tool_call_id: String::new(),
            },
            TaskLifecycleState::WaitingInteraction,
            TaskLifecycleState::Canceled,
            "interaction.turn_cancelled",
            now,
        )
        .await?;
        let event = super::runtime_event_store::append_runtime_event_on(
            &mut tx,
            RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::TurnCancelled,
                payload_json: serde_json::to_string(&TurnCancelledPayload {
                    session_id: session.0.to_string(),
                    task_id: task.0.to_string(),
                    turn_id: turn_id.to_owned(),
                    cancel_request_id: request_id.to_owned(),
                    reason: reason.to_owned(),
                    quiesced_at: format_timestamp(now)?,
                    last_tool_call_id: None,
                    terminal_outcome: "CANCELLED".to_owned(),
                })?,
                recorded_at: now,
            },
        )
        .await?;
        let sequence = u64::try_from(event.sequence_no)?;
        tx.commit().await?;
        self.notify_runtime_event(RuntimeEventNotice::Task(task));
        self.notify_runtime_event(RuntimeEventNotice::Session(session.clone()));
        Ok(Some(sequence))
    }
}

async fn close_claim(
    connection: &mut SqliteConnection,
    claim: &InteractionClaim,
    now: OffsetDateTime,
) -> Result<()> {
    let changed = sqlx::query(
        r#"UPDATE turn_interactions SET closed = 1, checkpoint_json = '{}', lease_until_us = NULL
        WHERE interaction_id = ?1 AND lease_generation = ?2 AND lease_until_us > ?3 AND closed = 0"#,
    )
    .bind(claim.interaction.interaction_id.0.to_string())
    .bind(i64::try_from(claim.generation)?)
    .bind(micros(now)?)
    .execute(connection)
    .await?
    .rows_affected();
    ensure!(changed == 1, "interaction.lease_lost");
    Ok(())
}

fn map_claim(row: &SqliteRow) -> Result<InteractionClaim> {
    let stage = if row
        .try_get::<Option<i64>, _>("model_start_generation")?
        .is_some()
    {
        InteractionRecoveryStage::ModelStartRecorded
    } else if row.try_get::<Option<String>, _>("result_json")?.is_some() {
        InteractionRecoveryStage::ToolResultRecorded
    } else {
        InteractionRecoveryStage::DecisionRecorded
    };
    Ok(InteractionClaim {
        interaction: map_interaction(row)?,
        checkpoint: serde_json::from_str(row.try_get("checkpoint_json")?)?,
        generation: u64::try_from(row.try_get::<i64, _>("lease_generation")?)?,
        stage,
    })
}
