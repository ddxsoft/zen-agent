use std::sync::Arc;
use std::time::Instant;

use zen_agent_domain::{ExecutionMode, ProcessOperationKind};
use zen_agent_ports::{ApprovalAuthorityStorePort, SandboxRuntimePort, ToolExecutionResult};

use crate::sandbox_execution::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatedProcessSession,
    CoordinatorError, CoordinatorErrorCode, CrashSafeExecutionCoordinator, EffectAdmissionGate,
    StartupRecoveryFailure, StartupRecoverySummary, REASON_ADMISSION_DENIED,
};

pub(crate) struct SandboxProcessBridge {
    coordinator: CrashSafeExecutionCoordinator,
}

impl SandboxProcessBridge {
    pub(crate) fn new(
        authority: Arc<dyn ApprovalAuthorityStorePort>,
        runtime: Arc<dyn SandboxRuntimePort>,
        gate: Arc<EffectAdmissionGate>,
    ) -> Self {
        Self {
            coordinator: CrashSafeExecutionCoordinator::new(authority, runtime, gate),
        }
    }

    pub(crate) async fn execute_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        self.coordinator.execute_one_shot(request).await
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

    pub(crate) async fn start_process_session(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedProcessSession, CoordinatorError> {
        self.coordinator.start_process_session(request).await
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
}
