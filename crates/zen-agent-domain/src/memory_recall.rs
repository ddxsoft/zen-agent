use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{MemoryId, MemoryRecallQuery, MemoryRecord};

pub const RECALL_FUSION_SHADOW_SCHEMA_REVISION: u16 = 1;
pub const RAW_RECALL_HIT_LIMIT_MIN: usize = 32;
pub const RAW_RECALL_HIT_LIMIT_MAX: usize = 128;
pub const RAW_RECALL_CHANNEL_COUNT_MAX: usize = 3;
pub const RAW_RECALL_IDENTITY_LIMIT_MAX: usize =
    RAW_RECALL_HIT_LIMIT_MAX * RAW_RECALL_CHANNEL_COUNT_MAX;
pub const RAW_RECALL_MATCHED_TERM_LIMIT: usize = 32;
pub const RAW_RECALL_MATCHED_TERM_BYTE_LIMIT: usize = 128;
pub const RECALL_SCORING_REVISION_V1: u16 = 3;
pub const RECALL_NATIVE_SCORE_REVISION_V1: u16 = 2;
pub const RECALL_RELEVANCE_MAX_MILLIS: u16 = 1_000;
pub const RECALL_SCOPE_BOOST_MAX_MILLIS: u16 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallScoringPolicyV1 {
    pub scoring_revision: u16,
    pub channel_score_revision: u16,
    pub base_relevance_gate_millis: u16,
    pub scope_boost_cap_millis: u16,
    pub final_relevance_cap_millis: u16,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub channel_score_revisions: std::collections::BTreeMap<RecallChannel, u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_calibration: Option<crate::SemanticCalibration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration_digest: Option<String>,
}

impl RecallScoringPolicyV1 {
    pub const fn release_default() -> Self {
        Self {
            scoring_revision: RECALL_SCORING_REVISION_V1,
            channel_score_revision: RECALL_NATIVE_SCORE_REVISION_V1,
            base_relevance_gate_millis: 1,
            scope_boost_cap_millis: RECALL_SCOPE_BOOST_MAX_MILLIS,
            final_relevance_cap_millis: RECALL_RELEVANCE_MAX_MILLIS,
            channel_score_revisions: std::collections::BTreeMap::new(),
            semantic_calibration: None,
            calibration_digest: None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.channel_score_revisions
                .iter()
                .all(
                    |(channel, revision)| (*channel == RecallChannel::Vector && *revision == 3)
                        || (*channel != RecallChannel::Vector && *revision == 2)
                ),
            "invalid per-channel score revision"
        );
        match &self.semantic_calibration {
            Some(calibration) => {
                calibration.validate()?;
                ensure!(
                    self.calibration_digest.as_deref() == Some(calibration.digest()?.as_str())
                        && self.channel_score_revisions.get(&RecallChannel::Vector) == Some(&3),
                    "semantic calibration binding mismatch"
                );
            }
            None => ensure!(
                self.calibration_digest.is_none()
                    && !self
                        .channel_score_revisions
                        .contains_key(&RecallChannel::Vector),
                "semantic calibration missing"
            ),
        }
        ensure!(
            self.scoring_revision > 0,
            "recall scoring revision must be positive"
        );
        ensure!(
            self.channel_score_revision > 0,
            "recall channel score revision must be positive"
        );
        ensure!(
            self.base_relevance_gate_millis <= RECALL_RELEVANCE_MAX_MILLIS,
            "recall relevance gate exceeds common domain"
        );
        ensure!(
            self.scope_boost_cap_millis <= RECALL_SCOPE_BOOST_MAX_MILLIS,
            "recall scope boost cap exceeds approved maximum"
        );
        ensure!(
            self.final_relevance_cap_millis == RECALL_RELEVANCE_MAX_MILLIS,
            "recall final relevance cap must be 1000"
        );
        Ok(())
    }

    pub fn digest(&self) -> Result<String> {
        self.validate()?;
        let mut hasher = Sha256::new();
        hasher.update(b"recall-scoring-policy-v1\n");
        hasher.update(self.scoring_revision.to_be_bytes());
        hasher.update(self.channel_score_revision.to_be_bytes());
        hasher.update(self.base_relevance_gate_millis.to_be_bytes());
        hasher.update(self.scope_boost_cap_millis.to_be_bytes());
        hasher.update(self.final_relevance_cap_millis.to_be_bytes());
        if let Some(digest) = &self.calibration_digest {
            hasher.update(b"semantic-v3\0");
            hasher.update(digest.as_bytes());
        }
        for (channel, revision) in &self.channel_score_revisions {
            hasher.update(channel.as_str().as_bytes());
            hasher.update(revision.to_be_bytes());
        }
        Ok(format!("{:x}", hasher.finalize()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecallRolloutMode {
    #[default]
    Legacy,
    Shadow,
    Canary,
    ReleaseDefault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallProductionPath {
    Legacy,
    Normalized,
}

impl RecallProductionPath {
    pub const ALL: [Self; 2] = [Self::Legacy, Self::Normalized];

    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Normalized => "normalized",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallRuntimeDecisionReason {
    LegacyConfigured,
    ShadowConfigured,
    CanarySelected,
    CanaryNotSelected,
    ReleaseDefault,
    KillSwitch,
}

impl RecallRuntimeDecisionReason {
    pub const ALL: [Self; 6] = [
        Self::LegacyConfigured,
        Self::ShadowConfigured,
        Self::CanarySelected,
        Self::CanaryNotSelected,
        Self::ReleaseDefault,
        Self::KillSwitch,
    ];

    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::LegacyConfigured => "legacy_configured",
            Self::ShadowConfigured => "shadow_configured",
            Self::CanarySelected => "canary_selected",
            Self::CanaryNotSelected => "canary_not_selected",
            Self::ReleaseDefault => "release_default",
            Self::KillSwitch => "kill_switch",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RecallRolloutPolicy {
    #[serde(default)]
    pub configured_mode: RecallRolloutMode,
    #[serde(default)]
    pub canary_basis_points: u16,
    #[serde(default)]
    pub kill_switch: bool,
}

impl RecallRolloutPolicy {
    pub const fn release_default() -> Self {
        Self {
            configured_mode: RecallRolloutMode::ReleaseDefault,
            canary_basis_points: 0,
            kill_switch: false,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.canary_basis_points <= 10_000,
            "recall canary basis points exceed 10000"
        );
        ensure!(
            matches!(self.configured_mode, RecallRolloutMode::Canary)
                || self.canary_basis_points == 0,
            "non-canary recall mode must not carry canary allocation"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryIdentity(pub MemoryId);

impl Ord for MemoryIdentity {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0 .0.cmp(&other.0 .0)
    }
}

impl PartialOrd for MemoryIdentity {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallChannel {
    Fts,
    Keyword,
    Vector,
}

impl RecallChannel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fts => "fts",
            Self::Keyword => "keyword",
            Self::Vector => "vector",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallChannelRequest {
    pub query: MemoryRecallQuery,
    pub hit_limit: usize,
}

impl RecallChannelRequest {
    pub fn for_query(query: MemoryRecallQuery) -> Self {
        let hit_limit = query
            .limit
            .saturating_mul(4)
            .clamp(RAW_RECALL_HIT_LIMIT_MIN, RAW_RECALL_HIT_LIMIT_MAX);
        Self { query, hit_limit }
    }

    pub fn validate(&self) -> Result<()> {
        self.query.validate()?;
        ensure!(
            self.hit_limit
                == self
                    .query
                    .limit
                    .saturating_mul(4)
                    .clamp(RAW_RECALL_HIT_LIMIT_MIN, RAW_RECALL_HIT_LIMIT_MAX,),
            "raw recall hit_limit does not match query-derived bound"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallChannelScore {
    pub channel: RecallChannel,
    pub native_score_micros: i64,
    pub score_revision: u16,
    pub matched_terms: Vec<String>,
    pub index_revision: Option<u64>,
    #[serde(default)]
    pub source_digest: Option<String>,
}

impl RecallChannelScore {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.score_revision > 0,
            "recall score revision must be positive"
        );
        ensure!(
            self.native_score_micros >= 0,
            "recall native score must be non-negative"
        );
        ensure!(
            self.matched_terms.len() <= RAW_RECALL_MATCHED_TERM_LIMIT,
            "too many recall matched terms"
        );
        ensure!(
            self.matched_terms
                .iter()
                .all(|term| term.len() <= RAW_RECALL_MATCHED_TERM_BYTE_LIMIT),
            "recall matched term exceeds byte limit"
        );
        match self.channel {
            RecallChannel::Vector => ensure!(
                self.index_revision.is_some_and(|revision| revision > 0),
                "vector recall score requires positive index revision"
            ),
            RecallChannel::Fts | RecallChannel::Keyword => ensure!(
                self.index_revision.is_none(),
                "lexical recall score must not carry index revision"
            ),
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallChannelHit {
    pub identity: MemoryIdentity,
    pub score: RecallChannelScore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallChannelDegradedReason {
    FtsDisabled,
    FtsIndexNotReady,
    IoTimeout,
    IoFailure,
    PayloadLimitExceeded,
    ProviderNativePrefilter,
    Unsupported,
    SemanticDisabled,
    SemanticModelNotReady,
    SemanticIdentityMismatch,
    SemanticIndexIncomplete,
    SemanticCapacityExceeded,
    SemanticCancelled,
    SemanticIndexCorrupt,
    SemanticPrivacyDenied,
}

impl RecallChannelDegradedReason {
    pub const ALL: [Self; 15] = [
        Self::FtsDisabled,
        Self::FtsIndexNotReady,
        Self::IoTimeout,
        Self::IoFailure,
        Self::PayloadLimitExceeded,
        Self::ProviderNativePrefilter,
        Self::Unsupported,
        Self::SemanticDisabled,
        Self::SemanticModelNotReady,
        Self::SemanticIdentityMismatch,
        Self::SemanticIndexIncomplete,
        Self::SemanticCapacityExceeded,
        Self::SemanticCancelled,
        Self::SemanticIndexCorrupt,
        Self::SemanticPrivacyDenied,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FtsDisabled => "fts_disabled",
            Self::FtsIndexNotReady => "fts_index_not_ready",
            Self::IoTimeout => "io_timeout",
            Self::IoFailure => "io_failure",
            Self::PayloadLimitExceeded => "payload_limit_exceeded",
            Self::ProviderNativePrefilter => "provider_native_prefilter",
            Self::Unsupported => "unsupported",
            Self::SemanticDisabled => "semantic_disabled",
            Self::SemanticModelNotReady => "semantic_model_not_ready",
            Self::SemanticIdentityMismatch => "semantic_identity_mismatch",
            Self::SemanticIndexIncomplete => "semantic_index_incomplete",
            Self::SemanticCapacityExceeded => "semantic_capacity_exceeded",
            Self::SemanticCancelled => "semantic_cancelled",
            Self::SemanticIndexCorrupt => "semantic_index_corrupt",
            Self::SemanticPrivacyDenied => "semantic_privacy_denied",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallChannelBatch {
    pub channel: RecallChannel,
    pub hits: Vec<RecallChannelHit>,
    pub scanned_count: u32,
    pub truncated: bool,
    pub degraded_reason: Option<RecallChannelDegradedReason>,
}

impl RecallChannelBatch {
    pub fn validate_for(
        &self,
        request: &RecallChannelRequest,
        expected_channel: RecallChannel,
    ) -> Result<()> {
        request.validate()?;
        ensure!(
            self.channel == expected_channel,
            "recall batch channel mismatch"
        );
        ensure!(
            self.hits.len() <= request.hit_limit,
            "raw recall hit limit exceeded"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallCandidate {
    pub identity: MemoryIdentity,
    pub record: MemoryRecord,
    pub channel_scores: Vec<RecallChannelScore>,
    pub base_relevance_millis: u16,
    pub scope_boost_millis: u16,
    pub final_relevance_millis: u16,
}

impl RecallCandidate {
    pub fn unscored_shadow(
        identity: MemoryIdentity,
        record: MemoryRecord,
        mut channel_scores: Vec<RecallChannelScore>,
    ) -> Self {
        channel_scores.sort_by(|left, right| {
            left.channel
                .cmp(&right.channel)
                .then_with(|| left.score_revision.cmp(&right.score_revision))
                .then_with(|| left.native_score_micros.cmp(&right.native_score_micros))
                .then_with(|| left.index_revision.cmp(&right.index_revision))
        });
        Self {
            identity,
            record,
            channel_scores,
            base_relevance_millis: 0,
            scope_boost_millis: 0,
            final_relevance_millis: 0,
        }
    }

    pub fn validate_scored(&self) -> Result<()> {
        ensure!(
            self.record.memory_id == self.identity.0,
            "recall candidate identity mismatch"
        );
        ensure!(
            self.base_relevance_millis <= RECALL_RELEVANCE_MAX_MILLIS,
            "base relevance exceeds common domain"
        );
        ensure!(
            self.scope_boost_millis <= RECALL_SCOPE_BOOST_MAX_MILLIS,
            "scope boost exceeds approved maximum"
        );
        ensure!(
            self.final_relevance_millis <= RECALL_RELEVANCE_MAX_MILLIS,
            "final relevance exceeds common domain"
        );
        ensure!(
            self.final_relevance_millis >= self.base_relevance_millis,
            "final relevance is below base relevance"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallGatedCandidate {
    pub candidate: RecallCandidate,
    pub base_relevance_millis: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallGateOutput {
    pub admitted: Vec<RecallGatedCandidate>,
    pub reason_counts: Vec<RecallFusionReasonCount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RecallCandidateBoosts {
    pub scope_millis: u16,
    pub importance_millis: u16,
    pub recency_millis: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallSelectionPolicy {
    pub top_k: usize,
    pub char_budget: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallSelectionOutput {
    pub selected: Vec<RecallCandidate>,
    pub reason_counts: Vec<RecallFusionReasonCount>,
    pub selected_chars: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallDecisionReason {
    VectorSourceChanged,
    Selected,
    DuplicateMerged,
    BelowRelevanceGate,
    TopKExceeded,
    RetrievalBudgetExceeded,
    PlannerBudgetExceeded,
    ChannelDegraded,
    InvalidChannelScore,
    AuthoritativeRecordMissing,
    AuthoritativeStoreDegraded,
    KnowledgeIdentityConflict,
    KnowledgeContentAlias,
}

impl RecallDecisionReason {
    pub const ALL: [Self; 13] = [
        Self::VectorSourceChanged,
        Self::Selected,
        Self::DuplicateMerged,
        Self::BelowRelevanceGate,
        Self::TopKExceeded,
        Self::RetrievalBudgetExceeded,
        Self::PlannerBudgetExceeded,
        Self::ChannelDegraded,
        Self::InvalidChannelScore,
        Self::AuthoritativeRecordMissing,
        Self::AuthoritativeStoreDegraded,
        Self::KnowledgeIdentityConflict,
        Self::KnowledgeContentAlias,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VectorSourceChanged => "vector_source_changed",
            Self::Selected => "selected",
            Self::DuplicateMerged => "duplicate_merged",
            Self::BelowRelevanceGate => "below_relevance_gate",
            Self::TopKExceeded => "top_k_exceeded",
            Self::RetrievalBudgetExceeded => "retrieval_budget_exceeded",
            Self::PlannerBudgetExceeded => "planner_budget_exceeded",
            Self::ChannelDegraded => "channel_degraded",
            Self::InvalidChannelScore => "invalid_channel_score",
            Self::AuthoritativeRecordMissing => "authoritative_record_missing",
            Self::AuthoritativeStoreDegraded => "authoritative_store_degraded",
            Self::KnowledgeIdentityConflict => "knowledge_identity_conflict",
            Self::KnowledgeContentAlias => "knowledge_content_alias",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallFusionReasonCount {
    pub reason: RecallDecisionReason,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallFusionShadowReport {
    pub schema_revision: u16,
    pub channel_count: u32,
    pub raw_hit_count: u32,
    pub unique_identity_count: u32,
    pub merged_candidate_count: u32,
    pub reason_counts: Vec<RecallFusionReasonCount>,
    pub identity_set_digest: String,
    pub elapsed_micros: u64,
}
