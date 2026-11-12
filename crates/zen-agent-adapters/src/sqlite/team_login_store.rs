use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::UserId;
use zen_agent_ports::{StoredLoginPoll, TeamApiToken, TeamLoginRequest, TeamLoginStorePort};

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
        let id:Option<String>=sqlx::query_scalar("UPDATE team_api_tokens SET last_used_at=? WHERE token_hash=? AND revoked_at IS NULL AND expires_at>? AND EXISTS(SELECT 1 FROM team_users u WHERE u.user_id=team_api_tokens.user_id AND u.enabled=1) RETURNING user_id")
            .bind(now).bind(hash).bind(now).fetch_optional(&self.pool).await?;
        id.map(|id| Ok(UserId(Uuid::parse_str(&id)?))).transpose()
    }
    async fn revoke_token(&self, hash: &str, now: i64) -> Result<()> {
        sqlx::query(
            "UPDATE team_api_tokens SET revoked_at=COALESCE(revoked_at,?) WHERE token_hash=?",
        )
        .bind(now)
        .bind(hash)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
