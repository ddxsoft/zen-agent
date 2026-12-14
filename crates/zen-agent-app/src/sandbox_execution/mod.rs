mod contracts;
mod coordinator;
pub mod document_export;
mod output_broker;
mod recovery;

pub(crate) use contracts::{REASON_ADMISSION_DENIED, REASON_CANCELLED, REASON_START_AMBIGUOUS};
pub use contracts::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatedOutputApplyResult,
    CoordinatedProcessSession, CoordinatorError, CoordinatorErrorCode, ProcessSessionDisposition,
    StartupRecoveryFailure, StartupRecoverySummary,
};
pub use coordinator::CrashSafeExecutionCoordinator;
pub(crate) use coordinator::EffectAdmissionGate;
#[cfg(test)]
pub(crate) use output_broker::{prepare_brokered_output_approval, BrokeredOutputApprovalContext};
pub use output_broker::BrokeredOutputApplyRequest;
pub(crate) use output_broker::{
    brokered_output_tool_descriptor_digest, PreparedBrokeredOutputApproval,
    BROKERED_OUTPUT_POLICY_REVISION, BROKERED_OUTPUT_TOOL_NAME,
};

#[cfg(test)]
pub(crate) mod tests;
