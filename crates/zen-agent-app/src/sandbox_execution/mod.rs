mod contracts;
mod coordinator;
mod recovery;

pub use contracts::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatedProcessSession,
    CoordinatorError, CoordinatorErrorCode, ProcessSessionDisposition, StartupRecoveryFailure,
    StartupRecoverySummary,
};
pub use coordinator::CrashSafeExecutionCoordinator;
pub(crate) use coordinator::EffectAdmissionGate;

#[cfg(test)]
pub(crate) mod tests;
