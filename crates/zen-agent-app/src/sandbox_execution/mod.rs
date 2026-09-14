mod contracts;
mod coordinator;

pub use contracts::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatorError, CoordinatorErrorCode,
};
pub use coordinator::CrashSafeExecutionCoordinator;
#[cfg(test)]
pub(crate) use coordinator::EffectAdmissionGate;

#[cfg(test)]
mod tests;
