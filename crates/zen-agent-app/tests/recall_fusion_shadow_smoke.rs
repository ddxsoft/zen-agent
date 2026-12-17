use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    merge_recall_fusion_shadow, RecallFusionShadowInput, RecallFusionShadowOutput,
};
use zen_agent_domain::{
    MemoryId, MemoryIdentity, MemoryRecallQuery, MemoryRecord, MemoryScope, RecallChannel,
    RecallChannelBatch, RecallChannelDegradedReason, RecallChannelHit, RecallChannelRequest,
    RecallChannelScore, RecallDecisionReason,
};

#[test]
fn recall_fusion_shadow_merges_non_adjacent_duplicates_and_uses_authoritative_payload() {
    let primary_identity = identity(1);
    let missing = identity(2);
    let output = merge_with_current_vectors(RecallFusionShadowInput {
        request: request(),
        batches: vec![
            batch(
                RecallChannel::Fts,
                vec![hit(primary_identity.clone(), RecallChannel::Fts, 10)],
            ),
            batch(
                RecallChannel::Keyword,
                vec![hit(missing, RecallChannel::Keyword, 20)],
            ),
            batch(
                RecallChannel::Vector,
                vec![hit(primary_identity.clone(), RecallChannel::Vector, 30)],
            ),
        ],
        authoritative_records: vec![record(primary_identity.clone(), "authoritative content")],
        authoritative_store_degraded: false,
    });

    assert_eq!(output.candidates.len(), 1);
    assert_eq!(output.candidates[0].identity, primary_identity);
    assert_eq!(output.candidates[0].record.content, "authoritative content");
    assert_eq!(output.candidates[0].channel_scores.len(), 2);
    assert_eq!(reason_count(&output, RecallDecisionReason::Selected), 1);
    assert_eq!(
        reason_count(&output, RecallDecisionReason::DuplicateMerged),
        1
    );
    assert_eq!(
        reason_count(&output, RecallDecisionReason::AuthoritativeRecordMissing),
        1
    );
}

#[test]
fn recall_fusion_shadow_drops_invalid_hits_and_degraded_authoritative_store() {
    let identity = identity(1);
    let mut mismatched = hit(identity.clone(), RecallChannel::Vector, 10);
    mismatched.score.score_revision = 0;
    let invalid = merge_with_current_vectors(RecallFusionShadowInput {
        request: request(),
        batches: vec![batch(RecallChannel::Fts, vec![mismatched])],
        authoritative_records: vec![record(identity.clone(), "content")],
        authoritative_store_degraded: false,
    });
    assert!(invalid.candidates.is_empty());
    assert_eq!(
        reason_count(&invalid, RecallDecisionReason::InvalidChannelScore),
        1
    );

    let degraded = merge_with_current_vectors(RecallFusionShadowInput {
        request: request(),
        batches: vec![batch(
            RecallChannel::Keyword,
            vec![hit(identity.clone(), RecallChannel::Keyword, 10)],
        )],
        authoritative_records: vec![record(identity, "content")],
        authoritative_store_degraded: true,
    });
    assert!(degraded.candidates.is_empty());
    assert_eq!(
        reason_count(&degraded, RecallDecisionReason::AuthoritativeStoreDegraded),
        1
    );
}

#[test]
fn recall_fusion_shadow_is_permutation_stable_and_sanitized() {
    let first = identity(1);
    let second = identity(2);
    let fts = batch(
        RecallChannel::Fts,
        vec![
            hit(second.clone(), RecallChannel::Fts, 15),
            hit(first.clone(), RecallChannel::Fts, 10),
        ],
    );
    let vector = batch(
        RecallChannel::Vector,
        vec![hit(first.clone(), RecallChannel::Vector, 20)],
    );
    let records = vec![
        record(first.clone(), "first"),
        record(second.clone(), "second"),
    ];
    let left = merge_with_current_vectors(RecallFusionShadowInput {
        request: request(),
        batches: vec![fts.clone(), vector.clone()],
        authoritative_records: records.clone(),
        authoritative_store_degraded: false,
    });
    let right = merge_with_current_vectors(RecallFusionShadowInput {
        request: request(),
        batches: vec![vector, fts],
        authoritative_records: records.into_iter().rev().collect(),
        authoritative_store_degraded: false,
    });
    assert_eq!(
        serde_json::to_value(&left.candidates).expect("serialize candidates"),
        serde_json::to_value(&right.candidates).expect("serialize candidates")
    );
    assert_eq!(
        serde_json::to_value(&left.report).expect("serialize report"),
        serde_json::to_value(&right.report).expect("serialize report")
    );
    let report = serde_json::to_value(&left.report).expect("serialize report");
    let rendered = report.to_string();
    for forbidden in ["authoritative content", "first", "second", "matched_terms"] {
        assert!(!rendered.contains(forbidden));
    }
}

#[test]
fn recall_fusion_shadow_handles_all_bounded_permutations_and_all_channels_degraded() {
    let channels = [
        RecallChannel::Fts,
        RecallChannel::Keyword,
        RecallChannel::Vector,
    ];
    for total in 1..=384usize {
        let identities = (0..total)
            .map(|index| identity(index as u128 + 1))
            .collect::<Vec<_>>();
        let records = identities
            .iter()
            .cloned()
            .map(|identity| record(identity, "authoritative"))
            .rev()
            .collect::<Vec<_>>();
        let batches = identities
            .chunks(128)
            .enumerate()
            .map(|(index, identities)| {
                let channel = channels[index];
                batch(
                    channel,
                    identities
                        .iter()
                        .rev()
                        .cloned()
                        .map(|identity| hit(identity, channel, 10))
                        .collect(),
                )
            })
            .collect();
        let output = merge_with_current_vectors(RecallFusionShadowInput {
            request: request(),
            batches,
            authoritative_records: records,
            authoritative_store_degraded: false,
        });
        assert_eq!(output.candidates.len(), total);
        assert!(output
            .candidates
            .windows(2)
            .all(|pair| pair[0].identity < pair[1].identity));
        assert!(output.candidates.iter().all(|candidate| {
            candidate.base_relevance_millis == 0
                && candidate.scope_boost_millis == 0
                && candidate.final_relevance_millis == 0
        }));
    }

    let degraded = merge_with_current_vectors(RecallFusionShadowInput {
        request: request(),
        batches: channels
            .into_iter()
            .map(|channel| RecallChannelBatch {
                channel,
                hits: Vec::new(),
                scanned_count: 0,
                truncated: false,
                degraded_reason: Some(RecallChannelDegradedReason::IoFailure),
            })
            .collect(),
        authoritative_records: Vec::new(),
        authoritative_store_degraded: false,
    });
    assert!(degraded.candidates.is_empty());
    assert_eq!(
        reason_count(&degraded, RecallDecisionReason::ChannelDegraded),
        3
    );
}

fn request() -> RecallChannelRequest {
    RecallChannelRequest::for_query(MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: "signal".to_owned(),
        limit: usize::MAX,
        char_budget: 1,
        min_score: Some(u32::MAX),
        now: OffsetDateTime::UNIX_EPOCH,
    })
}

fn identity(value: u128) -> MemoryIdentity {
    MemoryIdentity(MemoryId(Uuid::from_u128(value)))
}

fn record(identity: MemoryIdentity, content: &str) -> MemoryRecord {
    let mut record = MemoryRecord::new_workspace(
        "default".to_owned(),
        "authoritative title".to_owned(),
        content.to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    );
    record.memory_id = identity.0;
    record
}

fn hit(identity: MemoryIdentity, channel: RecallChannel, score: i64) -> RecallChannelHit {
    RecallChannelHit {
        identity,
        score: RecallChannelScore {
            channel,
            native_score_micros: score,
            score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
            matched_terms: vec!["signal".to_owned()],
            index_revision: (channel == RecallChannel::Vector).then_some(1),
            source_digest: None,
        },
    }
}

fn batch(channel: RecallChannel, hits: Vec<RecallChannelHit>) -> RecallChannelBatch {
    RecallChannelBatch {
        channel,
        scanned_count: hits.len() as u32,
        hits,
        truncated: false,
        degraded_reason: None,
    }
}

fn reason_count(output: &RecallFusionShadowOutput, reason: RecallDecisionReason) -> u32 {
    output
        .report
        .reason_counts
        .iter()
        .find(|count| count.reason == reason)
        .map(|count| count.count)
        .unwrap_or_default()
}

fn merge_with_current_vectors(mut input: RecallFusionShadowInput) -> RecallFusionShadowOutput {
    for batch in &mut input.batches {
        for hit in &mut batch.hits {
            if hit.score.channel == RecallChannel::Vector {
                if let Some(record) = input
                    .authoritative_records
                    .iter()
                    .find(|r| r.memory_id == hit.identity.0)
                {
                    hit.score.source_digest =
                        Some(zen_agent_domain::memory_vector_source_digest(record));
                }
            }
        }
    }
    merge_recall_fusion_shadow(input)
}

#[test]
fn v0201_changed_vector_source_preserves_independent_lexical_hit() {
    let id = identity(1);
    let old = record(id.clone(), "old source");
    let current = record(id.clone(), "new source");
    for digest in [
        None,
        Some(zen_agent_domain::memory_vector_source_digest(&old)),
    ] {
        let mut vector = hit(id.clone(), RecallChannel::Vector, 700_000);
        vector.score.source_digest = digest;
        let output = merge_recall_fusion_shadow(RecallFusionShadowInput {
            request: request(),
            batches: vec![
                batch(RecallChannel::Vector, vec![vector]),
                batch(
                    RecallChannel::Fts,
                    vec![hit(id.clone(), RecallChannel::Fts, 10)],
                ),
            ],
            authoritative_records: vec![current.clone()],
            authoritative_store_degraded: false,
        });
        assert_eq!(output.candidates.len(), 1);
        assert_eq!(output.candidates[0].channel_scores.len(), 1);
        assert_eq!(
            output.candidates[0].channel_scores[0].channel,
            RecallChannel::Fts
        );
        assert_eq!(
            reason_count(&output, RecallDecisionReason::VectorSourceChanged),
            1
        );
    }
}
