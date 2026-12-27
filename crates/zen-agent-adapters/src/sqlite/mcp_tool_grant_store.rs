use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{McpServerId, McpToolGrant};
use zen_agent_ports::McpToolGrantStorePort;

use super::SqliteRuntimeStateStore;

#[async_trait]
impl McpToolGrantStorePort for SqliteRuntimeStateStore {
    async fn upsert_mcp_tool_grant(&self, grant: McpToolGrant) -> Result<()> {
        let grant_json = serde_json::to_string(&grant)?;
        sqlx::query(
            r#"
            INSERT INTO mcp_tool_grants(server_id, normalized_tool_name, grant_json, updated_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(server_id, normalized_tool_name) DO UPDATE SET
                grant_json = excluded.grant_json,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(grant.server_id().as_str())
        .bind(grant.normalized_tool_name())
        .bind(grant_json)
        .bind(
            time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_mcp_tool_grant(
        &self,
        server_id: &McpServerId,
        normalized_tool_name: &str,
    ) -> Result<Option<McpToolGrant>> {
        let row = sqlx::query(
            "SELECT grant_json FROM mcp_tool_grants WHERE server_id = ?1 AND normalized_tool_name = ?2",
        )
        .bind(server_id.as_str())
        .bind(normalized_tool_name)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| serde_json::from_str(row.get::<&str, _>("grant_json")).map_err(Into::into))
            .transpose()
    }

    async fn list_mcp_tool_grants_for_server(
        &self,
        server_id: &McpServerId,
    ) -> Result<Vec<McpToolGrant>> {
        let rows = sqlx::query(
            "SELECT grant_json FROM mcp_tool_grants WHERE server_id = ?1 ORDER BY normalized_tool_name ASC",
        )
        .bind(server_id.as_str())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| serde_json::from_str(row.get::<&str, _>("grant_json")).map_err(Into::into))
            .collect()
    }

    async fn reconcile_server_mcp_tool_grants(
        &self,
        server_id: &McpServerId,
        grants: Vec<McpToolGrant>,
    ) -> Result<usize> {
        let mut tx = self.pool.begin().await?;
        let mut seen_tools = std::collections::BTreeSet::new();
        for grant in &grants {
            anyhow::ensure!(
                grant.server_id() == server_id,
                "mcp.tool_grant.server_mismatch"
            );
            anyhow::ensure!(
                seen_tools.insert(grant.normalized_tool_name()),
                "mcp.tool_grant.duplicate_tool_name"
            );
        }
        sqlx::query("DELETE FROM mcp_tool_grants WHERE server_id = ?1")
            .bind(server_id.as_str())
            .execute(&mut *tx)
            .await?;
        let updated_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?;
        for grant in &grants {
            let grant_json = serde_json::to_string(grant)?;
            sqlx::query(
                r#"
                INSERT INTO mcp_tool_grants(server_id, normalized_tool_name, grant_json, updated_at)
                VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT(server_id, normalized_tool_name) DO UPDATE SET
                    grant_json = excluded.grant_json,
                    updated_at = excluded.updated_at
                "#,
            )
            .bind(grant.server_id().as_str())
            .bind(grant.normalized_tool_name())
            .bind(grant_json)
            .bind(&updated_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(grants.len())
    }

    async fn delete_mcp_tool_grant(
        &self,
        server_id: &McpServerId,
        normalized_tool_name: &str,
    ) -> Result<bool> {
        let result = sqlx::query(
            "DELETE FROM mcp_tool_grants WHERE server_id = ?1 AND normalized_tool_name = ?2",
        )
        .bind(server_id.as_str())
        .bind(normalized_tool_name)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::SqliteRuntimeStateStore;
    use zen_agent_domain::{ApprovalTtlPolicy, McpToolRiskClass};

    const DIGEST_A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DIGEST_B: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    async fn in_memory_store() -> Result<SqliteRuntimeStateStore> {
        SqliteRuntimeStateStore::connect_in_memory_with_authority(ApprovalTtlPolicy::new(
            300, 3_600, 3_600,
        )?)
        .await
    }

    fn grant(
        server: &str,
        tool: &str,
        config_digest: Option<&str>,
    ) -> Result<McpToolGrant> {
        let grant = McpToolGrant::mutation(
            McpServerId::new(server)?,
            format!("mcp.{server}.{tool}"),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/out",
            "none",
            65_536,
            65_536,
            "once_or_session",
            Some("2030-01-01T00:00:00Z".to_owned()),
            "v0.32.0-mcp-stdio-write",
        )?;
        match config_digest {
            Some(digest) => grant.with_config_digest(digest),
            None => Ok(grant),
        }
    }

    #[tokio::test]
    async fn list_mcp_tool_grants_for_server_is_sorted_and_isolated() -> Result<()> {
        let store = in_memory_store().await?;
        let writer = McpServerId::new("writer")?;
        let other = McpServerId::new("other")?;
        store
            .upsert_mcp_tool_grant(grant("writer", "z_tool", Some(DIGEST_A))?)
            .await?;
        store
            .upsert_mcp_tool_grant(grant("writer", "a_tool", Some(DIGEST_B))?)
            .await?;
        store
            .upsert_mcp_tool_grant(grant("other", "hidden_tool", None)?)
            .await?;

        let listed = store.list_mcp_tool_grants_for_server(&writer).await?;
        assert_eq!(
            listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.writer.a_tool", "mcp.writer.z_tool"]
        );
        assert!(listed
            .iter()
            .all(|grant| grant.server_id() == &writer));
        assert_eq!(listed[0].config_digest(), Some(DIGEST_B));
        assert_eq!(listed[1].config_digest(), Some(DIGEST_A));

        let other_listed = store.list_mcp_tool_grants_for_server(&other).await?;
        assert_eq!(
            other_listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.other.hidden_tool"]
        );

        let empty = McpServerId::new("empty")?;
        assert!(store
            .list_mcp_tool_grants_for_server(&empty)
            .await?
            .is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn reconcile_server_mcp_tool_grants_upserts_deletes_and_clears_atomically() -> Result<()>
    {
        let store = in_memory_store().await?;
        let writer = McpServerId::new("writer")?;
        let other = McpServerId::new("other")?;
        store
            .upsert_mcp_tool_grant(grant("writer", "keep_tool", Some(DIGEST_A))?)
            .await?;
        store
            .upsert_mcp_tool_grant(grant("writer", "remove_tool", None)?)
            .await?;
        store
            .upsert_mcp_tool_grant(grant("other", "untouched_tool", None)?)
            .await?;

        let desired = vec![
            grant("writer", "keep_tool", Some(DIGEST_B))?,
            grant("writer", "add_tool", Some(DIGEST_A))?,
        ];
        let reconciled = store
            .reconcile_server_mcp_tool_grants(&writer, desired.clone())
            .await?;
        assert_eq!(reconciled, desired.len());

        let listed = store.list_mcp_tool_grants_for_server(&writer).await?;
        assert_eq!(
            listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.writer.add_tool", "mcp.writer.keep_tool"]
        );
        assert_eq!(listed[0].config_digest(), Some(DIGEST_A));
        assert_eq!(listed[1].config_digest(), Some(DIGEST_B));

        let other_listed = store.list_mcp_tool_grants_for_server(&other).await?;
        assert_eq!(
            other_listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.other.untouched_tool"]
        );

        assert_eq!(
            store
                .reconcile_server_mcp_tool_grants(&writer, Vec::new())
                .await?,
            0
        );
        assert!(store
            .list_mcp_tool_grants_for_server(&writer)
            .await?
            .is_empty());
        assert_eq!(
            store
                .list_mcp_tool_grants_for_server(&other)
                .await?
                .len(),
            1
        );
        Ok(())
    }

    #[tokio::test]
    async fn reconcile_rejects_mismatched_server_and_duplicate_tools_without_partial_changes(
    ) -> Result<()> {
        let store = in_memory_store().await?;
        let writer = McpServerId::new("writer")?;
        let other = McpServerId::new("other")?;
        store
            .upsert_mcp_tool_grant(grant("writer", "existing_tool", Some(DIGEST_A))?)
            .await?;
        store
            .upsert_mcp_tool_grant(grant("other", "other_tool", None)?)
            .await?;

        let mismatched = vec![
            grant("writer", "new_tool", Some(DIGEST_B))?,
            grant("other", "wrong_server_tool", None)?,
        ];
        assert!(store
            .reconcile_server_mcp_tool_grants(&writer, mismatched)
            .await
            .is_err());
        let writer_listed = store.list_mcp_tool_grants_for_server(&writer).await?;
        assert_eq!(
            writer_listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.writer.existing_tool"]
        );
        assert_eq!(
            writer_listed[0].config_digest(),
            Some(DIGEST_A)
        );
        assert_eq!(
            store
                .list_mcp_tool_grants_for_server(&other)
                .await?
                .len(),
            1
        );

        let duplicate = vec![
            grant("writer", "same_tool", Some(DIGEST_A))?,
            grant("writer", "same_tool", Some(DIGEST_B))?,
        ];
        assert!(store
            .reconcile_server_mcp_tool_grants(&writer, duplicate)
            .await
            .is_err());
        let writer_listed = store.list_mcp_tool_grants_for_server(&writer).await?;
        assert_eq!(
            writer_listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.writer.existing_tool"]
        );
        assert_eq!(
            writer_listed[0].config_digest(),
            Some(DIGEST_A)
        );
        assert_eq!(
            store
                .list_mcp_tool_grants_for_server(&other)
                .await?
                .len(),
            1
        );
        Ok(())
    }

    #[tokio::test]
    async fn reconcile_rolls_back_delete_and_upserts_on_sql_error() -> Result<()> {
        let store = in_memory_store().await?;
        let writer = McpServerId::new("writer")?;
        let other = McpServerId::new("other")?;
        store
            .upsert_mcp_tool_grant(grant("writer", "existing_tool", Some(DIGEST_A))?)
            .await?;
        store
            .upsert_mcp_tool_grant(grant("other", "other_tool", None)?)
            .await?;
        sqlx::query(
            "CREATE TRIGGER fail_reconcile_insert BEFORE INSERT ON mcp_tool_grants \
             WHEN NEW.normalized_tool_name = 'mcp.writer.failing_tool' \
             BEGIN SELECT RAISE(ABORT, 'forced reconcile insert failure'); END",
        )
        .execute(&store.pool)
        .await?;

        let desired = vec![
            grant("writer", "good_tool", Some(DIGEST_B))?,
            grant("writer", "failing_tool", Some(DIGEST_B))?,
        ];
        assert!(store
            .reconcile_server_mcp_tool_grants(&writer, desired)
            .await
            .is_err());

        let writer_listed = store.list_mcp_tool_grants_for_server(&writer).await?;
        assert_eq!(
            writer_listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.writer.existing_tool"]
        );
        assert_eq!(writer_listed[0].config_digest(), Some(DIGEST_A));
        assert!(store
            .get_mcp_tool_grant(&writer, "mcp.writer.good_tool")
            .await?
            .is_none());
        assert!(store
            .get_mcp_tool_grant(&writer, "mcp.writer.failing_tool")
            .await?
            .is_none());
        assert_eq!(
            store
                .list_mcp_tool_grants_for_server(&other)
                .await?
                .len(),
            1
        );
        Ok(())
    }

    #[tokio::test]
    async fn legacy_grant_json_without_config_digest_reads_back_with_none() -> Result<()> {
        let store = in_memory_store().await?;
        let server = McpServerId::new("legacy")?;
        let legacy_json = serde_json::json!({
            "server_id": "legacy",
            "normalized_tool_name": "mcp.legacy.write_doc",
            "risk_class": "WriteWorkspace",
            "sandbox_profile": "WORKSPACE_WRITE",
            "workspace_scope": "docs/out",
            "network_scope": "none",
            "max_input_bytes": 65536,
            "max_output_bytes": 65536,
            "approval_mode": "single_use",
            "expires_at": "2030-01-01T00:00:00Z",
            "policy_revision": "policy-v1"
        });
        sqlx::query(
            "INSERT INTO mcp_tool_grants(server_id, normalized_tool_name, grant_json, updated_at) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(server.as_str())
        .bind("mcp.legacy.write_doc")
        .bind(legacy_json.to_string())
        .bind("2026-12-23T00:00:00Z")
        .execute(&store.pool)
        .await?;

        let grant = store
            .get_mcp_tool_grant(&server, "mcp.legacy.write_doc")
            .await?
            .expect("legacy grant");
        assert_eq!(grant.config_digest(), None);
        assert_eq!(grant.approval_mode(), Some("single_use"));

        let listed = store.list_mcp_tool_grants_for_server(&server).await?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].config_digest(), None);
        Ok(())
    }

    #[tokio::test]
    async fn delete_mcp_tool_grant_removes_exact_row_and_preserves_siblings() -> Result<()> {
        let store = in_memory_store().await?;
        let writer = McpServerId::new("writer")?;
        let other = McpServerId::new("other")?;
        store
            .upsert_mcp_tool_grant(grant("writer", "tool_a", Some(DIGEST_A))?)
            .await?;
        store
            .upsert_mcp_tool_grant(grant("writer", "tool_b", Some(DIGEST_B))?)
            .await?;
        store
            .upsert_mcp_tool_grant(grant("other", "tool_a", Some(DIGEST_A))?)
            .await?;

        assert!(
            store
                .delete_mcp_tool_grant(&writer, "mcp.writer.tool_a")
                .await?
        );
        assert!(
            !store
                .delete_mcp_tool_grant(&writer, "mcp.writer.tool_a")
                .await?
        );
        assert!(
            !store
                .delete_mcp_tool_grant(&writer, "mcp.writer.nonexistent")
                .await?
        );

        let writer_listed = store.list_mcp_tool_grants_for_server(&writer).await?;
        assert_eq!(
            writer_listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.writer.tool_b"]
        );
        let other_listed = store.list_mcp_tool_grants_for_server(&other).await?;
        assert_eq!(
            other_listed
                .iter()
                .map(McpToolGrant::normalized_tool_name)
                .collect::<Vec<_>>(),
            vec!["mcp.other.tool_a"]
        );
        Ok(())
    }
}
