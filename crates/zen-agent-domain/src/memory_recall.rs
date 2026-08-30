use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

use crate::{MemoryId, MemoryRecallQuery, MemoryRecord};

pub const RECALL_FUSION_SHADOW_SCHEMA_REVISION: u16 = 1;
pub const RAW_RECALL_HIT_LIMIT_MIN: usize = 32;
pub const RAW_RECALL_HIT_LIMIT_MAX: usize = 128;
pub const RAW_RECALL_CHANNEL_COUNT_MAX: usize = 3;
pub const RAW_RECALL_IDENTITY_LIMIT_MAX: usize =
    RAW_RECALL_HIT_LIMIT_MAX * RAW_RECALL_CHANNEL_COUNT_MAX;
pub const RAW_RECALL_MATCHED_TERM_LIMIT: usize = 32;
pub const RAW_RECALL_MATCHED_TERM_BYTE_LIMIT: usize = 128;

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
    IoTimeout,
    IoFailure,
    PayloadLimitExceeded,
    ProviderNativePrefilter,
    Unsupported,
}

impl RecallChannelDegradedReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IoTimeout => "io_timeout",
            Self::IoFailure => "io_failure",
            Self::PayloadLimitExceeded => "payload_limit_exceeded",
            Self::ProviderNativePrefilter => "provider_native_prefilter",
            Self::Unsupported => "unsupported",
        }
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallDecisionReason {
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
}

impl RecallDecisionReason {
    pub const ALL: [Self; 10] = [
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
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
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
        }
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
