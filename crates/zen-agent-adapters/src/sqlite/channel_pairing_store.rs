use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelId, ChannelIdentityBindingId, ChannelPairingChallenge, ChannelPairingChallengeId,
    ChannelPairingState, ChannelThreadBindingId, ChannelTraceId,
};
use zen_agent_ports::{
    ChannelPairingAttemptOutcome, ChannelPairingAttemptRequest, ChannelPairingStorePort,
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
