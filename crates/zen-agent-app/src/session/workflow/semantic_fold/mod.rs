mod assemble;
mod breaker;
mod coordinator;
pub(crate) use coordinator::execute_semantic_fold_with_owner;
mod extract;
mod preflight;
mod render;

pub use assemble::{assemble_semantic_candidate, SemanticCandidateAssembly};
pub use breaker::{
    apply_semantic_breaker_observation, plan_semantic_breaker_attempt, SemanticBreakerAttemptPlan,
    SemanticBreakerObservation,
};
pub use coordinator::{
    execute_semantic_fold, SemanticAttemptRegistry, SemanticFoldExecutionResult,
};
pub use extract::{classify_semantic_seed, extract_semantic_render_input};
pub use preflight::{
    prepare_semantic_request, validate_semantic_dispatch_binding, PreparedSemanticRequest,
};
pub use render::{semantic_attempt_telemetry, ChatModelSemanticRenderer, SemanticAttemptTelemetry};
