use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ProgramOutcome, ProgramRegistration, ProgramRegistrySnapshot, ProgramRunRecord,
};
use zeroize::Zeroizing;

/// Read-only access to the validated managed fixed-program registry.
#[async_trait]
pub trait ProgramRegistryPort: Send + Sync {
    async fn snapshot(&self) -> Result<ProgramRegistrySnapshot>;
    async fn get_program(&self, program_id: &str) -> Result<Option<ProgramRegistration>>;
}

/// Memory-only credential lookup boundary keyed by logical `secret_ref`.
#[async_trait]
pub trait SecretResolutionPort: Send + Sync {
    async fn resolve_secret(&self, secret_ref: &str) -> Result<Zeroizing<String>>;
}

/// Terminal update applied to one already-persisted `STARTED` program run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkProgramRunFinished {
    pub run_id: String,
    pub outcome: ProgramOutcome,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub link_json: Option<String>,
    pub finished_at: String,
}

/// Bounded query selecting persisted `program_runs_v1` ledger rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgramRunListFilter {
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub program_id: Option<String>,
    pub intent_id: Option<String>,
    pub limit: u32,
}

/// Durable ledger of managed program runs backing idempotency, recovery, and audit.
#[async_trait]
pub trait ProgramRunStorePort: Send + Sync {
    /// Persists one newly admitted run in the `STARTED` state.
    async fn insert_started(&self, record: ProgramRunRecord) -> Result<()>;

    /// Transitions one run to `FINISHED`; the flag reports whether a row was updated.
    async fn mark_finished(&self, update: MarkProgramRunFinished) -> Result<bool>;

    /// Closes every `STARTED` row orphaned by a previous process and returns them.
    async fn reconcile_startup_started(&self, finished_at: &str) -> Result<Vec<ProgramRunRecord>>;

    /// Finds the newest unresolved recoverable run for this session and program.
    async fn find_unresolved_unknown_run(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
    ) -> Result<Option<ProgramRunRecord>>;

    /// Reports whether a matching write argv already reached a successful terminal state.
    async fn has_succeeded_write_for_argv(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
        argv_digest: &str,
    ) -> Result<bool>;

    /// Backfills recovery linkage onto the prior run's stored link JSON.
    async fn update_prior_link_recovery(
        &self,
        prior_run_id: &str,
        updated_link_json: &str,
    ) -> Result<bool>;

    /// Returns ledger rows matching the filter, capped by `limit`.
    async fn list_runs(&self, filter: ProgramRunListFilter) -> Result<Vec<ProgramRunRecord>>;
}
