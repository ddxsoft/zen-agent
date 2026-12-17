use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    MemoryId, MemoryIdentity, MemoryRecallQuery, MemoryRecord, MemoryScope, RecallCandidate,
    RecallChannel, RecallChannelBatch, RecallChannelHit, RecallChannelRequest, RecallChannelScore,
    RecallDecisionReason,
};

#[test]
fn raw_hit_limit_is_saturating_and_bounded() {
    assert_eq!(
        RecallChannelRequest::for_query(query_with_limit(1)).hit_limit,
        32
    );
    assert_eq!(
        RecallChannelRequest::for_query(query_with_limit(20)).hit_limit,
        80
    );
    assert_eq!(
        RecallChannelRequest::for_query(query_with_limit(usize::MAX)).hit_limit,
        128
    );
}

#[test]
fn decision_reasons_are_canonical_and_complete() {
    let names = RecallDecisionReason::ALL.map(RecallDecisionReason::as_str);
    assert_eq!(
        names,
        [
            "vector_source_changed",
            "selected",
            "duplicate_merged",
            "below_relevance_gate",
            "top_k_exceeded",
            "retrieval_budget_exceeded",
            "planner_budget_exceeded",
            "channel_degraded",
            "invalid_channel_score",
            "authoritative_record_missing",
            "authoritative_store_degraded",
            "knowledge_identity_conflict",
            "knowledge_content_alias",
        ]
    );
}

#[test]
fn channel_score_validation_rejects_invalid_phase_evidence() {
    let mut score = fts_score(10);
    score.score_revision = 0;
    assert!(score.validate().is_err());

    let mut score = fts_score(10);
    score.native_score_micros = -1;
    assert!(score.validate().is_err());

    let mut score = vector_score(10, 1);
    score.index_revision = Some(0);
    assert!(score.validate().is_err());

    let mut score = fts_score(10);
    score.matched_terms = vec!["x".repeat(129)];
    assert!(score.validate().is_err());
}

#[test]
fn batch_validation_enforces_request_bound_and_channel() {
    let request = RecallChannelRequest::for_query(query_with_limit(1));
    let oversized = RecallChannelBatch {
        channel: RecallChannel::Fts,
        hits: (0..33)
            .map(|value| hit(value, RecallChannel::Fts))
            .collect(),
        scanned_count: 33,
        truncated: true,
        degraded_reason: None,
    };
    assert!(oversized
        .validate_for(&request, RecallChannel::Fts)
        .is_err());

    let wrong_channel = RecallChannelBatch {
        channel: RecallChannel::Keyword,
        hits: vec![hit(1, RecallChannel::Keyword)],
        scanned_count: 1,
        truncated: false,
        degraded_reason: None,
    };
    assert!(wrong_channel
        .validate_for(&request, RecallChannel::Fts)
        .is_err());
}

#[test]
fn raw_channel_hit_serialization_has_no_authoritative_payload() {
    let rendered = serde_json::to_value(hit(1, RecallChannel::Fts)).expect("serialize hit");
    let object = rendered.as_object().expect("hit object");
    for forbidden in ["title", "content", "record", "payload"] {
        assert!(!object.contains_key(forbidden));
    }
}

#[test]
fn unscored_shadow_candidate_is_deterministic_and_phase_separated() {
    let identity = MemoryIdentity(MemoryId(Uuid::from_u128(7)));
    let record = workspace_record(identity.0.clone());
    let candidate = RecallCandidate::unscored_shadow(
        identity.clone(),
        record.clone(),
        vec![vector_score(20, 2), fts_score(10), vector_score(20, 1)],
    );

    assert_eq!(candidate.identity, identity);
    assert_eq!(candidate.record, record);
    assert_eq!(candidate.base_relevance_millis, 0);
    assert_eq!(candidate.scope_boost_millis, 0);
    assert_eq!(candidate.final_relevance_millis, 0);
    assert_eq!(candidate.channel_scores[0].channel, RecallChannel::Fts);
    assert_eq!(candidate.channel_scores[1].index_revision, Some(1));
    assert_eq!(candidate.channel_scores[2].index_revision, Some(2));
}

fn query_with_limit(limit: usize) -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: "release".to_owned(),
        limit,
        char_budget: 1_024,
        min_score: Some(1),
        now: OffsetDateTime::UNIX_EPOCH,
    }
}

fn hit(value: u128, channel: RecallChannel) -> RecallChannelHit {
    let score = match channel {
        RecallChannel::Vector => vector_score(10, 1),
        RecallChannel::Fts | RecallChannel::Keyword => RecallChannelScore {
            channel,
            ..fts_score(10)
        },
    };
    RecallChannelHit {
        identity: MemoryIdentity(MemoryId(Uuid::from_u128(value + 1))),
        score,
    }
}

fn fts_score(native_score_micros: i64) -> RecallChannelScore {
    RecallChannelScore {
        channel: RecallChannel::Fts,
        native_score_micros,
        score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
        matched_terms: vec!["release".to_owned()],
        index_revision: None,
        source_digest: None,
    }
}

fn vector_score(native_score_micros: i64, index_revision: u64) -> RecallChannelScore {
    RecallChannelScore {
        channel: RecallChannel::Vector,
        native_score_micros,
        score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
        matched_terms: Vec::new(),
        index_revision: Some(index_revision),
        source_digest: None,
    }
}

fn workspace_record(memory_id: MemoryId) -> MemoryRecord {
    let mut record = MemoryRecord::new_workspace(
        "default".to_owned(),
        "Release".to_owned(),
        "Authoritative content".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    );
    record.memory_id = memory_id;
    record
}
