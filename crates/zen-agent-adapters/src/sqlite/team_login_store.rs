use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{TeamAuditEvent, UserId};
use zen_agent_ports::{
    NewTeamPairingCode, RedeemedTeamPairing, StoredLoginPoll, TeamApiToken, TeamLoginRequest,
    TeamLoginStorePort, TeamPairingCodeSummary,
};

/// Minimum gap between `last_used_at` writes; validity itself is never cached.
const LAST_USED_REFRESH_SECS: i64 = 60;

#[async_trait]
impl TeamLoginStorePort for SqliteRuntimeStateStore {
    async fn invalidate_login_requests(&self) -> Result<()> {
        sqlx::query("DELETE FROM team_login_requests WHERE status != 'consumed'")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
    async fn insert_login(&self, r: &TeamLoginRequest, now: i64) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM team_login_requests WHERE expires_at<=?")
            .bind(now)
            .execute(&mut *tx)
            .await?;
        let result=sqlx::query("INSERT INTO team_login_requests(device_hash,user_code_hash,expires_at,device_kind,label) VALUES(?,?,?,?,?) ON CONFLICT DO NOTHING")
            .bind(&r.device_hash).bind(&r.user_code_hash).bind(r.expires_at).bind(&r.device_kind).bind(&r.label).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(result.rows_affected() == 1)
    }
    async fn login_request_summary(
        &self,
        code: &str,
        now: i64,
    ) -> Result<Option<zen_agent_ports::LoginRequestSummary>> {
        let row = sqlx::query(
            "SELECT device_kind,label FROM team_login_requests \
             WHERE user_code_hash=? AND expires_at>? AND status='pending' AND state_hash IS NULL",
        )
        .bind(code)
        .bind(now)
        .fetch_optional(&self.read_pool)
        .await?;
        Ok(row.map(|row| zen_agent_ports::LoginRequestSummary {
            device_kind: row.get("device_kind"),
            label: row.get("label"),
        }))
    }
    async fn bind_login(&self, code: &str, state: &str, browser: &str, now: i64) -> Result<()> {
        let r=sqlx::query("UPDATE team_login_requests SET state_hash=?,browser_hash=? WHERE user_code_hash=? AND expires_at>? AND status='pending' AND state_hash IS NULL")
            .bind(state).bind(browser).bind(code).bind(now).execute(&self.pool).await?;
        ensure!(r.rows_affected() == 1, "team.login.invalid_request");
        Ok(())
    }
    async fn consume_oauth_state(&self, state: &str, browser: &str, now: i64) -> Result<String> {
        // One UPDATE is the authorization-code exchange fence, including across processes.
        let row=sqlx::query("UPDATE team_login_requests SET status='authorized' WHERE state_hash=? AND browser_hash=? AND expires_at>? AND status='pending' RETURNING device_hash")
            .bind(state).bind(browser).bind(now).fetch_optional(&self.pool).await?;
        Ok(row
            .ok_or_else(|| anyhow::anyhow!("team.login.invalid_state"))?
            .get("device_hash"))
    }
    async fn confirm_login(&self, device: &str, user: UserId, now: i64) -> Result<()> {
        ensure!(
            user != UserId::local_single_user(),
            "team.login.invalid_user"
        );
        let r=sqlx::query("UPDATE team_login_requests SET user_id=?,status='confirmed' WHERE device_hash=? AND expires_at>? AND status='authorized' AND EXISTS(SELECT 1 FROM team_users WHERE user_id=? AND enabled=1)")
            .bind(user.0.to_string()).bind(device).bind(now).bind(user.0.to_string()).execute(&self.pool).await?;
        ensure!(r.rows_affected() == 1, "team.login.invalid_request");
        Ok(())
    }
    async fn poll_login(
        &self,
        device: &str,
        token: &TeamApiToken,
        now: i64,
    ) -> Result<StoredLoginPoll> {
        let mut tx = self.pool.begin().await?;
        // Obtain the write lock before reading the state. Never mint a token outside this transaction.
        let row=sqlx::query("UPDATE team_login_requests SET next_poll_at=next_poll_at WHERE device_hash=? AND expires_at>? AND status!='consumed' RETURNING status,user_id,next_poll_at,label,device_kind")
            .bind(device).bind(now).fetch_optional(&mut *tx).await?.ok_or_else(||anyhow::anyhow!("team.login.invalid_request"))?;
        if row.get::<i64, _>("next_poll_at") > now {
            tx.commit().await?;
            return Ok(StoredLoginPoll::SlowDown);
        }
        sqlx::query("UPDATE team_login_requests SET next_poll_at=? WHERE device_hash=?")
            .bind(now + 5)
            .bind(device)
            .execute(&mut *tx)
            .await?;
        if row.get::<String, _>("status") != "confirmed" {
            tx.commit().await?;
            return Ok(StoredLoginPoll::Pending);
        }
        let user: String = row.get("user_id");
        ensure!(user != Uuid::nil().to_string(), "team.login.invalid_user");
        let enabled: Option<i64> =
            sqlx::query_scalar("SELECT enabled FROM team_users WHERE user_id=?")
                .bind(&user)
                .fetch_optional(&mut *tx)
                .await?;
        ensure!(enabled == Some(1), "team.user.disabled");
        sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,?,?,?)")
            .bind(&token.token_hash).bind(&user).bind(row.get::<String,_>("label")).bind(row.get::<String,_>("device_kind")).bind(token.expires_at).execute(&mut *tx).await?;
        sqlx::query("UPDATE team_login_requests SET status='consumed' WHERE device_hash=?")
            .bind(device)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(StoredLoginPoll::Issued(UserId(Uuid::parse_str(&user)?)))
    }
    async fn token_user(&self, hash: &str, now: i64) -> Result<Option<UserId>> {
        // Validity is checked on every call via the read-only WAL pool; only the throttled
        // `last_used_at` stamp acquires the single writer connection.
        let row = sqlx::query(
            "SELECT t.user_id,t.last_used_at FROM team_api_tokens t \
             JOIN team_users u ON u.user_id=t.user_id \
             WHERE t.token_hash=? AND t.revoked_at IS NULL AND t.expires_at>? AND u.enabled=1",
        )
        .bind(hash)
        .bind(now)
        .fetch_optional(&self.read_pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let last_used: Option<i64> = row.get("last_used_at");
        if last_used.is_none_or(|previous| now.saturating_sub(previous) >= LAST_USED_REFRESH_SECS) {
            sqlx::query("UPDATE team_api_tokens SET last_used_at=? WHERE token_hash=?")
                .bind(now)
                .bind(hash)
                .execute(&self.pool)
                .await?;
        }
        Ok(Some(UserId(Uuid::parse_str(
            &row.get::<String, _>("user_id"),
        )?)))
    }
    async fn revoke_token(&self, hash: &str, now: i64) -> Result<()> {
        sqlx::query(
            "UPDATE team_api_tokens SET revoked_at=COALESCE(revoked_at,?) WHERE token_hash=?",
        )
        .bind(now)
        .bind(hash)
        .execute(&self.pool)
        .await?;
        self.notify_revocation(super::RevocationNotice::Token {
            token_hash: hash.to_owned(),
        });
        Ok(())
    }

    async fn insert_pairing_code(
        &self,
        code: &NewTeamPairingCode,
        max_active_per_user: usize,
        now: i64,
    ) -> Result<()> {
        ensure!(
            code.user_id != UserId::local_single_user(),
            "team.pairing.invalid_user"
        );
        let user_id_str = code.user_id.0.to_string();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let enabled: Option<i64> =
            sqlx::query_scalar("SELECT enabled FROM team_users WHERE user_id=?")
                .bind(&user_id_str)
                .fetch_optional(&mut *tx)
                .await?;
        match enabled {
            None => anyhow::bail!("team.pairing.user_not_found"),
            Some(0) => anyhow::bail!("team.pairing.user_disabled"),
            _ => {}
        }
        let active: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM team_pairing_codes \
             WHERE user_id=? AND redeemed_at IS NULL AND revoked_at IS NULL AND expires_at>?",
        )
        .bind(&user_id_str)
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;
        ensure!(
            (active as usize) < max_active_per_user,
            "team.pairing.limit_reached"
        );
        sqlx::query(
            "INSERT INTO team_pairing_codes(pairing_id,code_hash,user_id,issued_by,allowed_device_kind,label,expires_at,created_at) \
             VALUES(?,?,?,?,?,?,?,?)",
        )
        .bind(&code.pairing_id)
        .bind(&code.code_hash)
        .bind(&user_id_str)
        .bind(code.issued_by.map(|id| id.0.to_string()))
        .bind(&code.allowed_device_kind)
        .bind(&code.label)
        .bind(code.expires_at)
        .bind(code.created_at)
        .execute(&mut *tx)
        .await?;

        let mut audit = TeamAuditEvent::new(None, "team.pairing.issued")?;
        audit.actor_user_id = code.issued_by.map(|id| id.0.to_string());
        audit.on_behalf_of_user_id = Some(user_id_str);
        audit.origin = if code.issued_by.is_some() {
            "user".into()
        } else {
            "cli".into()
        };
        audit.execution_status = Some("issued".into());
        audit.dedup_key = Some(format!("pairing:{}:issued", code.pairing_id));
        super::append_team_audit_in_tx(&mut tx, &audit).await?;

        tx.commit().await?;
        Ok(())
    }

    async fn list_pairing_codes(
        &self,
        user_id: &UserId,
        limit: usize,
    ) -> Result<Vec<TeamPairingCodeSummary>> {
        let rows = sqlx::query(
            "SELECT pairing_id,user_id,issued_by,allowed_device_kind,label,created_at,expires_at,redeemed_at,revoked_at \
             FROM team_pairing_codes WHERE user_id=? ORDER BY created_at DESC LIMIT ?",
        )
        .bind(user_id.0.to_string())
        .bind(limit.clamp(1, 50) as i64)
        .fetch_all(&self.read_pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                let uid: String = row.get("user_id");
                let issued_by: Option<String> = row.get("issued_by");
                Ok(TeamPairingCodeSummary {
                    pairing_id: row.get("pairing_id"),
                    user_id: UserId(Uuid::parse_str(&uid)?),
                    issued_by: issued_by
                        .as_deref()
                        .map(Uuid::parse_str)
                        .transpose()?
                        .map(UserId),
                    allowed_device_kind: row.get("allowed_device_kind"),
                    label: row.get("label"),
                    created_at: row.get("created_at"),
                    expires_at: row.get("expires_at"),
                    redeemed_at: row.get("redeemed_at"),
                    revoked_at: row.get("revoked_at"),
                })
            })
            .collect()
    }

    async fn revoke_pairing_code(
        &self,
        pairing_id: &str,
        actor_user_id: Option<UserId>,
        now: i64,
    ) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "UPDATE team_pairing_codes SET revoked_at=? \
             WHERE pairing_id=? AND redeemed_at IS NULL AND revoked_at IS NULL \
             RETURNING user_id",
        )
        .bind(now)
        .bind(pairing_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(false);
        };
        let target_user: String = row.get("user_id");
        let mut audit = TeamAuditEvent::new(None, "team.pairing.revoked")?;
        audit.actor_user_id = actor_user_id.map(|id| id.0.to_string());
        audit.on_behalf_of_user_id = Some(target_user);
        audit.origin = if actor_user_id.is_some() {
            "user".into()
        } else {
            "cli".into()
        };
        audit.execution_status = Some("revoked".into());
        audit.dedup_key = Some(format!("pairing:{pairing_id}:revoked"));
        super::append_team_audit_in_tx(&mut tx, &audit).await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn redeem_pairing_code(
        &self,
        code_hash: &str,
        device_kind: &str,
        label: &str,
        token: &TeamApiToken,
        now: i64,
    ) -> Result<Option<RedeemedTeamPairing>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "UPDATE team_pairing_codes SET redeemed_at=? \
             WHERE code_hash=? AND redeemed_at IS NULL AND revoked_at IS NULL AND expires_at>? \
               AND (allowed_device_kind IS NULL OR allowed_device_kind=?) \
               AND EXISTS(SELECT 1 FROM team_users WHERE user_id=team_pairing_codes.user_id AND enabled=1) \
             RETURNING pairing_id,user_id,label",
        )
        .bind(now)
        .bind(code_hash)
        .bind(now)
        .bind(device_kind)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(None);
        };
        let pairing_id: String = row.get("pairing_id");
        let user_id_str: String = row.get("user_id");
        let stored_label: String = row.get("label");
        ensure!(
            user_id_str != Uuid::nil().to_string(),
            "team.pairing.invalid_user"
        );
        let final_label = if !label.trim().is_empty() {
            label.trim()
        } else if !stored_label.trim().is_empty() {
            stored_label.trim()
        } else {
            device_kind
        };
        sqlx::query(
            "INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,?,?,?)",
        )
        .bind(&token.token_hash)
        .bind(&user_id_str)
        .bind(final_label)
        .bind(device_kind)
        .bind(token.expires_at)
        .execute(&mut *tx)
        .await?;

        let mut audit = TeamAuditEvent::new(None, "team.pairing.redeemed")?;
        audit.actor_user_id = Some(user_id_str.clone());
        audit.origin = "user".into();
        audit.execution_status = Some("redeemed".into());
        audit.dedup_key = Some(format!("pairing:{pairing_id}:redeemed"));
        super::append_team_audit_in_tx(&mut tx, &audit).await?;

        tx.commit().await?;
        Ok(Some(RedeemedTeamPairing {
            pairing_id,
            user_id: UserId(Uuid::parse_str(&user_id_str)?),
        }))
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TeamDeviceTokenSummary {
    pub token_id: String,
    pub user_id: String,
    pub label: String,
    pub device_kind: String,
    pub expires_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

impl SqliteRuntimeStateStore {
    pub async fn list_user_device_tokens(
        &self,
        user_id: &UserId,
        limit: usize,
    ) -> Result<Vec<TeamDeviceTokenSummary>> {
        let rows = sqlx::query(
            "SELECT substr(token_hash, 1, 16) AS token_id, user_id, label, device_kind, \
             expires_at, last_used_at, revoked_at \
             FROM team_api_tokens WHERE user_id=?1 \
             ORDER BY COALESCE(last_used_at, expires_at) DESC LIMIT ?2",
        )
        .bind(user_id.0.to_string())
        .bind(limit.clamp(1, 100) as i64)
        .fetch_all(&self.read_pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| TeamDeviceTokenSummary {
                token_id: row.get("token_id"),
                user_id: row.get("user_id"),
                label: row.get("label"),
                device_kind: row.get("device_kind"),
                expires_at: row.get("expires_at"),
                last_used_at: row.get("last_used_at"),
                revoked_at: row.get("revoked_at"),
            })
            .collect())
    }

    pub async fn revoke_user_device_token(
        &self,
        user_id: &UserId,
        token_id: &str,
        actor_user_id: Option<UserId>,
        now: i64,
    ) -> Result<bool> {
        ensure!(
            token_id.len() == 16 && token_id.bytes().all(|b| b.is_ascii_hexdigit()),
            "team.management.invalid_token_id"
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let token_hash: Option<String> = sqlx::query_scalar(
            "UPDATE team_api_tokens SET revoked_at = COALESCE(revoked_at, ?1) \
             WHERE user_id = ?2 AND substr(token_hash, 1, 16) = ?3 AND revoked_at IS NULL \
             RETURNING token_hash",
        )
        .bind(now)
        .bind(user_id.0.to_string())
        .bind(token_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(token_hash) = token_hash else {
            tx.commit().await?;
            return Ok(false);
        };
        let mut audit = TeamAuditEvent::new(None, "team.token.revoked")?;
        audit.actor_user_id = actor_user_id.map(|id| id.0.to_string());
        audit.on_behalf_of_user_id = Some(user_id.0.to_string());
        audit.origin = "user".into();
        audit.execution_status = Some("revoked".into());
        audit.dedup_key = Some(format!("token_revoke:{}:{now}", token_id));
        super::append_team_audit_in_tx(&mut tx, &audit).await?;
        tx.commit().await?;
        self.notify_revocation(super::RevocationNotice::Token { token_hash });
        Ok(true)
    }
}
