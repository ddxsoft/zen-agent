use std::{collections::BTreeMap, time::Instant};

use sha2::{Digest, Sha256};
use zen_agent_domain::{
    MemoryIdentity, MemoryRecallOutcome, MemoryRecallQuery, MemoryRecord, RecallCandidate,
    RecallChannel, RecallChannelBatch, RecallChannelDegradedReason, RecallChannelRequest,
    RecallChannelScore, RecallDecisionReason, RecallFusionReasonCount, RecallFusionShadowReport,
    RECALL_FUSION_SHADOW_SCHEMA_REVISION,
};
use zen_agent_ports::{MemoryStorePort, MemoryVectorIndexPort};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecallFusionShadowInput {
    pub request: RecallChannelRequest,
    pub batches: Vec<RecallChannelBatch>,
    pub authoritative_records: Vec<MemoryRecord>,
    pub authoritative_store_degraded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecallFusionShadowOutput {
    pub authorization_denied: bool,
    pub candidates: Vec<RecallCandidate>,
    pub report: RecallFusionShadowReport,
    pub channel_batches: Vec<RecallChannelBatch>,
    pub authoritative_store_degraded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecallFusionShadowExecution {
    pub production: MemoryRecallOutcome,
    pub shadow: RecallFusionShadowOutput,
}

pub async fn execute_recall_fusion_shadow(
    memory_store: &dyn MemoryStorePort,
    vector_store: Option<&dyn MemoryVectorIndexPort>,
    query: MemoryRecallQuery,
    include_vector: bool,
    production: MemoryRecallOutcome,
    context: &zen_agent_domain::MemoryVectorQueryContext,
) -> RecallFusionShadowExecution {
    let shadow =
        execute_recall_fusion(memory_store, vector_store, query, include_vector, context).await;
    RecallFusionShadowExecution { production, shadow }
}

/// Executes each enabled raw recall channel once and resolves the resulting
/// identities once against the authoritative memory store.
pub async fn execute_recall_fusion(
    memory_store: &dyn MemoryStorePort,
    vector_store: Option<&dyn MemoryVectorIndexPort>,
    query: MemoryRecallQuery,
    include_vector: bool,
    context: &zen_agent_domain::MemoryVectorQueryContext,
) -> RecallFusionShadowOutput {
    let started = Instant::now();
    let request = RecallChannelRequest::for_query(query.clone());
    let (fts, keyword, vector) = tokio::join!(
        bounded_channel(
            RecallChannel::Fts,
            memory_store.load_fts_recall_channel(request.clone())
        ),
        bounded_channel(
            RecallChannel::Keyword,
            memory_store.load_keyword_recall_channel(request.clone())
        ),
        async {
            if include_vector {
                match vector_store {
                    Some(store) => Some(
                        bounded_channel(
                            RecallChannel::Vector,
                            store.load_vector_recall_channel(request.clone(), context),
                        )
                        .await,
                    ),
                    None => None,
                }
            } else {
                None
            }
        }
    );
    let authorization_denied = [&fts, &keyword]
        .into_iter()
        .chain(vector.iter())
        .any(|result| result.as_ref().err().is_some_and(is_denied));
    let mut batches = vec![
        channel_result_or_degraded(RecallChannel::Fts, fts),
        channel_result_or_degraded(RecallChannel::Keyword, keyword),
    ];
    if let Some(vector) = vector {
        batches.push(channel_result_or_degraded(RecallChannel::Vector, vector));
    }
    let mut identities = batches
        .iter()
        .flat_map(|batch| batch.hits.iter().map(|hit| hit.identity.clone()))
        .collect::<Vec<_>>();
    identities.sort();
    identities.dedup();
    if authorization_denied {
        for batch in &mut batches {
            batch.hits.clear();
        }
    }
    let resolution = if authorization_denied {
        Ok(Vec::new())
    } else {
        tokio::time::timeout(
            super::recall_execution::OPTIONAL_RECALL_TIMEOUT,
            memory_store.resolve_recall_records(&query, &identities),
        )
        .await
        .unwrap_or_else(|_| Err(anyhow::anyhow!("authoritative recall timed out")))
    };
    let authorization_denied =
        authorization_denied || resolution.as_ref().err().is_some_and(is_denied);
    if authorization_denied {
        for batch in &mut batches {
            batch.hits.clear();
        }
    }
    let (authoritative_records, authoritative_store_degraded) = resolution
        .map(|records| (records, false))
        .unwrap_or_else(|_| (Vec::new(), true));
    let mut shadow = merge_recall_fusion_shadow(RecallFusionShadowInput {
        request,
        batches,
        authoritative_records,
        authoritative_store_degraded,
    });
    shadow.report.elapsed_micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    shadow.authorization_denied = authorization_denied;
    shadow
}

pub fn merge_recall_fusion_shadow(input: RecallFusionShadowInput) -> RecallFusionShadowOutput {
    let channel_batches = input.batches.clone();
    let channel_count = saturating_u32(input.batches.len());
    let raw_hit_count = input.batches.iter().fold(0u32, |count, batch| {
        count.saturating_add(saturating_u32(batch.hits.len()))
    });
    let mut reasons = BTreeMap::<RecallDecisionReason, u32>::new();
    let mut scores = BTreeMap::<MemoryIdentity, BTreeMap<RecallChannel, RecallChannelScore>>::new();

    for batch in input.batches {
        if batch
            .degraded_reason
            .is_some_and(|r| r != RecallChannelDegradedReason::FtsDisabled)
        {
            increment_reason(&mut reasons, RecallDecisionReason::ChannelDegraded, 1);
        }
        if batch.validate_for(&input.request, batch.channel).is_err() {
            increment_reason(
                &mut reasons,
                RecallDecisionReason::InvalidChannelScore,
                saturating_u32(batch.hits.len()),
            );
            continue;
        }
        for hit in batch.hits {
            if hit.score.channel != batch.channel || hit.score.validate().is_err() {
                increment_reason(&mut reasons, RecallDecisionReason::InvalidChannelScore, 1);
                continue;
            }
            if scores.contains_key(&hit.identity) {
                increment_reason(&mut reasons, RecallDecisionReason::DuplicateMerged, 1);
            }
            let channel_scores = scores.entry(hit.identity).or_default();
            match channel_scores.entry(batch.channel) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(hit.score);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if score_preference(&hit.score, entry.get()).is_gt() {
                        entry.insert(hit.score);
                    }
                }
            }
        }
    }

    let unique_identity_count = saturating_u32(scores.len());
    let mut records = BTreeMap::<MemoryIdentity, MemoryRecord>::new();
    for record in input.authoritative_records {
        if !zen_agent_domain::external_scope_matches(
            record.external_scope.as_deref(),
            input.request.query.external_scope.as_deref(),
        ) {
            continue;
        }
        let identity = MemoryIdentity(record.memory_id.clone());
        records
            .entry(identity)
            .and_modify(|existing| {
                if authoritative_record_key(&record) < authoritative_record_key(existing) {
                    *existing = record.clone();
                }
            })
            .or_insert(record);
    }

    let mut candidates = Vec::new();
    for (identity, mut channel_scores) in scores {
        if input.authoritative_store_degraded {
            increment_reason(
                &mut reasons,
                RecallDecisionReason::AuthoritativeStoreDegraded,
                1,
            );
            continue;
        }
        let Some(record) = records.remove(&identity) else {
            increment_reason(
                &mut reasons,
                RecallDecisionReason::AuthoritativeRecordMissing,
                1,
            );
            continue;
        };
        if record.validate().is_err() || record.memory_id != identity.0 {
            increment_reason(
                &mut reasons,
                RecallDecisionReason::AuthoritativeRecordMissing,
                1,
            );
            continue;
        }
        if channel_scores
            .get(&RecallChannel::Vector)
            .is_some_and(|score| {
                score.source_digest.as_deref()
                    != Some(zen_agent_domain::memory_vector_source_digest(&record).as_str())
            })
        {
            channel_scores.remove(&RecallChannel::Vector);
            increment_reason(&mut reasons, RecallDecisionReason::VectorSourceChanged, 1);
        }
        if channel_scores.is_empty() {
            continue;
        }
        candidates.push(RecallCandidate::unscored_shadow(
            identity,
            record,
            channel_scores.into_values().collect(),
        ));
        increment_reason(&mut reasons, RecallDecisionReason::Selected, 1);
    }

    let identity_set_digest = sha256_hex(
        candidates
            .iter()
            .map(|candidate| candidate.identity.0 .0.to_string())
            .collect::<Vec<_>>()
            .join("\n")
            .as_bytes(),
    );
    let reason_counts = RecallDecisionReason::ALL
        .into_iter()
        .map(|reason| RecallFusionReasonCount {
            reason,
            count: reasons.get(&reason).copied().unwrap_or_default(),
        })
        .collect();
    RecallFusionShadowOutput {
        authorization_denied: false,
        channel_batches,
        authoritative_store_degraded: input.authoritative_store_degraded,
        report: RecallFusionShadowReport {
            schema_revision: RECALL_FUSION_SHADOW_SCHEMA_REVISION,
            channel_count,
            raw_hit_count,
            unique_identity_count,
            merged_candidate_count: saturating_u32(candidates.len()),
            reason_counts,
            identity_set_digest,
            elapsed_micros: 0,
        },
        candidates,
    }
}

fn is_denied(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.to_string().contains(".denied") || cause.to_string().contains("scope_mismatch")
    })
}

fn score_preference(left: &RecallChannelScore, right: &RecallChannelScore) -> std::cmp::Ordering {
    left.native_score_micros
        .cmp(&right.native_score_micros)
        .then_with(|| left.score_revision.cmp(&right.score_revision))
        .then_with(|| left.index_revision.cmp(&right.index_revision))
        .then_with(|| left.matched_terms.cmp(&right.matched_terms))
}

async fn bounded_channel(
    channel: RecallChannel,
    future: impl std::future::Future<Output = anyhow::Result<RecallChannelBatch>>,
) -> anyhow::Result<RecallChannelBatch> {
    tokio::time::timeout(super::recall_execution::OPTIONAL_RECALL_TIMEOUT, future)
        .await
        .unwrap_or_else(|_| {
            Ok(RecallChannelBatch {
                channel,
                hits: Vec::new(),
                scanned_count: 0,
                truncated: false,
                degraded_reason: Some(RecallChannelDegradedReason::IoTimeout),
            })
        })
}

fn channel_result_or_degraded(
    channel: RecallChannel,
    result: anyhow::Result<RecallChannelBatch>,
) -> RecallChannelBatch {
    result.unwrap_or_else(|_| RecallChannelBatch {
        channel,
        hits: Vec::new(),
        scanned_count: 0,
        truncated: false,
        degraded_reason: Some(RecallChannelDegradedReason::IoFailure),
    })
}

fn authoritative_record_key(record: &MemoryRecord) -> String {
    serde_json::to_string(record).unwrap_or_default()
}

fn increment_reason(
    reasons: &mut BTreeMap<RecallDecisionReason, u32>,
    reason: RecallDecisionReason,
    count: u32,
) {
    let current = reasons.entry(reason).or_default();
    *current = current.saturating_add(count);
}

fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
