use std::collections::BTreeMap;

use anyhow::Result;
use zen_agent_domain::{
    MemoryIdentity, MemoryRecallQuery, RecallCandidate, RecallCandidateBoosts, RecallChannelScore,
    RecallDecisionReason, RecallFusionReasonCount, RecallGateOutput, RecallGatedCandidate,
    RecallScoringPolicyV1, RecallSelectionOutput, RecallSelectionPolicy,
};
use zen_agent_ports::{AcceptedMemoryImportance, CommittedMemoryImportance};

use super::{
    importance::build_recall_candidate_boosts, recall_fusion::RecallFusionShadowOutput,
    retrieval::normalized_candidates_to_outcome,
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

pub fn plan_normalized_memory_recall(
    query: &MemoryRecallQuery,
    fusion: RecallFusionShadowOutput,
    committed_tags: &[CommittedMemoryImportance],
    legacy_annotations: &[AcceptedMemoryImportance],
    policy: &RecallScoringPolicyV1,
) -> Result<zen_agent_domain::MemoryRecallOutcome> {
    anyhow::ensure!(!fusion.authorization_denied, "team.retrieval.denied");
    let RecallFusionShadowOutput {
        candidates, report, ..
    } = fusion;
    let normalizer = RecallScoreNormalizer::new(policy.clone())?;
    let gate = normalize_and_gate_recall_candidates(&normalizer, query, candidates);
    let boosts = build_recall_candidate_boosts(
        &gate.admitted,
        query,
        committed_tags,
        legacy_annotations,
        policy,
    );
    let selection = finalize_recall_selection(
        gate.admitted,
        &boosts,
        policy,
        RecallSelectionPolicy {
            top_k: query.limit,
            char_budget: query.char_budget,
        },
    );
    Ok(normalized_candidates_to_outcome(selection, &report))
}

pub fn normalize_channel_score(
    score: &RecallChannelScore,
    policy: &RecallScoringPolicyV1,
) -> Result<u16, RecallDecisionReason> {
    let expected = policy
        .channel_score_revisions
        .get(&score.channel)
        .copied()
        .unwrap_or(policy.channel_score_revision);
    if score.validate().is_err() || score.score_revision != expected {
        return Err(RecallDecisionReason::InvalidChannelScore);
    }

    if score.channel == zen_agent_domain::RecallChannel::Vector && score.score_revision == 3 {
        return policy
            .semantic_calibration
            .as_ref()
            .ok_or(RecallDecisionReason::InvalidChannelScore)?
            .normalize(
                u32::try_from(score.native_score_micros)
                    .map_err(|_| RecallDecisionReason::InvalidChannelScore)?,
            )
            .map_err(|_| RecallDecisionReason::InvalidChannelScore);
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
        candidate
            .channel_scores
            .retain(|score| match normalizer.normalize(score) {
                Ok(normalized) => {
                    base_relevance_millis = Some(
                        base_relevance_millis
                            .map_or(normalized, |current: u16| current.max(normalized)),
                    );
                    true
                }
                Err(reason) => {
                    increment_reason(&mut counts, reason);
                    false
                }
            });

        let Some(base_relevance_millis) = base_relevance_millis else {
            continue;
        };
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
            .filter(|(_, count)| *count > 0)
            .map(|(reason, count)| RecallFusionReasonCount { reason, count })
            .collect(),
    }
}

pub fn finalize_recall_selection(
    admitted: Vec<RecallGatedCandidate>,
    boosts: &BTreeMap<MemoryIdentity, RecallCandidateBoosts>,
    policy: &RecallScoringPolicyV1,
    selection: RecallSelectionPolicy,
) -> RecallSelectionOutput {
    let mut counts = [0_u32; RecallDecisionReason::ALL.len()];
    let mut ranked = Vec::with_capacity(admitted.len());

    for mut gated in admitted {
        let applied = boosts
            .get(&gated.candidate.identity)
            .copied()
            .unwrap_or_default();
        let scope = applied.scope_millis.min(policy.scope_boost_cap_millis);
        let importance = applied
            .importance_millis
            .min(policy.final_relevance_cap_millis);
        let recency = applied
            .recency_millis
            .min(policy.final_relevance_cap_millis);
        gated.candidate.scope_boost_millis = scope;
        gated.candidate.final_relevance_millis = gated
            .base_relevance_millis
            .saturating_add(scope)
            .saturating_add(importance)
            .saturating_add(recency)
            .min(policy.final_relevance_cap_millis);
        ranked.push(gated.candidate);
    }

    debug_assert!(ranked
        .windows(2)
        .all(|pair| pair[0].identity != pair[1].identity));

    ranked.sort_by(|left, right| {
        right
            .final_relevance_millis
            .cmp(&left.final_relevance_millis)
            .then_with(|| right.base_relevance_millis.cmp(&left.base_relevance_millis))
            .then_with(|| left.identity.cmp(&right.identity))
    });

    let mut selected = Vec::with_capacity(selection.top_k.min(ranked.len()));
    let mut selected_chars = 0usize;
    for (index, candidate) in ranked.into_iter().enumerate() {
        if index >= selection.top_k {
            increment_reason(&mut counts, RecallDecisionReason::TopKExceeded);
            continue;
        }
        let cost = candidate
            .record
            .title
            .len()
            .saturating_add(candidate.record.content.len());
        if selected_chars.saturating_add(cost) > selection.char_budget {
            increment_reason(&mut counts, RecallDecisionReason::RetrievalBudgetExceeded);
            continue;
        }
        selected_chars = selected_chars.saturating_add(cost);
        increment_reason(&mut counts, RecallDecisionReason::Selected);
        selected.push(candidate);
    }

    RecallSelectionOutput {
        selected,
        reason_counts: RecallDecisionReason::ALL
            .into_iter()
            .zip(counts)
            .filter(|(_, count)| *count > 0)
            .map(|(reason, count)| RecallFusionReasonCount { reason, count })
            .collect(),
        selected_chars,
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
