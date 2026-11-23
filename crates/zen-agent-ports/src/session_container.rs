use anyhow::Result;
use async_trait::async_trait;
use std::path::PathBuf;
use zen_agent_domain::{
    SessionId, SessionInputSnapshot, SessionWorkspaceMaintenance, SessionWorkspaceState, UserId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionContainerIdentity {
    pub owner_id: UserId,
    pub session_id: SessionId,
}

/// Constructed only from an authorized persisted Session, never transport input.
#[derive(Debug, Clone)]
pub struct SessionContainerSpec {
    pub identity: SessionContainerIdentity,
    pub workspace_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionContainerObservation {
    Absent,
    Stopped,
    Running,
}

#[derive(Debug, Clone)]
pub struct SessionCommand {
    pub argv: Vec<String>,
    pub cwd: String,
    pub stdin: Vec<u8>,
    pub timeout_secs: u64,
    pub max_output_bytes: usize,
}

#[derive(Debug, Clone)]
pub struct SessionCommandOutput {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[async_trait]
pub trait SessionProcessPort: Send {
    async fn exchange(
        &mut self,
        payload: Vec<u8>,
        timeout_secs: u64,
        max_output_bytes: usize,
    ) -> Result<Vec<u8>>;
    async fn close(&mut self) -> Result<()>;
}

#[async_trait]
pub trait SessionContainerPort: Send + Sync {
    /// Probe the execution backend without creating or modifying a Session.
    async fn check_available(&self) -> Result<()> {
        Ok(())
    }
    /// Trusted fixed action, never a user-supplied command. Also works stopped.
    async fn measure_workspace(&self, _spec: &SessionContainerSpec) -> Result<u64> {
        anyhow::bail!("workspace.meter_unavailable")
    }
    /// Fixed image and execution policy identity, bound into pending Once input.
    fn execution_identity(&self) -> Option<String> {
        None
    }
    async fn open_process(
        &self,
        _spec: &SessionContainerSpec,
        _command: SessionCommand,
    ) -> Result<Box<dyn SessionProcessPort>> {
        anyhow::bail!("session.stdio_unavailable")
    }
    async fn ensure_running(&self, spec: &SessionContainerSpec) -> Result<()>;
    async fn exec(
        &self,
        spec: &SessionContainerSpec,
        command: SessionCommand,
    ) -> Result<SessionCommandOutput>;
    /// Successful return proves that this owned container is stopped or absent.
    async fn stop(&self, spec: &SessionContainerSpec) -> Result<()>;
    /// Unknown identity or changed controls must return an error, never Absent.
    async fn reconcile(&self, spec: &SessionContainerSpec) -> Result<SessionContainerObservation>;
}

#[async_trait]
pub trait SessionWorkspaceStorePort: Send + Sync {
    /// Persist truth even when over quota. None retains prior bytes as unknown.
    /// Returns whether new consumption is admitted, after committing the truth.
    async fn record_session_storage(
        &self,
        _owner: &UserId,
        _session: &SessionId,
        _bytes: Option<u64>,
        _platform_limit: u64,
    ) -> Result<bool> {
        anyhow::bail!("workspace.meter_unavailable")
    }
    async fn session_workspace(
        &self,
        owner: &UserId,
        session: &SessionId,
    ) -> Result<Option<SessionWorkspaceState>>;
    async fn freeze_session_inputs(
        &self,
        owner: &UserId,
        session: &SessionId,
        inputs: &[SessionInputSnapshot],
        private_limit: u64,
    ) -> Result<()>;
    async fn mark_session_input_copied(
        &self,
        owner: &UserId,
        session: &SessionId,
        index: usize,
    ) -> Result<()>;
    async fn reserve_session_container(&self, owner: &UserId, session: &SessionId) -> Result<()>;
    async fn set_session_container_state(
        &self,
        owner: &UserId,
        session: &SessionId,
        state: &str,
        release_slot: bool,
    ) -> Result<()>;
    async fn touch_session_container(
        &self,
        owner: &UserId,
        session: &SessionId,
        now: i64,
    ) -> Result<()>;
    /// At most 100 entries in stable Session ID order; resume strictly after ID.
    async fn session_workspace_maintenance(
        &self,
        after: &str,
    ) -> Result<Vec<SessionWorkspaceMaintenance>>;
    async fn session_recovery_error(
        &self,
        owner: &UserId,
        session: &SessionId,
    ) -> Result<Option<String>>;
    async fn set_session_recovery_error(
        &self,
        owner: &UserId,
        session: &SessionId,
        reason: Option<&str>,
    ) -> Result<bool>;
    async fn sessions_pending_recovery(
        &self,
        after: &str,
    ) -> Result<Vec<SessionWorkspaceMaintenance>>;
    async fn set_session_needs_attention(&self, owner: &UserId, session: &SessionId) -> Result<()>;
}
