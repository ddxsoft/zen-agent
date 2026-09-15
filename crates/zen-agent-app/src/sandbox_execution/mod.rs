mod contracts;
mod coordinator;
mod output_broker;
mod recovery;

pub(crate) use contracts::REASON_ADMISSION_DENIED;
pub use contracts::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatedOutputApplyResult,
    CoordinatedProcessSession, CoordinatorError, CoordinatorErrorCode, ProcessSessionDisposition,
    StartupRecoveryFailure, StartupRecoverySummary,
};
pub use coordinator::CrashSafeExecutionCoordinator;
pub(crate) use coordinator::EffectAdmissionGate;
pub use output_broker::BrokeredOutputApplyRequest;

#[cfg(test)]
pub(crate) mod tests;
