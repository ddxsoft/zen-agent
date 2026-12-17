use std::collections::BTreeMap;

use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    build_recall_candidate_boosts, finalize_recall_selection, normalize_and_gate_recall_candidates,
    normalize_channel_score, normalized_candidates_to_outcome, RecallScoreNormalizer,
};
use zen_agent_domain::{
    MemoryId, MemoryIdentity, MemoryImportanceSignal, MemoryRecallQuery, MemoryRecord, MemoryScope,
    RecallCandidate, RecallChannel, RecallChannelScore, RecallDecisionReason,
    RecallFusionShadowReport, RecallScoringPolicyV1, RecallSelectionPolicy, SessionId,
};
use zen_agent_ports::AcceptedMemoryImportance;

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
        output.admitted[0].candidate.channel_scores.len(),
        1,
        "invalid channels must not become selected evidence"
    );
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

#[test]
fn finalize_applies_post_gate_scope_and_importance_boosts_with_stable_order() {
    let policy = RecallScoringPolicyV1::release_default();
    let normalizer = RecallScoreNormalizer::new(policy.clone()).expect("valid policy");
    let session_id = SessionId(Uuid::from_u128(77));
    let mut request = query(Some(500));
    request.session_id = Some(session_id.clone());
    request.scopes = vec![
        MemoryScope::Session,
        MemoryScope::Workspace,
        MemoryScope::User,
    ];
    let session = scoped_candidate(1, MemoryScope::Session, Some(session_id), 970, 3, 7);
    let workspace = scoped_candidate(2, MemoryScope::Workspace, None, 994, 3, 7);
    let user = scoped_candidate(3, MemoryScope::User, None, 996, 3, 7);
    let gated =
        normalize_and_gate_recall_candidates(&normalizer, &request, vec![user, workspace, session]);
    let annotations = vec![AcceptedMemoryImportance {
        memory_id: MemoryId(Uuid::from_u128(1)),
        scope: MemoryScope::Session,
        importance_signal: MemoryImportanceSignal::ExplicitUserEdict,
    }];
    let boosts =
        build_recall_candidate_boosts(&gated.admitted, &request, &[], &annotations, &policy);

    assert_eq!(
        boosts[&MemoryIdentity(MemoryId(Uuid::from_u128(1)))].scope_millis,
        30
    );
    assert_eq!(
        boosts[&MemoryIdentity(MemoryId(Uuid::from_u128(1)))].importance_millis,
        8
    );
    assert_eq!(
        boosts[&MemoryIdentity(MemoryId(Uuid::from_u128(2)))].scope_millis,
        6
    );
    assert_eq!(
        boosts[&MemoryIdentity(MemoryId(Uuid::from_u128(3)))].scope_millis,
        4
    );

    let output = finalize_recall_selection(
        gated.admitted,
        &boosts,
        &policy,
        RecallSelectionPolicy {
            top_k: 3,
            char_budget: 100,
        },
    );
    assert_eq!(
        output
            .selected
            .iter()
            .map(|item| item.identity.0 .0)
            .collect::<Vec<_>>(),
        vec![Uuid::from_u128(3), Uuid::from_u128(2), Uuid::from_u128(1)]
    );
    assert!(output
        .selected
        .iter()
        .all(|item| item.final_relevance_millis == 1_000));
}

#[test]
fn finalize_separates_top_k_and_budget_and_continues_after_large_item() {
    let policy = RecallScoringPolicyV1::release_default();
    let normalizer = RecallScoreNormalizer::new(policy.clone()).expect("valid policy");
    let request = query(None);
    let candidates = vec![
        scoped_candidate(1, MemoryScope::Workspace, None, 900, 10, 10),
        scoped_candidate(2, MemoryScope::Workspace, None, 800, 40, 40),
        scoped_candidate(3, MemoryScope::Workspace, None, 700, 2, 3),
        scoped_candidate(4, MemoryScope::Workspace, None, 600, 2, 3),
    ];
    let gated = normalize_and_gate_recall_candidates(&normalizer, &request, candidates);
    let output = finalize_recall_selection(
        gated.admitted,
        &BTreeMap::new(),
        &policy,
        RecallSelectionPolicy {
            top_k: 3,
            char_budget: 25,
        },
    );

    assert_eq!(
        output
            .selected
            .iter()
            .map(|item| item.identity.0 .0)
            .collect::<Vec<_>>(),
        vec![Uuid::from_u128(1), Uuid::from_u128(3)]
    );
    assert_eq!(output.selected_chars, 25);
    assert_eq!(
        reason_count(
            &output.reason_counts,
            RecallDecisionReason::RetrievalBudgetExceeded
        ),
        1
    );
    assert_eq!(
        reason_count(&output.reason_counts, RecallDecisionReason::TopKExceeded),
        1
    );
    assert_eq!(
        reason_count(&output.reason_counts, RecallDecisionReason::Selected),
        2
    );
}

#[test]
fn finalize_cannot_rescue_a_below_gate_candidate_with_hypothetical_boost() {
    let policy = RecallScoringPolicyV1::release_default();
    let normalizer = RecallScoreNormalizer::new(policy.clone()).expect("valid policy");
    let mut request = query(Some(500));
    let session_id = SessionId(Uuid::from_u128(77));
    request.session_id = Some(session_id.clone());
    let below = scoped_candidate(1, MemoryScope::Session, Some(session_id), 480, 1, 1);
    let gated = normalize_and_gate_recall_candidates(&normalizer, &request, vec![below]);
    assert!(gated.admitted.is_empty());
    let boosts = build_recall_candidate_boosts(&gated.admitted, &request, &[], &[], &policy);
    assert!(boosts.is_empty());
}

#[test]
fn finalize_adapts_selected_candidates_to_revision_two_legacy_outcome() {
    let policy = RecallScoringPolicyV1::release_default();
    let normalizer = RecallScoreNormalizer::new(policy.clone()).expect("valid policy");
    let mut channel_score = score(RecallChannel::Keyword, 700_000);
    channel_score.matched_terms = vec!["beta".to_owned(), "alpha".to_owned(), "beta".to_owned()];
    let gated = normalize_and_gate_recall_candidates(
        &normalizer,
        &query(None),
        vec![candidate(1, vec![channel_score])],
    );
    let selected = finalize_recall_selection(
        gated.admitted,
        &BTreeMap::new(),
        &policy,
        RecallSelectionPolicy {
            top_k: 1,
            char_budget: 100,
        },
    );
    let outcome = normalized_candidates_to_outcome(
        selected,
        &RecallFusionShadowReport {
            schema_revision: 1,
            channel_count: 1,
            raw_hit_count: 1,
            unique_identity_count: 1,
            merged_candidate_count: 1,
            reason_counts: Vec::new(),
            identity_set_digest: "digest".to_owned(),
            elapsed_micros: 0,
        },
    );

    assert_eq!(outcome.results.len(), 1);
    assert_eq!(
        outcome.diagnostics.adapter_path,
        zen_agent_domain::MemoryRecallAdapterPath::KeywordFallback
    );
    assert_eq!(outcome.results[0].score, 700);
    assert_eq!(outcome.results[0].matched_terms, vec!["alpha", "beta"]);
    let breakdown = outcome.results[0]
        .score_breakdown
        .as_ref()
        .expect("breakdown");
    assert_eq!(
        breakdown.scoring_version,
        zen_agent_domain::RECALL_SCORING_REVISION_V1
    );
    assert_eq!(breakdown.normalized_score_component, Some(700));
    assert_eq!(outcome.diagnostics.selected_count, 1);
}

fn score(channel: RecallChannel, native_score_micros: i64) -> RecallChannelScore {
    RecallChannelScore {
        channel,
        native_score_micros,
        score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
        matched_terms: Vec::new(),
        index_revision: (channel == RecallChannel::Vector).then_some(1),
        source_digest: None,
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

fn scoped_candidate(
    value: u128,
    scope: MemoryScope,
    session_id: Option<SessionId>,
    score_millis: i64,
    title_chars: usize,
    content_chars: usize,
) -> RecallCandidate {
    let identity = MemoryIdentity(MemoryId(Uuid::from_u128(value)));
    let title = "t".repeat(title_chars);
    let content = "c".repeat(content_chars);
    let mut record = match scope {
        MemoryScope::User => MemoryRecord::new_user(title, content, OffsetDateTime::UNIX_EPOCH),
        MemoryScope::Workspace => MemoryRecord::new_workspace(
            "default".to_owned(),
            title,
            content,
            OffsetDateTime::UNIX_EPOCH,
        ),
        MemoryScope::Session => MemoryRecord::new_session(
            "default".to_owned(),
            session_id.expect("session candidate needs session id"),
            None,
            title,
            content,
            OffsetDateTime::UNIX_EPOCH,
        ),
    };
    record.memory_id = identity.0.clone();
    RecallCandidate::unscored_shadow(
        identity,
        record,
        vec![score(RecallChannel::Keyword, score_millis * 1_000)],
    )
}

fn query(min_score: Option<u32>) -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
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
