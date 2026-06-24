use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_domain::WorkspaceId;
use zen_agent_ports::{
    McpCompareAndSwapDraftOutcome, McpCompareAndSwapDraftRequest, McpConfigStorePort,
    McpRegistryStorePort, McpWorkspaceConfigRevision,
};

use super::session_store::format_timestamp;
use super::SqliteRuntimeStateStore;

#[async_trait]
impl McpConfigStorePort for SqliteRuntimeStateStore {
    async fn current_revision(
        &self,
        workspace_id: &WorkspaceId,
    ) -> Result<Option<McpWorkspaceConfigRevision>> {
        let row = sqlx::query("SELECT workspace_id, revision FROM mcp_workspace_config_revisions WHERE workspace_id = ?1")
            .bind(&workspace_id.0).fetch_optional(&self.pool).await?;
        Ok(row.map(|row| McpWorkspaceConfigRevision {
            workspace_id: WorkspaceId(row.get("workspace_id")),
            revision: row.get("revision"),
        }))
    }

    async fn compare_and_swap_draft(
        &self,
        request: McpCompareAndSwapDraftRequest,
    ) -> Result<McpCompareAndSwapDraftOutcome> {
        let current = self.current_revision(&request.workspace_id).await?;
        if current.as_ref().map(|value| &value.revision) != request.expected_revision.as_ref() {
            return Ok(McpCompareAndSwapDraftOutcome::RevisionConflict(
                current.unwrap_or(McpWorkspaceConfigRevision {
                    workspace_id: request.workspace_id,
                    revision: String::new(),
                }),
            ));
        }
        self.save_draft(request.draft.clone()).await?;
        let next = McpWorkspaceConfigRevision {
            workspace_id: request.workspace_id,
            revision: request.draft.digest().to_owned(),
        };
        sqlx::query(
            "INSERT INTO mcp_workspace_config_revisions (workspace_id, revision, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(workspace_id) DO UPDATE SET revision = excluded.revision, updated_at = excluded.updated_at",
        ).bind(&next.workspace_id.0).bind(&next.revision)
         .bind(format_timestamp(OffsetDateTime::now_utc())?).execute(&self.pool).await?;
        Ok(McpCompareAndSwapDraftOutcome::Applied(next))
    }
}
