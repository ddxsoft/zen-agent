// Skill/package review persistence is intentionally separate from governed MCP candidates.
use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{RemoteRegistryInstallReviewRecord, RemoteRegistryStagedInstallProposal};
use zen_agent_ports::{
    RemoteRegistryReviewQuery, RemoteRegistryReviewStorePort, RemoteRegistryStagedProposalQuery,
};

use super::SqliteRuntimeStateStore;

#[async_trait]
impl RemoteRegistryReviewStorePort for SqliteRuntimeStateStore {
    async fn record_remote_registry_install_review(
        &self,
        review: RemoteRegistryInstallReviewRecord,
    ) -> Result<RemoteRegistryInstallReviewRecord> {
        let payload_json = serde_json::to_string(&review)?;
        sqlx::query(
            r#"
            INSERT OR REPLACE INTO remote_registry_install_reviews (
                review_id,
                registry_id,
                entry_id,
                decision,
                payload_json,
                created_at,
                decided_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
        )
        .bind(review.review_id.clone())
        .bind(review.registry_id.clone())
        .bind(review.entry_id.clone())
        .bind(review.decision.as_str())
        .bind(payload_json)
        .bind(review.created_at.clone())
        .bind(review.decided_at.clone())
        .execute(&self.pool)
        .await?;

        Ok(review)
    }

    async fn get_remote_registry_install_review(
        &self,
        review_id: &str,
    ) -> Result<Option<RemoteRegistryInstallReviewRecord>> {
        let row = sqlx::query(
            r#"
            SELECT payload_json
            FROM remote_registry_install_reviews
            WHERE review_id = ?1
            "#,
        )
        .bind(review_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_remote_registry_review_row).transpose()
    }

    async fn list_remote_registry_install_reviews(
        &self,
        query: RemoteRegistryReviewQuery,
    ) -> Result<Vec<RemoteRegistryInstallReviewRecord>> {
        let limit = query.limit.clamp(1, 500) as i64;
        let rows = sqlx::query(
            r#"
            SELECT payload_json
            FROM remote_registry_install_reviews
            WHERE (?1 IS NULL OR registry_id = ?1)
              AND (?2 IS NULL OR entry_id = ?2)
              AND (?3 IS NULL OR decision = ?3)
            ORDER BY created_at DESC, review_id DESC
            LIMIT ?4
            "#,
        )
        .bind(query.registry_id)
        .bind(query.entry_id)
        .bind(query.decision)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(map_remote_registry_review_row)
            .collect()
    }

    async fn record_remote_registry_staged_proposal(
        &self,
        proposal: RemoteRegistryStagedInstallProposal,
    ) -> Result<RemoteRegistryStagedInstallProposal> {
        let payload_json = serde_json::to_string(&proposal)?;
        sqlx::query(
            r#"
            INSERT OR REPLACE INTO remote_registry_staged_proposals (
                proposal_id,
                review_id,
                registry_id,
                entry_id,
                state,
                payload_json,
                created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
        )
        .bind(proposal.proposal_id.clone())
        .bind(proposal.review_id.clone())
        .bind(proposal.registry_id.clone())
        .bind(proposal.entry_id.clone())
        .bind(proposal.state.clone())
        .bind(payload_json)
        .bind(proposal.created_at.clone())
        .execute(&self.pool)
        .await?;

        Ok(proposal)
    }

    async fn list_remote_registry_staged_proposals(
        &self,
        query: RemoteRegistryStagedProposalQuery,
    ) -> Result<Vec<RemoteRegistryStagedInstallProposal>> {
        let limit = query.limit.clamp(1, 500) as i64;
        let rows = sqlx::query(
            r#"
            SELECT payload_json
            FROM remote_registry_staged_proposals
            WHERE (?1 IS NULL OR registry_id = ?1)
              AND (?2 IS NULL OR entry_id = ?2)
              AND (?3 IS NULL OR state = ?3)
            ORDER BY created_at DESC, proposal_id DESC
            LIMIT ?4
            "#,
        )
        .bind(query.registry_id)
        .bind(query.entry_id)
        .bind(query.state)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(map_remote_registry_proposal_row)
            .collect()
    }
}

fn map_remote_registry_review_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<RemoteRegistryInstallReviewRecord> {
    let payload_json: String = row.try_get("payload_json")?;
    Ok(serde_json::from_str(&payload_json)?)
}

fn map_remote_registry_proposal_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<RemoteRegistryStagedInstallProposal> {
    let payload_json: String = row.try_get("payload_json")?;
    Ok(serde_json::from_str(&payload_json)?)
}
