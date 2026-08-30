use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zen_agent_domain::{RecallRolloutMode, RecallRolloutPolicy};

pub const RECALL_PROMOTION_CORPUS_DIGEST: &str =
    "8d1f15692bdcc37672569568a9a5100606ab685d811f7d2827978d2db06c316d";
pub const RECALL_PROMOTION_POLICY_DIGEST: &str =
    "63c7a5fbaa022d6ac6b9f19d0f3f2c222e3f0618d5da221b24751b91c1a6a9f3";
pub const RECALL_PROMOTION_RESULT_DIGEST: &str =
    "3906e2a7576a1b75d967714812bab18fe69dc89c0570114c9bec8acfb09ace1f";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallProductionPath {
    Legacy,
    Normalized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallRuntimeDecisionReason {
    LegacyConfigured,
    ShadowConfigured,
    CanarySelected,
    CanaryNotSelected,
    ReleaseDefault,
    KillSwitch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallRuntimeDecision {
    pub configured_mode: RecallRolloutMode,
    pub effective_production: RecallProductionPath,
    pub shadow_compare: bool,
    pub kill_switch_applied: bool,
    pub canary_bucket: Option<u16>,
    pub reason: RecallRuntimeDecisionReason,
}

pub fn resolve_recall_runtime_decision(
    policy: &RecallRolloutPolicy,
    workspace_id: &str,
) -> Result<RecallRuntimeDecision> {
    policy.validate()?;
    ensure!(
        !workspace_id.trim().is_empty(),
        "recall rollout workspace id is required"
    );

    if policy.kill_switch {
        return Ok(RecallRuntimeDecision {
            configured_mode: policy.configured_mode,
            effective_production: RecallProductionPath::Legacy,
            shadow_compare: false,
            kill_switch_applied: true,
            canary_bucket: None,
            reason: RecallRuntimeDecisionReason::KillSwitch,
        });
    }

    let (effective_production, shadow_compare, canary_bucket, reason) = match policy.configured_mode
    {
        RecallRolloutMode::Legacy => (
            RecallProductionPath::Legacy,
            false,
            None,
            RecallRuntimeDecisionReason::LegacyConfigured,
        ),
        RecallRolloutMode::Shadow => (
            RecallProductionPath::Legacy,
            true,
            None,
            RecallRuntimeDecisionReason::ShadowConfigured,
        ),
        RecallRolloutMode::Canary => {
            let bucket = canary_bucket(workspace_id);
            if bucket < policy.canary_basis_points {
                (
                    RecallProductionPath::Normalized,
                    false,
                    Some(bucket),
                    RecallRuntimeDecisionReason::CanarySelected,
                )
            } else {
                (
                    RecallProductionPath::Legacy,
                    false,
                    Some(bucket),
                    RecallRuntimeDecisionReason::CanaryNotSelected,
                )
            }
        }
        RecallRolloutMode::ReleaseDefault => (
            RecallProductionPath::Normalized,
            false,
            None,
            RecallRuntimeDecisionReason::ReleaseDefault,
        ),
    };
    Ok(RecallRuntimeDecision {
        configured_mode: policy.configured_mode,
        effective_production,
        shadow_compare,
        kill_switch_applied: false,
        canary_bucket,
        reason,
    })
}

fn canary_bucket(workspace_id: &str) -> u16 {
    let mut hasher = Sha256::new();
    hasher.update(b"v0192-m2-recall-canary\n");
    hasher.update(workspace_id.as_bytes());
    let digest = hasher.finalize();
    u16::from_be_bytes([digest[0], digest[1]]) % 10_000
}
