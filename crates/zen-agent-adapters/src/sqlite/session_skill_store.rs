use std::collections::BTreeSet;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use sqlx::{Row, Sqlite, Transaction};
use uuid::Uuid;
use zen_agent_domain::{
    SessionId, SessionSkillAttachment, SessionSkillIdentityValue, SessionSkillReasonCode,
    SessionSkillState, SkillAttachmentBudgetProjection, SkillAttachmentContentIdentity,
    SkillAttachmentProposal, SkillAttachmentProposalId, SkillAttachmentProposalStatus,
    SkillAttachmentResolutionSource, MAX_ACTIVE_SESSION_SKILLS,
};
use zen_agent_ports::{
    CompareAndSwapSessionSkillStateOutcome, CompareAndSwapSessionSkillStateRequest,
    ConfirmSessionSkillAttachmentOutcome, ConfirmSessionSkillAttachmentRequest,
    InsertPendingSkillProposalOutcome, InsertPendingSkillProposalRequest,
    ResolveSkillProposalOutcome, ResolveSkillProposalRequest, SessionSkillConfirmationStorePort,
    SessionSkillStateStorePort, SkillAttachmentProposalStorePort,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl SkillAttachmentProposalStorePort for SqliteRuntimeStateStore {
    async fn get_proposal(
        &self,
        session_id: &SessionId,
        proposal_id: &SkillAttachmentProposalId,
    ) -> Result<Option<SkillAttachmentProposal>> {
        let row = sqlx::query(
            r#"
            SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
                   content_identity_digest, attachment_decision_digest, budget_projection_json,
                   reason_codes_json, status, created_at, expires_at, resolved_at,
                   resolution_source
            FROM skill_attachment_proposals
            WHERE session_id = ?1 AND proposal_id = ?2
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(proposal_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_proposal_row).transpose()
    }

    async fn list_pending_proposals(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<SkillAttachmentProposal>> {
        let rows = sqlx::query(
            r#"
            SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
                   content_identity_digest, attachment_decision_digest, budget_projection_json,
                   reason_codes_json, status, created_at, expires_at, resolved_at,
                   resolution_source
            FROM skill_attachment_proposals
            WHERE session_id = ?1 AND status = 'pending'
            ORDER BY created_at ASC, proposal_id ASC
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_proposal_row).collect()
    }

    async fn insert_pending_proposal(
        &self,
        request: InsertPendingSkillProposalRequest,
    ) -> Result<InsertPendingSkillProposalOutcome> {
        if request.proposal.status != SkillAttachmentProposalStatus::Pending {
            return Err(anyhow!("proposal insert requires pending status"));
        }
        let mut tx = self.pool.begin().await?;
        let current_pending =
            load_pending_proposals_tx(&mut tx, &request.proposal.session_id).await?;

        if let Some(existing) = current_pending
            .iter()
            .find(|existing| existing.same_preview_binding(&request.proposal))
        {
            let existing = existing.clone();
            tx.commit().await?;
            return Ok(InsertPendingSkillProposalOutcome::Reused(existing));
        }

        let current_ids = current_pending
            .iter()
            .map(|proposal| proposal.proposal_id.clone())
            .collect::<BTreeSet<_>>();
        if current_ids != request.expected_pending_ids {
            tx.rollback().await?;
            return Ok(InsertPendingSkillProposalOutcome::Conflict { current_pending });
        }

        let requested_name = &request.proposal.skill_identity.stable_skill_name;
        for proposal_id in &request.supersede_pending_ids {
            let Some(existing) = current_pending
                .iter()
                .find(|proposal| &proposal.proposal_id == proposal_id)
            else {
                tx.rollback().await?;
                return Err(anyhow!("supersede proposal is not pending in this session"));
            };
            if &existing.skill_identity.stable_skill_name != requested_name {
                tx.rollback().await?;
                return Err(anyhow!("supersede proposal targets another skill"));
            }
        }

        for proposal_id in &request.supersede_pending_ids {
            let existing = current_pending
                .iter()
                .find(|proposal| &proposal.proposal_id == proposal_id)
                .expect("supersede proposal validated");
            let replacement = existing.transition(
                SkillAttachmentProposalStatus::Superseded,
                request.proposal.created_at,
                SkillAttachmentResolutionSource::ServiceSupersede,
                vec![SessionSkillReasonCode::ProposalSuperseded],
            )?;
            update_proposal_tx(
                &mut tx,
                &replacement,
                SkillAttachmentProposalStatus::Pending,
            )
            .await?;
        }

        insert_proposal_tx(&mut tx, &request.proposal).await?;
        tx.commit().await?;
        Ok(InsertPendingSkillProposalOutcome::Created(request.proposal))
    }

    async fn resolve_proposal(
        &self,
        request: ResolveSkillProposalRequest,
    ) -> Result<ResolveSkillProposalOutcome> {
        validate_resolution_request(&request)?;
        let mut tx = self.pool.begin().await?;
        let Some(current) =
            load_proposal_tx(&mut tx, &request.session_id, &request.proposal_id).await?
        else {
            tx.rollback().await?;
            return Ok(ResolveSkillProposalOutcome::NotFound);
        };
        if current.status == request.replacement.status {
            tx.commit().await?;
            return Ok(ResolveSkillProposalOutcome::Idempotent(current));
        }
        if current.status != request.expected_status {
            tx.rollback().await?;
            return Ok(ResolveSkillProposalOutcome::Conflict { current });
        }
        let affected =
            update_proposal_tx(&mut tx, &request.replacement, request.expected_status).await?;
        if affected != 1 {
            let current = load_proposal_tx(&mut tx, &request.session_id, &request.proposal_id)
                .await?
                .ok_or_else(|| anyhow!("proposal disappeared during resolution"))?;
            tx.rollback().await?;
            return Ok(ResolveSkillProposalOutcome::Conflict { current });
        }
        tx.commit().await?;
        Ok(ResolveSkillProposalOutcome::Resolved(request.replacement))
    }
}

#[async_trait]
impl SessionSkillStateStorePort for SqliteRuntimeStateStore {
    async fn get_session_skill_state(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionSkillState>> {
        load_state_pool(&self.pool, session_id).await
    }

    async fn compare_and_swap_session_skill_state(
        &self,
        request: CompareAndSwapSessionSkillStateRequest,
    ) -> Result<CompareAndSwapSessionSkillStateOutcome> {
        validate_state_replacement(&request)?;
        let mut tx = self.pool.begin().await?;
        let next_revision = i64::try_from(request.replacement.revision)?;
        let expected_revision = i64::try_from(request.expected_revision)?;

        let updated = sqlx::query(
            r#"
            UPDATE session_skill_states
            SET revision = ?3, updated_at = ?4
            WHERE session_id = ?1 AND revision = ?2
            "#,
        )
        .bind(request.session_id.0.to_string())
        .bind(expected_revision)
        .bind(next_revision)
        .bind(format_timestamp(request.replacement.updated_at)?)
        .execute(&mut *tx)
        .await?
        .rows_affected();

        let applied = if updated == 1 {
            true
        } else if request.expected_revision == 0 {
            sqlx::query(
                r#"
                INSERT INTO session_skill_states (session_id, revision, updated_at)
                VALUES (?1, ?2, ?3)
                ON CONFLICT(session_id) DO NOTHING
                "#,
            )
            .bind(request.session_id.0.to_string())
            .bind(next_revision)
            .bind(format_timestamp(request.replacement.updated_at)?)
            .execute(&mut *tx)
            .await?
            .rows_affected()
                == 1
        } else {
            false
        };

        if !applied {
            let current = load_state_tx(&mut tx, &request.session_id).await?;
            tx.rollback().await?;
            return Ok(CompareAndSwapSessionSkillStateOutcome::Conflict { current });
        }

        sqlx::query("DELETE FROM session_skill_attachments WHERE session_id = ?1")
            .bind(request.session_id.0.to_string())
            .execute(&mut *tx)
            .await?;
        for attachment in &request.replacement.active_attachments {
            insert_attachment_tx(&mut tx, &request.session_id, attachment).await?;
        }
        tx.commit().await?;
        Ok(CompareAndSwapSessionSkillStateOutcome::Applied(
            request.replacement,
        ))
    }
}

#[async_trait]
impl SessionSkillConfirmationStorePort for SqliteRuntimeStateStore {
    async fn confirm_session_skill_attachment(
        &self,
        request: ConfirmSessionSkillAttachmentRequest,
    ) -> Result<ConfirmSessionSkillAttachmentOutcome> {
        validate_confirmation_request(&request)?;
        let mut tx = self.pool.begin().await?;
        let Some(current_proposal) =
            load_proposal_tx(&mut tx, &request.session_id, &request.proposal_id).await?
        else {
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalNotFound);
        };

        if current_proposal.status == SkillAttachmentProposalStatus::Accepted {
            let current_state = load_state_tx(&mut tx, &request.session_id).await?;
            if let Some(state) = current_state.as_ref() {
                let idempotent = state.active_attachments.iter().any(|attachment| {
                    attachment.proposal_id.as_ref() == Some(&request.proposal_id)
                        && attachment.skill_identity == request.attachment.skill_identity
                });
                if idempotent {
                    tx.commit().await?;
                    return Ok(ConfirmSessionSkillAttachmentOutcome::Idempotent {
                        proposal: current_proposal,
                        state: state.clone(),
                    });
                }
            }
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalConflict {
                current: current_proposal,
            });
        }
        if current_proposal.status != request.expected_proposal_status {
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalConflict {
                current: current_proposal,
            });
        }

        let current_state = load_state_tx(&mut tx, &request.session_id).await?;
        let current_revision = current_state.as_ref().map_or(0, |state| state.revision);
        if current_revision != request.expected_state_revision {
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::StateConflict {
                current: current_state,
            });
        }

        let affected = update_proposal_tx(
            &mut tx,
            &request.accepted_proposal,
            request.expected_proposal_status,
        )
        .await?;
        if affected != 1 {
            let current = load_proposal_tx(&mut tx, &request.session_id, &request.proposal_id)
                .await?
                .ok_or_else(|| anyhow!("proposal disappeared during confirmation"))?;
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalConflict { current });
        }

        replace_state_tx(
            &mut tx,
            &request.session_id,
            request.expected_state_revision,
            &request.replacement_state,
        )
        .await?;
        tx.commit().await?;
        Ok(ConfirmSessionSkillAttachmentOutcome::Applied {
            proposal: request.accepted_proposal,
            state: request.replacement_state,
        })
    }
}

async fn insert_proposal_tx(
    tx: &mut Transaction<'_, Sqlite>,
    proposal: &SkillAttachmentProposal,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO skill_attachment_proposals (
            proposal_id, session_id, stable_skill_name, content_identity_json,
            content_identity_digest, attachment_decision_digest, budget_projection_json,
            reason_codes_json, status, created_at, expires_at, resolved_at, resolution_source
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
        "#,
    )
    .bind(proposal.proposal_id.0.to_string())
    .bind(proposal.session_id.0.to_string())
    .bind(proposal.skill_identity.stable_skill_name.as_str())
    .bind(serde_json::to_string(&proposal.skill_identity)?)
    .bind(proposal.skill_identity.binding_digest())
    .bind(proposal.attachment_decision_digest.as_str())
    .bind(serde_json::to_string(&proposal.budget_projection)?)
    .bind(serde_json::to_string(&proposal.reason_codes)?)
    .bind(proposal.status.as_str())
    .bind(format_timestamp(proposal.created_at)?)
    .bind(format_timestamp(proposal.expires_at)?)
    .bind(proposal.resolved_at.map(format_timestamp).transpose()?)
    .bind(
        proposal
            .resolution_source
            .as_ref()
            .map(|source| source.as_str()),
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn update_proposal_tx(
    tx: &mut Transaction<'_, Sqlite>,
    proposal: &SkillAttachmentProposal,
    expected_status: SkillAttachmentProposalStatus,
) -> Result<u64> {
    Ok(sqlx::query(
        r#"
        UPDATE skill_attachment_proposals
        SET reason_codes_json = ?4, status = ?5, resolved_at = ?6, resolution_source = ?7
        WHERE proposal_id = ?1 AND session_id = ?2 AND status = ?3
        "#,
    )
    .bind(proposal.proposal_id.0.to_string())
    .bind(proposal.session_id.0.to_string())
    .bind(expected_status.as_str())
    .bind(serde_json::to_string(&proposal.reason_codes)?)
    .bind(proposal.status.as_str())
    .bind(proposal.resolved_at.map(format_timestamp).transpose()?)
    .bind(
        proposal
            .resolution_source
            .as_ref()
            .map(|source| source.as_str()),
    )
    .execute(&mut **tx)
    .await?
    .rows_affected())
}

async fn load_pending_proposals_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
) -> Result<Vec<SkillAttachmentProposal>> {
    let rows = sqlx::query(
        r#"
        SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
               content_identity_digest, attachment_decision_digest, budget_projection_json,
               reason_codes_json, status, created_at, expires_at, resolved_at,
               resolution_source
        FROM skill_attachment_proposals
        WHERE session_id = ?1 AND status = 'pending'
        ORDER BY created_at ASC, proposal_id ASC
        "#,
    )
    .bind(session_id.0.to_string())
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter().map(map_proposal_row).collect()
}

async fn load_proposal_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
    proposal_id: &SkillAttachmentProposalId,
) -> Result<Option<SkillAttachmentProposal>> {
    let row = sqlx::query(
        r#"
        SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
               content_identity_digest, attachment_decision_digest, budget_projection_json,
               reason_codes_json, status, created_at, expires_at, resolved_at,
               resolution_source
        FROM skill_attachment_proposals
        WHERE session_id = ?1 AND proposal_id = ?2
        "#,
    )
    .bind(session_id.0.to_string())
    .bind(proposal_id.0.to_string())
    .fetch_optional(&mut **tx)
    .await?;
    row.map(map_proposal_row).transpose()
}

fn map_proposal_row(row: sqlx::sqlite::SqliteRow) -> Result<SkillAttachmentProposal> {
    let identity: SkillAttachmentContentIdentity =
        serde_json::from_str(row.get::<&str, _>("content_identity_json"))?;
    let persisted_digest = row.get::<&str, _>("content_identity_digest");
    if identity.binding_digest() != persisted_digest {
        return Err(anyhow!("persisted skill content identity digest mismatch"));
    }
    let stable_name = row.get::<&str, _>("stable_skill_name");
    if identity.stable_skill_name.as_str() != stable_name {
        return Err(anyhow!("persisted stable skill name mismatch"));
    }
    SkillAttachmentProposal::from_persisted_parts(
        SkillAttachmentProposalId(Uuid::parse_str(row.get::<&str, _>("proposal_id"))?),
        SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        identity,
        SessionSkillIdentityValue::new(row.get::<&str, _>("attachment_decision_digest"))?,
        serde_json::from_str::<SkillAttachmentBudgetProjection>(
            row.get::<&str, _>("budget_projection_json"),
        )?,
        serde_json::from_str::<Vec<SessionSkillReasonCode>>(
            row.get::<&str, _>("reason_codes_json"),
        )?,
        parse_string_code(row.get::<&str, _>("status"))?,
        parse_timestamp(row.get::<&str, _>("created_at"))?,
        parse_timestamp(row.get::<&str, _>("expires_at"))?,
        row.try_get::<Option<String>, _>("resolved_at")?
            .map(|value| parse_timestamp(&value))
            .transpose()?,
        row.try_get::<Option<String>, _>("resolution_source")?
            .map(|value| parse_string_code(&value))
            .transpose()?,
    )
}

async fn load_state_pool(
    pool: &sqlx::SqlitePool,
    session_id: &SessionId,
) -> Result<Option<SessionSkillState>> {
    let row = sqlx::query(
        "SELECT session_id, revision, updated_at FROM session_skill_states WHERE session_id = ?1",
    )
    .bind(session_id.0.to_string())
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let attachments = load_attachments_pool(pool, session_id).await?;
    map_state_row(row, attachments).map(Some)
}

async fn load_state_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
) -> Result<Option<SessionSkillState>> {
    let row = sqlx::query(
        "SELECT session_id, revision, updated_at FROM session_skill_states WHERE session_id = ?1",
    )
    .bind(session_id.0.to_string())
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let attachments = load_attachments_tx(tx, session_id).await?;
    map_state_row(row, attachments).map(Some)
}

fn map_state_row(
    row: sqlx::sqlite::SqliteRow,
    attachments: Vec<SessionSkillAttachment>,
) -> Result<SessionSkillState> {
    let revision = row.get::<i64, _>("revision");
    if revision < 0 {
        return Err(anyhow!("persisted session skill revision is negative"));
    }
    SessionSkillState::from_persisted_parts(
        SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        revision as u64,
        attachments,
        parse_timestamp(row.get::<&str, _>("updated_at"))?,
    )
}

async fn load_attachments_pool(
    pool: &sqlx::SqlitePool,
    session_id: &SessionId,
) -> Result<Vec<SessionSkillAttachment>> {
    let rows = sqlx::query(
        r#"
        SELECT stable_skill_name, content_identity_json, content_identity_digest,
               proposal_id, attached_by, attached_at
        FROM session_skill_attachments
        WHERE session_id = ?1
        ORDER BY stable_skill_name ASC
        "#,
    )
    .bind(session_id.0.to_string())
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(map_attachment_row).collect()
}

async fn load_attachments_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
) -> Result<Vec<SessionSkillAttachment>> {
    let rows = sqlx::query(
        r#"
        SELECT stable_skill_name, content_identity_json, content_identity_digest,
               proposal_id, attached_by, attached_at
        FROM session_skill_attachments
        WHERE session_id = ?1
        ORDER BY stable_skill_name ASC
        "#,
    )
    .bind(session_id.0.to_string())
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter().map(map_attachment_row).collect()
}

fn map_attachment_row(row: sqlx::sqlite::SqliteRow) -> Result<SessionSkillAttachment> {
    let identity: SkillAttachmentContentIdentity =
        serde_json::from_str(row.get::<&str, _>("content_identity_json"))?;
    if identity.binding_digest() != row.get::<&str, _>("content_identity_digest") {
        return Err(anyhow!("persisted attachment identity digest mismatch"));
    }
    if identity.stable_skill_name.as_str() != row.get::<&str, _>("stable_skill_name") {
        return Err(anyhow!("persisted attachment stable name mismatch"));
    }
    Ok(SessionSkillAttachment {
        skill_identity: identity,
        proposal_id: row
            .try_get::<Option<String>, _>("proposal_id")?
            .map(|value| Uuid::parse_str(&value).map(SkillAttachmentProposalId))
            .transpose()?,
        attached_by: parse_string_code(row.get::<&str, _>("attached_by"))?,
        attached_at: parse_timestamp(row.get::<&str, _>("attached_at"))?,
    })
}

async fn insert_attachment_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
    attachment: &SessionSkillAttachment,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO session_skill_attachments (
            session_id, stable_skill_name, content_identity_json, content_identity_digest,
            proposal_id, attached_by, attached_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        "#,
    )
    .bind(session_id.0.to_string())
    .bind(attachment.skill_identity.stable_skill_name.as_str())
    .bind(serde_json::to_string(&attachment.skill_identity)?)
    .bind(attachment.skill_identity.binding_digest())
    .bind(
        attachment
            .proposal_id
            .as_ref()
            .map(|proposal_id| proposal_id.0.to_string()),
    )
    .bind(attachment.attached_by.as_str())
    .bind(format_timestamp(attachment.attached_at)?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn replace_state_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
    expected_revision: u64,
    replacement: &SessionSkillState,
) -> Result<()> {
    let next_revision = i64::try_from(replacement.revision)?;
    if expected_revision == 0 && load_state_tx(tx, session_id).await?.is_none() {
        sqlx::query(
            "INSERT INTO session_skill_states (session_id, revision, updated_at) VALUES (?1, ?2, ?3)",
        )
        .bind(session_id.0.to_string())
        .bind(next_revision)
        .bind(format_timestamp(replacement.updated_at)?)
        .execute(&mut **tx)
        .await?;
    } else {
        let affected = sqlx::query(
            "UPDATE session_skill_states SET revision = ?3, updated_at = ?4 WHERE session_id = ?1 AND revision = ?2",
        )
        .bind(session_id.0.to_string())
        .bind(i64::try_from(expected_revision)?)
        .bind(next_revision)
        .bind(format_timestamp(replacement.updated_at)?)
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if affected != 1 {
            return Err(anyhow!("session skill state changed during confirmation"));
        }
    }

    sqlx::query("DELETE FROM session_skill_attachments WHERE session_id = ?1")
        .bind(session_id.0.to_string())
        .execute(&mut **tx)
        .await?;
    for attachment in &replacement.active_attachments {
        insert_attachment_tx(tx, session_id, attachment).await?;
    }
    Ok(())
}

fn validate_resolution_request(request: &ResolveSkillProposalRequest) -> Result<()> {
    if request.replacement.proposal_id != request.proposal_id
        || request.replacement.session_id != request.session_id
    {
        return Err(anyhow!("proposal resolution identity mismatch"));
    }
    Ok(())
}

fn validate_state_replacement(request: &CompareAndSwapSessionSkillStateRequest) -> Result<()> {
    if request.replacement.session_id != request.session_id {
        return Err(anyhow!("session skill replacement session mismatch"));
    }
    if request.replacement.revision != request.expected_revision.saturating_add(1) {
        return Err(anyhow!(
            "session skill replacement revision must increment by one"
        ));
    }
    if request.replacement.active_attachments.len() > MAX_ACTIVE_SESSION_SKILLS {
        return Err(anyhow!("session skill replacement exceeds active limit"));
    }
    Ok(())
}

fn validate_confirmation_request(request: &ConfirmSessionSkillAttachmentRequest) -> Result<()> {
    if request.accepted_proposal.session_id != request.session_id
        || request.accepted_proposal.proposal_id != request.proposal_id
    {
        return Err(anyhow!("proposal confirmation identity mismatch"));
    }
    if request.expected_proposal_status != SkillAttachmentProposalStatus::Pending
        || request.accepted_proposal.status != SkillAttachmentProposalStatus::Accepted
    {
        return Err(anyhow!(
            "proposal confirmation requires pending to accepted"
        ));
    }
    if request.attachment.proposal_id.as_ref() != Some(&request.proposal_id)
        || request.attachment.skill_identity != request.accepted_proposal.skill_identity
    {
        return Err(anyhow!("proposal confirmation attachment mismatch"));
    }
    if request.replacement_state.session_id != request.session_id
        || request.replacement_state.revision != request.expected_state_revision.saturating_add(1)
    {
        return Err(anyhow!("proposal confirmation state mismatch"));
    }
    let matching = request
        .replacement_state
        .active_attachments
        .iter()
        .filter(|attachment| {
            attachment.skill_identity.stable_skill_name
                == request.attachment.skill_identity.stable_skill_name
        })
        .collect::<Vec<_>>();
    if matching.len() != 1 || *matching[0] != request.attachment {
        return Err(anyhow!(
            "proposal confirmation replacement omits attachment"
        ));
    }
    if request.replacement_state.active_attachments.len() > MAX_ACTIVE_SESSION_SKILLS {
        return Err(anyhow!("proposal confirmation exceeds active limit"));
    }
    Ok(())
}

fn parse_string_code<T>(value: &str) -> Result<T>
where
    T: DeserializeOwned,
{
    Ok(serde_json::from_value(serde_json::Value::String(
        value.to_owned(),
    ))?)
}
