use std::collections::{BTreeMap, HashMap};

use zen_agent_domain::{
    MemoryIdentity, MemoryRecallOutcome, MemoryRecallQuery, MemoryRecallResult,
    MemoryRecallScoreBreakdown, MemoryScope, RecallCandidateBoosts, RecallGatedCandidate,
    RecallScoringPolicyV1,
};
use zen_agent_ports::{AcceptedMemoryImportance, CommittedMemoryImportance};

pub(crate) const MAX_IMPORTANCE_RERANK_CANDIDATES: usize = 64;

pub fn build_recall_candidate_boosts(
    admitted: &[RecallGatedCandidate],
    query: &MemoryRecallQuery,
    committed_tags: &[CommittedMemoryImportance],
    legacy_annotations: &[AcceptedMemoryImportance],
    policy: &RecallScoringPolicyV1,
) -> BTreeMap<MemoryIdentity, RecallCandidateBoosts> {
    let committed_by_memory_id = committed_tags
        .iter()
        .fold(HashMap::new(), |mut tags, item| {
            tags.entry(item.memory_id.clone()).or_insert(item.tag);
            tags
        });
    let legacy_by_memory_id =
        legacy_annotations
            .iter()
            .fold(HashMap::new(), |mut annotations, item| {
                annotations
                    .entry(item.memory_id.clone())
                    .or_insert(item.importance_signal);
                annotations
            });

    admitted
        .iter()
        .map(|item| {
            let candidate = &item.candidate;
            let scope_millis = match candidate.record.scope {
                MemoryScope::Session
                    if candidate.record.session_id.as_ref() == query.session_id.as_ref() =>
                {
                    30
                }
                MemoryScope::Workspace => 6,
                MemoryScope::User => 4,
                MemoryScope::Session => 0,
            }
            .min(policy.scope_boost_cap_millis);
            let importance_millis = committed_by_memory_id
                .get(&candidate.record.memory_id)
                .map(|tag| tag.recall_boost())
                .or_else(|| {
                    legacy_by_memory_id
                        .get(&candidate.record.memory_id)
                        .map(|signal| signal.recall_boost())
                })
                .unwrap_or_default()
                .min(u32::from(policy.final_relevance_cap_millis))
                as u16;
            (
                candidate.identity.clone(),
                RecallCandidateBoosts {
                    scope_millis,
                    importance_millis,
                    recency_millis: 0,
                },
            )
        })
        .collect()
}

pub(crate) fn apply_importance_rerank(
    mut outcome: MemoryRecallOutcome,
    committed_tags: &[CommittedMemoryImportance],
    legacy_annotations: &[AcceptedMemoryImportance],
    limit: usize,
) -> MemoryRecallOutcome {
    let mut committed_by_memory_id = HashMap::new();
    for tag in committed_tags {
        committed_by_memory_id
            .entry(tag.memory_id.clone())
            .or_insert(tag.tag);
    }

    let mut legacy_by_memory_id = HashMap::new();
    for annotation in legacy_annotations {
        legacy_by_memory_id
            .entry(annotation.memory_id.clone())
            .or_insert(annotation.importance_signal);
    }

    for result in &mut outcome.results {
        let boost = if let Some(tag) = committed_by_memory_id
            .get(&result.record.memory_id)
            .copied()
        {
            tag.recall_boost()
        } else if let Some(signal) = legacy_by_memory_id.get(&result.record.memory_id).copied() {
            signal.recall_boost()
        } else {
            continue;
        };
        match result.score_breakdown.as_mut() {
            Some(breakdown) if breakdown.importance_boost == 0 => {
                breakdown.importance_boost = boost;
                result.score = result.score.saturating_add(boost);
            }
            Some(_) => {}
            None => {
                let original_score = result.score;
                result.score = original_score.saturating_add(boost);
                result.score_breakdown = Some(MemoryRecallScoreBreakdown {
                    scoring_version: 1,
                    title_exact: 0,
                    title_partial: 0,
                    content_term: 0,
                    scope_boost: 0,
                    importance_boost: boost,
                    recency_boost: 0,
                    fts_rank_component: None,
                    vector_score_component: None,
                    normalized_score_component: Some(original_score),
                    adapter_path: outcome.diagnostics.adapter_path,
                });
            }
        }
    }

    outcome.results.sort_by(recall_result_order);
    outcome.results.truncate(limit);
    outcome
}

fn recall_result_order(
    left: &MemoryRecallResult,
    right: &MemoryRecallResult,
) -> std::cmp::Ordering {
    right
        .score
        .cmp(&left.score)
        .then_with(|| {
            memory_scope_rank(&right.record.scope).cmp(&memory_scope_rank(&left.record.scope))
        })
        .then_with(|| right.record.updated_at.cmp(&left.record.updated_at))
        .then_with(|| left.record.memory_id.0.cmp(&right.record.memory_id.0))
}

fn memory_scope_rank(scope: &MemoryScope) -> i64 {
    match scope {
        MemoryScope::Session => 3,
        MemoryScope::Workspace => 2,
        MemoryScope::User => 1,
    }
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        MemoryId, MemoryImportanceSignal, MemoryImportanceSource, MemoryImportanceTag,
        MemoryRecallAdapterPath, MemoryRecallDiagnostics, MemoryRecallOutcome, MemoryRecallReason,
        MemoryRecallResult, MemoryRecallScoreBreakdown, MemoryRecord, MemoryScope,
    };
    use zen_agent_ports::{AcceptedMemoryImportance, CommittedMemoryImportance};

    use super::{apply_importance_rerank, MAX_IMPORTANCE_RERANK_CANDIDATES};

    #[test]
    fn importance_boost_reranks_only_admitted_recall_results() {
        let low = recall_result(
            MemoryScope::Workspace,
            "00000000-0000-0000-0000-000000000001",
            10,
            10,
            0,
        );
        let high = recall_result(
            MemoryScope::Workspace,
            "00000000-0000-0000-0000-000000000002",
            13,
            13,
            0,
        );
        let unmatched = MemoryId(Uuid::from_u128(99));
        let outcome = recall_outcome(vec![high.clone(), low.clone()], 2);

        let boosted = apply_importance_rerank(
            outcome,
            &[],
            &[
                AcceptedMemoryImportance {
                    memory_id: low.record.memory_id.clone(),
                    scope: MemoryScope::Workspace,
                    importance_signal: MemoryImportanceSignal::ExplicitUserEdict,
                },
                AcceptedMemoryImportance {
                    memory_id: unmatched,
                    scope: MemoryScope::Workspace,
                    importance_signal: MemoryImportanceSignal::RepeatedToolFailure,
                },
            ],
            1,
        );

        assert_eq!(boosted.results.len(), 1);
        assert_eq!(boosted.results[0].record.memory_id, low.record.memory_id);
        assert_eq!(boosted.results[0].score, 18);
        let breakdown = boosted.results[0].score_breakdown.as_ref().unwrap();
        assert_eq!(breakdown.importance_boost, 8);
        assert_eq!(score_sum(breakdown), boosted.results[0].score);
        assert_eq!(boosted.diagnostics.post_min_score_count, 2);
    }

    #[test]
    fn importance_rerank_keeps_first_annotation_and_stable_ordering() {
        let first = recall_result(
            MemoryScope::User,
            "00000000-0000-0000-0000-000000000001",
            10,
            6,
            4,
        );
        let second = recall_result(
            MemoryScope::Workspace,
            "00000000-0000-0000-0000-000000000002",
            10,
            4,
            6,
        );
        let outcome = recall_outcome(vec![first.clone(), second.clone()], 2);

        let boosted = apply_importance_rerank(
            outcome,
            &[],
            &[
                AcceptedMemoryImportance {
                    memory_id: first.record.memory_id.clone(),
                    scope: MemoryScope::User,
                    importance_signal: MemoryImportanceSignal::StableWorkspaceDecision,
                },
                AcceptedMemoryImportance {
                    memory_id: first.record.memory_id.clone(),
                    scope: MemoryScope::User,
                    importance_signal: MemoryImportanceSignal::ExplicitUserEdict,
                },
            ],
            2,
        );

        assert_eq!(boosted.results[0].record.memory_id, first.record.memory_id);
        assert_eq!(
            boosted.results[0]
                .score_breakdown
                .as_ref()
                .unwrap()
                .importance_boost,
            4
        );
        assert_eq!(boosted.results[1].record.memory_id, second.record.memory_id);
        assert_eq!(MAX_IMPORTANCE_RERANK_CANDIDATES, 64);
    }

    #[test]
    fn committed_tag_takes_precedence_over_legacy_signal_boost() {
        let memory = recall_result(
            MemoryScope::Workspace,
            "00000000-0000-0000-0000-000000000001",
            10,
            4,
            6,
        );
        let outcome = recall_outcome(vec![memory.clone()], 1);

        let boosted = apply_importance_rerank(
            outcome,
            &[CommittedMemoryImportance {
                memory_id: memory.record.memory_id.clone(),
                scope: MemoryScope::Workspace,
                tag: MemoryImportanceTag::Low,
                source: MemoryImportanceSource::HeuristicExtract,
            }],
            &[AcceptedMemoryImportance {
                memory_id: memory.record.memory_id.clone(),
                scope: MemoryScope::Workspace,
                importance_signal: MemoryImportanceSignal::ExplicitUserEdict,
            }],
            1,
        );

        let breakdown = boosted.results[0].score_breakdown.as_ref().unwrap();
        assert_eq!(breakdown.importance_boost, 4);
        assert_eq!(boosted.results[0].score, 14);
    }

    #[test]
    fn legacy_signal_only_still_matches_v0_8_4_boost() {
        let memory = recall_result(
            MemoryScope::Workspace,
            "00000000-0000-0000-0000-000000000001",
            10,
            4,
            6,
        );
        let outcome = recall_outcome(vec![memory.clone()], 1);

        let boosted = apply_importance_rerank(
            outcome,
            &[],
            &[AcceptedMemoryImportance {
                memory_id: memory.record.memory_id.clone(),
                scope: MemoryScope::Workspace,
                importance_signal: MemoryImportanceSignal::ExplicitUserEdict,
            }],
            1,
        );

        assert_eq!(
            boosted.results[0]
                .score_breakdown
                .as_ref()
                .unwrap()
                .importance_boost,
            8
        );
    }

    #[test]
    fn v0201_importance_preserves_vector_base_and_is_idempotent() {
        for with_breakdown in [true, false] {
            let mut memory = recall_result(
                MemoryScope::Workspace,
                "00000000-0000-0000-0000-000000000001",
                700,
                0,
                0,
            );
            if with_breakdown {
                let b = memory.score_breakdown.as_mut().unwrap();
                b.vector_score_component = Some(700);
                b.normalized_score_component = Some(700);
            } else {
                memory.score_breakdown = None;
            }
            let annotations = [AcceptedMemoryImportance {
                memory_id: memory.record.memory_id.clone(),
                scope: MemoryScope::Workspace,
                importance_signal: MemoryImportanceSignal::StableWorkspaceDecision,
            }];
            let first =
                apply_importance_rerank(recall_outcome(vec![memory], 1), &[], &annotations, 1);
            assert_eq!(first.results[0].score, 704);
            let second = apply_importance_rerank(first, &[], &annotations, 1);
            assert_eq!(second.results[0].score, 704);
        }
    }

    fn recall_outcome(
        results: Vec<MemoryRecallResult>,
        post_min_score_count: u32,
    ) -> MemoryRecallOutcome {
        MemoryRecallOutcome {
            diagnostics: MemoryRecallDiagnostics {
                active_channels: Vec::new(),
                execution_status: None,
                adapter_path: MemoryRecallAdapterPath::KeywordFallback,
                candidate_count: results.len() as u32,
                scored_count: results.len() as u32,
                post_min_score_count,
                selected_count: 0,
                zero_match_bucket: None,
                degraded_reason: None,
            },
            results,
        }
    }

    fn recall_result(
        scope: MemoryScope,
        memory_id: &str,
        score: u32,
        content_term: u32,
        scope_boost: u32,
    ) -> MemoryRecallResult {
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut record = match scope {
            MemoryScope::User => MemoryRecord::new_user(
                format!("memory {memory_id}"),
                "concise plans".to_owned(),
                now,
            ),
            MemoryScope::Workspace => MemoryRecord::new_workspace(
                "workspace-1".to_owned(),
                format!("memory {memory_id}"),
                "concise plans".to_owned(),
                now,
            ),
            MemoryScope::Session => MemoryRecord::new_session(
                "workspace-1".to_owned(),
                zen_agent_domain::SessionId(Uuid::nil()),
                None,
                format!("memory {memory_id}"),
                "concise plans".to_owned(),
                now,
            ),
        };
        record.memory_id = MemoryId(Uuid::parse_str(memory_id).unwrap());
        MemoryRecallResult {
            record,
            score,
            reason: MemoryRecallReason::ContentTermMatch,
            matched_terms: vec!["concise".to_owned()],
            degraded_reason: None,
            score_breakdown: Some(MemoryRecallScoreBreakdown {
                scoring_version: 1,
                title_exact: 0,
                title_partial: 0,
                content_term,
                scope_boost,
                importance_boost: 0,
                recency_boost: 0,
                fts_rank_component: None,
                vector_score_component: None,
                normalized_score_component: None,
                adapter_path: MemoryRecallAdapterPath::KeywordFallback,
            }),
        }
    }

    fn score_sum(breakdown: &MemoryRecallScoreBreakdown) -> u32 {
        breakdown
            .title_exact
            .saturating_add(breakdown.title_partial)
            .saturating_add(breakdown.content_term)
            .saturating_add(breakdown.scope_boost)
            .saturating_add(breakdown.importance_boost)
            .saturating_add(breakdown.recency_boost)
            .saturating_add(breakdown.fts_rank_component.unwrap_or_default())
            .saturating_add(breakdown.vector_score_component.unwrap_or_default())
            .saturating_add(breakdown.normalized_score_component.unwrap_or_default())
    }
}
