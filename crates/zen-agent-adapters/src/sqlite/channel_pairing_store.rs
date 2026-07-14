use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelBindingDecision, ChannelBindingDecisionKind, ChannelDeliveryPurpose, ChannelId,
    ChannelIdentityBindingId, ChannelPairingChallenge, ChannelPairingChallengeId,
    ChannelPairingState, ChannelThreadBindingId, ChannelTraceId, DeliveryAttempt,
    DeliveryAttemptId, DeliveryAttemptState, EgressEvent, EgressEventId, EgressEventKind,
};
use zen_agent_ports::{
    ChannelPairingAttemptOutcome, ChannelPairingAttemptRequest, ChannelPairingCompletionOutcome,
    ChannelPairingCompletionRequest, ChannelPairingDeliveryEnqueueOutcome,
    ChannelPairingDeliveryEnqueueRequest, ChannelPairingStorePort,
};

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

#[async_trait]
impl ChannelPairingStorePort for SqliteRuntimeStateStore {
    async fn create_or_reuse_pairing_challenge(
        &self,
        challenge: ChannelPairingChallenge,
    ) -> Result<ChannelPairingChallenge> {
        challenge.validate()?;
        ensure!(
            challenge.state == ChannelPairingState::Pending,
            "new channel pairing challenge must be pending"
        );
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = create_or_reuse_locked(&mut connection, &challenge).await;
        finish_transaction(&mut connection, result).await
    }

    async fn get_active_pairing_challenge(
        &self,
        channel_id: &ChannelId,
        external_user_id: &str,
        external_thread_id: &str,
        now: OffsetDateTime,
    ) -> Result<Option<ChannelPairingChallenge>> {
        let row = sqlx::query(
            r#"
            SELECT pairing_challenge_id, channel_trace_id, channel_id, external_user_id,
                   external_thread_id, identity_binding_id, thread_binding_id, code_digest,
                   code_derivation_key_ref, state, attempt_count, max_attempts, expires_at,
                   created_at, consumed_at
            FROM channel_pairing_challenges
            WHERE channel_id = ?1 AND external_user_id = ?2 AND external_thread_id = ?3
              AND state = 'PENDING' AND expires_at > ?4
            ORDER BY created_at DESC, pairing_challenge_id DESC
            LIMIT 1
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(external_user_id)
        .bind(external_thread_id)
        .bind(format_timestamp(now)?)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_pairing_challenge_row).transpose()
    }

    async fn get_latest_pairing_challenge(
        &self,
        channel_id: &ChannelId,
        external_user_id: &str,
        external_thread_id: &str,
    ) -> Result<Option<ChannelPairingChallenge>> {
        let row = sqlx::query(
            r#"
            SELECT pairing_challenge_id, channel_trace_id, channel_id, external_user_id,
                   external_thread_id, identity_binding_id, thread_binding_id, code_digest,
                   code_derivation_key_ref, state, attempt_count, max_attempts, expires_at,
                   created_at, consumed_at
            FROM channel_pairing_challenges
            WHERE channel_id = ?1 AND external_user_id = ?2 AND external_thread_id = ?3
            ORDER BY created_at DESC, pairing_challenge_id DESC
            LIMIT 1
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(external_user_id)
        .bind(external_thread_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_pairing_challenge_row).transpose()
    }

    async fn complete_pairing_challenge(
        &self,
        request: ChannelPairingCompletionRequest,
    ) -> Result<ChannelPairingCompletionOutcome> {
        request.validate()?;
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = complete_pairing_challenge_locked(&mut connection, &request).await;
        finish_transaction(&mut connection, result).await
    }

    async fn expire_pairing_challenge(
        &self,
        challenge_id: &ChannelPairingChallengeId,
        now: OffsetDateTime,
    ) -> Result<Option<ChannelPairingChallenge>> {
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = expire_pairing_challenge_locked(&mut connection, challenge_id, now).await;
        finish_transaction(&mut connection, result).await
    }

    async fn enqueue_pairing_delivery(
        &self,
        request: ChannelPairingDeliveryEnqueueRequest,
    ) -> Result<ChannelPairingDeliveryEnqueueOutcome> {
        request.validate()?;
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = enqueue_pairing_delivery_locked(&mut connection, &request).await;
        finish_transaction(&mut connection, result).await
    }

    async fn apply_pairing_attempt(
        &self,
        request: ChannelPairingAttemptRequest,
    ) -> Result<ChannelPairingAttemptOutcome> {
        request.validate()?;
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = apply_pairing_attempt_locked(&mut connection, &request).await;
        finish_transaction(&mut connection, result).await
    }

    async fn list_pairing_challenges(
        &self,
        channel_id: Option<&ChannelId>,
        limit: usize,
    ) -> Result<Vec<ChannelPairingChallenge>> {
        let limit = i64::try_from(limit.clamp(1, 100))?;
        let rows = if let Some(channel_id) = channel_id {
            sqlx::query(
                r#"
                SELECT pairing_challenge_id, channel_trace_id, channel_id, external_user_id,
                       external_thread_id, identity_binding_id, thread_binding_id, code_digest,
                       code_derivation_key_ref, state, attempt_count, max_attempts, expires_at,
                       created_at, consumed_at
                FROM channel_pairing_challenges
                WHERE channel_id = ?1
                ORDER BY created_at DESC, pairing_challenge_id DESC
                LIMIT ?2
                "#,
            )
            .bind(channel_id.0.to_string())
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT pairing_challenge_id, channel_trace_id, channel_id, external_user_id,
                       external_thread_id, identity_binding_id, thread_binding_id, code_digest,
                       code_derivation_key_ref, state, attempt_count, max_attempts, expires_at,
                       created_at, consumed_at
                FROM channel_pairing_challenges
                ORDER BY created_at DESC, pairing_challenge_id DESC
                LIMIT ?1
                "#,
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };
        rows.into_iter().map(map_pairing_challenge_row).collect()
    }
}

async fn finish_transaction<T>(connection: &mut SqliteConnection, result: Result<T>) -> Result<T> {
    match result {
        Ok(value) => {
            sqlx::query("COMMIT").execute(connection).await?;
            Ok(value)
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(connection).await;
            Err(error)
        }
    }
}

async fn create_or_reuse_locked(
    connection: &mut SqliteConnection,
    challenge: &ChannelPairingChallenge,
) -> Result<ChannelPairingChallenge> {
    if let Some(existing) = select_active_pairing_challenge(
        connection,
        &challenge.channel_id,
        &challenge.external_user_id,
        &challenge.external_thread_id,
        challenge.created_at,
    )
    .await?
    {
        return Ok(existing);
    }

    sqlx::query(
        r#"
        INSERT INTO channel_pairing_challenges (
            pairing_challenge_id, channel_trace_id, channel_id, external_user_id,
            external_thread_id, identity_binding_id, thread_binding_id, code_digest,
            code_derivation_key_ref, state, attempt_count, max_attempts, expires_at,
            created_at, consumed_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        "#,
    )
    .bind(challenge.pairing_challenge_id.0.to_string())
    .bind(challenge.channel_trace_id.0.to_string())
    .bind(challenge.channel_id.0.to_string())
    .bind(&challenge.external_user_id)
    .bind(&challenge.external_thread_id)
    .bind(
        challenge
            .identity_binding_id
            .as_ref()
            .map(|value| value.0.to_string()),
    )
    .bind(
        challenge
            .thread_binding_id
            .as_ref()
            .map(|value| value.0.to_string()),
    )
    .bind(&challenge.code_digest)
    .bind(&challenge.code_derivation_key_ref)
    .bind(challenge.state.as_str())
    .bind(i64::from(challenge.attempt_count))
    .bind(i64::from(challenge.max_attempts))
    .bind(format_timestamp(challenge.expires_at)?)
    .bind(format_timestamp(challenge.created_at)?)
    .bind(optional_timestamp(challenge.consumed_at)?)
    .execute(&mut *connection)
    .await?;
    Ok(challenge.clone())
}

async fn apply_pairing_attempt_locked(
    connection: &mut SqliteConnection,
    request: &ChannelPairingAttemptRequest,
) -> Result<ChannelPairingAttemptOutcome> {
    let challenge = select_pairing_challenge(connection, &request.pairing_challenge_id)
        .await?
        .ok_or_else(|| anyhow!("channel pairing challenge not found"))?;
    if challenge.state != ChannelPairingState::Pending {
        return Ok(terminal_outcome(challenge));
    }

    if request.now >= challenge.expires_at {
        let changed = update_pairing_state(
            connection,
            &challenge,
            ChannelPairingState::Expired,
            challenge.attempt_count,
            Some(request.now),
        )
        .await?;
        if !changed {
            return reload_terminal_outcome(connection, &request.pairing_challenge_id).await;
        }
        return Ok(ChannelPairingAttemptOutcome::Expired(
            select_pairing_challenge(connection, &request.pairing_challenge_id)
                .await?
                .ok_or_else(|| anyhow!("expired pairing challenge disappeared"))?,
        ));
    }

    if !constant_time_eq(
        challenge.code_digest.as_bytes(),
        request.candidate_code_digest.as_bytes(),
    ) {
        let attempt_count = challenge
            .attempt_count
            .checked_add(1)
            .ok_or_else(|| anyhow!("channel pairing attempt count overflow"))?;
        let locked = attempt_count >= challenge.max_attempts;
        let changed = update_pairing_state(
            connection,
            &challenge,
            if locked {
                ChannelPairingState::Locked
            } else {
                ChannelPairingState::Pending
            },
            attempt_count,
            locked.then_some(request.now),
        )
        .await?;
        if !changed {
            return reload_terminal_outcome(connection, &request.pairing_challenge_id).await;
        }
        let updated = select_pairing_challenge(connection, &request.pairing_challenge_id)
            .await?
            .ok_or_else(|| anyhow!("updated pairing challenge disappeared"))?;
        if locked {
            return Ok(ChannelPairingAttemptOutcome::Locked(updated));
        }
        return Ok(ChannelPairingAttemptOutcome::Invalid {
            attempts_remaining: updated.max_attempts - updated.attempt_count,
            challenge: updated,
        });
    }

    let changed = update_pairing_state(
        connection,
        &challenge,
        request.requested_terminal_state,
        challenge.attempt_count,
        Some(request.now),
    )
    .await?;
    if !changed {
        return reload_terminal_outcome(connection, &request.pairing_challenge_id).await;
    }
    let consumed = select_pairing_challenge(connection, &request.pairing_challenge_id)
        .await?
        .ok_or_else(|| anyhow!("consumed pairing challenge disappeared"))?;
    Ok(ChannelPairingAttemptOutcome::Consumed(consumed))
}

async fn complete_pairing_challenge_locked(
    connection: &mut SqliteConnection,
    request: &ChannelPairingCompletionRequest,
) -> Result<ChannelPairingCompletionOutcome> {
    let challenge = select_pairing_challenge(connection, &request.pairing_challenge_id)
        .await?
        .ok_or_else(|| anyhow!("channel pairing challenge not found"))?;
    if challenge.channel_id != request.channel_id
        || challenge.channel_trace_id != request.channel_trace_id
        || challenge.external_user_id != request.external_user_id
        || challenge.external_thread_id != request.external_thread_id
    {
        return Ok(ChannelPairingCompletionOutcome::ScopeMismatch(challenge));
    }
    if challenge.state != ChannelPairingState::Pending {
        return Ok(completion_terminal_outcome(challenge));
    }
    if request.now >= challenge.expires_at {
        let changed = update_pairing_state(
            connection,
            &challenge,
            ChannelPairingState::Expired,
            challenge.attempt_count,
            Some(request.now),
        )
        .await?;
        let updated = if changed {
            select_pairing_challenge(connection, &request.pairing_challenge_id)
                .await?
                .ok_or_else(|| anyhow!("expired pairing challenge disappeared"))?
        } else {
            select_pairing_challenge(connection, &request.pairing_challenge_id)
                .await?
                .ok_or_else(|| anyhow!("pairing challenge disappeared"))?
        };
        return Ok(completion_terminal_outcome(updated));
    }
    if !constant_time_eq(
        challenge.code_digest.as_bytes(),
        request.candidate_code_digest.as_bytes(),
    ) {
        let attempt_count = challenge
            .attempt_count
            .checked_add(1)
            .ok_or_else(|| anyhow!("channel pairing attempt count overflow"))?;
        let locked = attempt_count >= challenge.max_attempts;
        let changed = update_pairing_state(
            connection,
            &challenge,
            if locked {
                ChannelPairingState::Locked
            } else {
                ChannelPairingState::Pending
            },
            attempt_count,
            locked.then_some(request.now),
        )
        .await?;
        ensure!(
            changed,
            "pairing challenge changed during locked completion transaction"
        );
        let updated = select_pairing_challenge(connection, &request.pairing_challenge_id)
            .await?
            .ok_or_else(|| anyhow!("updated pairing challenge disappeared"))?;
        return if locked {
            Ok(ChannelPairingCompletionOutcome::Locked(updated))
        } else {
            Ok(ChannelPairingCompletionOutcome::Invalid {
                attempts_remaining: updated.max_attempts - updated.attempt_count,
                challenge: updated,
            })
        };
    }

    let identity_binding_id = challenge
        .identity_binding_id
        .as_ref()
        .ok_or_else(|| anyhow!("pairing challenge identity binding is missing"))?;
    let thread_binding_id = challenge
        .thread_binding_id
        .as_ref()
        .ok_or_else(|| anyhow!("pairing challenge thread binding is missing"))?;
    let target_state = match request.requested_terminal_state {
        ChannelPairingState::Approved => "ACTIVE",
        ChannelPairingState::Rejected => "REJECTED",
        _ => unreachable!(),
    };
    let decision_kind = match request.requested_terminal_state {
        ChannelPairingState::Approved => ChannelBindingDecisionKind::PairingApproved,
        ChannelPairingState::Rejected => ChannelBindingDecisionKind::PairingRejected,
        _ => unreachable!(),
    };
    ensure!(
        update_pairing_state(
            connection,
            &challenge,
            request.requested_terminal_state,
            challenge.attempt_count,
            Some(request.now),
        )
        .await?,
        "pairing challenge changed during completion transaction"
    );
    let identity_update = sqlx::query(
        r#"
        UPDATE channel_identity_bindings
        SET state = ?1, updated_at = ?2
        WHERE identity_binding_id = ?3 AND channel_id = ?4 AND external_user_id = ?5
          AND state = 'REVIEW_NEEDED'
        "#,
    )
    .bind(target_state)
    .bind(format_timestamp(request.now)?)
    .bind(identity_binding_id.0.to_string())
    .bind(request.channel_id.0.to_string())
    .bind(&request.external_user_id)
    .execute(&mut *connection)
    .await?;
    ensure!(
        identity_update.rows_affected() == 1,
        "pairing identity binding transition failed"
    );
    let thread_update = sqlx::query(
        r#"
        UPDATE channel_thread_bindings
        SET state = ?1, updated_at = ?2
        WHERE thread_binding_id = ?3 AND channel_id = ?4 AND external_thread_id = ?5
          AND state = 'REVIEW_NEEDED'
        "#,
    )
    .bind(target_state)
    .bind(format_timestamp(request.now)?)
    .bind(thread_binding_id.0.to_string())
    .bind(request.channel_id.0.to_string())
    .bind(&request.external_thread_id)
    .execute(&mut *connection)
    .await?;
    ensure!(
        thread_update.rows_affected() == 1,
        "pairing thread binding transition failed"
    );

    let (base_kind, detail_kind) = match decision_kind {
        ChannelBindingDecisionKind::PairingApproved => ("APPROVED", "PAIRING_APPROVED"),
        ChannelBindingDecisionKind::PairingRejected => ("REJECTED", "PAIRING_REJECTED"),
        _ => unreachable!(),
    };
    sqlx::query(
        r#"
        INSERT INTO channel_binding_decisions (
            binding_decision_id, channel_trace_id, channel_id, external_user_id,
            external_thread_id, identity_binding_id, thread_binding_id, decision_kind,
            decision_kind_detail, reason, operator_id, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
        "#,
    )
    .bind(request.binding_decision_id.0.to_string())
    .bind(request.channel_trace_id.0.to_string())
    .bind(request.channel_id.0.to_string())
    .bind(&request.external_user_id)
    .bind(&request.external_thread_id)
    .bind(identity_binding_id.0.to_string())
    .bind(thread_binding_id.0.to_string())
    .bind(base_kind)
    .bind(detail_kind)
    .bind(&request.reason)
    .bind(&request.operator_id)
    .bind(format_timestamp(request.now)?)
    .execute(&mut *connection)
    .await?;
    let decision = ChannelBindingDecision {
        binding_decision_id: request.binding_decision_id.clone(),
        channel_trace_id: Some(request.channel_trace_id.clone()),
        channel_id: request.channel_id.clone(),
        external_user_id: request.external_user_id.clone(),
        external_thread_id: request.external_thread_id.clone(),
        identity_binding_id: Some(identity_binding_id.clone()),
        thread_binding_id: Some(thread_binding_id.clone()),
        decision_kind,
        reason: request.reason.clone(),
        operator_id: request.operator_id.clone(),
        created_at: request.now,
    };
    decision.validate()?;
    let updated = select_pairing_challenge(connection, &request.pairing_challenge_id)
        .await?
        .ok_or_else(|| anyhow!("consumed pairing challenge disappeared"))?;
    Ok(ChannelPairingCompletionOutcome::Consumed {
        challenge: updated,
        decision,
    })
}

async fn expire_pairing_challenge_locked(
    connection: &mut SqliteConnection,
    challenge_id: &ChannelPairingChallengeId,
    now: OffsetDateTime,
) -> Result<Option<ChannelPairingChallenge>> {
    let Some(challenge) = select_pairing_challenge(connection, challenge_id).await? else {
        return Ok(None);
    };
    if challenge.state == ChannelPairingState::Pending {
        update_pairing_state(
            connection,
            &challenge,
            ChannelPairingState::Expired,
            challenge.attempt_count,
            Some(now),
        )
        .await?;
    }
    select_pairing_challenge(connection, challenge_id).await
}

async fn enqueue_pairing_delivery_locked(
    connection: &mut SqliteConnection,
    request: &ChannelPairingDeliveryEnqueueRequest,
) -> Result<ChannelPairingDeliveryEnqueueOutcome> {
    if let Some(outcome) = select_pairing_delivery(
        connection,
        request.delivery_purpose,
        &request.pairing_challenge_id,
    )
    .await?
    {
        ensure!(
            outcome.egress_event.channel_id == request.channel_id
                && outcome.egress_event.channel_trace_id.as_ref()
                    == Some(&request.channel_trace_id)
                && outcome.egress_event.thread_binding_id == request.thread_binding_id,
            "existing pairing delivery scope mismatch"
        );
        ensure!(
            outcome.egress_event.body_text == format!("template:{}", request.template_key),
            "existing pairing delivery template mismatch"
        );
        return Ok(ChannelPairingDeliveryEnqueueOutcome {
            reused: true,
            ..outcome
        });
    }
    let challenge = select_pairing_challenge(connection, &request.pairing_challenge_id)
        .await?
        .ok_or_else(|| anyhow!("channel pairing challenge not found"))?;
    ensure!(
        challenge.channel_id == request.channel_id,
        "pairing delivery channel mismatch"
    );
    ensure!(
        challenge.channel_trace_id == request.channel_trace_id,
        "pairing delivery trace mismatch"
    );
    ensure!(
        challenge.thread_binding_id.as_ref() == Some(&request.thread_binding_id),
        "pairing delivery thread mismatch"
    );
    match request.delivery_purpose {
        ChannelDeliveryPurpose::PairingChallenge => ensure!(
            challenge.state == ChannelPairingState::Pending,
            "pairing challenge delivery requires pending challenge"
        ),
        ChannelDeliveryPurpose::PairingResult => ensure!(
            challenge.state.is_terminal(),
            "pairing result delivery requires terminal challenge"
        ),
        _ => unreachable!(),
    }
    let egress_event = EgressEvent::pairing_template(
        Uuid::new_v4(),
        request.channel_trace_id.clone(),
        request.channel_id.clone(),
        request.thread_binding_id.clone(),
        request.delivery_purpose,
        request.pairing_challenge_id.0.to_string(),
        &request.template_key,
        request.now,
    );
    egress_event.validate()?;
    sqlx::query(
        r#"
        INSERT INTO channel_egress_events (
            egress_event_id, channel_trace_id, channel_id, thread_binding_id, kind,
            delivery_purpose, delivery_reference_id, body_text, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        "#,
    )
    .bind(egress_event.egress_event_id.0.to_string())
    .bind(request.channel_trace_id.0.to_string())
    .bind(request.channel_id.0.to_string())
    .bind(request.thread_binding_id.0.to_string())
    .bind(egress_event.kind.as_str())
    .bind(request.delivery_purpose.as_str())
    .bind(request.pairing_challenge_id.0.to_string())
    .bind(&egress_event.body_text)
    .bind(format_timestamp(request.now)?)
    .execute(&mut *connection)
    .await?;
    let delivery_attempt = DeliveryAttempt::queued(
        Uuid::new_v4(),
        egress_event.egress_event_id.clone(),
        request.now,
    )
    .with_channel_trace_id(request.channel_trace_id.clone());
    sqlx::query(
        r#"
        INSERT INTO channel_delivery_attempts (
            delivery_attempt_id, channel_trace_id, egress_event_id, state, details,
            retry_count, max_attempts, next_attempt_at, last_error, terminal_reason,
            adapter_payload_hash, provider_message_id_summary, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
        "#,
    )
    .bind(delivery_attempt.delivery_attempt_id.0.to_string())
    .bind(request.channel_trace_id.0.to_string())
    .bind(egress_event.egress_event_id.0.to_string())
    .bind(delivery_attempt.state.as_str())
    .bind(&delivery_attempt.details)
    .bind(i64::from(delivery_attempt.retry_count))
    .bind(i64::from(delivery_attempt.max_attempts))
    .bind(Option::<String>::None)
    .bind(Option::<String>::None)
    .bind(Option::<String>::None)
    .bind(Option::<String>::None)
    .bind(Option::<String>::None)
    .bind(format_timestamp(request.now)?)
    .bind(format_timestamp(request.now)?)
    .execute(&mut *connection)
    .await?;
    Ok(ChannelPairingDeliveryEnqueueOutcome {
        egress_event,
        delivery_attempt,
        reused: false,
    })
}

async fn select_pairing_delivery(
    connection: &mut SqliteConnection,
    purpose: ChannelDeliveryPurpose,
    challenge_id: &ChannelPairingChallengeId,
) -> Result<Option<ChannelPairingDeliveryEnqueueOutcome>> {
    let row = sqlx::query(
        r#"
        SELECT egress_event_id, channel_trace_id, channel_id, thread_binding_id, kind,
               delivery_purpose, delivery_reference_id, body_text, created_at
        FROM channel_egress_events
        WHERE delivery_purpose = ?1 AND delivery_reference_id = ?2
        LIMIT 1
        "#,
    )
    .bind(purpose.as_str())
    .bind(challenge_id.0.to_string())
    .fetch_optional(&mut *connection)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let egress_event = map_pairing_egress_row(row)?;
    let attempt_row = sqlx::query(
        r#"
        SELECT delivery_attempt_id, channel_trace_id, egress_event_id, state, details,
               retry_count, max_attempts, next_attempt_at, last_error, terminal_reason,
               adapter_payload_hash, provider_message_id_summary, governance_decision,
               governance_reason_code, next_eligible_at, created_at, updated_at
        FROM channel_delivery_attempts
        WHERE egress_event_id = ?1
        ORDER BY created_at ASC, delivery_attempt_id ASC
        LIMIT 1
        "#,
    )
    .bind(egress_event.egress_event_id.0.to_string())
    .fetch_one(&mut *connection)
    .await?;
    Ok(Some(ChannelPairingDeliveryEnqueueOutcome {
        egress_event,
        delivery_attempt: map_pairing_delivery_attempt_row(attempt_row)?,
        reused: true,
    }))
}

fn completion_terminal_outcome(
    challenge: ChannelPairingChallenge,
) -> ChannelPairingCompletionOutcome {
    match challenge.state {
        ChannelPairingState::Expired => ChannelPairingCompletionOutcome::Expired(challenge),
        ChannelPairingState::Locked => ChannelPairingCompletionOutcome::Locked(challenge),
        ChannelPairingState::Approved | ChannelPairingState::Rejected => {
            ChannelPairingCompletionOutcome::AlreadyConsumed(challenge)
        }
        ChannelPairingState::Pending => unreachable!(),
    }
}
async fn update_pairing_state(
    connection: &mut SqliteConnection,
    challenge: &ChannelPairingChallenge,
    state: ChannelPairingState,
    attempt_count: u32,
    consumed_at: Option<OffsetDateTime>,
) -> Result<bool> {
    let result = sqlx::query(
        r#"
        UPDATE channel_pairing_challenges
        SET state = ?1, attempt_count = ?2, consumed_at = ?3
        WHERE pairing_challenge_id = ?4 AND state = 'PENDING' AND attempt_count = ?5
        "#,
    )
    .bind(state.as_str())
    .bind(i64::from(attempt_count))
    .bind(optional_timestamp(consumed_at)?)
    .bind(challenge.pairing_challenge_id.0.to_string())
    .bind(i64::from(challenge.attempt_count))
    .execute(&mut *connection)
    .await?;
    Ok(result.rows_affected() == 1)
}

async fn reload_terminal_outcome(
    connection: &mut SqliteConnection,
    pairing_challenge_id: &ChannelPairingChallengeId,
) -> Result<ChannelPairingAttemptOutcome> {
    let challenge = select_pairing_challenge(connection, pairing_challenge_id)
        .await?
        .ok_or_else(|| anyhow!("channel pairing challenge disappeared after concurrent update"))?;
    ensure!(
        challenge.state != ChannelPairingState::Pending,
        "channel pairing challenge remained pending after concurrent update"
    );
    Ok(terminal_outcome(challenge))
}

async fn select_active_pairing_challenge(
    connection: &mut SqliteConnection,
    channel_id: &ChannelId,
    external_user_id: &str,
    external_thread_id: &str,
    now: OffsetDateTime,
) -> Result<Option<ChannelPairingChallenge>> {
    let row = sqlx::query(
        r#"
        SELECT pairing_challenge_id, channel_trace_id, channel_id, external_user_id,
               external_thread_id, identity_binding_id, thread_binding_id, code_digest,
               code_derivation_key_ref, state, attempt_count, max_attempts, expires_at,
               created_at, consumed_at
        FROM channel_pairing_challenges
        WHERE channel_id = ?1 AND external_user_id = ?2 AND external_thread_id = ?3
          AND state = 'PENDING' AND expires_at > ?4
        ORDER BY created_at DESC, pairing_challenge_id DESC
        LIMIT 1
        "#,
    )
    .bind(channel_id.0.to_string())
    .bind(external_user_id)
    .bind(external_thread_id)
    .bind(format_timestamp(now)?)
    .fetch_optional(&mut *connection)
    .await?;
    row.map(map_pairing_challenge_row).transpose()
}

async fn select_pairing_challenge(
    connection: &mut SqliteConnection,
    pairing_challenge_id: &ChannelPairingChallengeId,
) -> Result<Option<ChannelPairingChallenge>> {
    let row = sqlx::query(
        r#"
        SELECT pairing_challenge_id, channel_trace_id, channel_id, external_user_id,
               external_thread_id, identity_binding_id, thread_binding_id, code_digest,
               code_derivation_key_ref, state, attempt_count, max_attempts, expires_at,
               created_at, consumed_at
        FROM channel_pairing_challenges
        WHERE pairing_challenge_id = ?1
        "#,
    )
    .bind(pairing_challenge_id.0.to_string())
    .fetch_optional(&mut *connection)
    .await?;
    row.map(map_pairing_challenge_row).transpose()
}

fn terminal_outcome(challenge: ChannelPairingChallenge) -> ChannelPairingAttemptOutcome {
    match challenge.state {
        ChannelPairingState::Expired => ChannelPairingAttemptOutcome::Expired(challenge),
        ChannelPairingState::Locked => ChannelPairingAttemptOutcome::Locked(challenge),
        ChannelPairingState::Approved | ChannelPairingState::Rejected => {
            ChannelPairingAttemptOutcome::AlreadyConsumed(challenge)
        }
        ChannelPairingState::Pending => unreachable!("pending challenge is not terminal"),
    }
}

fn map_pairing_egress_row(row: SqliteRow) -> Result<EgressEvent> {
    Ok(EgressEvent {
        egress_event_id: EgressEventId(Uuid::parse_str(row.get::<&str, _>("egress_event_id"))?),
        channel_trace_id: row
            .get::<Option<&str>, _>("channel_trace_id")
            .map(Uuid::parse_str)
            .transpose()?
            .map(ChannelTraceId),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        thread_binding_id: ChannelThreadBindingId(Uuid::parse_str(
            row.get::<&str, _>("thread_binding_id"),
        )?),
        kind: match row.get::<&str, _>("kind") {
            "ASSISTANT_RESPONSE" => EgressEventKind::AssistantResponse,
            value => return Err(anyhow!("unknown channel egress event kind: {value}")),
        },
        delivery_purpose: parse_delivery_purpose(row.get::<&str, _>("delivery_purpose"))?,
        delivery_reference_id: row.get("delivery_reference_id"),
        source_evidence: None,
        body_text: row.get("body_text"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

fn map_pairing_delivery_attempt_row(row: SqliteRow) -> Result<DeliveryAttempt> {
    Ok(DeliveryAttempt {
        delivery_attempt_id: DeliveryAttemptId(Uuid::parse_str(
            row.get::<&str, _>("delivery_attempt_id"),
        )?),
        channel_trace_id: row
            .get::<Option<&str>, _>("channel_trace_id")
            .map(Uuid::parse_str)
            .transpose()?
            .map(ChannelTraceId),
        egress_event_id: EgressEventId(Uuid::parse_str(row.get::<&str, _>("egress_event_id"))?),
        state: match row.get::<&str, _>("state") {
            "QUEUED" => DeliveryAttemptState::Queued,
            "IN_PROGRESS" => DeliveryAttemptState::InProgress,
            "SENT" => DeliveryAttemptState::Sent,
            "RETRY_SCHEDULED" => DeliveryAttemptState::RetryScheduled,
            "DEGRADED" => DeliveryAttemptState::Degraded,
            "FAILED" => DeliveryAttemptState::Failed,
            "CANCELED" => DeliveryAttemptState::Canceled,
            value => return Err(anyhow!("unknown channel delivery attempt state: {value}")),
        },
        details: row.get("details"),
        retry_count: u32::try_from(row.get::<i64, _>("retry_count"))?,
        max_attempts: u32::try_from(row.get::<i64, _>("max_attempts"))?,
        next_attempt_at: parse_optional_timestamp(row.get("next_attempt_at"))?,
        last_error: row.get("last_error"),
        terminal_reason: row.get("terminal_reason"),
        adapter_payload_hash: row.get("adapter_payload_hash"),
        provider_message_id_summary: row.get("provider_message_id_summary"),
        governance_decision: row.get("governance_decision"),
        governance_reason_code: row.get("governance_reason_code"),
        next_eligible_at: parse_optional_timestamp(row.get("next_eligible_at"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn parse_delivery_purpose(value: &str) -> Result<ChannelDeliveryPurpose> {
    match value {
        "pairing_challenge" => Ok(ChannelDeliveryPurpose::PairingChallenge),
        "pairing_result" => Ok(ChannelDeliveryPurpose::PairingResult),
        _ => Err(anyhow!("unknown pairing delivery purpose: {value}")),
    }
}
fn map_pairing_challenge_row(row: SqliteRow) -> Result<ChannelPairingChallenge> {
    let challenge = ChannelPairingChallenge {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::parse_str(
            row.get::<&str, _>("pairing_challenge_id"),
        )?),
        channel_trace_id: ChannelTraceId(Uuid::parse_str(row.get::<&str, _>("channel_trace_id"))?),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        external_user_id: row.get("external_user_id"),
        external_thread_id: row.get("external_thread_id"),
        identity_binding_id: parse_optional_uuid(row.get("identity_binding_id"))?
            .map(ChannelIdentityBindingId),
        thread_binding_id: parse_optional_uuid(row.get("thread_binding_id"))?
            .map(ChannelThreadBindingId),
        code_digest: row.get("code_digest"),
        code_derivation_key_ref: row.get("code_derivation_key_ref"),
        state: parse_pairing_state(row.get::<&str, _>("state"))?,
        attempt_count: u32::try_from(row.get::<i64, _>("attempt_count"))?,
        max_attempts: u32::try_from(row.get::<i64, _>("max_attempts"))?,
        expires_at: parse_timestamp(row.get::<&str, _>("expires_at"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        consumed_at: parse_optional_timestamp(row.get("consumed_at"))?,
    };
    challenge.validate()?;
    Ok(challenge)
}

fn parse_pairing_state(value: &str) -> Result<ChannelPairingState> {
    match value {
        "PENDING" => Ok(ChannelPairingState::Pending),
        "APPROVED" => Ok(ChannelPairingState::Approved),
        "REJECTED" => Ok(ChannelPairingState::Rejected),
        "EXPIRED" => Ok(ChannelPairingState::Expired),
        "LOCKED" => Ok(ChannelPairingState::Locked),
        _ => Err(anyhow!("unknown channel pairing state: {value}")),
    }
}

fn optional_timestamp(value: Option<OffsetDateTime>) -> Result<Option<String>> {
    value.map(format_timestamp).transpose()
}

fn parse_optional_timestamp(value: Option<&str>) -> Result<Option<OffsetDateTime>> {
    value.map(parse_timestamp).transpose()
}

fn parse_optional_uuid(value: Option<&str>) -> Result<Option<Uuid>> {
    value.map(Uuid::parse_str).transpose().map_err(Into::into)
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}
