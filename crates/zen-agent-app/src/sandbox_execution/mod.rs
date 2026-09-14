mod contracts;
mod coordinator;
mod recovery;

pub use contracts::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatedProcessSession,
    CoordinatorError, CoordinatorErrorCode, ProcessSessionDisposition, StartupRecoveryFailure,
    StartupRecoverySummary,
};
pub use coordinator::CrashSafeExecutionCoordinator;
#[cfg(test)]
pub(crate) use coordinator::EffectAdmissionGate;

#[cfg(test)]
mod tests;
