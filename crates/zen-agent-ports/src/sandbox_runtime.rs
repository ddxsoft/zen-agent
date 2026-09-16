use async_trait::async_trait;
use zen_agent_domain::{
    BackendHealth, BoundedStdioExchange, BoundedStdioReply, BrokeredOutputCandidateEvidence,
    ProcessSessionHandle, ReconcileOutcome, ReconcileRequest, SandboxAttestation,
    SandboxExecRequest, SandboxExecResult, SandboxExecutionPlan, SandboxLease,
    SandboxPrepareRequest, SandboxProbeRequest, SandboxRuntimeError, SandboxStartupReconcileReport,
    SandboxStartupReconcileRequest, SandboxTermination,
};

/// Runtime boundary for enforceable Docker/Windows/Linux sandbox adapters.
///
/// M1 intentionally provides no default methods, no noop implementation and no
/// host-process fallback. An unavailable adapter must return a typed error.
#[async_trait]
pub trait SandboxRuntimePort: Send + Sync {
    async fn probe(
        &self,
        request: SandboxProbeRequest,
    ) -> Result<SandboxAttestation, SandboxRuntimeError>;

    /// An ordinary error must leave no owned runtime artifact. If cleanup or
    /// absence cannot be proven, return `ReconcileFailed` or
    /// `TerminationFailed` so the coordinator retains INTENT and fails closed.
    async fn prepare(
        &self,
        plan: SandboxExecutionPlan,
        request: SandboxPrepareRequest,
    ) -> Result<SandboxLease, SandboxRuntimeError>;

    async fn activate_one_shot(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<SandboxExecResult, SandboxRuntimeError>;

    async fn collect_successful_output_candidate(
        &self,
        lease: &mut SandboxLease,
    ) -> Result<Option<BrokeredOutputCandidateEvidence>, SandboxRuntimeError>;

    async fn activate_process_session(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError>;

    async fn exchange(
        &self,
        session: &ProcessSessionHandle,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError>;

    async fn terminate(
        &self,
        lease: &mut SandboxLease,
    ) -> Result<SandboxTermination, SandboxRuntimeError>;

    async fn reconcile(
        &self,
        request: ReconcileRequest,
    ) -> Result<ReconcileOutcome, SandboxRuntimeError>;

    async fn reconcile_startup(
        &self,
        request: SandboxStartupReconcileRequest,
    ) -> Result<SandboxStartupReconcileReport, SandboxRuntimeError>;

    async fn health(&self) -> BackendHealth;
}
