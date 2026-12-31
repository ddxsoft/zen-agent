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
mod team_governance;
mod team_quotas;
mod team_storage;
mod team_tokens;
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
pub use memory_fts_v2::FtsReadinessCounters;
mod memory_migration;
mod memory_store;
mod policy_tool_approval_store;
mod program_run_store;
mod profile_store;
mod provider_check_store;
mod provider_profile_store;
pub use provider_profile_store::{
    read_active_provider_profile_readonly, read_provider_profiles_readonly,
    ProviderProfileMutationError, ProviderProfileRecordMeta,
};
mod workbench_zenkb_store;
pub use workbench_zenkb_store::{StoredWorkbenchZenKbConfig, StoredZenKbRetrievalConfig};
mod workbench_settings_store;
pub use workbench_settings_store::{StoredWorkbenchSkillsConfig, StoredWorkbenchWebSearchConfig};
mod reduction_metrics_store;
mod remote_registry_evidence_store;
mod remote_registry_review_store;
mod repository;
mod repository_publish;
mod research_run_store;
mod research_resume_store;
mod runtime_event_store;
mod web_research_grant_store;
mod web_result_cache;
pub use web_result_cache::{SqliteWebResultCache, WebCacheScope, WebCacheStats, WebCacheValue};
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
mod subagent_plan_store;
mod subagent_evidence_store;
mod subagent_run_store;
mod subagent_schema;
mod delegation_root_store;
mod task_delegation_plan_store;
mod task_event_store;
mod task_graph_store;
mod task_store;
mod team_audit;
mod team_execution;
pub use team_audit::append_team_audit_in_tx;
mod approval_cards;
mod team_open_gate;
pub use team_open_gate::{TeamOpenGateIssue, TeamOpenGateReport};
mod team_login_store;
mod team_management;
mod team_schema;
mod team_store;
mod tool_call_store;
mod turn_interaction_store;
mod workspace_files;
mod workspace_reduction_policy_store;

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{QueryBuilder, Row, Sqlite};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{
    atomic::{AtomicU32, AtomicU8, Ordering},
    Arc,
};
use std::time::Duration;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::sync::broadcast;
use uuid::Uuid;
use zen_agent_domain::{ApprovalTtlPolicy, SessionId, TaskId, UserId};

const DEFAULT_SQLITE_READ_CONNECTIONS: u32 = 6;
const ENV_SQLITE_READ_CONNECTIONS: &str = "ZEN_AGENT_SQLITE_READ_CONNECTIONS";
const ENV_MAX_GLOBAL_SESSIONS: &str = "ZEN_AGENT_MAX_GLOBAL_SESSIONS";
const REVOCATION_BUS_CAPACITY: usize = 256;
const RUNTIME_EVENT_BUS_CAPACITY: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevocationNotice {
    Token { token_hash: String },
    User { user_id: UserId },
    Governance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeEventNotice {
    Session(SessionId),
    Task(TaskId),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionSummaryMeta {
    pub latest_task_state: Option<String>,
    pub latest_task_input_text: Option<String>,
    pub pending_approval_count: usize,
}

fn configured_read_pool_connections() -> u32 {
    std::env::var(ENV_SQLITE_READ_CONNECTIONS)
        .ok()
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .map(|n| n.clamp(2, 16))
        .unwrap_or(DEFAULT_SQLITE_READ_CONNECTIONS)
}

fn configured_max_global_sessions() -> u32 {
    std::env::var(ENV_MAX_GLOBAL_SESSIONS)
        .ok()
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .map(|n| n.clamp(1, 256))
        .unwrap_or(zen_agent_core::DEFAULT_MAX_GLOBAL_SESSIONS)
}

fn is_in_memory_sqlite_url(url: &str) -> bool {
    url.contains(":memory:") || url.contains("mode=memory")
}

async fn open_read_pool_for_url(
    database_url: &str,
    writer_pool: &sqlx::SqlitePool,
) -> Result<sqlx::SqlitePool> {
    if is_in_memory_sqlite_url(database_url) {
        return Ok(writer_pool.clone());
    }
    let options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(false)
        .read_only(true)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(15));
    Ok(SqlitePoolOptions::new()
        .max_connections(configured_read_pool_connections())
        .acquire_timeout(Duration::from_secs(15))
        .connect_with(options)
        .await?)
}

#[derive(Debug, Clone)]
pub struct SqliteRuntimeStateStore {
    pub(crate) pool: sqlx::SqlitePool,
    pub(crate) read_pool: sqlx::SqlitePool,
    pub(crate) fts_recall_enabled: bool,
    pub(crate) frontier_fault: Arc<AtomicU8>,
    pub(crate) fts_readiness: Arc<memory_fts_v2::FtsReadinessCache>,
    pub(crate) revocation_tx: broadcast::Sender<RevocationNotice>,
    pub(crate) runtime_events_tx: broadcast::Sender<RuntimeEventNotice>,
    pub(crate) max_global_sessions: Arc<AtomicU32>,
    pub(crate) startup_reconciled_runs: Arc<program_run_store::StartupReconciledRuns>,
    pub(crate) live_program_runs: Arc<program_run_store::LiveProgramRunScope>,
}

impl SqliteRuntimeStateStore {
    /// Opens the fenced database and performs startup recovery.
    ///
    /// # Ownership precondition
    ///
    /// This path closes every leftover `STARTED` program run as
    /// `FINISHED / outcome_unknown`, so it must be used only by the single
    /// service process that owns the profile. Cross-process exclusivity is
    /// provided by the `ProfileOwner` profile-directory file lock, which is not
    /// keyed to this database URL; this store therefore also skips runs that a
    /// live store in the same process still has in flight.
    pub async fn connect_v0200_fenced(
        configured_path: &std::path::Path,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Result<Self> {
        let outcome = approval_migration::migrate_approval_authority_v0200(configured_path).await?;
        let authority =
            SqliteApprovalAuthorityStore::connect_v0200_fenced(configured_path, ttl_policy).await?;
        let backup =
            memory_migration::prepare_memory_reliability_migration(&authority.pool, true).await?;
        memory_migration::migrate_memory_reliability_v1(&authority.pool, backup).await?;
        schema::apply_schema(&authority.pool).await?;
        memory_migration::migrate_memory_reliability_v1(&authority.pool, None).await?;
        let read_pool = approval_migration::read_only_pool(
            &outcome.database_path,
            configured_read_pool_connections(),
        )
        .await?;
        let (revocation_tx, _) = broadcast::channel(REVOCATION_BUS_CAPACITY);
        let (runtime_events_tx, _) = broadcast::channel(RUNTIME_EVENT_BUS_CAPACITY);
        let store = Self {
            pool: authority.pool.clone(),
            read_pool,
            fts_recall_enabled: true,
            frontier_fault: Arc::new(AtomicU8::new(0)),
            fts_readiness: Arc::new(memory_fts_v2::FtsReadinessCache::default()),
            revocation_tx,
            runtime_events_tx,
            max_global_sessions: Arc::new(AtomicU32::new(configured_max_global_sessions())),
            startup_reconciled_runs: program_run_store::empty_startup_reconciled_runs(),
            live_program_runs: program_run_store::new_live_program_run_scope(),
        };
        store.ensure_memory_fts_backfill_scheduled().await?;
        team_audit::recover_unfinished(&store.pool).await?;
        // Fail closed: a run left STARTED by a previous process must become
        // FINISHED / outcome_unknown before this process admits new work. The
        // converted records are retained for the runtime builder's audit
        // events instead of being discarded here.
        let reconciled = program_run_store::reconcile_leftover_started_runs(
            &store.pool,
            &OffsetDateTime::now_utc().format(&Rfc3339)?,
        )
        .await?;
        program_run_store::retain_startup_reconciled_runs(
            &store.startup_reconciled_runs,
            reconciled,
        );
        Ok(store)
    }

    /// Fresh in-memory runtime and authority sharing the same SQLite pool.
    pub async fn connect_in_memory_with_authority(ttl: ApprovalTtlPolicy) -> Result<Self> {
        let authority = SqliteApprovalAuthorityStore::connect_in_memory(ttl).await?;
        let (revocation_tx, _) = broadcast::channel(REVOCATION_BUS_CAPACITY);
        let (runtime_events_tx, _) = broadcast::channel(RUNTIME_EVENT_BUS_CAPACITY);
        let store = Self {
            pool: authority.pool.clone(),
            read_pool: authority.pool.clone(),
            fts_recall_enabled: true,
            frontier_fault: Arc::new(AtomicU8::new(0)),
            fts_readiness: Arc::new(memory_fts_v2::FtsReadinessCache::default()),
            revocation_tx,
            runtime_events_tx,
            max_global_sessions: Arc::new(AtomicU32::new(configured_max_global_sessions())),
            startup_reconciled_runs: program_run_store::empty_startup_reconciled_runs(),
            live_program_runs: program_run_store::new_live_program_run_scope(),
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
        let read_pool = open_read_pool_for_url(database_url, &pool).await?;
        let (revocation_tx, _) = broadcast::channel(REVOCATION_BUS_CAPACITY);
        let (runtime_events_tx, _) = broadcast::channel(RUNTIME_EVENT_BUS_CAPACITY);
        let store = Self {
            pool,
            read_pool,
            fts_recall_enabled,
            frontier_fault: Arc::new(AtomicU8::new(0)),
            fts_readiness: Arc::new(memory_fts_v2::FtsReadinessCache::default()),
            revocation_tx,
            runtime_events_tx,
            max_global_sessions: Arc::new(AtomicU32::new(configured_max_global_sessions())),
            startup_reconciled_runs: program_run_store::empty_startup_reconciled_runs(),
            live_program_runs: program_run_store::new_live_program_run_scope(),
        };
        store.ensure_memory_fts_backfill_scheduled().await?;
        Ok(store)
    }

    /// Configured max connections on the dedicated read-only WAL pool.
    pub fn read_pool_max_connections(&self) -> u32 {
        self.read_pool.options().get_max_connections()
    }

    /// Configured global concurrent session container slot limit.
    pub fn max_global_sessions(&self) -> u32 {
        self.max_global_sessions.load(Ordering::Relaxed)
    }

    /// Override global concurrent session container slot limit (clamped to `1..=256`).
    pub fn set_max_global_sessions(&self, limit: u32) {
        self.max_global_sessions
            .store(limit.clamp(1, 256), Ordering::Relaxed);
    }

    /// Reconciles residual Team `EXECUTING` / `WAITING_TOOL` tasks left behind by an
    /// unclean crash or interrupted shutdown into `FAILED` so unknown side effects
    /// are never replayed automatically on restart.
    pub async fn reconcile_interrupted_team_tasks(&self) -> Result<usize> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let affected = sqlx::query(
            "UPDATE tasks \
             SET lifecycle_state = 'FAILED', \
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
             WHERE lifecycle_state IN ('EXECUTING', 'WAITING_TOOL') \
               AND owner_id != '00000000-0000-0000-0000-000000000000'",
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if affected > 0 {
            let mut event =
                zen_agent_domain::TeamAuditEvent::new(None, "team.task.interrupted_on_restart")?;
            event.execution_status = Some("needs_review".to_owned());
            team_audit::append_team_audit_in_tx(&mut tx, &event).await?;
        }
        tx.commit().await?;
        Ok(affected as usize)
    }

    /// Subscribe to in-process token/governance revocation notices.
    pub fn subscribe_revocations(&self) -> broadcast::Receiver<RevocationNotice> {
        self.revocation_tx.subscribe()
    }

    /// Broadcast a revocation notice to active downloads and live streams.
    pub fn notify_revocation(&self, notice: RevocationNotice) {
        let _ = self.revocation_tx.send(notice);
    }

    /// Subscribe to in-process runtime/task event notifications.
    pub fn subscribe_runtime_events(&self) -> broadcast::Receiver<RuntimeEventNotice> {
        self.runtime_events_tx.subscribe()
    }

    /// Broadcast a runtime/task event notice to waiting gRPC/SSE watchers.
    pub fn notify_runtime_event(&self, notice: RuntimeEventNotice) {
        let _ = self.runtime_events_tx.send(notice);
    }

    /// Batched session summary read (latest task state/input + pending approval count)
    /// replacing N+1 per-session queries in Team session listing.
    pub async fn summarize_sessions_for_owner(
        &self,
        owner: &UserId,
        session_ids: &[SessionId],
        now: OffsetDateTime,
    ) -> Result<HashMap<SessionId, SessionSummaryMeta>> {
        let mut summaries = HashMap::with_capacity(session_ids.len());
        if session_ids.is_empty() {
            return Ok(summaries);
        }
        let owner_str = owner.0.to_string();
        let id_strings: Vec<String> = session_ids.iter().map(|id| id.0.to_string()).collect();

        // Query 1: latest task per session via SQLite window function on read_pool.
        let mut task_qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT session_id, lifecycle_state, input_text FROM (\
             SELECT t.session_id, t.lifecycle_state, t.input_text, \
             ROW_NUMBER() OVER (PARTITION BY t.session_id ORDER BY t.updated_at DESC, t.task_id DESC) AS rn \
             FROM tasks t \
             JOIN sessions s ON s.session_id = t.session_id AND s.owner_id = t.owner_id \
             WHERE t.owner_id = ",
        );
        task_qb.push_bind(&owner_str);
        task_qb.push(" AND t.session_id IN (");
        let mut separated = task_qb.separated(", ");
        for id in &id_strings {
            separated.push_bind(id);
        }
        separated.push_unseparated(")) WHERE rn = 1");
        let task_rows = task_qb.build().fetch_all(&self.read_pool).await?;
        for row in task_rows {
            let sid = SessionId(Uuid::parse_str(row.try_get::<&str, _>("session_id")?)?);
            let entry = summaries
                .entry(sid)
                .or_insert_with(SessionSummaryMeta::default);
            entry.latest_task_state = Some(row.try_get("lifecycle_state")?);
            entry.latest_task_input_text = Some(row.try_get("input_text")?);
        }

        // Query 2: pending non-expired approval counts per session on read_pool.
        let has_approvals_table: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='scoped_approval_requests_v1')",
        )
        .fetch_one(&self.read_pool)
        .await?;
        if has_approvals_table {
            let now_rfc3339 = now.format(&Rfc3339)?;
            let mut app_qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT r.session_id, COUNT(*) AS pending_count \
                 FROM scoped_approval_requests_v1 r \
                 JOIN team_users owner ON owner.user_id = r.owner_id AND owner.enabled = 1 \
                 JOIN tasks t ON t.task_id = r.task_id AND t.owner_id = r.owner_id \
                   AND t.session_id = r.session_id AND t.turn_id = r.turn_id AND t.project_id IS r.project_id \
                 JOIN sessions s ON s.session_id = t.session_id AND s.owner_id = t.owner_id \
                   AND s.workspace_id = t.workspace_id AND s.project_id IS t.project_id \
                 WHERE r.lifecycle_state = 'PENDING' AND julianday(r.expires_at) > julianday(",
            );
            app_qb.push_bind(now_rfc3339);
            app_qb.push(
                ") AND s.governance_stop_required = 0 \
                 AND r.owner_id != '00000000-0000-0000-0000-000000000000' \
                 AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p \
                   JOIN team_project_members m ON m.project_id = p.project_id \
                   WHERE p.project_id = t.project_id AND p.enabled = 1 AND m.user_id = t.owner_id)) \
                 AND r.owner_id = ",
            );
            app_qb.push_bind(&owner_str);
            app_qb.push(" AND r.session_id IN (");
            let mut separated = app_qb.separated(", ");
            for id in &id_strings {
                separated.push_bind(id);
            }
            separated.push_unseparated(") GROUP BY r.session_id");
            let app_rows = app_qb.build().fetch_all(&self.read_pool).await?;
            for row in app_rows {
                let sid = SessionId(Uuid::parse_str(row.try_get::<&str, _>("session_id")?)?);
                let count: i64 = row.try_get("pending_count")?;
                let entry = summaries
                    .entry(sid)
                    .or_insert_with(SessionSummaryMeta::default);
                entry.pending_approval_count = usize::try_from(count.max(0)).unwrap_or(0);
            }
        }

        Ok(summaries)
    }

    pub fn is_fts_recall_enabled_for_test(&self) -> bool {
        self.fts_recall_enabled
    }

    pub fn fts_readiness_counters(&self) -> FtsReadinessCounters {
        self.fts_readiness.counters()
    }

    pub fn reset_fts_readiness_counters(&self) {
        self.fts_readiness.reset_counters();
    }

    /// SQLite `busy_timeout` in milliseconds for the current connection settings.
    pub async fn busy_timeout_ms(&self) -> Result<i64> {
        let value: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
            .fetch_one(&self.pool)
            .await?;
        Ok(value)
    }

    pub async fn run_due_maintenance_jobs_once(&self, now: OffsetDateTime) -> Result<usize> {
        maintenance_job_store::run_due_once(self, now).await
    }

    async fn ensure_memory_fts_backfill_scheduled(&self) -> Result<()> {
        maintenance_job_store::ensure_backfill_scheduled(self).await
    }
}
