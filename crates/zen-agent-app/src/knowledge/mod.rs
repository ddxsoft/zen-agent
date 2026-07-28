mod context_projection;
mod coordinator;
mod diagnostics;
mod ranking;

pub(crate) use context_projection::{project_guarded_knowledge_hits, KnowledgeContextProjection};
pub use coordinator::{
    KnowledgeCoordinator, KnowledgeCoordinatorError, KnowledgeCoordinatorErrorKind,
    KnowledgeCoordinatorRequest, KnowledgeCoordinatorResult,
};
pub use diagnostics::{
    KnowledgeAggregateDiagnostics, KnowledgeBackendDiagnostic, KnowledgeLatencyBucket,
};
pub use ranking::{KnowledgeHitPolicy, KnowledgeHitPolicyDecision, KnowledgeTrustTier};
