use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;
use time::OffsetDateTime;
use zen_agent_domain::{
    ExecutionTodo, InteractionCheckpoint, InteractionId, InteractionState, NewTurnInteraction,
    SessionId, TodoWriteInput, TodoWriteOutcome, TurnInteraction, UserId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionRecoveryStage {
    DecisionRecorded,
    ToolResultRecorded,
    ModelStartRecorded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractionClaim {
    pub interaction: TurnInteraction,
    pub checkpoint: InteractionCheckpoint,
    pub generation: u64,
    pub stage: InteractionRecoveryStage,
}

/// Storage boundary for server-authenticated turn workflows. The caller also
/// verifies transport, session access and model authorization before execution.
#[async_trait]
pub trait TurnInteractionStorePort: Send + Sync {
    async fn plan_mode(&self, session: &SessionId, default_enabled: bool) -> Result<bool>;

    async fn set_plan_mode(&self, session: &SessionId, enabled: bool) -> Result<()>;

    async fn execution_todo(&self, session: &SessionId) -> Result<Option<ExecutionTodo>>;

    async fn write_execution_todo(
        &self,
        session: &SessionId,
        input: TodoWriteInput,
        default_plan_mode: bool,
    ) -> Result<TodoWriteOutcome>;

    async fn pause_for_interaction(
        &self,
        interaction: &NewTurnInteraction,
        previous_claim: Option<&InteractionClaim>,
        now: OffsetDateTime,
    ) -> Result<()>;

    async fn pending_interaction(
        &self,
        session: &SessionId,
        owner: UserId,
    ) -> Result<Option<TurnInteraction>>;

    async fn get_interaction(
        &self,
        session: &SessionId,
        owner: UserId,
        id: &InteractionId,
    ) -> Result<Option<TurnInteraction>>;

    /// Store the validated decision and make recovery claimable atomically.
    #[allow(clippy::too_many_arguments)]
    async fn resolve_interaction(
        &self,
        session: &SessionId,
        owner: UserId,
        id: &InteractionId,
        expected_revision: u64,
        state: InteractionState,
        decision: &Value,
        now: OffsetDateTime,
    ) -> Result<()>;

    async fn claim_interaction(
        &self,
        now: OffsetDateTime,
        lease_until: OffsetDateTime,
    ) -> Result<Option<InteractionClaim>>;

    async fn claim_interaction_by_id(
        &self,
        _session: &SessionId,
        _id: &InteractionId,
        now: OffsetDateTime,
        lease_until: OffsetDateTime,
    ) -> Result<Option<InteractionClaim>> {
        self.claim_interaction(now, lease_until).await
    }

    async fn renew_interaction_claim(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
        lease_until: OffsetDateTime,
    ) -> Result<()>;

    async fn record_interaction_result(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<Value>;

    async fn mark_interaction_model_started(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<()>;

    /// Finish an abandoned model request whose delivery can no longer be determined.
    async fn fail_ambiguous_interaction(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<()>;

    async fn finish_interaction_claim(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<()>;

    async fn fail_waiting_interaction(
        &self,
        claim: &InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<()>;

    /// Cancel a parked turn and discard its resumable checkpoint and queued decision.
    async fn cancel_interaction_turn(
        &self,
        session: &SessionId,
        owner: UserId,
        turn_id: &str,
        request_id: &str,
        reason: &str,
        now: OffsetDateTime,
    ) -> Result<Option<u64>>;
}
