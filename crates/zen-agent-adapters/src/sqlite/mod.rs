mod approval_authority_store;
mod approval_migration;
mod approval_request_store;
pub use approval_authority_store::SqliteApprovalAuthorityStore;
pub use approval_migration::{
    create_v0192_deauthorized_rollback_copy, migrate_approval_authority_v0200,
    ApprovalMigrationKind, ApprovalMigrationOutcome,
};
pub use approval_request_store::SqliteLegacyApprovalHistory;
mod autonomy_store;
mod background_job_store;
mod budget_ledger;
mod team_tokens;
mod team_storage;
mod team_quotas;
mod team_governance;
mod calibration_store;
mod canary_promotion_store;
mod channel_delivery_governance_store;
mod channel_pairing_store;
mod channel_store;
mod channel_trace_store;
mod context_guard_store;
mod context_projection_store;
mod executable_lifecycle_store;
mod external_source_trust_store;
mod frontier_store;
pub use frontier_store::SqliteFrontierFaultPoint;
mod frontier_runtime_policy_store;
mod gateway_binding_store;
mod history_read;
mod history_schema;
mod history_search;
mod history_store;
mod hook_registry;
mod knowledge_check_store;
mod knowledge_feedback_schema;
mod knowledge_feedback_store;
mod knowledge_feedback_usage;
mod learning_store;
mod local_session_ownership;
mod maintenance_job_store;
mod mcp_authorization_store;
mod mcp_config_store;
mod mcp_oauth_device_store;
mod mcp_operator_store;
mod mcp_registry_store;
mod mcp_tool_grant_store;
mod memory_fts_v2;
mod memory_migration;
mod memory_store;
mod policy_tool_approval_store;
mod profile_store;
mod provider_check_store;
mod provider_profile_store;
mod reduction_metrics_store;
mod remote_registry_evidence_store;
mod remote_registry_review_store;
mod repository;
mod repository_publish;
mod runtime_event_store;
mod scheduler_operations_store;
mod schema;
mod semantic_memory_read;
mod semantic_memory_schema;
mod semantic_memory_stage;
mod semantic_memory_store;
mod session_skill_store;
mod session_store;
mod session_workspace;
mod skill_candidate_store;
mod skill_effectiveness_feedback_store;
mod skill_package_state_store;
mod skill_registry_store;
mod stewardship_store;
mod task_delegation_plan_store;
mod task_event_store;
mod task_graph_store;
mod task_store;
mod team_execution;
mod team_audit;
pub use team_audit::append_team_audit_in_tx;
mod approval_cards;
mod team_open_gate;
mod team_data_migration;
pub use team_data_migration::{scan_team_data, scan_team_data_backup, TeamDataApplyGuard, TeamDataMapping, TeamDataMappingItem, TeamDataOwnerProof, TeamDataScanReport, TeamDataScanSources};
pub use team_open_gate::{TeamOpenGateIssue, TeamOpenGateReport};
mod team_login_store;
mod team_schema;
mod team_store;
mod team_management;
mod tool_call_store;
mod workspace_files;
mod workspace_reduction_policy_store;

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::Row;
use std::str::FromStr;
use std::sync::{atomic::AtomicU8, Arc};
use std::time::Duration;
use time::OffsetDateTime;
use zen_agent_domain::{ApprovalTtlPolicy, MaintenanceJobLifecycleState, MaintenanceJobRecord};
use zen_agent_ports::{MaintenanceJobStorePort, MemoryFtsMaintenancePort};

#[derive(Debug, Clone)]
pub struct SqliteRuntimeStateStore {
    pub(crate) pool: sqlx::SqlitePool,
    pub(crate) fts_recall_enabled: bool,
    pub(crate) frontier_fault: Arc<AtomicU8>,
}

impl SqliteRuntimeStateStore {
    pub async fn connect_v0200_fenced(
        configured_path: &std::path::Path,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Result<Self> {
        approval_migration::migrate_approval_authority_v0200(configured_path).await?;
        let authority =
            SqliteApprovalAuthorityStore::connect_v0200_fenced(configured_path, ttl_policy).await?;
        let backup =
            memory_migration::prepare_memory_reliability_migration(&authority.pool, true).await?;
        memory_migration::migrate_memory_reliability_v1(&authority.pool, backup).await?;
        schema::apply_schema(&authority.pool).await?;
        memory_migration::migrate_memory_reliability_v1(&authority.pool, None).await?;
        let store = Self {
            pool: authority.pool.clone(),
            fts_recall_enabled: true,
            frontier_fault: Arc::new(AtomicU8::new(0)),
        };
        store.ensure_memory_fts_backfill_scheduled().await?;
        team_audit::recover_unfinished(&store.pool).await?;
        Ok(store)
    }

    /// Fresh in-memory runtime and authority sharing the same SQLite pool.
    pub async fn connect_in_memory_with_authority(ttl: ApprovalTtlPolicy) -> Result<Self> {
        let authority = SqliteApprovalAuthorityStore::connect_in_memory(ttl).await?;
        let store = Self {
            pool: authority.pool.clone(),
            fts_recall_enabled: true,
            frontier_fault: Arc::new(AtomicU8::new(0)),
        };
        store.ensure_memory_fts_backfill_scheduled().await?;
        Ok(store)
    }

    pub async fn v0200_approval_authority_store(
        &self,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Result<SqliteApprovalAuthorityStore> {
        let metadata = sqlx::query(
            "SELECT schema_revision, runtime_epoch, migration_state FROM approval_authority_metadata_v1 WHERE singleton=1",
        )
        .fetch_one(&self.pool)
        .await?;
        if metadata.get::<i64, _>("schema_revision") != 1
            || metadata.get::<String, _>("runtime_epoch")
                != zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH
            || metadata.get::<String, _>("migration_state") != "COMPLETE"
        {
            anyhow::bail!("fenced approval authority metadata mismatch");
        }
        Ok(SqliteApprovalAuthorityStore::from_fenced_pool(
            self.pool.clone(),
            ttl_policy,
        ))
    }

    pub async fn connect(database_url: &str) -> Result<Self> {
        Self::connect_with_fts_recall_enabled(database_url, true).await
    }

    pub async fn connect_with_fts_recall_enabled(
        database_url: &str,
        fts_recall_enabled: bool,
    ) -> Result<Self> {
        // SQLite allows one writer at a time. Cap the pool at one connection so
        // concurrent app tasks queue on the pool instead of competing as parallel
        // writers and failing with SQLITE_BUSY. busy_timeout covers multi-process
        // and short residual contention (e.g. WAL checkpoint).
        let options = SqliteConnectOptions::from_str(database_url)?
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(30));
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(30))
            .connect_with(options)
            .await?;
        let backup = memory_migration::prepare_memory_reliability_migration(&pool, false).await?;
        memory_migration::migrate_memory_reliability_v1(&pool, backup).await?;
        schema::apply_schema(&pool).await?;
        memory_migration::migrate_memory_reliability_v1(&pool, None).await?;
        let store = Self {
            pool,
            fts_recall_enabled,
            frontier_fault: Arc::new(AtomicU8::new(0)),
        };
        store.ensure_memory_fts_backfill_scheduled().await?;
        Ok(store)
    }

    pub fn is_fts_recall_enabled_for_test(&self) -> bool {
        self.fts_recall_enabled
    }

    /// SQLite `busy_timeout` in milliseconds for the current connection settings.
    pub async fn busy_timeout_ms(&self) -> Result<i64> {
        let value: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
            .fetch_one(&self.pool)
            .await?;
        Ok(value)
    }

    pub async fn run_due_maintenance_jobs_once(&self, now: OffsetDateTime) -> Result<usize> {
        let jobs = self.list_runnable_maintenance_jobs(now, 10).await?;
        let mut completed_count = 0;
        for mut job in jobs {
            job.lifecycle_state = MaintenanceJobLifecycleState::Running;
            job.started_at = Some(now);
            job.updated_at = now;
            self.update_maintenance_job(job.clone()).await?;

            let mut requeue_payload = None;
            let outcome = if job.job_type == "memory_fts.backfill" {
                let payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
                let limit = payload["batch_size"].as_u64().unwrap_or(100) as usize;
                let status = self.backfill_memory_fts(limit).await?;
                if !status.ready {
                    requeue_payload = Some(job.payload_json.clone());
                }
                Ok(serde_json::json!({
                    "inserted_count": status.inserted_count,
                    "ready": status.ready,
                })
                .to_string())
            } else {
                Err(anyhow::anyhow!(
                    "unsupported maintenance job type: {}",
                    job.job_type
                ))
            };
            let mut finished = job;
            finished.updated_at = now;
            finished.finished_at = Some(now);
            match outcome {
                Ok(output_json) => {
                    finished.lifecycle_state = MaintenanceJobLifecycleState::Succeeded;
                    finished.output_json = Some(output_json);
                    finished.last_error = None;
                }
                Err(error) => {
                    finished.lifecycle_state = MaintenanceJobLifecycleState::Failed;
                    finished.last_error = Some(error.to_string());
                }
            }
            self.update_maintenance_job(finished).await?;
            if let Some(payload_json) = requeue_payload {
                self.create_maintenance_job(zen_agent_domain::MaintenanceJobRecord::pending(
                    "memory_fts.backfill".to_owned(),
                    payload_json,
                    now,
                ))
                .await?;
            }
            completed_count += 1;
        }
        Ok(completed_count)
    }

    async fn ensure_memory_fts_backfill_scheduled(&self) -> Result<()> {
        if !self.fts_recall_enabled
            || (self.memory_fts_is_ready().await? && self.memory_lexical_revision().await? == 2)
        {
            return Ok(());
        }
        let pending_count = sqlx::query(
            "SELECT COUNT(*) AS count FROM maintenance_jobs WHERE job_type = 'memory_fts.backfill' AND lifecycle_state = 'PENDING'",
        )
        .fetch_one(&self.pool)
        .await?
        .get::<i64, _>("count");
        if pending_count == 0 {
            self.create_maintenance_job(MaintenanceJobRecord::pending(
                "memory_fts.backfill".to_owned(),
                r#"{"batch_size":100}"#.to_owned(),
                OffsetDateTime::now_utc(),
            ))
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn memory_fts_is_ready(&self) -> Result<bool> {
        let metadata = sqlx::query(
            "SELECT schema_version, covered_memory_count FROM memory_fts_metadata WHERE singleton = 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        let Some(metadata) = metadata else {
            return Ok(false);
        };
        let total = sqlx::query("SELECT COUNT(*) AS count FROM memories")
            .fetch_one(&self.pool)
            .await?
            .get::<i64, _>("count");
        let indexed = sqlx::query("SELECT COUNT(*) AS count, COUNT(DISTINCT f.memory_id) AS distinct_count, COALESCE(SUM(m.memory_id IS NULL), 0) AS orphan_count FROM memory_fts f LEFT JOIN memories m ON m.memory_id = f.memory_id")
            .fetch_one(&self.pool)
            .await?
            ;
        Ok(metadata.get::<i64, _>("schema_version") == 1
            && metadata.get::<i64, _>("covered_memory_count") == total
            && indexed.get::<i64, _>("count") == total
            && indexed.get::<i64, _>("distinct_count") == total
            && indexed.get::<i64, _>("orphan_count") == 0)
    }
}
