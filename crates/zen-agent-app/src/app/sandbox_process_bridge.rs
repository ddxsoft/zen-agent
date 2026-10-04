use std::time::Instant;
use std::{collections::BTreeMap, sync::Arc};

use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use zen_agent_domain::{
    BackendHealth, BackendKind, BoundedStdioExchange, BoundedStdioReply, ExecutionIdentity,
    ExecutionMode, ProcessOperationKind, SecurityDigest,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ExecutionAuthority, SandboxRuntimePort, ToolExecutionResult,
};

use crate::sandbox_execution::{
    BrokeredOutputApplyRequest, BrokeredOutputApprovalContext, CoordinateExecutionRequest,
    CoordinatedOneShotResult, CoordinatedOutputApplyResult, CoordinatedProcessSession,
    CoordinatorError, CoordinatorErrorCode, CrashSafeExecutionCoordinator, EffectAdmissionGate,
    PreparedBrokeredOutputApproval, ProcessSessionDisposition, StartupRecoveryFailure,
    StartupRecoverySummary, REASON_ADMISSION_DENIED,
};

// M5 freezes and tests typed-authority execution APIs; M6 owns their production
// approval-protocol handoff. Keep the exceptions item-local and production-only:
// `expect` must be removed when M6 callers make an item live.
const REASON_MCP_SESSION_NOT_FOUND: &str = "mcp.stdio_session_not_found";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct McpProcessSessionContext {
    pub(crate) server_id: String,
    pub(crate) workspace_id: String,
    pub(crate) application_session_id: String,
}

impl McpProcessSessionContext {
    pub(crate) fn new(
        server_id: impl Into<String>,
        workspace_id: impl Into<String>,
        application_session_id: impl Into<String>,
    ) -> Result<Self, CoordinatorError> {
        let context = Self {
            server_id: server_id.into(),
            workspace_id: workspace_id.into(),
            application_session_id: application_session_id.into(),
        };
        if [
            context.server_id.as_str(),
            context.workspace_id.as_str(),
            context.application_session_id.as_str(),
        ]
        .into_iter()
        .any(|value| {
            value.is_empty()
                || value.len() > 256
                || value.trim() != value
                || value.chars().any(char::is_control)
        }) {
            return Err(admission_denied());
        }
        Ok(context)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct McpProcessSessionBinding {
    context: McpProcessSessionContext,
    execution_id: ExecutionIdentity,
    execution_plan_digest: SecurityDigest,
    authority_identity_digest: SecurityDigest,
    pub(crate) lease_expires_at: time::OffsetDateTime,
    approved_backend: BackendKind,
}

struct McpProcessSessionEntry {
    context: McpProcessSessionContext,
    execution_id: ExecutionIdentity,
    execution_plan_digest: SecurityDigest,
    authority_identity_digest: SecurityDigest,
    lease_expires_at: time::OffsetDateTime,
    approved_backend: BackendKind,
    session: CoordinatedProcessSession,
    closing: bool,
}

impl McpProcessSessionEntry {
    fn binding(&self) -> McpProcessSessionBinding {
        McpProcessSessionBinding {
            context: self.context.clone(),
            execution_id: self.execution_id.clone(),
            execution_plan_digest: self.execution_plan_digest.clone(),
            authority_identity_digest: self.authority_identity_digest.clone(),
            lease_expires_at: self.lease_expires_at,
            approved_backend: self.approved_backend,
        }
    }

    fn matches(
        &self,
        context: &McpProcessSessionContext,
        binding: &McpProcessSessionBinding,
    ) -> bool {
        &self.context == context
            && &binding.context == context
            && self.execution_id == binding.execution_id
            && self.execution_plan_digest == binding.execution_plan_digest
            && self.authority_identity_digest == binding.authority_identity_digest
            && self.lease_expires_at == binding.lease_expires_at
            && self.approved_backend == binding.approved_backend
            && self.approved_backend == BackendKind::Docker
    }
}

pub(crate) struct SandboxProcessBridge {
    coordinator: CrashSafeExecutionCoordinator,
    mcp_sessions: Mutex<BTreeMap<McpProcessSessionContext, Arc<Mutex<McpProcessSessionEntry>>>>,
}

impl SandboxProcessBridge {
    pub(crate) fn new(
        authority: Arc<dyn ApprovalAuthorityStorePort>,
        runtime: Arc<dyn SandboxRuntimePort>,
        gate: Arc<EffectAdmissionGate>,
    ) -> Self {
        Self {
            coordinator: CrashSafeExecutionCoordinator::new(authority, runtime, gate),
            mcp_sessions: Mutex::new(BTreeMap::new()),
        }
    }

    pub(crate) fn with_output_broker(
        mut self,
        output: Arc<dyn zen_agent_ports::WorkspaceOutputApplyPort>,
    ) -> Self {
        self.coordinator = self.coordinator.with_output_broker(output);
        self
    }

    #[cfg_attr(not(test), expect(dead_code))]
    pub(crate) async fn execute_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        self.coordinator.execute_one_shot(request).await
    }

    // Task 5 wires the typed protocol projection to this Task 4 backend entrypoint.
    #[allow(dead_code)]
    pub(crate) async fn prepare_brokered_output_approval(
        &self,
        candidate: zen_agent_domain::BrokeredOutputCandidateEvidence,
        context: BrokeredOutputApprovalContext,
    ) -> Result<PreparedBrokeredOutputApproval, CoordinatorError> {
        self.coordinator
            .prepare_brokered_output_approval(candidate, context)
            .await
    }

    // Task 5 wires the typed protocol projection to this Task 4 backend entrypoint.
    #[allow(dead_code)]
    pub(crate) async fn apply_brokered_output(
        &self,
        request: BrokeredOutputApplyRequest,
    ) -> Result<CoordinatedOutputApplyResult, CoordinatorError> {
        self.coordinator.apply_brokered_output(request).await
    }

    pub(crate) async fn discard_brokered_output_candidate(
        &self,
        candidate: &zen_agent_domain::BrokeredOutputCandidateEvidence,
    ) -> anyhow::Result<()> {
        self.coordinator
            .output
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("sandbox.output_broker_unavailable"))?
            .discard(candidate)
            .await
            .map_err(anyhow::Error::from)
    }

    pub(crate) async fn execute_shell_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<ToolExecutionResult, CoordinatorError> {
        if request.plan.process().operation != ProcessOperationKind::OpaqueShell
            || request.plan.process().mode != ExecutionMode::OneShot
        {
            return Err(CoordinatorError::new(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_ADMISSION_DENIED,
            ));
        }

        let backend = request.plan.backend();
        let timeout_secs = request.plan.resources().wall_clock_ms().div_ceil(1_000);
        let started_at = Instant::now();
        let coordinated = self.coordinator.execute_one_shot(request).await?;
        let output = coordinated.output;

        Ok(ToolExecutionResult::succeeded(
            serde_json::json!({
                "exit_code": output.exit_code(),
                "stdout": String::from_utf8_lossy(output.stdout()),
                "stderr": String::from_utf8_lossy(output.stderr()),
                "stdout_truncated": output.truncated(),
                "stderr_truncated": output.truncated(),
                "redacted_env_count": 0,
                "timed_out": false,
                "timeout_secs": timeout_secs,
                "elapsed_ms": started_at.elapsed().as_millis() as u64,
                "kill_status": "not_needed",
                "shell_host": backend.as_str(),
                "shell_classification": "sandboxed_opaque",
                "shell_reason_code": "sandbox.opaque_shell",
                "sandbox_working_directory": "/workspace",
                "workspace_view": "isolated_snapshot",
                "host_absolute_paths_available": false,
                "workspace_path_hint": "Use relative paths under /workspace. Large workspaces contain only the explicitly declared workspace_files; host absolute paths are not mounted.",
            })
            .to_string(),
        ))
    }

    pub(crate) async fn execute_extension_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        if request.plan.backend() != zen_agent_domain::BackendKind::Docker
            || request.plan.process().mode != ExecutionMode::OneShot
            || !matches!(
                request.plan.process().operation,
                ProcessOperationKind::LocalSkillExecutable
                    | ProcessOperationKind::LocalPluginExecutable
            )
        {
            return Err(CoordinatorError::new(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_ADMISSION_DENIED,
            ));
        }

        self.coordinator.execute_one_shot(request).await
    }

    pub(crate) async fn execute_constrained_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        if request.plan.backend() != BackendKind::Docker
            || request.plan.process().mode != ExecutionMode::OneShot
            || request.plan.process().operation != ProcessOperationKind::ConstrainedSnapshotTest
        {
            return Err(admission_denied());
        }
        self.coordinator.execute_one_shot(request).await
    }

    #[cfg_attr(not(test), expect(dead_code))]
    pub(crate) async fn start_process_session(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedProcessSession, CoordinatorError> {
        self.coordinator.start_process_session(request).await
    }

    pub(crate) async fn start_mcp_stdio_session(
        &self,
        context: McpProcessSessionContext,
        request: CoordinateExecutionRequest,
    ) -> Result<McpProcessSessionBinding, CoordinatorError> {
        if request.plan.backend() != BackendKind::Docker
            || request.plan.process().mode != ExecutionMode::ProcessSession
            || request.plan.process().operation != ProcessOperationKind::McpStdioServer
        {
            return Err(admission_denied());
        }
        let proposed = McpProcessSessionBinding {
            context: context.clone(),
            execution_id: request.plan.execution_id().clone(),
            execution_plan_digest: request.plan.execution_plan_digest().clone(),
            authority_identity_digest: authority_identity_digest(&request.authority),
            lease_expires_at: time::OffsetDateTime::UNIX_EPOCH,
            approved_backend: request.plan.backend(),
        };
        let mut sessions = self.mcp_sessions.lock().await;
        if let Some(existing) = sessions.get(&context) {
            let existing = existing.lock().await;
            if existing.closing {
                return Err(admission_denied());
            }
            let existing_binding = existing.binding();
            if existing.execution_id == proposed.execution_id
                && existing.execution_plan_digest == proposed.execution_plan_digest
                && existing.authority_identity_digest == proposed.authority_identity_digest
            {
                return Ok(existing_binding);
            }
            return Err(admission_denied());
        }

        let session = self.coordinator.start_process_session(request).await?;
        let entry = McpProcessSessionEntry {
            context: context.clone(),
            execution_id: session.execution_id().clone(),
            execution_plan_digest: proposed.execution_plan_digest,
            authority_identity_digest: proposed.authority_identity_digest,
            lease_expires_at: session.expires_at(),
            approved_backend: BackendKind::Docker,
            session,
            closing: false,
        };
        let binding = entry.binding();
        sessions.insert(context, Arc::new(Mutex::new(entry)));
        Ok(binding)
    }

    #[cfg_attr(not(test), expect(dead_code))]
    pub(crate) async fn exchange_mcp_stdio_session(
        &self,
        context: &McpProcessSessionContext,
        binding: &McpProcessSessionBinding,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, CoordinatorError> {
        if &binding.context != context {
            return Err(admission_denied());
        }
        let entry = self
            .mcp_sessions
            .lock()
            .await
            .get(context)
            .cloned()
            .ok_or_else(session_not_found)?;
        let entry = entry.lock().await;
        if entry.closing || !entry.matches(context, binding) {
            return Err(admission_denied());
        }
        self.coordinator
            .exchange_process_session(&entry.session, request)
            .await
    }

    #[cfg_attr(not(test), expect(dead_code))]
    pub(crate) async fn close_mcp_stdio_session(
        &self,
        context: &McpProcessSessionContext,
        binding: &McpProcessSessionBinding,
        disposition: ProcessSessionDisposition,
    ) -> Result<(), CoordinatorError> {
        if &binding.context != context {
            return Err(admission_denied());
        }
        let Some(entry) = self.mcp_sessions.lock().await.get(context).cloned() else {
            return Ok(());
        };
        let mut entry_guard = entry.lock().await;
        if !entry_guard.matches(context, binding) {
            return Err(admission_denied());
        }
        if entry_guard.closing {
            return Ok(());
        }
        entry_guard.closing = true;
        let result = self
            .coordinator
            .terminate_process_session(&mut entry_guard.session, disposition)
            .await;
        drop(entry_guard);
        let mut sessions = self.mcp_sessions.lock().await;
        if sessions
            .get(context)
            .is_some_and(|registered| Arc::ptr_eq(registered, &entry))
        {
            sessions.remove(context);
        }
        result.map(|_| ())
    }

    pub(crate) async fn recover_startup(
        &self,
        limit: usize,
    ) -> Result<StartupRecoverySummary, StartupRecoveryFailure> {
        self.coordinator.recover_startup(limit).await
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.coordinator.gate.effects_admitted()
    }

    pub(crate) async fn backend_health(&self) -> BackendHealth {
        self.coordinator.runtime.health().await
    }
}

fn authority_identity_digest(authority: &ExecutionAuthority) -> SecurityDigest {
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/mcp-process-session-authority/v1\0");
    match authority {
        ExecutionAuthority::Once { request_id } => {
            hasher.update(b"once\0");
            hasher.update(request_id.to_string().as_bytes());
        }
        ExecutionAuthority::Reusable {
            request_id,
            grant_id,
        } => {
            hasher.update(b"reusable\0");
            hasher.update(request_id.to_string().as_bytes());
            hasher.update(b"\0");
            hasher.update(grant_id.to_string().as_bytes());
        }
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
        .expect("SHA-256 always produces a valid security digest")
}

fn admission_denied() -> CoordinatorError {
    CoordinatorError::new(
        CoordinatorErrorCode::AdmissionDenied,
        REASON_ADMISSION_DENIED,
    )
}

fn session_not_found() -> CoordinatorError {
    CoordinatorError::new(
        CoordinatorErrorCode::StateConflict,
        REASON_MCP_SESSION_NOT_FOUND,
    )
}
