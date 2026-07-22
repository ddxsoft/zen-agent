use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::NormalizedProviderError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelReliabilityPolicy {
    pub transient_recovery_enabled: bool,
    pub max_attempts_per_provider: u32,
    pub max_total_attempts: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    pub client_rebuild_after_failures: Option<u32>,
    pub fallback_enabled: bool,
}

impl Default for ModelReliabilityPolicy {
    fn default() -> Self {
        Self {
            transient_recovery_enabled: true,
            max_attempts_per_provider: 3,
            max_total_attempts: 5,
            base_delay_ms: 500,
            max_delay_ms: 5_000,
            client_rebuild_after_failures: Some(2),
            fallback_enabled: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAttemptIdentity {
    pub turn_id: String,
    pub model_call_id: String,
    pub attempt_id: String,
    pub attempt_no: u32,
    pub provider_generation: u32,
}

impl ModelAttemptIdentity {
    pub fn new(
        turn_id: impl Into<String>,
        model_call_id: impl Into<String>,
        attempt_no: u32,
        provider_generation: u32,
    ) -> Self {
        let turn_id = turn_id.into();
        let model_call_id = model_call_id.into();
        let attempt_id =
            format!("{model_call_id}:attempt:{attempt_no}:generation:{provider_generation}");
        Self {
            turn_id,
            model_call_id,
            attempt_id,
            attempt_no,
            provider_generation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ModelOutputEvidence {
    pub visible_text_units: usize,
    pub completed_tool_calls: usize,
    pub incomplete_tool_fragment: bool,
}

impl ModelOutputEvidence {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn visible_text(units: usize) -> Self {
        Self {
            visible_text_units: units,
            ..Self::default()
        }
    }

    pub fn completed_tool_calls(count: usize) -> Self {
        Self {
            completed_tool_calls: count,
            ..Self::default()
        }
    }

    pub fn incomplete_tool_fragment() -> Self {
        Self {
            incomplete_tool_fragment: true,
            ..Self::default()
        }
    }

    pub fn visible_output_committed(&self) -> bool {
        self.visible_text_units > 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryDisposition {
    RetrySameProvider,
    RebuildThenRetry,
    CompactThenRetry,
    SelectFallback,
    AcceptCompleteToolCalls,
    InterruptPreservingPartial,
    Fail,
    Cancel,
}

pub fn classify_recovery(
    policy: &ModelReliabilityPolicy,
    error: &NormalizedProviderError,
    evidence: ModelOutputEvidence,
    provider_failures: u32,
    total_attempts: u32,
) -> RecoveryDisposition {
    if matches!(error.category.as_str(), "cancelled" | "terminal_lost") {
        return RecoveryDisposition::Cancel;
    }
    if evidence.visible_output_committed() {
        return RecoveryDisposition::InterruptPreservingPartial;
    }
    if evidence.completed_tool_calls > 0 {
        return RecoveryDisposition::AcceptCompleteToolCalls;
    }
    if error.category == "prompt_too_long" {
        return if total_attempts < policy.max_total_attempts {
            RecoveryDisposition::CompactThenRetry
        } else {
            RecoveryDisposition::Fail
        };
    }
    if !policy.transient_recovery_enabled || !is_retryable_category(&error.category) {
        return RecoveryDisposition::Fail;
    }
    if total_attempts >= policy.max_total_attempts {
        return RecoveryDisposition::Fail;
    }
    if provider_failures < policy.max_attempts_per_provider {
        if policy
            .client_rebuild_after_failures
            .is_some_and(|threshold| provider_failures >= threshold)
        {
            RecoveryDisposition::RebuildThenRetry
        } else {
            RecoveryDisposition::RetrySameProvider
        }
    } else if policy.fallback_enabled {
        RecoveryDisposition::SelectFallback
    } else {
        RecoveryDisposition::Fail
    }
}

pub fn deterministic_retry_delay_ms(
    policy: &ModelReliabilityPolicy,
    identity: &ModelAttemptIdentity,
    retry_after_ms: Option<u64>,
) -> u64 {
    if let Some(retry_after_ms) = retry_after_ms {
        return retry_after_ms.min(policy.max_delay_ms);
    }

    let exponent = identity.attempt_no.saturating_sub(1).min(20);
    let lower = policy
        .base_delay_ms
        .saturating_mul(1_u64 << exponent)
        .min(policy.max_delay_ms);
    if lower >= policy.max_delay_ms {
        return policy.max_delay_ms;
    }

    let mut hasher = Sha256::new();
    hasher.update(identity.turn_id.as_bytes());
    hasher.update([0]);
    hasher.update(identity.model_call_id.as_bytes());
    hasher.update([0]);
    hasher.update(identity.attempt_no.to_le_bytes());
    let digest = hasher.finalize();
    let sample = u64::from_le_bytes(digest[..8].try_into().expect("sha256 prefix length"));
    lower + sample % (policy.max_delay_ms - lower + 1)
}

fn is_retryable_category(category: &str) -> bool {
    matches!(
        category,
        "timeout"
            | "connect_error"
            | "read_error"
            | "connection_reset"
            | "temporary_dns"
            | "temporary_tls"
            | "rate_limited"
            | "http_408"
            | "http_500"
            | "http_502"
            | "http_503"
            | "http_504"
            | "overloaded"
            | "busy"
    )
}
