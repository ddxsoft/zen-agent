use anyhow::{ensure, Result};
use async_trait::async_trait;
use serde_json::json;
use sqlx::{Row, SqliteConnection, SqlitePool};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, WebResearchGrant, WebResearchGrantLimits,
    WebResearchGrantStatus, WebResearchScope,
};
use zen_agent_ports::{
    ResearchCallKey, ResearchDispatchCharge, ResearchDispatchCheck, ResearchDispatchId,
    UnfinishedResearchCall, WebResearchGrantStorePort,
};

use super::{runtime_event_store::append_runtime_event_on, SqliteRuntimeStateStore};

pub(super) async fn apply_schema(pool: &SqlitePool) -> Result<()> {
    sqlx::Executor::execute(pool, sqlx::raw_sql(
        r#"
        CREATE TABLE IF NOT EXISTS web_research_grants (
            grant_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
            authorization_revision INTEGER NOT NULL CHECK(authorization_revision > 0),
            binding_json TEXT NOT NULL,
            ledger_revision INTEGER NOT NULL DEFAULT 0,
            credits_used INTEGER NOT NULL DEFAULT 0 CHECK(credits_used BETWEEN 0 AND 20),
            calls_used INTEGER NOT NULL DEFAULT 0 CHECK(calls_used BETWEEN 0 AND 50),
            revoked INTEGER NOT NULL DEFAULT 0 CHECK(revoked IN (0, 1)),
            UNIQUE(session_id, authorization_revision)
        );
        CREATE TABLE IF NOT EXISTS web_research_calls (
            call_id INTEGER PRIMARY KEY,
            grant_id TEXT NOT NULL REFERENCES web_research_grants(grant_id) ON DELETE CASCADE,
            turn_id TEXT NOT NULL,
            tool_call_id TEXT NOT NULL,
            call_charged INTEGER NOT NULL DEFAULT 0 CHECK(call_charged IN (0, 1)),
            closed INTEGER NOT NULL DEFAULT 0 CHECK(closed IN (0, 1)),
            UNIQUE(grant_id, turn_id, tool_call_id)
        );
        CREATE TABLE IF NOT EXISTS web_research_children (
            call_id INTEGER NOT NULL REFERENCES web_research_calls(call_id) ON DELETE CASCADE,
            child_index INTEGER NOT NULL CHECK(child_index BETWEEN 0 AND 4),
            credits INTEGER NOT NULL CHECK(credits BETWEEN 1 AND 4),
            dispatched INTEGER NOT NULL DEFAULT 0 CHECK(dispatched IN (0, 1)),
            PRIMARY KEY(call_id, child_index)
        );
        CREATE INDEX IF NOT EXISTS ix_web_research_open_calls
        ON web_research_calls(grant_id, call_id) WHERE closed = 0;
    "#,
    ))
    .await?;
    Ok(())
}

fn grant_from_row(row: sqlx::sqlite::SqliteRow) -> Result<WebResearchGrant> {
    let mut grant: WebResearchGrant = serde_json::from_str(row.try_get("binding_json")?)?;
    grant.ledger_revision = u64::try_from(row.try_get::<i64, _>("ledger_revision")?)?;
    grant.credits_used = u32::try_from(row.try_get::<i64, _>("credits_used")?)?;
    grant.calls_used = u32::try_from(row.try_get::<i64, _>("calls_used")?)?;
    grant.status = if row.try_get("revoked")? {
        WebResearchGrantStatus::Revoked
    } else if grant.calls_used == grant.call_cap {
        WebResearchGrantStatus::Exhausted
    } else {
        WebResearchGrantStatus::Active
    };
    Ok(grant)
}

async fn owns_session(db: &mut SqliteConnection, scope: &WebResearchScope) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM sessions s
            WHERE s.session_id=? AND s.workspace_id=? AND s.owner_id=?
              AND (s.owner_id=? OR (
                  s.governance_stop_required=0
                  AND EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1)
                  AND (s.project_id IS NULL OR EXISTS (
                      SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id
                      WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id
                  ))
              ))
        )",
    )
    .bind(scope.session_id.0.to_string())
    .bind(&scope.workspace_id.0)
    .bind(scope.owner_id.0.to_string())
    .bind(zen_agent_domain::UserId::local_single_user().0.to_string())
    .fetch_one(db)
    .await?)
}

async fn latest_grant(
    db: &mut SqliteConnection,
    scope: &WebResearchScope,
) -> Result<Option<WebResearchGrant>> {
    sqlx::query(
        "SELECT * FROM web_research_grants WHERE session_id=? ORDER BY authorization_revision DESC LIMIT 1",
    )
    .bind(scope.session_id.0.to_string())
    .fetch_optional(db)
    .await?
    .map(grant_from_row)
    .transpose()
}

async fn bound_grant(
    db: &mut SqliteConnection,
    expected: &WebResearchGrant,
) -> Result<WebResearchGrant> {
    ensure!(
        owns_session(db, &expected.scope).await?,
        "web.actor_mismatch"
    );
    let grant = latest_grant(db, &expected.scope)
        .await?
        .filter(|grant| {
            grant.scope == expected.scope
                && grant.grant_id == expected.grant_id
                && grant.authorization_revision == expected.authorization_revision
        })
        .ok_or_else(|| anyhow::anyhow!("web.grant_revoked"))?;
    ensure!(
        grant.config_digest == expected.config_digest,
        "web.config_changed"
    );
    ensure!(
        grant.policy_revision == expected.policy_revision,
        "web.policy_changed"
    );
    Ok(grant)
}

async fn record_change(
    db: &mut SqliteConnection,
    grant: &WebResearchGrant,
    reason: &str,
    now: OffsetDateTime,
    dispatch: Option<serde_json::Value>,
) -> Result<RuntimeEventRecord> {
    let mut payload = json!({
        "grant_id": grant.grant_id,
        "workspace_id": grant.scope.workspace_id,
        "owner_id": grant.scope.owner_id,
        "authorization_revision": grant.authorization_revision,
        "credit_cap": grant.credit_cap,
        "credits_used": grant.credits_used,
        "call_cap": grant.call_cap,
        "calls_used": grant.calls_used,
        "include_domains": grant.include_domains,
        "exclude_domains": grant.exclude_domains,
        "allow_advanced": grant.allow_advanced,
        "status": grant.effective_status(now),
        "reason_code": reason,
    });
    if let Some(dispatch) = dispatch {
        payload["dispatch"] = dispatch;
    }
    append_runtime_event_on(
        db,
        RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: grant.scope.session_id.clone(),
            sequence_no: 0,
            event_kind: RuntimeEventKind::WebResearchGrantChanged,
            payload_json: serde_json::to_string(&payload)?,
            recorded_at: now,
        },
    )
    .await
}

async fn update_ledger(
    db: &mut SqliteConnection,
    grant: &WebResearchGrant,
    credits: u32,
    calls: u32,
) -> Result<()> {
    ensure!(
        credits <= grant.credit_cap && calls <= grant.call_cap,
        "web.grant_ledger_invalid"
    );
    let updated = sqlx::query(
        "UPDATE web_research_grants SET credits_used=?, calls_used=?, ledger_revision=ledger_revision+1
         WHERE grant_id=? AND ledger_revision=? AND revoked=0",
    )
    .bind(i64::from(credits))
    .bind(i64::from(calls))
    .bind(grant.grant_id.to_string())
    .bind(i64::try_from(grant.ledger_revision)?)
    .execute(db)
    .await?;
    ensure!(updated.rows_affected() == 1, "web.grant_ledger_conflict");
    Ok(())
}

/// Return the durable first-dispatch flag for a bounded, unique tool call.
async fn lookup_call(
    db: &mut SqliteConnection,
    grant_id: Uuid,
    key: &ResearchCallKey,
) -> Result<Option<(i64, bool, bool)>> {
    Ok(sqlx::query_as(
        "SELECT call_id, call_charged, closed FROM web_research_calls
         WHERE grant_id=? AND turn_id=? AND tool_call_id=?",
    )
    .bind(grant_id.to_string())
    .bind(&key.turn_id)
    .bind(&key.tool_call_id)
    .fetch_optional(db)
    .await?)
}

fn valid_call_key(key: &ResearchCallKey) -> bool {
    [&key.turn_id, &key.tool_call_id].into_iter().all(|value| {
        !value.trim().is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control)
    })
}

async fn commit_call(
    store: &SqliteRuntimeStateStore,
    expected: &WebResearchGrant,
    key: &ResearchCallKey,
    child: Option<u8>,
    check: &ResearchDispatchCheck<'_>,
) -> Result<bool> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut grant = bound_grant(&mut tx, expected).await?;
    let (call_id, charged, closed) = lookup_call(&mut tx, grant.grant_id, key)
        .await?
        .ok_or_else(|| anyhow::anyhow!("web.grant_reservation_missing"))?;
    let child_rows: Vec<(i64, i64, bool)> = sqlx::query_as(
        "SELECT child_index, credits, dispatched FROM web_research_children WHERE call_id=?",
    )
    .bind(call_id)
    .fetch_all(&mut *tx)
    .await?;
    let credits = if let Some(child) = child {
        let (_, credits, dispatched) = child_rows
            .iter()
            .find(|row| row.0 == i64::from(child))
            .ok_or_else(|| anyhow::anyhow!("web.grant_reservation_missing"))?;
        if *dispatched {
            return Ok(false);
        }
        u32::try_from(*credits)?
    } else {
        ensure!(child_rows.is_empty(), "web.grant_reservation_missing");
        if charged {
            return Ok(false);
        }
        0
    };
    ensure!(!closed, "web.grant_reservation_missing");
    let now = check()?;
    // Already charged calls may finish their reserved children when the call
    // cap was reached at first dispatch. Other state changes still fence them.
    if grant.effective_status(now) != WebResearchGrantStatus::Exhausted || !charged {
        grant.check_active(now)?;
    }
    update_ledger(
        &mut tx,
        &grant,
        grant.credits_used + credits,
        grant.calls_used + u32::from(!charged),
    )
    .await?;
    if let Some(child) = child {
        sqlx::query(
            "UPDATE web_research_children SET dispatched=1 WHERE call_id=? AND child_index=?",
        )
        .bind(call_id)
        .bind(i64::from(child))
        .execute(&mut *tx)
        .await?;
    }
    if !charged {
        sqlx::query("UPDATE web_research_calls SET call_charged=1 WHERE call_id=?")
            .bind(call_id)
            .execute(&mut *tx)
            .await?;
    }
    grant.credits_used += credits;
    grant.calls_used += u32::from(!charged);
    if grant.calls_used == grant.call_cap {
        grant.status = WebResearchGrantStatus::Exhausted;
    }
    let reason = if child.is_some() {
        "web.grant_dispatch_committed"
    } else {
        "web.grant_publication_committed"
    };
    let event = record_change(
        &mut tx,
        &grant,
        reason,
        now,
        Some(json!({
            "turn_id": key.turn_id,
            "tool_call_id": key.tool_call_id,
            "child_index": child,
            "charged_credits": credits,
            "charged_calls": u32::from(!charged),
        })),
    )
    .await?;
    ensure!(check()? < grant.expires_at, "web.grant_expired");
    tx.commit().await.map_err(|_| {
        zen_agent_domain::RetrievalError::new("web.grant_ledger_unavailable").with_dispatched(true)
    })?;
    store.notify_runtime_event(super::RuntimeEventNotice::Session(event.session_id));
    Ok(true)
}

#[async_trait]
impl WebResearchGrantStorePort for SqliteRuntimeStateStore {
    async fn current_web_research_grant(
        &self,
        scope: &WebResearchScope,
        now: OffsetDateTime,
    ) -> Result<Option<WebResearchGrant>> {
        let mut tx = self.read_pool.begin().await?;
        if !owns_session(&mut tx, scope).await? {
            return Ok(None);
        }
        let grant = latest_grant(&mut tx, scope)
            .await?
            .filter(|grant| &grant.scope == scope)
            .map(|mut grant| {
                grant.status = grant.effective_status(now);
                grant
            });
        tx.commit().await?;
        Ok(grant)
    }

    async fn create_web_research_grant(
        &self,
        scope: &WebResearchScope,
        limits: &WebResearchGrantLimits,
        config_digest: &str,
        policy_revision: &str,
        now: OffsetDateTime,
    ) -> Result<WebResearchGrant> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        ensure!(owns_session(&mut tx, scope).await?, "web.actor_mismatch");
        let old = latest_grant(&mut tx, scope).await?;
        if let Some(grant) = old.as_ref().filter(|grant| &grant.scope == scope) {
            ensure!(
                grant.effective_status(now) != WebResearchGrantStatus::Active,
                "web.grant_already_active"
            );
        }
        let revision = old.map_or(1, |grant| grant.authorization_revision + 1);
        let grant = WebResearchGrant::new(
            scope.clone(),
            limits.clone(),
            revision,
            config_digest,
            policy_revision,
            now,
        )?;
        sqlx::query(
            "INSERT INTO web_research_grants(grant_id,session_id,authorization_revision,binding_json)
             VALUES(?,?,?,?)",
        )
        .bind(grant.grant_id.to_string())
        .bind(scope.session_id.0.to_string())
        .bind(i64::try_from(revision)?)
        .bind(serde_json::to_string(&grant)?)
        .execute(&mut *tx)
        .await?;
        let event = record_change(&mut tx, &grant, "web.grant_created", now, None).await?;
        tx.commit().await?;
        self.notify_runtime_event(super::RuntimeEventNotice::Session(event.session_id));
        Ok(grant)
    }

    async fn revoke_web_research_grant(
        &self,
        scope: &WebResearchScope,
        grant_id: Uuid,
        authorization_revision: u64,
        now: OffsetDateTime,
    ) -> Result<WebResearchGrant> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        ensure!(owns_session(&mut tx, scope).await?, "web.actor_mismatch");
        let mut grant = latest_grant(&mut tx, scope)
            .await?
            .filter(|grant| {
                &grant.scope == scope
                    && grant.grant_id == grant_id
                    && grant.authorization_revision == authorization_revision
            })
            .ok_or_else(|| anyhow::anyhow!("web.grant_revoked"))?;
        let event = if grant.status != WebResearchGrantStatus::Revoked {
            sqlx::query("UPDATE web_research_grants SET revoked=1, ledger_revision=ledger_revision+1 WHERE grant_id=?")
                .bind(grant_id.to_string())
                .execute(&mut *tx)
                .await?;
            grant.status = WebResearchGrantStatus::Revoked;
            grant.ledger_revision += 1;
            Some(record_change(&mut tx, &grant, "web.grant_revoked", now, None).await?)
        } else {
            None
        };
        tx.commit().await?;
        if let Some(event) = event {
            self.notify_runtime_event(super::RuntimeEventNotice::Session(event.session_id));
        }
        Ok(grant)
    }

    async fn reserve_web_research_call(
        &self,
        expected: &WebResearchGrant,
        key: &ResearchCallKey,
        estimates: &[u32],
        now: OffsetDateTime,
    ) -> Result<()> {
        ensure!(
            valid_call_key(key)
                && estimates.len() <= 5
                && estimates.iter().all(|cost| (1..=4).contains(cost)),
            "retrieval.invalid_argument"
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let grant = bound_grant(&mut tx, expected).await?;
        grant.check_active(now)?;
        ensure!(
            lookup_call(&mut tx, grant.grant_id, key).await?.is_none(),
            "web.grant_call_replayed"
        );
        let grant_id = grant.grant_id.to_string();
        let calls: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM web_research_calls WHERE grant_id=? AND closed=0 AND call_charged=0",
        )
        .bind(&grant_id)
        .fetch_one(&mut *tx)
        .await?;
        ensure!(
            i64::from(grant.calls_used) + calls < i64::from(grant.call_cap),
            "web.grant_exhausted_calls"
        );
        let credits: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(d.credits),0) FROM web_research_calls c
             JOIN web_research_children d ON d.call_id=c.call_id
             WHERE c.grant_id=? AND c.closed=0 AND d.dispatched=0",
        )
        .bind(&grant_id)
        .fetch_one(&mut *tx)
        .await?;
        ensure!(
            i64::from(grant.credits_used) + credits + i64::from(estimates.iter().sum::<u32>())
                <= i64::from(grant.credit_cap),
            "web.grant_exhausted_credits"
        );
        let call_id = sqlx::query(
            "INSERT INTO web_research_calls(grant_id,turn_id,tool_call_id) VALUES(?,?,?)",
        )
        .bind(grant_id)
        .bind(&key.turn_id)
        .bind(&key.tool_call_id)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
        for (index, &cost) in estimates.iter().enumerate() {
            sqlx::query(
                "INSERT INTO web_research_children(call_id,child_index,credits) VALUES(?,?,?)",
            )
            .bind(call_id)
            .bind(i64::try_from(index)?)
            .bind(i64::from(cost))
            .execute(&mut *tx)
            .await?;
        }
        update_ledger(&mut tx, &grant, grant.credits_used, grant.calls_used).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn commit_web_research_dispatch(
        &self,
        grant: &WebResearchGrant,
        key: &ResearchCallKey,
        child_index: u8,
        check: &ResearchDispatchCheck<'_>,
    ) -> Result<bool> {
        commit_call(self, grant, key, Some(child_index), check).await
    }

    async fn commit_web_research_publication(
        &self,
        grant: &WebResearchGrant,
        key: &ResearchCallKey,
        check: &ResearchDispatchCheck<'_>,
    ) -> Result<bool> {
        commit_call(self, grant, key, None, check).await
    }

    async fn release_web_research_call(
        &self,
        grant: &WebResearchGrant,
        key: &ResearchCallKey,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((call_id, charged, false)) = lookup_call(&mut tx, grant.grant_id, key).await? {
            if charged {
                sqlx::query("UPDATE web_research_calls SET closed=1 WHERE call_id=?")
                    .bind(call_id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query("DELETE FROM web_research_calls WHERE call_id=?")
                    .bind(call_id)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "UPDATE web_research_grants SET ledger_revision=ledger_revision+1 WHERE grant_id=?",
            )
            .bind(grant.grant_id.to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn unfinished_web_research_calls(&self) -> Result<Vec<UnfinishedResearchCall>> {
        let mut tx = self.read_pool.begin().await?;
        let rows = sqlx::query(
            "SELECT g.*, c.call_id, c.turn_id, c.tool_call_id FROM web_research_calls c
             JOIN web_research_grants g ON g.grant_id=c.grant_id WHERE c.closed=0 ORDER BY c.call_id",
        ).fetch_all(&mut *tx).await?;
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            let call_id: i64 = row.try_get("call_id")?;
            let key = ResearchCallKey::new(
                row.try_get::<String, _>("turn_id")?,
                row.try_get::<String, _>("tool_call_id")?,
            );
            let dispatched: Vec<(i64, i64)> = sqlx::query_as(
                "SELECT child_index,credits FROM web_research_children
                 WHERE call_id=? AND dispatched=1 ORDER BY child_index",
            )
            .bind(call_id)
            .fetch_all(&mut *tx)
            .await?;
            result.push(UnfinishedResearchCall {
                grant: grant_from_row(row)?,
                key,
                dispatched_credits: dispatched
                    .into_iter()
                    .map(|(index, cost)| Ok((u8::try_from(index)?, u32::try_from(cost)?)))
                    .collect::<Result<_>>()?,
            });
        }
        tx.commit().await?;
        Ok(result)
    }

    async fn recover_web_research_dispatches(
        &self,
        now: OffsetDateTime,
    ) -> Result<Vec<ResearchDispatchCharge>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "UPDATE web_research_grants AS g SET ledger_revision=ledger_revision+1
             WHERE EXISTS (SELECT 1 FROM web_research_calls c
                           WHERE c.grant_id=g.grant_id AND c.closed=0)",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM web_research_calls WHERE closed=0 AND call_charged=0")
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE web_research_calls SET closed=1 WHERE closed=0")
            .execute(&mut *tx)
            .await?;

        let grants =
            sqlx::query("SELECT * FROM web_research_grants WHERE credits_used>0 ORDER BY grant_id")
                .fetch_all(&mut *tx)
                .await?;
        let mut charges = Vec::new();
        for row in grants {
            let grant = grant_from_row(row)?;
            if grant.expires_at <= now {
                continue;
            }
            let children: Vec<(String, String, i64, i64)> = sqlx::query_as(
                "SELECT c.turn_id,c.tool_call_id,d.child_index,d.credits
                 FROM web_research_calls c JOIN web_research_children d ON c.call_id=d.call_id
                 WHERE c.grant_id=? AND d.dispatched=1 ORDER BY c.call_id,d.child_index",
            )
            .bind(grant.grant_id.to_string())
            .fetch_all(&mut *tx)
            .await?;
            let mut credits = 0;
            for (turn, tool_call, index, cost) in children {
                let cost = u32::try_from(cost)?;
                credits += cost;
                charges.push(ResearchDispatchCharge {
                    id: ResearchDispatchId {
                        grant_id: grant.grant_id,
                        call: ResearchCallKey::new(turn, tool_call),
                        child_index: u8::try_from(index)?,
                    },
                    scope: grant.scope.clone(),
                    credits: cost,
                });
            }
            ensure!(credits == grant.credits_used, "web.grant_ledger_invalid");
        }
        tx.commit().await?;
        Ok(charges)
    }
}
