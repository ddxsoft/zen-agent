use anyhow::{ensure, Result};
use zen_agent_domain::{RecallScoringPolicyV1, SemanticCalibration};
pub fn calibrate_semantic_score(cosine: f32, calibration: &SemanticCalibration) -> Result<u16> {
    ensure!(cosine.is_finite(), "semantic.score_invalid");
    calibration.normalize(((cosine.clamp(-1., 1.) + 1.) * 500_000.).round() as u32)
}
pub fn semantic_scoring_policy(calibration: &SemanticCalibration) -> Result<RecallScoringPolicyV1> {
    let mut policy = RecallScoringPolicyV1::release_default();
    policy
        .channel_score_revisions
        .insert(zen_agent_domain::RecallChannel::Vector, 3);
    policy.calibration_digest = Some(calibration.digest()?);
    policy.semantic_calibration = Some(calibration.clone());
    policy.validate()?;
    Ok(policy)
}
