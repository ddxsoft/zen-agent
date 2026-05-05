use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{GatewayBindingId, GatewaySessionBindingRecord};
use zen_agent_ports::GatewayBindingStorePort;

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

#[async_trait]
impl GatewayBindingStorePort for SqliteRuntimeStateStore {
    async fn get_binding(
        &self,
        gateway_name: &str,
        external_thread_id: &str,
    ) -> Result<Option<GatewaySessionBindingRecord>> {
        let row = sqlx::query(
            r#"
            SELECT
                binding_id,
                gateway_name,
                external_thread_id,
                session_id,
                workspace_id,
                created_at,
                updated_at
            FROM gateway_session_bindings
            WHERE gateway_name = ?1 AND external_thread_id = ?2
            "#,
        )
        .bind(gateway_name)
        .bind(external_thread_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_gateway_binding_row).transpose()
    }

    async fn upsert_binding(
        &self,
        binding: GatewaySessionBindingRecord,
    ) -> Result<GatewaySessionBindingRecord> {
        sqlx::query(
            r#"
            INSERT INTO gateway_session_bindings (
                binding_id,
                gateway_name,
                external_thread_id,
                session_id,
                workspace_id,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(gateway_name, external_thread_id) DO UPDATE SET
                session_id = excluded.session_id,
                workspace_id = excluded.workspace_id,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(binding.binding_id.0.to_string())
        .bind(binding.gateway_name.clone())
        .bind(binding.external_thread_id.clone())
        .bind(binding.session_id.clone())
        .bind(binding.workspace_id.clone())
        .bind(format_timestamp(binding.created_at)?)
        .bind(format_timestamp(binding.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(binding)
    }
}

fn map_gateway_binding_row(row: sqlx::sqlite::SqliteRow) -> Result<GatewaySessionBindingRecord> {
    Ok(GatewaySessionBindingRecord {
        binding_id: GatewayBindingId(Uuid::parse_str(row.get::<&str, _>("binding_id"))?),
        gateway_name: row.get("gateway_name"),
        external_thread_id: row.get("external_thread_id"),
        session_id: row.get("session_id"),
        workspace_id: row.get("workspace_id"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}
