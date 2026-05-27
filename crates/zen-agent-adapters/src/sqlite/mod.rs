mod approval_request_store;
mod autonomy_store;
mod background_job_store;
mod budget_ledger;
mod channel_store;
mod context_projection_store;
mod executable_lifecycle_store;
mod external_source_trust_store;
mod gateway_binding_store;
mod hook_registry;
mod learning_store;
mod mcp_operator_store;
mod memory_store;
mod profile_store;
mod provider_check_store;
mod provider_profile_store;
mod remote_registry_evidence_store;
mod remote_registry_review_store;
mod runtime_event_store;
mod schema;
mod session_store;
mod skill_candidate_store;
mod skill_package_state_store;
mod skill_registry_store;
mod stewardship_store;
mod task_delegation_plan_store;
mod task_event_store;
mod task_graph_store;
mod task_store;
mod tool_call_store;

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use std::str::FromStr;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct SqliteRuntimeStateStore {
    pub(crate) pool: sqlx::SqlitePool,
}

impl SqliteRuntimeStateStore {
    pub async fn connect(database_url: &str) -> Result<Self> {
        let options = SqliteConnectOptions::from_str(database_url)?
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new().connect_with(options).await?;
        schema::apply_schema(&pool).await?;
        Ok(Self { pool })
    }
}
