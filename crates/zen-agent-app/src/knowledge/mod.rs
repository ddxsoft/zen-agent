mod context_projection;
mod coordinator;
mod diagnostics;
mod feedback;
pub(crate) use feedback::tracking;
pub use feedback::KnowledgeFeedbackService;
pub use feedback::RuntimeKnowledgeFeedbackDeps;
pub use feedback::{KnowledgeTrackingDiagnostics, KnowledgeUseTracker};
mod ranking;

pub(crate) use context_projection::{
    project_guarded_knowledge_hits_with_options, KnowledgeContextProjection, PromptSourceBinding,
};
pub use coordinator::{
    KnowledgeCoordinator, KnowledgeCoordinatorError, KnowledgeCoordinatorErrorKind,
    KnowledgeCoordinatorRequest, KnowledgeCoordinatorResult,
};
pub use diagnostics::{
    KnowledgeAggregateDiagnostics, KnowledgeBackendDiagnostic, KnowledgeLatencyBucket,
};
pub use ranking::{
    normalize_knowledge_hits, KnowledgeHitPolicy, KnowledgeHitPolicyDecision,
    KnowledgeIdentitySelection, KnowledgeTrustTier,
};
