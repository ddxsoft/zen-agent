use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskScope, TaskGraphEdge, TaskGraphEdgeId, TaskGraphPropagationPolicy, TaskId,
    TaskRelationshipKind,
};
use zen_agent_ports::TaskGraphStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl TaskGraphStorePort for SqliteRuntimeStateStore {
    async fn upsert_task_graph_edge(&self, edge: TaskGraphEdge) -> Result<TaskGraphEdge> {
        sqlx::query(
            r#"
            INSERT INTO task_graph_edges (
                edge_id,
                parent_task_id,
                child_task_id,
                relationship_kind,
                propagation_policy,
                scope_json,
                created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(child_task_id) DO UPDATE SET
                parent_task_id = excluded.parent_task_id,
                relationship_kind = excluded.relationship_kind,
                propagation_policy = excluded.propagation_policy,
                scope_json = excluded.scope_json,
                created_at = excluded.created_at
            "#,
        )
        .bind(edge.edge_id.0.to_string())
        .bind(edge.parent_task_id.0.to_string())
        .bind(edge.child_task_id.0.to_string())
        .bind(edge.relationship_kind.as_str())
        .bind(edge.propagation_policy.as_str())
        .bind(serde_json::to_string(&edge.scope)?)
        .bind(format_timestamp(edge.created_at)?)
        .execute(&self.pool)
        .await?;

        Ok(edge)
    }

    async fn get_task_graph_edge_by_child(
        &self,
        child_task_id: &TaskId,
    ) -> Result<Option<TaskGraphEdge>> {
        let row = sqlx::query(
            r#"
            SELECT edge_id, parent_task_id, child_task_id, relationship_kind,
                   propagation_policy, scope_json, created_at
            FROM task_graph_edges
            WHERE child_task_id = ?1
            "#,
        )
        .bind(child_task_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_task_graph_edge_row).transpose()
    }

    async fn list_child_task_graph_edges(
        &self,
        parent_task_id: &TaskId,
    ) -> Result<Vec<TaskGraphEdge>> {
        let rows = sqlx::query(
            r#"
            SELECT edge_id, parent_task_id, child_task_id, relationship_kind,
                   propagation_policy, scope_json, created_at
            FROM task_graph_edges
            WHERE parent_task_id = ?1
            ORDER BY created_at ASC, child_task_id ASC
            "#,
        )
        .bind(parent_task_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_task_graph_edge_row).collect()
    }
}

fn map_task_graph_edge_row(row: sqlx::sqlite::SqliteRow) -> Result<TaskGraphEdge> {
    Ok(TaskGraphEdge {
        edge_id: TaskGraphEdgeId(Uuid::parse_str(row.get::<&str, _>("edge_id"))?),
        parent_task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("parent_task_id"))?),
        child_task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("child_task_id"))?),
        relationship_kind: TaskRelationshipKind::parse(row.get::<&str, _>("relationship_kind"))?,
        propagation_policy: TaskGraphPropagationPolicy::parse(
            row.get::<&str, _>("propagation_policy"),
        )?,
        scope: serde_json::from_str::<DelegatedTaskScope>(row.get::<&str, _>("scope_json"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}
