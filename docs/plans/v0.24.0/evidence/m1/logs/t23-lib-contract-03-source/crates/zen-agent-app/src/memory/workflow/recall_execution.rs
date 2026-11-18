use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
pub(crate) use zen_agent_domain::MemoryRecallExecutionStatus;
use zen_agent_domain::{
    MemoryRecallOutcome, RecallChannel, RecallEvidence, RecallEvidenceOrigin,
    RecallFusionReasonCount, RecallFusionShadowReport, RecallGateOutput, RecallSelectionOutput,
};

#[derive(Clone, Copy)]
pub(crate) enum RecallPresentation {
    Prompt,
    ModelExcerpt,
}

#[cfg(test)]
pub(crate) mod selection_probe {
    use std::{
        collections::{HashMap, HashSet},
        sync::{Mutex, OnceLock},
    };
    use zen_agent_domain::MemoryId;
    fn counts() -> &'static Mutex<HashMap<uuid::Uuid, u32>> {
        static COUNTS: OnceLock<Mutex<HashMap<uuid::Uuid, u32>>> = OnceLock::new();
        COUNTS.get_or_init(|| Mutex::new(HashMap::new()))
    }
    pub(crate) struct Watch(uuid::Uuid);
    pub(crate) fn watch(id: &MemoryId) -> Watch {
        counts().lock().unwrap().insert(id.0, 0);
        Watch(id.0)
    }
    impl Watch {
        pub(crate) fn calls(&self) -> u32 {
            *counts().lock().unwrap().get(&self.0).unwrap()
        }
    }
    impl Drop for Watch {
        fn drop(&mut self) {
            counts().lock().unwrap().remove(&self.0);
        }
    }
    pub(crate) fn record<'a>(ids: impl IntoIterator<Item = &'a MemoryId>) {
        let ids = ids.into_iter().map(|id| id.0).collect::<HashSet<_>>();
        let mut values = counts().lock().unwrap();
        for id in ids {
            if let Some(n) = values.get_mut(&id) {
                *n += 1;
            }
        }
    }
}
impl RecallPresentation {
    pub(crate) fn selection_char_budget(self, requested: usize) -> usize {
        match self {
            Self::Prompt => requested,
            // The model projection owns the whole serialized payload budget.
            Self::ModelExcerpt => usize::MAX,
        }
    }
}

pub(crate) struct MemoryRecallExecution {
    pub outcome: MemoryRecallOutcome,
    pub runtime: crate::app::recall_rollout::RecallRuntimeDecision,
    pub vector_gate: MemoryVectorGateStatus,
    pub active_channels: Vec<RecallChannel>,
    pub status: MemoryRecallExecutionStatus,
    pub fusion: Option<RecallFusionShadowReport>,
    pub gate: Option<RecallGateOutput>,
    pub selection: Option<RecallSelectionOutput>,
    pub legacy_budget_excluded: u32,
    pub score_revision: u16,
    pub shadow: Option<MemoryRecallShadowDiff>,
    pub note: Option<String>,
    pub vector_candidate_count: Option<u32>,
    pub vector_selected_count: Option<u32>,
}

impl MemoryRecallExecution {
    pub fn evidence(&self) -> RecallEvidence {
        let mut counts = std::collections::BTreeMap::new();
        for reason in self
            .fusion
            .iter()
            .flat_map(|r| r.reason_counts.iter())
            .chain(self.gate.iter().flat_map(|r| r.reason_counts.iter()))
            .filter(|r| r.reason != zen_agent_domain::RecallDecisionReason::Selected)
        {
            let count = counts.entry(reason.reason).or_insert(0u32);
            *count = count.saturating_add(reason.count);
        }
        for reason in self.selection.iter().flat_map(|r| r.reason_counts.iter()) {
            let count = counts.entry(reason.reason).or_insert(0u32);
            *count = count.saturating_add(reason.count);
        }
        if self.selection.is_none() && !self.outcome.results.is_empty() {
            counts.insert(
                zen_agent_domain::RecallDecisionReason::Selected,
                self.outcome.results.len() as u32,
            );
        }
        if self.legacy_budget_excluded > 0 {
            counts.insert(
                zen_agent_domain::RecallDecisionReason::RetrievalBudgetExceeded,
                self.legacy_budget_excluded,
            );
        }
        RecallEvidence {
            section_schema_revision: 2,
            origin: RecallEvidenceOrigin::ActualExecution,
            fusion_counts_observed: self.fusion.is_some(),
            score_revision: self.score_revision,
            configured_mode: self.runtime.configured_mode,
            production_path: self.runtime.effective_production,
            runtime_reason: self.runtime.reason,
            channel_count: self.active_channels.len() as u32,
            active_channels: self.active_channels.clone(),
            execution_status: Some(self.status),
            vector_gate: Some(self.vector_gate.as_str().into()),
            degraded_reason: self
                .outcome
                .diagnostics
                .degraded_reason
                .map(|r| r.as_str().into()),
            raw_hit_count: self.fusion.as_ref().map_or(0, |r| r.raw_hit_count),
            unique_identity_count: self.fusion.as_ref().map_or(0, |r| r.unique_identity_count),
            merged_candidate_count: self.fusion.as_ref().map_or(0, |r| r.merged_candidate_count),
            scored_count: self.outcome.diagnostics.scored_count,
            post_gate_count: self.outcome.diagnostics.post_min_score_count,
            selected_count: self.outcome.results.len() as u32,
            reason_counts: counts
                .into_iter()
                .filter(|(_, count)| *count > 0)
                .map(|(reason, count)| RecallFusionReasonCount { reason, count })
                .collect(),
            shadow: self
                .shadow
                .as_ref()
                .map(|diff| zen_agent_domain::RecallShadowComparison {
                    production_only_count: diff.production_only_count,
                    shadow_only_count: diff.shadow_only_count,
                    rank_changed_count: diff.rank_changed_count,
                    production_ranking_digest: diff.production_ranking_digest.clone(),
                    shadow_ranking_digest: diff.shadow_ranking_digest.clone(),
                    production_score_revision: diff.production_score_revision,
                    shadow_score_revision: diff.shadow_score_revision,
                    shadow_policy_digest: diff.shadow_policy_digest.clone(),
                    failure: diff.failure.map(|f| f.as_str().into()),
                }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MemoryRecallShadowDiff {
    pub production_only_count: u32,
    pub shadow_only_count: u32,
    pub rank_changed_count: u32,
    pub production_ranking_digest: String,
    pub shadow_ranking_digest: Option<String>,
    pub production_score_revision: u16,
    pub shadow_score_revision: Option<u16>,
    pub shadow_policy_digest: Option<String>,
    pub failure: Option<MemoryRecallShadowFailure>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MemoryRecallShadowFailure {
    Timeout,
    ExecutionFailed,
    EvidenceWriteFailed,
}

impl MemoryRecallShadowFailure {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::ExecutionFailed => "execution_failed",
            Self::EvidenceWriteFailed => "evidence_write_failed",
        }
    }
}

impl MemoryRecallShadowDiff {
    pub fn compare(
        production: &MemoryRecallExecution,
        shadow: Option<&MemoryRecallExecution>,
        failure: Option<MemoryRecallShadowFailure>,
    ) -> Self {
        let production_ids = ranking(&production.outcome);
        let shadow_ids = shadow.map(|s| ranking(&s.outcome)).unwrap_or_default();
        let positions = |ids: &[String]| {
            ids.iter()
                .enumerate()
                .map(|(n, id)| (id.clone(), n))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let left = positions(&production_ids);
        let right = positions(&shadow_ids);
        Self {
            production_only_count: if shadow.is_some() {
                left.keys().filter(|id| !right.contains_key(*id)).count() as u32
            } else {
                0
            },
            shadow_only_count: right.keys().filter(|id| !left.contains_key(*id)).count() as u32,
            rank_changed_count: left
                .iter()
                .filter(|(id, n)| right.get(*id).is_some_and(|other| other != *n))
                .count() as u32,
            production_ranking_digest: ranking_digest(&production_ids),
            shadow_ranking_digest: shadow.map(|_| ranking_digest(&shadow_ids)),
            production_score_revision: production.score_revision,
            shadow_score_revision: shadow.map(|s| s.score_revision),
            shadow_policy_digest: shadow.and_then(|_| {
                zen_agent_domain::RecallScoringPolicyV1::release_default()
                    .digest()
                    .ok()
            }),
            failure,
        }
    }
}

fn ranking(outcome: &MemoryRecallOutcome) -> Vec<String> {
    outcome
        .results
        .iter()
        .take(128)
        .map(|r| r.record.memory_id.0.to_string())
        .collect()
}
fn ranking_digest(ids: &[String]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"zen-agent.recall-ranking.v1");
    for id in ids {
        hash.update((id.len() as u64).to_be_bytes());
        hash.update(id.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub(crate) const SHADOW_COMPARISON_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

pub(crate) const OPTIONAL_RECALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MemoryVectorGateStatus {
    NotEvaluated,
    DisabledByPolicy,
    Allowed,
    PreflightFailed(MemoryVectorPreflightFailure),
    QualityNotReady,
    TriageMissing,
    IndexNotReady,
    PrivacyDenied,
    ProviderUnavailable,
    ScoreUnavailable,
}

impl MemoryVectorGateStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotEvaluated => "not_evaluated",
            Self::DisabledByPolicy => "disabled_by_policy",
            Self::Allowed => "allowed",
            Self::PreflightFailed(MemoryVectorPreflightFailure::QualityUnavailable) => {
                "preflight_quality_unavailable"
            }
            Self::PreflightFailed(MemoryVectorPreflightFailure::IndexUnavailable) => {
                "preflight_index_unavailable"
            }
            Self::PreflightFailed(MemoryVectorPreflightFailure::TimedOut) => "preflight_timed_out",
            Self::QualityNotReady => "quality_not_ready",
            Self::TriageMissing => "triage_missing",
            Self::IndexNotReady => "index_not_ready",
            Self::PrivacyDenied => "privacy_denied",
            Self::ProviderUnavailable => "provider_unavailable",
            Self::ScoreUnavailable => "score_unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MemoryVectorPreflightFailure {
    QualityUnavailable,
    IndexUnavailable,
    TimedOut,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn execution(ids: &[u128]) -> MemoryRecallExecution {
        use zen_agent_domain::*;
        let results = ids
            .iter()
            .map(|id| {
                let mut record = MemoryRecord::new_workspace(
                    "default".into(),
                    "private title".into(),
                    "private body".into(),
                    time::OffsetDateTime::UNIX_EPOCH,
                );
                record.memory_id = MemoryId(uuid::Uuid::from_u128(*id));
                MemoryRecallResult {
                    record,
                    score: 10,
                    reason: MemoryRecallReason::ContentTermMatch,
                    matched_terms: vec![],
                    degraded_reason: None,
                    score_breakdown: None,
                }
            })
            .collect();
        MemoryRecallExecution {
            outcome: MemoryRecallOutcome {
                results,
                diagnostics: MemoryRecallDiagnostics {
                    active_channels: Vec::new(),
                    execution_status: None,
                    adapter_path: MemoryRecallAdapterPath::KeywordFallback,
                    candidate_count: 0,
                    scored_count: 0,
                    post_min_score_count: 0,
                    selected_count: 0,
                    zero_match_bucket: None,
                    degraded_reason: None,
                },
            },
            runtime: crate::resolve_recall_runtime_decision(
                &RecallRolloutPolicy::default(),
                "default",
            )
            .unwrap(),
            vector_gate: MemoryVectorGateStatus::DisabledByPolicy,
            active_channels: vec![],
            status: MemoryRecallExecutionStatus::Selected,
            fusion: None,
            gate: None,
            selection: None,
            legacy_budget_excluded: 0,
            score_revision: 1,
            shadow: None,
            note: None,
            vector_candidate_count: None,
            vector_selected_count: None,
        }
    }
    #[test]
    fn v0201_shadow_compares_sets_positions_and_sanitized_digests() {
        let production = execution(&[1, 2]);
        let mut shadow = execution(&[2, 3]);
        shadow.score_revision = 3;
        let diff = MemoryRecallShadowDiff::compare(&production, Some(&shadow), None);
        assert_eq!(
            (
                diff.production_only_count,
                diff.shadow_only_count,
                diff.rank_changed_count
            ),
            (1, 1, 1)
        );
        assert_eq!(
            diff.shadow_policy_digest,
            Some(
                zen_agent_domain::RecallScoringPolicyV1::release_default()
                    .digest()
                    .unwrap()
            )
        );
        let json = serde_json::to_string(&diff).unwrap();
        assert!(!json.contains("private"));
        assert!(json.len() <= 4096);
        assert_eq!(
            diff.production_ranking_digest,
            MemoryRecallShadowDiff::compare(&production, Some(&shadow), None)
                .production_ranking_digest
        );
    }
}
