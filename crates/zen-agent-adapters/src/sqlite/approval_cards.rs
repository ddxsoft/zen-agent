//! Correlation for IM delivery. This table never grants execution authority.
use super::SqliteRuntimeStateStore;
use anyhow::Result;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zen_agent_domain::{
    ApprovalCardRecord, ApprovalTtlPolicy, ScopedApprovalRequestId, ScopedApprovalRequestRecord,
    SessionId, UserId,
};

pub(super) async fn install(pool: &SqlitePool) -> Result<()> {
    sqlx::query(r#"CREATE TABLE IF NOT EXISTS team_approval_cards (
        request_id TEXT NOT NULL,
        approver_user_id TEXT NOT NULL,
        provider TEXT NOT NULL,
        card_nonce TEXT NOT NULL,
        request_updated_at TEXT NOT NULL,
        provider_message_id TEXT,
        delivered_updated_at TEXT,
        delivery_status TEXT NOT NULL CHECK(delivery_status IN ('PENDING','SENT','FAILED','NEEDS_REVIEW')),
        last_error_code TEXT,
        updated_at TEXT NOT NULL,
        PRIMARY KEY(request_id,approver_user_id,provider)
    )"#).execute(pool).await?;
    sqlx::query("CREATE TRIGGER IF NOT EXISTS approval_card_binding_immutable BEFORE UPDATE ON team_approval_cards WHEN NEW.request_id IS NOT OLD.request_id OR NEW.approver_user_id IS NOT OLD.approver_user_id OR NEW.provider IS NOT OLD.provider OR NEW.card_nonce IS NOT OLD.card_nonce OR NEW.request_updated_at IS NOT OLD.request_updated_at BEGIN SELECT RAISE(ABORT,'approval.card.binding_immutable'); END")
        .execute(pool).await?;
    Ok(())
}

impl SqliteRuntimeStateStore {
    /// Query only undelivered current recipients, so old pending requests cannot
    /// starve newly eligible requests or maintainers in the bounded maintenance batch.
    pub async fn approval_card_candidates(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<(ScopedApprovalRequestId, UserId)>> {
        let rows = sqlx::query(r#"SELECT r.request_id,u.user_id FROM scoped_approval_requests_v1 r
            JOIN team_users owner ON owner.user_id=r.owner_id AND owner.enabled=1
            JOIN team_users u ON u.enabled=1
            JOIN tasks t ON t.task_id=r.task_id AND t.owner_id=r.owner_id AND t.session_id=r.session_id
                AND t.turn_id=r.turn_id AND t.project_id IS r.project_id
            JOIN sessions s ON s.session_id=t.session_id AND s.owner_id=t.owner_id
                AND s.workspace_id=t.workspace_id AND s.project_id IS t.project_id
            WHERE r.lifecycle_state='PENDING' AND r.expires_at>?
            AND r.owner_id!='00000000-0000-0000-0000-000000000000'
            AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id
                WHERE p.project_id=t.project_id AND p.enabled=1 AND m.user_id=t.owner_id))
            AND ((r.approver_route='self' AND u.user_id=r.owner_id)
                OR (r.approver_route='project_maintainer' AND u.user_id!=r.owner_id
                    AND EXISTS(SELECT 1 FROM team_project_members om WHERE om.project_id=r.target_project_id AND om.user_id=r.owner_id)
                    AND EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id
                        WHERE m.project_id=r.target_project_id AND m.user_id=u.user_id AND m.project_role='maintainer' AND p.enabled=1)))
            AND NOT EXISTS(SELECT 1 FROM team_approval_cards c WHERE c.request_id=r.request_id AND c.approver_user_id=u.user_id AND c.provider='feishu')
            ORDER BY r.created_at,u.user_id LIMIT ?"#)
            .bind(now.format(&Rfc3339)?).bind(limit.min(100) as i64).fetch_all(&self.pool).await?;
        rows.into_iter()
            .map(|r| {
                Ok((
                    ScopedApprovalRequestId::parse(r.try_get("request_id")?)?,
                    UserId(uuid::Uuid::parse_str(r.try_get("user_id")?)?),
                ))
            })
            .collect()
    }

    pub async fn list_pending_approvals_for_session_owner(
        &self,
        owner: &UserId,
        session_id: &SessionId,
        limit: usize,
        now: OffsetDateTime,
        ttl_policy: &ApprovalTtlPolicy,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        let has_table: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='scoped_approval_requests_v1')",
        )
        .fetch_one(&self.read_pool)
        .await?;
        if !has_table {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            r#"SELECT r.* FROM scoped_approval_requests_v1 r
            JOIN team_users owner ON owner.user_id=r.owner_id AND owner.enabled=1
            JOIN tasks t ON t.task_id=r.task_id AND t.owner_id=r.owner_id AND t.session_id=r.session_id
                AND t.turn_id=r.turn_id AND t.project_id IS r.project_id
            JOIN sessions s ON s.session_id=t.session_id AND s.owner_id=t.owner_id
                AND s.workspace_id=t.workspace_id AND s.project_id IS t.project_id
            WHERE r.lifecycle_state='PENDING' AND julianday(r.expires_at)>julianday(?1)
            AND s.governance_stop_required=0
            AND r.owner_id!='00000000-0000-0000-0000-000000000000'
            AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id
                WHERE p.project_id=t.project_id AND p.enabled=1 AND m.user_id=t.owner_id))
            AND r.owner_id=?2 AND r.session_id=?3
            ORDER BY r.created_at DESC, r.request_id DESC LIMIT ?4"#,
        )
        .bind(now.format(&Rfc3339)?)
        .bind(owner.0.to_string())
        .bind(session_id.0.to_string())
        .bind(limit.clamp(1, 100) as i64)
        .fetch_all(&self.read_pool)
        .await?;
        rows.into_iter()
            .map(|row| super::approval_authority_store::map_scoped_request_row(row, ttl_policy))
            .collect()
    }

    pub async fn list_pending_approvals_for_decider(
        &self,
        decider: &UserId,
        limit: usize,
        now: OffsetDateTime,
        ttl_policy: &ApprovalTtlPolicy,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        let has_table: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='scoped_approval_requests_v1')",
        )
        .fetch_one(&self.pool)
        .await?;
        if !has_table {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            r#"SELECT r.* FROM scoped_approval_requests_v1 r
            JOIN team_users owner ON owner.user_id=r.owner_id AND owner.enabled=1
            JOIN team_users u ON u.user_id=?2 AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000'
            JOIN tasks t ON t.task_id=r.task_id AND t.owner_id=r.owner_id AND t.session_id=r.session_id
                AND t.turn_id=r.turn_id AND t.project_id IS r.project_id
            JOIN sessions s ON s.session_id=t.session_id AND s.owner_id=t.owner_id
                AND s.workspace_id=t.workspace_id AND s.project_id IS t.project_id
            WHERE r.lifecycle_state='PENDING' AND julianday(r.expires_at)>julianday(?1)
            AND s.governance_stop_required=0
            AND r.owner_id!='00000000-0000-0000-0000-000000000000'
            AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id
                WHERE p.project_id=t.project_id AND p.enabled=1 AND m.user_id=t.owner_id))
            AND (
                r.owner_id=u.user_id
                OR (
                    r.approver_route='project_maintainer' AND u.user_id!=r.owner_id
                    AND EXISTS(SELECT 1 FROM team_project_members om WHERE om.project_id=r.target_project_id AND om.user_id=r.owner_id)
                    AND EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id
                        WHERE m.project_id=r.target_project_id AND m.user_id=u.user_id AND m.project_role='maintainer' AND p.enabled=1)
                )
            )
            ORDER BY r.created_at DESC, r.request_id DESC LIMIT ?3"#,
        )
        .bind(now.format(&Rfc3339)?)
        .bind(decider.0.to_string())
        .bind(limit.clamp(1, 100) as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| super::approval_authority_store::map_scoped_request_row(row, ttl_policy))
            .collect()
    }

    pub async fn get_approval_card(
        &self,
        request: &ScopedApprovalRequestId,
        user: &UserId,
    ) -> Result<Option<ApprovalCardRecord>> {
        let row = sqlx::query("SELECT * FROM team_approval_cards WHERE request_id=? AND approver_user_id=? AND provider='feishu'")
            .bind(request.to_string()).bind(user.0.to_string()).fetch_optional(&self.pool).await?;
        row.as_ref().map(map_card).transpose()
    }

    /// Reserve before HTTP. An existing correlation is never blindly resent.
    pub async fn reserve_approval_card(&self, card: &ApprovalCardRecord) -> Result<bool> {
        let inserted = sqlx::query(r#"INSERT OR IGNORE INTO team_approval_cards
            (request_id,approver_user_id,provider,card_nonce,request_updated_at,delivery_status,updated_at)
            SELECT request_id,?,'feishu',?,?,'PENDING',? FROM scoped_approval_requests_v1
            WHERE request_id=? AND lifecycle_state='PENDING' AND updated_at=? AND expires_at>?
              AND EXISTS(SELECT 1 FROM team_users WHERE user_id=? AND enabled=1)"#)
            .bind(card.approver_user_id.0.to_string()).bind(&card.card_nonce)
            .bind(card.request_updated_at.format(&Rfc3339)?).bind(card.updated_at.format(&Rfc3339)?)
            .bind(card.request_id.to_string()).bind(card.request_updated_at.format(&Rfc3339)?)
            .bind(card.updated_at.format(&Rfc3339)?).bind(card.approver_user_id.0.to_string())
            .execute(&self.pool).await?;
        Ok(inserted.rows_affected() == 1)
    }

    pub async fn save_approval_card_delivery(
        &self,
        card: &ApprovalCardRecord,
        message: Option<&str>,
        version: Option<OffsetDateTime>,
        status: &str,
        error: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<()> {
        sqlx::query("UPDATE team_approval_cards SET provider_message_id=coalesce(?,provider_message_id),delivered_updated_at=coalesce(?,delivered_updated_at),delivery_status=?,last_error_code=?,updated_at=? WHERE request_id=? AND approver_user_id=? AND provider=? AND card_nonce=?")
            .bind(message).bind(version.map(|v| v.format(&Rfc3339)).transpose()?)
            .bind(status).bind(error).bind(now.format(&Rfc3339)?)
            .bind(card.request_id.to_string()).bind(card.approver_user_id.0.to_string())
            .bind(&card.provider).bind(&card.card_nonce).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn approval_cards_needing_update(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalCardRecord>> {
        let rows = sqlx::query("SELECT c.* FROM team_approval_cards c JOIN scoped_approval_requests_v1 r ON r.request_id=c.request_id WHERE c.provider='feishu' AND c.provider_message_id IS NOT NULL AND r.lifecycle_state!='PENDING' AND c.delivered_updated_at IS NOT r.updated_at ORDER BY c.updated_at LIMIT ?")
            .bind(limit.min(100) as i64).fetch_all(&self.pool).await?;
        rows.iter().map(map_card).collect()
    }

    pub async fn recover_uncertain_approval_cards(&self) -> Result<()> {
        sqlx::query("UPDATE team_approval_cards SET delivery_status='NEEDS_REVIEW',last_error_code='approval.card.send_uncertain' WHERE delivery_status='PENDING' AND provider_message_id IS NULL")
            .execute(&self.pool).await?;
        Ok(())
    }
}

fn map_card(row: &SqliteRow) -> Result<ApprovalCardRecord> {
    Ok(ApprovalCardRecord {
        request_id: ScopedApprovalRequestId::parse(row.try_get("request_id")?)?,
        approver_user_id: UserId(uuid::Uuid::parse_str(row.try_get("approver_user_id")?)?),
        provider: row.try_get("provider")?,
        card_nonce: row.try_get("card_nonce")?,
        request_updated_at: OffsetDateTime::parse(row.try_get("request_updated_at")?, &Rfc3339)?,
        provider_message_id: row.try_get("provider_message_id")?,
        delivered_updated_at: row
            .try_get::<Option<&str>, _>("delivered_updated_at")?
            .map(|v| OffsetDateTime::parse(v, &Rfc3339))
            .transpose()?,
        delivery_status: row.try_get("delivery_status")?,
        last_error_code: row.try_get("last_error_code")?,
        updated_at: OffsetDateTime::parse(row.try_get("updated_at")?, &Rfc3339)?,
    })
}

#[async_trait::async_trait]
impl zen_agent_ports::TeamApprovalCardStorePort for SqliteRuntimeStateStore {
    async fn recover_uncertain_approval_cards(&self) -> Result<()> {
        SqliteRuntimeStateStore::recover_uncertain_approval_cards(self).await
    }

    async fn approval_card_candidates(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<(ScopedApprovalRequestId, UserId)>> {
        SqliteRuntimeStateStore::approval_card_candidates(self, limit, now).await
    }

    async fn reserve_approval_card(&self, card: &ApprovalCardRecord) -> Result<bool> {
        SqliteRuntimeStateStore::reserve_approval_card(self, card).await
    }

    async fn save_approval_card_delivery(
        &self,
        card: &ApprovalCardRecord,
        provider_message_id: Option<&str>,
        delivered_updated_at: Option<OffsetDateTime>,
        delivery_status: &str,
        last_error_code: Option<&str>,
        updated_at: OffsetDateTime,
    ) -> Result<()> {
        SqliteRuntimeStateStore::save_approval_card_delivery(
            self,
            card,
            provider_message_id,
            delivered_updated_at,
            delivery_status,
            last_error_code,
            updated_at,
        )
        .await
    }

    async fn approval_cards_needing_update(&self, limit: usize) -> Result<Vec<ApprovalCardRecord>> {
        SqliteRuntimeStateStore::approval_cards_needing_update(self, limit).await
    }

    async fn get_approval_card(
        &self,
        request_id: &ScopedApprovalRequestId,
        approver_user_id: &UserId,
    ) -> Result<Option<ApprovalCardRecord>> {
        SqliteRuntimeStateStore::get_approval_card(self, request_id, approver_user_id).await
    }
}
