//! Daily token accounting. A reservation is admission, never permission to
//! replay a previously admitted attempt. All arithmetic and audit share one tx.
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection};
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};
use zen_agent_domain::{
    ReserveUserTokensCommand, ReserveUserTokensOutcome, SettleUserTokensCommand,
    SettleUserTokensOutcome, TaskId, TeamAuditEvent, UserDailyTokenUsage, UserId,
};

use super::{team_audit::append_team_audit_in_tx, SqliteRuntimeStateStore};

// The day ledger already includes these attempts. Count only the part of
// each live readonly allocation that has yet to enter the day ledger.
// W4 records the decision to dispatch, so its counters alone cannot provide
// credit against the Team ledger.
pub(super) async fn readonly_token_holds(
    db: &mut SqliteConnection,
    owner: &str,
    day: &str,
    task: Option<&str>,
) -> Result<(i64, i64, i64)> {
    Ok(sqlx::query_as(
        "WITH allocations AS (
             SELECT p.task_id, SUM(b.reserved) AS units
             FROM active_subagent_parents p
             JOIN subagent_budget_reservations b ON b.root_task_id = p.task_id
             WHERE p.owner_id = ?1 AND b.child_task_id IS NULL
               AND b.state <> 'RELEASED' AND b.dimension IN ('input_tokens', 'output_tokens')
             GROUP BY p.task_id
             UNION ALL
             SELECT r.child_task_id, SUM(b.reserved)
             FROM subagent_runs r
             JOIN subagent_budget_reservations b ON b.child_task_id = r.child_task_id
             WHERE r.owner_id = ?1 AND r.preset = 'readonly'
               AND r.state IN ('QUEUED', 'RUNNING', 'CANCELLING')
               AND b.state <> 'RELEASED' AND b.dimension IN ('input_tokens', 'output_tokens')
             GROUP BY r.child_task_id
         ), booked AS (
             SELECT token_task_id, SUM(COALESCE(settled_tokens, reserved_tokens)) AS units
             FROM team_token_attempts
             WHERE user_id = ?1 AND date_utc = ?2
               AND token_task_id IS NOT NULL AND state <> 'RELEASED'
             GROUP BY token_task_id
         ), held AS (
             SELECT a.task_id, MAX(a.units - COALESCE(b.units, 0), 0) AS units
             FROM allocations a LEFT JOIN booked b ON b.token_task_id = a.task_id
         )
         SELECT COALESCE(SUM(units), 0),
                COALESCE(MAX(CASE WHEN task_id = ?3 THEN units END), 0),
                COALESCE((SELECT units FROM booked WHERE token_task_id = ?3), 0)
         FROM held",
    )
    .bind(owner)
    .bind(day)
    .bind(task)
    .fetch_one(db)
    .await?)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_:./".contains(&c))
}

fn stamp(now: OffsetDateTime) -> Result<String> {
    Ok(now.to_offset(UtcOffset::UTC).format(&Rfc3339)?)
}

fn usage_from_row(
    row: &sqlx::sqlite::SqliteRow,
    now: OffsetDateTime,
) -> Result<SettleUserTokensCommand> {
    Ok(SettleUserTokensCommand {
        attempt_id: String::new(),
        now,
        input_tokens: row
            .try_get::<Option<i64>, _>("input_tokens")?
            .and_then(|v| u64::try_from(v).ok()),
        output_tokens: row
            .try_get::<Option<i64>, _>("output_tokens")?
            .and_then(|v| u64::try_from(v).ok()),
        total_tokens: row
            .try_get::<Option<i64>, _>("total_tokens")?
            .and_then(|v| u64::try_from(v).ok()),
    })
}

async fn audit(
    tx: &mut SqliteConnection,
    user: &str,
    attempt: &str,
    reason: &str,
    status: &str,
) -> Result<()> {
    let mut event = TeamAuditEvent::new(None, reason)?;
    event.on_behalf_of_user_id = Some(user.into());
    event.execution_status = Some(status.into());
    // Keep bounded audit metadata even for the longest valid attempt identity.
    event.dedup_key = Some(format!("{reason}:{:x}", Sha256::digest(attempt.as_bytes())));
    append_team_audit_in_tx(tx, &event).await
}

impl SqliteRuntimeStateStore {
    /// Preserve immutable provider evidence even if the later settlement audit
    /// fails. This is the original attempt row, not another accounting ledger.
    async fn record_daily_token_usage(&self, cmd: &SettleUserTokensCommand) -> Result<()> {
        let Some(total) = cmd.legal_total() else {
            return Ok(());
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT user_id,state,settled_tokens,input_tokens,output_tokens,total_tokens,usage_recorded FROM team_token_attempts WHERE attempt_id=?")
            .bind(&cmd.attempt_id).fetch_optional(&mut *tx).await?.context("team.tokens.attempt_missing")?;
        let state: String = row.get("state");
        ensure!(state != "RELEASED", "team.tokens.attempt_released");
        if state == "SETTLED" {
            ensure!(
                row.get::<Option<i64>, _>("settled_tokens") == Some(total),
                "team.tokens.usage_conflict"
            );
        } else if row.get::<bool, _>("usage_recorded") {
            let evidence = usage_from_row(&row, cmd.now)?;
            ensure!(
                evidence.legal_total() == Some(total),
                "team.tokens.usage_conflict"
            );
        } else {
            sqlx::query("UPDATE team_token_attempts SET input_tokens=?,output_tokens=?,total_tokens=?,usage_recorded=1,updated_at=? WHERE attempt_id=?")
                .bind(cmd.input_tokens.and_then(|v|i64::try_from(v).ok()))
                .bind(cmd.output_tokens.and_then(|v|i64::try_from(v).ok()))
                .bind(cmd.total_tokens.and_then(|v|i64::try_from(v).ok()))
                .bind(stamp(cmd.now)?).bind(&cmd.attempt_id).execute(&mut *tx).await?;
            audit(
                &mut tx,
                row.try_get("user_id")?,
                &cmd.attempt_id,
                "team.tokens.usage_recorded",
                "recorded",
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// One bounded, fair maintenance batch. Missing evidence retains the
    /// reservation; known evidence settles the original admission day only.
    pub async fn reconcile_team_token_usage(&self, limit: usize) -> Result<usize> {
        let rows = sqlx::query("SELECT attempt_id,input_tokens,output_tokens,total_tokens FROM team_token_attempts WHERE state='RESERVED' OR (state='NEEDS_REVIEW' AND usage_recorded=1) ORDER BY usage_recovery_attempted_at,attempt_id LIMIT ?")
            .bind(i64::try_from(limit.clamp(1,100))?).fetch_all(&self.pool).await?;
        let mut settled = 0;
        let mut failed = false;
        for row in rows {
            let id: String = row.try_get("attempt_id")?;
            sqlx::query(
                "UPDATE team_token_attempts SET usage_recovery_attempted_at=? WHERE attempt_id=?",
            )
            .bind(i64::try_from(
                OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000,
            )?)
            .bind(&id)
            .execute(&self.pool)
            .await?;
            let mut cmd = usage_from_row(&row, OffsetDateTime::now_utc())?;
            cmd.attempt_id = id;
            match self.settle_daily_tokens(cmd).await {
                Ok(SettleUserTokensOutcome::Settled) => settled += 1,
                Ok(_) => {}
                Err(_) => failed = true,
            }
        }
        ensure!(!failed, "team.tokens.recovery_pending");
        Ok(settled)
    }

    pub(super) async fn reserve_daily_tokens(
        &self,
        cmd: ReserveUserTokensCommand,
        task: Option<&TaskId>,
    ) -> Result<ReserveUserTokensOutcome> {
        ensure!(
            !cmd.user_id.0.is_nil() && valid_id(&cmd.attempt_id) && valid_id(&cmd.invocation_id),
            "team.tokens.invalid_admission"
        );
        let amount = cmd
            .estimate_tokens
            .checked_add(cmd.max_output_tokens)
            .and_then(|n| i64::try_from(n).ok())
            .filter(|n| *n > 0)
            .context("team.tokens.invalid_reservation")?;
        let user = cmd.user_id.0.to_string();
        let day = cmd.now.to_offset(UtcOffset::UTC).date().to_string();
        let task = task.map(|id| id.0.to_string());
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let quota: i64 = sqlx::query_scalar(
            "SELECT daily_token_quota FROM team_users WHERE user_id=? AND enabled=1",
        )
        .bind(&user)
        .fetch_optional(&mut *tx)
        .await?
        .context("team.tokens.user_disabled_or_missing")?;
        ensure!(quota >= 0, "team.tokens.invalid_quota");
        let existing =
            sqlx::query("SELECT user_id,invocation_id FROM team_token_attempts WHERE attempt_id=?")
                .bind(&cmd.attempt_id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(existing) = existing {
            ensure!(
                existing.get::<String, _>("user_id") == user
                    && existing.get::<String, _>("invocation_id") == cmd.invocation_id,
                "team.tokens.attempt_conflict"
            );
            tx.commit().await?;
            return Ok(ReserveUserTokensOutcome::DuplicateAttempt);
        }
        let unsettled_evidence: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_token_attempts WHERE user_id=? AND usage_recorded=1 AND state IN ('RESERVED','NEEDS_REVIEW'))")
            .bind(&user).fetch_one(&mut *tx).await?;
        if unsettled_evidence {
            // Known usage may exceed its estimate. Until its atomic settlement
            // succeeds, do not admit another provider request against the cap.
            audit(
                &mut tx,
                &user,
                &cmd.attempt_id,
                "team.tokens.recovery_pending",
                "needs_review",
            )
            .await?;
            tx.commit().await?;
            return Ok(ReserveUserTokensOutcome::QuotaExceeded);
        }
        sqlx::query("INSERT INTO team_user_daily_tokens(user_id,date_utc) VALUES(?,?) ON CONFLICT DO NOTHING")
            .bind(&user).bind(&day).execute(&mut *tx).await?;
        let usage = sqlx::query("SELECT reserved_tokens,settled_tokens FROM team_user_daily_tokens WHERE user_id=? AND date_utc=?")
            .bind(&user).bind(&day).fetch_one(&mut *tx).await?;
        let (held, task_hold, _) = readonly_token_holds(&mut tx, &user, &day, task.as_deref()).await?;
        let new_total = usage
            .get::<i64, _>("reserved_tokens")
            .checked_add(usage.get::<i64, _>("settled_tokens"))
            .and_then(|n| n.checked_add(held))
            .and_then(|n| n.checked_add(amount.saturating_sub(task_hold).max(0)));
        if new_total.is_none_or(|n| n > quota) {
            audit(
                &mut tx,
                &user,
                &cmd.attempt_id,
                "team.tokens.quota_exceeded",
                "denied",
            )
            .await?;
            tx.commit().await?;
            return Ok(ReserveUserTokensOutcome::QuotaExceeded);
        }
        sqlx::query("INSERT INTO team_token_attempts
            (attempt_id,invocation_id,user_id,date_utc,reserved_tokens,state,updated_at,token_task_id)
            VALUES(?,?,?,?,?,'RESERVED',?,?)")
            .bind(&cmd.attempt_id).bind(&cmd.invocation_id).bind(&user).bind(&day)
            .bind(amount).bind(stamp(cmd.now)?).bind(task).execute(&mut *tx).await?;
        sqlx::query("UPDATE team_user_daily_tokens SET reserved_tokens=reserved_tokens+? WHERE user_id=? AND date_utc=?")
            .bind(amount).bind(&user).bind(&day).execute(&mut *tx).await?;
        audit(
            &mut tx,
            &user,
            &cmd.attempt_id,
            "team.tokens.reserved",
            "reserved",
        )
        .await?;
        tx.commit().await?;
        Ok(ReserveUserTokensOutcome::Reserved { date_utc: day })
    }

    pub(super) async fn settle_daily_tokens(
        &self,
        cmd: SettleUserTokensCommand,
    ) -> Result<SettleUserTokensOutcome> {
        ensure!(valid_id(&cmd.attempt_id), "team.tokens.invalid_attempt");
        self.record_daily_token_usage(&cmd).await?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let attempt = sqlx::query("SELECT user_id,date_utc,reserved_tokens,settled_tokens,state FROM team_token_attempts WHERE attempt_id=?")
            .bind(&cmd.attempt_id).fetch_optional(&mut *tx).await?
            .context("team.tokens.attempt_missing")?;
        let state: String = attempt.get("state");
        let total = cmd.legal_total();
        if state == "SETTLED" {
            if let Some(total) = total {
                ensure!(
                    attempt.get::<Option<i64>, _>("settled_tokens") == Some(total),
                    "team.tokens.usage_conflict"
                );
            }
            tx.commit().await?;
            return Ok(SettleUserTokensOutcome::AlreadySettled);
        }
        ensure!(state != "RELEASED", "team.tokens.attempt_released");
        let user: String = attempt.get("user_id");
        let Some(total) = total else {
            if state != "NEEDS_REVIEW" {
                sqlx::query("UPDATE team_token_attempts SET state='NEEDS_REVIEW',updated_at=? WHERE attempt_id=?")
                    .bind(stamp(cmd.now)?).bind(&cmd.attempt_id).execute(&mut *tx).await?;
                audit(
                    &mut tx,
                    &user,
                    &cmd.attempt_id,
                    "team.tokens.usage_unknown",
                    "needs_review",
                )
                .await?;
            }
            tx.commit().await?;
            return Ok(SettleUserTokensOutcome::NeedsReview);
        };
        // Use the admission day even after midnight, and account the complete
        // actual usage even if it exceeds both the reservation and current cap.
        let day: String = attempt.get("date_utc");
        let reserved: i64 = attempt.get("reserved_tokens");
        let usage = sqlx::query("SELECT reserved_tokens,settled_tokens FROM team_user_daily_tokens WHERE user_id=? AND date_utc=?")
            .bind(&user).bind(&day).fetch_one(&mut *tx).await?;
        let remaining = usage
            .get::<i64, _>("reserved_tokens")
            .checked_sub(reserved)
            .filter(|n| *n >= 0)
            .context("team.tokens.corrupt_reservation")?;
        let settled = usage
            .get::<i64, _>("settled_tokens")
            .checked_add(total)
            .context("team.tokens.usage_overflow")?;
        sqlx::query("UPDATE team_user_daily_tokens SET reserved_tokens=?,settled_tokens=? WHERE user_id=? AND date_utc=?")
            .bind(remaining).bind(settled).bind(&user).bind(&day).execute(&mut *tx).await?;
        // The separately durable evidence stays immutable. Settlement and its
        // audit still commit together; recovery never resends the provider call.
        sqlx::query("UPDATE team_token_attempts SET settled_tokens=?,state='SETTLED',updated_at=? WHERE attempt_id=?")
            .bind(total)
            .bind(stamp(cmd.now)?).bind(&cmd.attempt_id).execute(&mut *tx).await?;
        audit(
            &mut tx,
            &user,
            &cmd.attempt_id,
            "team.tokens.settled",
            "settled",
        )
        .await?;
        tx.commit().await?;
        Ok(SettleUserTokensOutcome::Settled)
    }

    pub(super) async fn release_daily_tokens(&self, attempt_id: &str, reason: &str) -> Result<()> {
        ensure!(valid_id(attempt_id), "team.tokens.invalid_attempt");
        ensure!(
            matches!(
                reason,
                "pre_send_failed" | "admission_cancelled" | "provider_error_unbilled"
            ),
            "team.tokens.invalid_release_reason"
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let attempt = sqlx::query("SELECT user_id,date_utc,reserved_tokens,state,usage_recorded FROM team_token_attempts WHERE attempt_id=?")
            .bind(attempt_id).fetch_optional(&mut *tx).await?.context("team.tokens.attempt_missing")?;
        let state: String = attempt.get("state");
        if state == "RELEASED" {
            tx.commit().await?;
            return Ok(());
        }
        let allowed_state = if reason == "provider_error_unbilled" {
            matches!(state.as_str(), "RESERVED" | "NEEDS_REVIEW")
        } else {
            state == "RESERVED"
        };
        ensure!(allowed_state, "team.tokens.release_requires_unsent");
        ensure!(
            !attempt.get::<bool, _>("usage_recorded"),
            "team.tokens.release_requires_unsent"
        );
        let user: String = attempt.get("user_id");
        let changed = sqlx::query("UPDATE team_user_daily_tokens SET reserved_tokens=reserved_tokens-? WHERE user_id=? AND date_utc=? AND reserved_tokens>=?")
            .bind(attempt.get::<i64,_>("reserved_tokens")).bind(&user)
            .bind(attempt.get::<String,_>("date_utc")).bind(attempt.get::<i64,_>("reserved_tokens"))
            .execute(&mut *tx).await?.rows_affected();
        ensure!(changed == 1, "team.tokens.corrupt_reservation");
        sqlx::query(
            "UPDATE team_token_attempts SET state='RELEASED',updated_at=? WHERE attempt_id=?",
        )
        .bind(stamp(OffsetDateTime::now_utc())?)
        .bind(attempt_id)
        .execute(&mut *tx)
        .await?;
        audit(
            &mut tx,
            &user,
            attempt_id,
            "team.tokens.released_unsent",
            "released",
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(super) async fn daily_token_usage(
        &self,
        user_id: &UserId,
        day: &str,
    ) -> Result<UserDailyTokenUsage> {
        let format = time::format_description::parse("[year]-[month]-[day]")?;
        ensure!(
            !user_id.0.is_nil() && day.len() == 10 && time::Date::parse(day, &format).is_ok(),
            "team.tokens.invalid_query"
        );
        let row = sqlx::query("SELECT u.daily_token_quota,COALESCE(d.reserved_tokens,0) AS reserved_tokens,COALESCE(d.settled_tokens,0) AS settled_tokens FROM team_users u LEFT JOIN team_user_daily_tokens d ON d.user_id=u.user_id AND d.date_utc=? WHERE u.user_id=?")
            .bind(day).bind(user_id.0.to_string()).fetch_optional(&self.pool).await?
            .context("team.tokens.user_missing")?;
        Ok(UserDailyTokenUsage {
            user_id: *user_id,
            date_utc: day.into(),
            quota: u64::try_from(row.get::<i64, _>("daily_token_quota"))?,
            reserved_tokens: u64::try_from(row.get::<i64, _>("reserved_tokens"))?,
            settled_tokens: u64::try_from(row.get::<i64, _>("settled_tokens"))?,
        })
    }

    pub async fn team_daily_usage_report(
        &self,
        actor: &zen_agent_domain::ActorContext,
        date_utc: Option<&str>,
        limit: usize,
    ) -> Result<Vec<TeamDailyUsageEntry>> {
        let format = time::format_description::parse("[year]-[month]-[day]")?;
        let day = match date_utc.map(str::trim).filter(|s| !s.is_empty()) {
            Some(day) => {
                ensure!(
                    day.len() == 10 && time::Date::parse(day, &format).is_ok(),
                    "team.tokens.invalid_query"
                );
                day.to_owned()
            }
            None => OffsetDateTime::now_utc().date().format(&format)?,
        };
        let role: Option<String> = sqlx::query_scalar(
            "SELECT org_role FROM team_users WHERE user_id=? AND enabled=1 AND user_id!='00000000-0000-0000-0000-000000000000'",
        )
        .bind(actor.user_id().0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        let Some(role) = role else {
            anyhow::bail!("team.management.forbidden");
        };
        let is_admin = role == "admin";
        let rows = if is_admin {
            sqlx::query(
                "SELECT u.user_id, u.display_name, u.daily_token_quota, \
                 COALESCE(d.reserved_tokens, 0) AS reserved_tokens, \
                 COALESCE(d.settled_tokens, 0) AS settled_tokens \
                 FROM team_users u \
                 LEFT JOIN team_user_daily_tokens d ON d.user_id = u.user_id AND d.date_utc = ?1 \
                 WHERE u.user_id != '00000000-0000-0000-0000-000000000000' \
                 ORDER BY settled_tokens DESC, u.user_id ASC LIMIT ?2",
            )
            .bind(&day)
            .bind(limit.clamp(1, 200) as i64)
            .fetch_all(&self.read_pool)
            .await?
        } else {
            sqlx::query(
                "SELECT u.user_id, u.display_name, u.daily_token_quota, \
                 COALESCE(d.reserved_tokens, 0) AS reserved_tokens, \
                 COALESCE(d.settled_tokens, 0) AS settled_tokens \
                 FROM team_users u \
                 LEFT JOIN team_user_daily_tokens d ON d.user_id = u.user_id AND d.date_utc = ?1 \
                 WHERE u.user_id = ?2",
            )
            .bind(&day)
            .bind(actor.user_id().0.to_string())
            .fetch_all(&self.read_pool)
            .await?
        };
        rows.into_iter()
            .map(|row| {
                Ok(TeamDailyUsageEntry {
                    user_id: row.get("user_id"),
                    display_name: row.get("display_name"),
                    date_utc: day.clone(),
                    daily_token_quota: u64::try_from(row.get::<i64, _>("daily_token_quota"))?,
                    reserved_tokens: u64::try_from(row.get::<i64, _>("reserved_tokens"))?,
                    settled_tokens: u64::try_from(row.get::<i64, _>("settled_tokens"))?,
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TeamDailyUsageEntry {
    pub user_id: String,
    pub display_name: String,
    pub date_utc: String,
    pub daily_token_quota: u64,
    pub reserved_tokens: u64,
    pub settled_tokens: u64,
}

#[async_trait::async_trait]
impl zen_agent_ports::TeamTokenStorePort for SqliteRuntimeStateStore {
    async fn reconcile_team_token_usage(&self, limit: usize) -> Result<usize> {
        SqliteRuntimeStateStore::reconcile_team_token_usage(self, limit).await
    }
}
