use anyhow::{ensure, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    ChannelId, ChannelPairingChallenge, ChannelPairingChallengeId, ChannelPairingState,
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
        ensure!(
            matches!(
                self.requested_terminal_state,
                ChannelPairingState::Approved | ChannelPairingState::Rejected
            ),
            "pairing attempt terminal state must be approved or rejected"
        );
        ensure!(
            self.candidate_code_digest.starts_with("hmac-sha256:")
                && self.candidate_code_digest.len() > "hmac-sha256:".len(),
            "pairing attempt digest must use hmac-sha256"
        );
        Ok(())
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

    async fn apply_pairing_attempt(
        &self,
        request: ChannelPairingAttemptRequest,
    ) -> Result<ChannelPairingAttemptOutcome>;

    async fn list_pairing_challenges(
        &self,
        channel_id: Option<&ChannelId>,
        limit: usize,
    ) -> Result<Vec<ChannelPairingChallenge>>;
}
