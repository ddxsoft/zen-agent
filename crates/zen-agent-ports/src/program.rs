use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ProgramOutcome, ProgramOutputArtifacts, ProgramOutputStream, ProgramOutputSlice,
    ProgramRegistration, ProgramRegistrySnapshot, ProgramRunRecord, TrustedSessionProgramGrant,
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
    /// Serialized [`ProgramOutputArtifacts`] for redacted large-output offload.
    pub artifact_refs_json: Option<String>,
    pub finished_at: String,
}

/// Promotion of one live `STARTED` run to the managed `RUNNING` handle state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkProgramRunRunning {
    pub run_id: String,
    pub handle_id: String,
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

    /// Promotes one live `STARTED` run to `RUNNING` with its managed handle id.
    async fn mark_running(&self, update: MarkProgramRunRunning) -> Result<bool>;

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

/// Already-redacted program output handed to the artifact store for offload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreProgramOutputCommand {
    pub workspace_id: String,
    pub session_id: String,
    pub run_id: String,
    /// Redacted stdout captured by the executor.
    pub stdout: String,
    /// Redacted stderr captured by the executor.
    pub stderr: String,
    /// Number of credential literals replaced before the store saw the bytes.
    pub redacted_secret_count: u64,
    /// True when the executor already dropped output beyond its capture budget,
    /// so the persisted artifact is incomplete even if it fits `max_bytes`.
    pub executor_truncated: bool,
    /// Per-stream ceiling; the store additionally clamps to its own hard cap.
    pub max_bytes: u64,
}

/// Bounded, session-scoped request to read back one persisted output stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadProgramOutputSliceQuery {
    pub workspace_id: String,
    pub session_id: String,
    pub run_id: String,
    pub stream: ProgramOutputStream,
    pub offset_bytes: u64,
    /// Requested window; implementations clamp to the 32 KiB read ceiling.
    pub limit_bytes: u64,
    pub grep_pattern: Option<String>,
}

/// Isolated, redacted large-output artifact store (v0.30.2 spec §3).
///
/// Deliberately decoupled from `FixedProgram` so the `v0.31.0` generic
/// `native.shell.run` can reuse the same offload and slice-read mechanism.
#[async_trait]
pub trait ProgramOutputArtifactPort: Send + Sync {
    /// Persists already-redacted streams and returns their bounded references.
    async fn store_run_output(
        &self,
        command: StoreProgramOutputCommand,
    ) -> Result<ProgramOutputArtifacts>;

    /// Reads one bounded slice, enforcing session ownership of the artifact.
    async fn read_slice(&self, query: ReadProgramOutputSliceQuery) -> Result<ProgramOutputSlice>;

    /// Deletes every artifact owned by one session, returning the removed count.
    async fn cleanup_session(&self, workspace_id: &str, session_id: &str) -> Result<u64>;
}

/// Resolves the active `v0.28.0` `trusted_session` grant for one session.
#[async_trait]
pub trait ProgramSessionTrustPort: Send + Sync {
    async fn resolve_active_grant(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Result<Option<TrustedSessionProgramGrant>>;
}

/// Fail-closed default: no `v0.28.0` trust store is mounted, so no grant exists.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopProgramSessionTrustPort;

#[async_trait]
impl ProgramSessionTrustPort for NoopProgramSessionTrustPort {
    async fn resolve_active_grant(
        &self,
        _workspace_id: &str,
        _session_id: &str,
    ) -> Result<Option<TrustedSessionProgramGrant>> {
        Ok(None)
    }
}
