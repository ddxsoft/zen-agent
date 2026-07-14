use anyhow::{ensure, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    ChannelBindingDecision, ChannelBindingDecisionId, ChannelDeliveryPurpose, ChannelId,
    ChannelPairingChallenge, ChannelPairingChallengeId, ChannelPairingState,
    ChannelThreadBindingId, ChannelTraceId, DeliveryAttempt, EgressEvent,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPairingAttemptRequest {
    pub pairing_challenge_id: ChannelPairingChallengeId,
    pub candidate_code_digest: String,
    pub requested_terminal_state: ChannelPairingState,
    pub now: OffsetDateTime,
}

impl ChannelPairingAttemptRequest {
    pub fn validate(&self) -> Result<()> {
        validate_terminal_state_and_digest(
            self.requested_terminal_state,
            &self.candidate_code_digest,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelPairingAttemptOutcome {
    Consumed(ChannelPairingChallenge),
    Invalid {
        challenge: ChannelPairingChallenge,
        attempts_remaining: u32,
    },
    Expired(ChannelPairingChallenge),
    Locked(ChannelPairingChallenge),
    AlreadyConsumed(ChannelPairingChallenge),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPairingCompletionRequest {
    pub pairing_challenge_id: ChannelPairingChallengeId,
    pub channel_id: ChannelId,
    pub channel_trace_id: ChannelTraceId,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub candidate_code_digest: String,
    pub requested_terminal_state: ChannelPairingState,
    pub binding_decision_id: ChannelBindingDecisionId,
    pub reason: String,
    pub operator_id: String,
    pub now: OffsetDateTime,
}

impl ChannelPairingCompletionRequest {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "pairing completion external user id is required"
        );
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "pairing completion external thread id is required"
        );
        ensure!(
            !self.reason.trim().is_empty(),
            "pairing completion reason is required"
        );
        ensure!(
            !self.operator_id.trim().is_empty(),
            "pairing completion operator id is required"
        );
        validate_terminal_state_and_digest(
            self.requested_terminal_state,
            &self.candidate_code_digest,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelPairingCompletionOutcome {
    Consumed {
        challenge: ChannelPairingChallenge,
        decision: ChannelBindingDecision,
    },
    Invalid {
        challenge: ChannelPairingChallenge,
        attempts_remaining: u32,
    },
    Expired(ChannelPairingChallenge),
    Locked(ChannelPairingChallenge),
    AlreadyConsumed(ChannelPairingChallenge),
    ScopeMismatch(ChannelPairingChallenge),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPairingDeliveryEnqueueRequest {
    pub pairing_challenge_id: ChannelPairingChallengeId,
    pub channel_trace_id: ChannelTraceId,
    pub channel_id: ChannelId,
    pub thread_binding_id: ChannelThreadBindingId,
    pub delivery_purpose: ChannelDeliveryPurpose,
    pub template_key: String,
    pub now: OffsetDateTime,
}

impl ChannelPairingDeliveryEnqueueRequest {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            matches!(
                self.delivery_purpose,
                ChannelDeliveryPurpose::PairingChallenge | ChannelDeliveryPurpose::PairingResult
            ),
            "pairing delivery purpose must be challenge or result"
        );
        let expected = match self.delivery_purpose {
            ChannelDeliveryPurpose::PairingChallenge => "channel_pairing_challenge_v1",
            ChannelDeliveryPurpose::PairingResult => "channel_pairing_result_v1",
            _ => unreachable!(),
        };
        ensure!(
            self.template_key == expected,
            "pairing delivery template does not match purpose"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPairingDeliveryEnqueueOutcome {
    pub egress_event: EgressEvent,
    pub delivery_attempt: DeliveryAttempt,
    pub reused: bool,
}

#[async_trait]
pub trait ChannelPairingStorePort: Send + Sync {
    async fn create_or_reuse_pairing_challenge(
        &self,
        challenge: ChannelPairingChallenge,
    ) -> Result<ChannelPairingChallenge>;

    async fn get_active_pairing_challenge(
        &self,
        channel_id: &ChannelId,
        external_user_id: &str,
        external_thread_id: &str,
        now: OffsetDateTime,
    ) -> Result<Option<ChannelPairingChallenge>>;

    async fn get_latest_pairing_challenge(
        &self,
        channel_id: &ChannelId,
        external_user_id: &str,
        external_thread_id: &str,
    ) -> Result<Option<ChannelPairingChallenge>>;

    async fn apply_pairing_attempt(
        &self,
        request: ChannelPairingAttemptRequest,
    ) -> Result<ChannelPairingAttemptOutcome>;

    async fn complete_pairing_challenge(
        &self,
        request: ChannelPairingCompletionRequest,
    ) -> Result<ChannelPairingCompletionOutcome>;

    async fn expire_pairing_challenge(
        &self,
        challenge_id: &ChannelPairingChallengeId,
        now: OffsetDateTime,
    ) -> Result<Option<ChannelPairingChallenge>>;

    async fn enqueue_pairing_delivery(
        &self,
        request: ChannelPairingDeliveryEnqueueRequest,
    ) -> Result<ChannelPairingDeliveryEnqueueOutcome>;

    async fn list_pairing_challenges(
        &self,
        channel_id: Option<&ChannelId>,
        limit: usize,
    ) -> Result<Vec<ChannelPairingChallenge>>;
}

fn validate_terminal_state_and_digest(
    requested_terminal_state: ChannelPairingState,
    candidate_code_digest: &str,
) -> Result<()> {
    ensure!(
        matches!(
            requested_terminal_state,
            ChannelPairingState::Approved | ChannelPairingState::Rejected
        ),
        "pairing attempt terminal state must be approved or rejected"
    );
    ensure!(
        candidate_code_digest.starts_with("hmac-sha256:")
            && candidate_code_digest.len() > "hmac-sha256:".len(),
        "pairing attempt digest must use hmac-sha256"
    );
    Ok(())
}
