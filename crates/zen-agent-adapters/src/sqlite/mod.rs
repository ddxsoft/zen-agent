mod approval_request_store;
mod autonomy_store;
mod background_job_store;
mod budget_ledger;
mod channel_store;
mod context_projection_store;
mod gateway_binding_store;
mod learning_store;
mod memory_store;
mod profile_store;
mod runtime_event_store;
mod schema;
mod session_store;
mod skill_candidate_store;
mod skill_registry_store;
mod stewardship_store;
mod task_event_store;
mod task_store;
mod tool_call_store;

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;

#[derive(Debug, Clone)]
pub struct SqliteRuntimeStateStore {
    pub(crate) pool: sqlx::SqlitePool,
}

impl SqliteRuntimeStateStore {
    pub async fn connect(database_url: &str) -> Result<Self> {
        let options = SqliteConnectOptions::from_str(database_url)?.create_if_missing(true);
        let pool = SqlitePoolOptions::new().connect_with(options).await?;
        schema::apply_schema(&pool).await?;
        Ok(Self { pool })
    }
}
