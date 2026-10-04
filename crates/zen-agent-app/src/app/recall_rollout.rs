use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
pub use zen_agent_domain::{RecallProductionPath, RecallRuntimeDecisionReason};
use zen_agent_domain::{RecallRolloutMode, RecallRolloutPolicy};

pub const RECALL_PROMOTION_CORPUS_DIGEST: &str =
    "311e4cc01bcb38ef0adfe9a91a0f27f9e75ac0fd4ec30aa2af2e8482430697cf";
pub const RECALL_PROMOTION_POLICY_DIGEST: &str =
    "6959b912259556f1c65de899fc7730d0fa9a4a25237f4117affe6c9c84f6b6e8";
pub const RECALL_PROMOTION_RESULT_DIGEST: &str =
    "855564fab2a00eb8e8d3f350261631e43c434c60b5ca67e9a3360ee79677ffa7";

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
