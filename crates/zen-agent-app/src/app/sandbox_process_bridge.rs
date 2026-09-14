use std::sync::Arc;

use zen_agent_ports::{ApprovalAuthorityStorePort, SandboxRuntimePort};

use crate::sandbox_execution::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatedProcessSession,
    CoordinatorError, CrashSafeExecutionCoordinator, EffectAdmissionGate, StartupRecoveryFailure,
    StartupRecoverySummary,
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
