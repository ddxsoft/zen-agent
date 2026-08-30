use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    normalize_and_gate_recall_candidates, normalize_channel_score, RecallScoreNormalizer,
};
use zen_agent_domain::{
    MemoryId, MemoryIdentity, MemoryRecallQuery, MemoryRecord, MemoryScope, RecallCandidate,
    RecallChannel, RecallChannelScore, RecallDecisionReason, RecallScoringPolicyV1,
};

#[test]
fn normalizer_maps_all_channels_into_the_common_integer_domain() {
    let policy = RecallScoringPolicyV1::release_default();

    assert_eq!(
        normalize_channel_score(&score(RecallChannel::Keyword, 900_000), &policy),
        Ok(900)
    );
    assert_eq!(
        normalize_channel_score(&score(RecallChannel::Vector, 100_000), &policy),
        Ok(100)
    );
    assert_eq!(
        normalize_channel_score(&score(RecallChannel::Fts, 1_250_000), &policy),
        Ok(1_000)
    );
    assert_eq!(
        normalize_channel_score(&score(RecallChannel::Fts, 0), &policy),
        Ok(0)
    );

    let samples = [0, 1, 999, 1_000, 100_000, 999_999, 1_000_000, i64::MAX];
    for channel in [
        RecallChannel::Fts,
        RecallChannel::Keyword,
        RecallChannel::Vector,
    ] {
        let normalized = samples.map(|native| {
            normalize_channel_score(&score(channel, native), &policy).expect("valid score")
        });
        assert!(normalized.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(normalized.into_iter().all(|value| value <= 1_000));
    }
}

#[test]
fn normalizer_rejects_revision_mismatch() {
    let policy = RecallScoringPolicyV1::release_default();
    let mut mismatched = score(RecallChannel::Fts, 900_000);
    mismatched.score_revision += 1;

    assert_eq!(
        normalize_channel_score(&mismatched, &policy),
        Err(RecallDecisionReason::InvalidChannelScore)
    );
}

#[test]
fn base_gate_uses_max_channel_score_without_cross_channel_addition() {
    let normalizer =
        RecallScoreNormalizer::new(RecallScoringPolicyV1::release_default()).expect("valid policy");
    let candidate = candidate(
        1,
        vec![
            score(RecallChannel::Fts, 400_000),
            score(RecallChannel::Vector, 700_000),
        ],
    );

    let output =
        normalize_and_gate_recall_candidates(&normalizer, &query(Some(650)), vec![candidate]);

    assert_eq!(output.admitted.len(), 1);
    assert_eq!(output.admitted[0].base_relevance_millis, 700);
    assert_eq!(output.admitted[0].candidate.base_relevance_millis, 700);
    assert_eq!(output.admitted[0].candidate.final_relevance_millis, 700);
}

#[test]
fn base_gate_counts_each_invalid_score_and_each_rejected_candidate_once() {
    let normalizer =
        RecallScoreNormalizer::new(RecallScoringPolicyV1::release_default()).expect("valid policy");
    let below = candidate(1, vec![score(RecallChannel::Keyword, 599_000)]);
    let mut first_invalid = score(RecallChannel::Fts, 800_000);
    first_invalid.score_revision = 99;
    let mut second_invalid = score(RecallChannel::Vector, 700_000);
    second_invalid.native_score_micros = -1;
    let partially_valid = candidate(
        2,
        vec![
            first_invalid,
            second_invalid,
            score(RecallChannel::Keyword, 900_000),
        ],
    );

    let output = normalize_and_gate_recall_candidates(
        &normalizer,
        &query(Some(600)),
        vec![below, partially_valid],
    );

    assert_eq!(output.admitted.len(), 1);
    assert_eq!(
        reason_count(
            &output.reason_counts,
            RecallDecisionReason::BelowRelevanceGate
        ),
        1
    );
    assert_eq!(
        reason_count(
            &output.reason_counts,
            RecallDecisionReason::InvalidChannelScore
        ),
        2
    );
}

#[test]
fn gate_output_is_stable_across_candidate_and_channel_permutations() {
    let normalizer =
        RecallScoreNormalizer::new(RecallScoringPolicyV1::release_default()).expect("valid policy");
    let first_scores = vec![
        score(RecallChannel::Keyword, 700_000),
        score(RecallChannel::Fts, 600_000),
    ];
    let second_scores = vec![score(RecallChannel::Vector, 800_000)];

    let left = normalize_and_gate_recall_candidates(
        &normalizer,
        &query(None),
        vec![
            candidate(2, second_scores.clone()),
            candidate(1, first_scores.clone()),
        ],
    );
    let right = normalize_and_gate_recall_candidates(
        &normalizer,
        &query(None),
        vec![
            candidate(1, first_scores.into_iter().rev().collect()),
            candidate(2, second_scores),
        ],
    );

    assert_eq!(
        serde_json::to_value(left).expect("serialize left"),
        serde_json::to_value(right).expect("serialize right")
    );
}

fn score(channel: RecallChannel, native_score_micros: i64) -> RecallChannelScore {
    RecallChannelScore {
        channel,
        native_score_micros,
        score_revision: 1,
        matched_terms: Vec::new(),
        index_revision: (channel == RecallChannel::Vector).then_some(1),
    }
}

fn candidate(value: u128, channel_scores: Vec<RecallChannelScore>) -> RecallCandidate {
    let identity = MemoryIdentity(MemoryId(Uuid::from_u128(value)));
    RecallCandidate::unscored_shadow(
        identity.clone(),
        MemoryRecord::new_workspace(
            "default".to_owned(),
            format!("memory-{value}"),
            "content".to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        )
        .with_memory_id(identity.0.clone()),
        channel_scores,
    )
}

fn query(min_score: Option<u32>) -> MemoryRecallQuery {
    MemoryRecallQuery {
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        prompt: "signal".to_owned(),
        limit: 10,
        char_budget: 10_000,
        min_score,
        now: OffsetDateTime::UNIX_EPOCH,
    }
}

fn reason_count(
    counts: &[zen_agent_domain::RecallFusionReasonCount],
    reason: RecallDecisionReason,
) -> u32 {
    counts
        .iter()
        .find(|entry| entry.reason == reason)
        .map_or(0, |entry| entry.count)
}

trait WithMemoryId {
    fn with_memory_id(self, memory_id: MemoryId) -> Self;
}

impl WithMemoryId for MemoryRecord {
    fn with_memory_id(mut self, memory_id: MemoryId) -> Self {
        self.memory_id = memory_id;
        self
    }
}
