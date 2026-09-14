mod contracts;
mod coordinator;

pub use contracts::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatedProcessSession,
    CoordinatorError, CoordinatorErrorCode, ProcessSessionDisposition,
};
pub use coordinator::CrashSafeExecutionCoordinator;
#[cfg(test)]
pub(crate) use coordinator::EffectAdmissionGate;

#[cfg(test)]
mod tests;
