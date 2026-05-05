use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{BudgetChargeId, BudgetChargeRecord, BudgetUsageSnapshot};
use zen_agent_ports::{BudgetLedgerPort, BudgetUsageQuery};

use super::session_store::parse_timestamp;
use super::SqliteRuntimeStateStore;

#[async_trait]
impl BudgetLedgerPort for SqliteRuntimeStateStore {
    async fn record_budget_charge(&self, charge: BudgetChargeRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO budget_charges (
                budget_charge_id,
                workspace_id,
                session_id,
                task_id,
                tool_name,
                tool_units,
                created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
        )
        .bind(charge.budget_charge_id.0.to_string())
        .bind(charge.workspace_id)
        .bind(charge.session_id)
        .bind(charge.task_id)
        .bind(charge.tool_name)
        .bind(charge.tool_units)
        .bind(super::session_store::format_timestamp(charge.created_at)?)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn get_budget_usage(&self, query: BudgetUsageQuery) -> Result<BudgetUsageSnapshot> {
        let row = sqlx::query(
            r#"
            SELECT COALESCE(SUM(tool_units), 0) AS consumed_tool_units
            FROM budget_charges
            WHERE session_id = ?1
            "#,
        )
        .bind(query.session_id.clone())
        .fetch_one(&self.pool)
        .await?;

        Ok(BudgetUsageSnapshot {
            session_id: query.session_id,
            consumed_tool_units: row.get::<i64, _>("consumed_tool_units") as u32,
        })
    }
}

#[allow(dead_code)]
fn _map_budget_charge_row(row: sqlx::sqlite::SqliteRow) -> Result<BudgetChargeRecord> {
    Ok(BudgetChargeRecord {
        budget_charge_id: BudgetChargeId(Uuid::parse_str(row.get::<&str, _>("budget_charge_id"))?),
        workspace_id: row.get("workspace_id"),
        session_id: row.get("session_id"),
        task_id: row.get("task_id"),
        tool_name: row.get("tool_name"),
        tool_units: row.get::<i64, _>("tool_units") as u32,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}
