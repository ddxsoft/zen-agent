use anyhow::Result;
use zen_agent_domain::{
    MemoryRecallQuery, RecallCandidate, RecallChannelScore, RecallDecisionReason,
    RecallFusionReasonCount, RecallGateOutput, RecallGatedCandidate, RecallScoringPolicyV1,
};

#[derive(Debug, Clone)]
pub struct RecallScoreNormalizer {
    policy: RecallScoringPolicyV1,
}

impl RecallScoreNormalizer {
    pub fn new(policy: RecallScoringPolicyV1) -> Result<Self> {
        policy.validate()?;
        Ok(Self { policy })
    }

    pub const fn policy(&self) -> &RecallScoringPolicyV1 {
        &self.policy
    }

    pub fn normalize(&self, score: &RecallChannelScore) -> Result<u16, RecallDecisionReason> {
        normalize_channel_score(score, &self.policy)
    }
}

pub fn normalize_channel_score(
    score: &RecallChannelScore,
    policy: &RecallScoringPolicyV1,
) -> Result<u16, RecallDecisionReason> {
    if score.validate().is_err() || score.score_revision != policy.channel_score_revision {
        return Err(RecallDecisionReason::InvalidChannelScore);
    }

    let normalized =
        (score.native_score_micros / 1_000).clamp(0, i64::from(policy.final_relevance_cap_millis));
    Ok(normalized as u16)
}

pub fn normalize_and_gate_recall_candidates(
    normalizer: &RecallScoreNormalizer,
    query: &MemoryRecallQuery,
    candidates: Vec<RecallCandidate>,
) -> RecallGateOutput {
    let query_gate = query.min_score.unwrap_or(0).min(u32::from(u16::MAX)) as u16;
    let effective_gate = normalizer
        .policy()
        .base_relevance_gate_millis
        .max(query_gate.min(normalizer.policy().final_relevance_cap_millis));
    let mut counts = [0_u32; RecallDecisionReason::ALL.len()];
    let mut admitted = Vec::with_capacity(candidates.len());

    for mut candidate in candidates {
        candidate.channel_scores.sort_by(|left, right| {
            left.channel
                .cmp(&right.channel)
                .then_with(|| left.score_revision.cmp(&right.score_revision))
                .then_with(|| left.native_score_micros.cmp(&right.native_score_micros))
                .then_with(|| left.index_revision.cmp(&right.index_revision))
                .then_with(|| left.matched_terms.cmp(&right.matched_terms))
        });

        let mut base_relevance_millis = None;
        for score in &candidate.channel_scores {
            match normalizer.normalize(score) {
                Ok(normalized) => {
                    base_relevance_millis = Some(
                        base_relevance_millis
                            .map_or(normalized, |current: u16| current.max(normalized)),
                    );
                }
                Err(reason) => increment_reason(&mut counts, reason),
            }
        }

        let base_relevance_millis = base_relevance_millis.unwrap_or(0);
        if base_relevance_millis < effective_gate {
            increment_reason(&mut counts, RecallDecisionReason::BelowRelevanceGate);
            continue;
        }

        candidate.base_relevance_millis = base_relevance_millis;
        candidate.scope_boost_millis = 0;
        candidate.final_relevance_millis = base_relevance_millis;
        admitted.push(RecallGatedCandidate {
            candidate,
            base_relevance_millis,
        });
    }

    admitted.sort_by(|left, right| left.candidate.identity.cmp(&right.candidate.identity));
    RecallGateOutput {
        admitted,
        reason_counts: RecallDecisionReason::ALL
            .into_iter()
            .zip(counts)
            .map(|(reason, count)| RecallFusionReasonCount { reason, count })
            .collect(),
    }
}

fn increment_reason(
    counts: &mut [u32; RecallDecisionReason::ALL.len()],
    reason: RecallDecisionReason,
) {
    let index = RecallDecisionReason::ALL
        .iter()
        .position(|candidate| *candidate == reason)
        .expect("all recall reasons have a stable counter");
    counts[index] = counts[index].saturating_add(1);
}
