use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryRuntimeState {
    Ok,
    Skipped,
    Degraded,
    Failed,
}

impl MemoryRuntimeState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Skipped => "SKIPPED",
            Self::Degraded => "DEGRADED",
            Self::Failed => "FAILED",
        }
    }

    pub fn as_note_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Skipped => "skipped",
            Self::Degraded => "degraded",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryFailureCategory {
    Store,
    Io,
    Validation,
    Unknown,
}

impl MemoryFailureCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Store => "store",
            Self::Io => "io",
            Self::Validation => "validation",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryScope {
    User,
    Workspace,
    Session,
}

impl MemoryScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "USER",
            Self::Workspace => "WORKSPACE",
            Self::Session => "SESSION",
        }
    }
}

/// Authority tier of a long-term memory record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryAuthorityLevel {
    /// User preferences, habits, and historical subjective feedback (default).
    #[default]
    AdvisoryPreference,
    /// Facts verified by an external tool/system (still re-query live state).
    VerifiedSnapshot,
}

impl MemoryAuthorityLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AdvisoryPreference => "advisory_preference",
            Self::VerifiedSnapshot => "verified_snapshot",
        }
    }

    pub fn parse_canonical(value: &str) -> Result<Self> {
        match value {
            "advisory_preference" => Ok(Self::AdvisoryPreference),
            "verified_snapshot" => Ok(Self::VerifiedSnapshot),
            _ => Err(anyhow!("unknown MemoryAuthorityLevel value")),
        }
    }
}

/// Maximum UTF-8 byte length of an `external_scope` identifier.
pub const MAX_EXTERNAL_SCOPE_BYTES: usize = 128;

/// Validates a bounded external project/domain scope key.
///
/// Allowed shape: starts with a lowercase ASCII letter or digit, followed by
/// lowercase letters/digits and `. _ : - /`, at most 128 bytes, never `..`.
pub fn validate_external_scope(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty() && value.len() <= MAX_EXTERNAL_SCOPE_BYTES,
        "memory.external_scope_invalid: length must be within 1..=128 bytes"
    );
    ensure!(
        !value.contains(".."),
        "memory.external_scope_invalid: traversal segment is not allowed"
    );
    let bytes = value.as_bytes();
    ensure!(
        matches!(bytes.first(), Some(b'a'..=b'z' | b'0'..=b'9')),
        "memory.external_scope_invalid: scope must start with a lowercase letter or digit"
    );
    ensure!(
        bytes.iter().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'.' | b'_' | b':' | b'-' | b'/')
        }),
        "memory.external_scope_invalid: scope contains unsupported characters"
    );
    Ok(())
}

/// Returns whether a record with `record_scope` is visible to a recall bound
/// to `query_scope`. Unscoped queries only see unscoped records; a scoped
/// query sees unscoped preferences plus records bound to that exact scope.
pub fn external_scope_matches(record_scope: Option<&str>, query_scope: Option<&str>) -> bool {
    match query_scope {
        None => record_scope.is_none(),
        Some(scope) => record_scope.is_none() || record_scope == Some(scope),
    }
}

/// Trusted per-query policy and actual provider transport, never model JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryVectorQueryContext {
    pub policy: crate::ContextBudgetPolicy,
    pub remote: bool,
    pub provider_boundary_ref: Option<String>,
}

/// Internal lifecycle target resolved from a trusted owner/session, never model JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryVectorIndexScope {
    pub owner_id: crate::UserId,
    pub workspace_id: String,
    pub scopes: Vec<MemoryScope>,
}

impl MemoryVectorIndexScope {
    pub fn new(
        owner_id: crate::UserId,
        workspace_id: String,
        scopes: Vec<MemoryScope>,
    ) -> Result<Self> {
        let mut unique = Vec::new();
        for scope in scopes {
            if !unique.contains(&scope) {
                unique.push(scope);
            }
        }
        let target = Self {
            owner_id,
            workspace_id,
            scopes: unique,
        };
        target.validate()?;
        Ok(target)
    }
    pub fn from_query(query: &MemoryRecallQuery) -> Result<Self> {
        Self::new(
            query.owner_id,
            query.workspace_id.clone(),
            query.scopes.clone(),
        )
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.scopes.is_empty(), "memory.vector_scope.empty");
        crate::SemanticPartition::workspace(&self.workspace_id)?;
        Ok(())
    }
    pub fn partitions(&self) -> Result<Vec<crate::SemanticPartition>> {
        self.validate()?;
        let mut parts = Vec::new();
        for scope in [MemoryScope::User, MemoryScope::Workspace] {
            if self.scopes.contains(&scope) {
                let local = if scope == MemoryScope::User {
                    crate::SemanticPartition::parse("USER")?
                } else {
                    crate::SemanticPartition::workspace(&self.workspace_id)?
                };
                parts.push(crate::SemanticPartition::for_owner(&self.owner_id, local)?);
            }
        }
        Ok(parts)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub memory_id: MemoryId,
    pub workspace_id: Option<String>,
    pub scope: MemoryScope,
    pub session_id: Option<SessionId>,
    pub source_task_id: Option<TaskId>,
    pub title: String,
    pub content: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    #[serde(default)]
    pub authority_level: MemoryAuthorityLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_scope: Option<String>,
}

impl MemoryRecord {
    pub fn new_user(title: String, content: String, now: OffsetDateTime) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: None,
            scope: MemoryScope::User,
            session_id: None,
            source_task_id: None,
            title,
            content,
            created_at: now,
            updated_at: now,
            authority_level: MemoryAuthorityLevel::AdvisoryPreference,
            external_scope: None,
        }
    }

    pub fn new_workspace(
        workspace_id: String,
        title: String,
        content: String,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: Some(workspace_id),
            scope: MemoryScope::Workspace,
            session_id: None,
            source_task_id: None,
            title,
            content,
            created_at: now,
            updated_at: now,
            authority_level: MemoryAuthorityLevel::AdvisoryPreference,
            external_scope: None,
        }
    }

    pub fn new_session(
        workspace_id: String,
        session_id: SessionId,
        source_task_id: Option<TaskId>,
        title: String,
        content: String,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: Some(workspace_id),
            scope: MemoryScope::Session,
            session_id: Some(session_id),
            source_task_id,
            title,
            content,
            created_at: now,
            updated_at: now,
            authority_level: MemoryAuthorityLevel::AdvisoryPreference,
            external_scope: None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(scope) = self.external_scope.as_deref() {
            validate_external_scope(scope)?;
        }
        match self.scope {
            MemoryScope::User => {
                if self.workspace_id.is_some() || self.session_id.is_some() {
                    return Err(anyhow!(
                        "USER memory must not carry workspace_id or session_id"
                    ));
                }
            }
            MemoryScope::Workspace => {
                if self.workspace_id.is_none() || self.session_id.is_some() {
                    return Err(anyhow!(
                        "WORKSPACE memory must carry workspace_id and must not carry session_id"
                    ));
                }
            }
            MemoryScope::Session => {
                if self.workspace_id.is_none() || self.session_id.is_none() {
                    return Err(anyhow!(
                        "SESSION memory must carry both workspace_id and session_id"
                    ));
                }
            }
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryRecallReason {
    TitleExact,
    TitlePartial,
    ContentTermMatch,
    ScopePriority,
    Recency,
    LegacyFallback,
}

impl MemoryRecallReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TitleExact => "title_exact",
            Self::TitlePartial => "title_partial",
            Self::ContentTermMatch => "content_term_match",
            Self::ScopePriority => "scope_priority",
            Self::Recency => "recency",
            Self::LegacyFallback => "legacy_fallback",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryRecallDegradedReason {
    FtsUnavailable,
    KeywordFallback,
    EmptyQuery,
    StoreErrorFallback,
    ScoreUnavailable,
    VectorPolicyDisabled,
    VectorReadinessNotMet,
    VectorTriageMissing,
    VectorIndexUnavailable,
    VectorProviderUnavailable,
    VectorPrivacyDenied,
    VectorScoreUnavailable,
}

impl MemoryRecallDegradedReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FtsUnavailable => "fts_unavailable",
            Self::KeywordFallback => "keyword_fallback",
            Self::EmptyQuery => "empty_query",
            Self::StoreErrorFallback => "store_error_fallback",
            Self::ScoreUnavailable => "score_unavailable",
            Self::VectorPolicyDisabled => "vector_policy_disabled",
            Self::VectorReadinessNotMet => "vector_readiness_not_met",
            Self::VectorTriageMissing => "vector_triage_missing",
            Self::VectorIndexUnavailable => "vector_index_unavailable",
            Self::VectorProviderUnavailable => "vector_provider_unavailable",
            Self::VectorPrivacyDenied => "vector_privacy_denied",
            Self::VectorScoreUnavailable => "vector_score_unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecallQuery {
    #[serde(skip, default = "crate::UserId::local_single_user")]
    pub owner_id: crate::UserId,
    pub workspace_id: String,
    pub session_id: Option<SessionId>,
    pub scopes: Vec<MemoryScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_scope: Option<String>,
    pub prompt: String,
    pub limit: usize,
    pub char_budget: usize,
    pub min_score: Option<u32>,
    pub now: OffsetDateTime,
}

impl MemoryRecallQuery {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "memory recall workspace_id is required"
        );
        ensure!(
            !self.scopes.is_empty(),
            "memory recall scopes must not be empty"
        );
        ensure!(self.limit > 0, "memory recall limit must be > 0");
        ensure!(
            self.char_budget > 0,
            "memory recall char_budget must be > 0"
        );
        if let Some(scope) = self.external_scope.as_deref() {
            validate_external_scope(scope)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecallResult {
    pub record: MemoryRecord,
    pub score: u32,
    pub reason: MemoryRecallReason,
    pub matched_terms: Vec<String>,
    pub degraded_reason: Option<MemoryRecallDegradedReason>,
    pub score_breakdown: Option<MemoryRecallScoreBreakdown>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryRecallAdapterPath {
    Fts,
    KeywordFallback,
    Vector,
    HybridVectorFts,
    VectorDegradedToFts,
    VectorDegradedToKeyword,
}
impl MemoryRecallAdapterPath {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fts => "fts",
            Self::KeywordFallback => "keyword_fallback",
            Self::Vector => "vector",
            Self::HybridVectorFts => "hybrid_vector_fts",
            Self::VectorDegradedToFts => "vector_degraded_to_fts",
            Self::VectorDegradedToKeyword => "vector_degraded_to_keyword",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryRecallZeroMatchBucket {
    StoreEmpty,
    NoTerms,
    BelowMinScore,
    BudgetExhausted,
}
impl MemoryRecallZeroMatchBucket {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StoreEmpty => "store_empty",
            Self::NoTerms => "no_terms",
            Self::BelowMinScore => "below_min_score",
            Self::BudgetExhausted => "budget_exhausted",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecallScoreBreakdown {
    pub scoring_version: u16,
    pub title_exact: u32,
    pub title_partial: u32,
    pub content_term: u32,
    pub scope_boost: u32,
    pub importance_boost: u32,
    pub recency_boost: u32,
    pub fts_rank_component: Option<u32>,
    pub vector_score_component: Option<u32>,
    pub normalized_score_component: Option<u32>,
    pub adapter_path: MemoryRecallAdapterPath,
}
impl MemoryRecallScoreBreakdown {
    pub fn keyword_v1() -> Self {
        Self {
            scoring_version: 1,
            title_exact: 0,
            title_partial: 0,
            content_term: 0,
            scope_boost: 0,
            importance_boost: 0,
            recency_boost: 0,
            fts_rank_component: None,
            vector_score_component: None,
            normalized_score_component: None,
            adapter_path: MemoryRecallAdapterPath::KeywordFallback,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecallDiagnostics {
    #[serde(default)]
    pub active_channels: Vec<crate::RecallChannel>,
    #[serde(default)]
    pub execution_status: Option<MemoryRecallExecutionStatus>,
    pub adapter_path: MemoryRecallAdapterPath,
    pub candidate_count: u32,
    pub scored_count: u32,
    pub post_min_score_count: u32,
    pub selected_count: u32,
    pub zero_match_bucket: Option<MemoryRecallZeroMatchBucket>,
    pub degraded_reason: Option<MemoryRecallDegradedReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryRecallExecutionStatus {
    Selected,
    EmptyQuery,
    StoreEmpty,
    NoLexicalMatch,
    BelowRelevanceGate,
    TopKExcluded,
    BudgetExhausted,
    AllChannelsFailed,
    AuthoritativeStoreFailed,
    AuthoritativeRecordMissing,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecallOutcome {
    pub results: Vec<MemoryRecallResult>,
    pub diagnostics: MemoryRecallDiagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryVectorIndexState {
    Disabled,
    Empty,
    Ready,
    Stale,
    Unavailable,
}

impl MemoryVectorIndexState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Empty => "empty",
            Self::Ready => "ready",
            Self::Stale => "stale",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryVectorCandidate {
    pub memory_id: MemoryId,
    pub score: u32,
    pub index_revision: u64,
    #[serde(default)]
    pub source_digest: Option<String>,
}

/// Binds vector evidence to the exact authoritative source, before redaction.
pub fn memory_vector_source_digest(record: &MemoryRecord) -> String {
    let session = record
        .session_id
        .as_ref()
        .map(|id| id.0.to_string())
        .unwrap_or_default();
    let workspace = record.workspace_id.as_deref().unwrap_or_default();
    let mut hash = Sha256::new();
    for field in [
        "zen-agent.memory-vector-source.v1",
        record.scope.as_str(),
        workspace,
        session.as_str(),
        record.title.as_str(),
        record.content.as_str(),
    ] {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VectorCandidateReadiness {
    Insufficient,
    Observe,
    CandidateReady,
}

impl VectorCandidateReadiness {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Insufficient => "insufficient",
            Self::Observe => "observe",
            Self::CandidateReady => "candidate_ready",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryRecallStateRate {
    pub ok: f64,
    pub skipped: f64,
    pub degraded: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryZeroMatchBucketRate {
    pub store_empty: f64,
    pub no_terms: f64,
    pub below_min_score: f64,
    pub budget_exhausted: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryAdapterPathRate {
    pub fts: f64,
    pub keyword_fallback: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryQualityMetrics {
    pub turn_sample_count: u32,
    pub on_demand_recall_turn_count: u32,
    pub recall_ok_count: u32,
    pub recall_skipped_count: u32,
    pub recall_degraded_count: u32,
    pub zero_match_store_empty_count: u32,
    pub zero_match_no_terms_count: u32,
    pub zero_match_below_min_score_count: u32,
    pub zero_match_budget_exhausted_count: u32,
    pub fts_count: u32,
    pub keyword_fallback_count: u32,
    pub selected_memory_counts: Vec<u32>,
    pub committed_memory_count: u32,
    pub committed_importance_tag_count: u32,
    pub deposition_proposed_count: u32,
    pub deposition_accepted_write_count: u32,
    pub paraphrase_proxy_miss_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryQualitySnapshot {
    pub workspace_id: String,
    pub active_window_days: u16,
    pub archive_window_days: u16,
    pub generated_at: OffsetDateTime,
    pub turn_sample_count: u32,
    pub on_demand_recall_turn_count: u32,
    pub recall_state_rate: MemoryRecallStateRate,
    pub zero_match_bucket_rate: MemoryZeroMatchBucketRate,
    pub adapter_path_rate: MemoryAdapterPathRate,
    pub selected_memory_count_p50: u32,
    pub selected_memory_count_p95: u32,
    pub committed_memory_count: u32,
    pub committed_importance_tag_count: u32,
    pub deposition_proposed_count: u32,
    pub deposition_accepted_write_count: u32,
    pub importance_coverage_rate: f64,
    pub deposition_accept_rate: f64,
    pub paraphrase_miss_proxy_rate: f64,
    pub vector_candidate_readiness: VectorCandidateReadiness,
    pub advisory_notes: Vec<String>,
    pub degraded_reason: Option<String>,
}

impl MemoryQualitySnapshot {
    pub fn new(
        workspace_id: String,
        active_window_days: u16,
        archive_window_days: u16,
        generated_at: OffsetDateTime,
        metrics: MemoryQualityMetrics,
    ) -> Result<Self> {
        ensure!(
            !workspace_id.trim().is_empty(),
            "memory quality workspace_id is required"
        );
        ensure!(
            active_window_days > 0,
            "memory quality active_window_days must be > 0"
        );
        ensure!(
            archive_window_days >= active_window_days,
            "memory quality archive_window_days must be >= active_window_days"
        );

        let recall_state_rate = MemoryRecallStateRate {
            ok: rate(metrics.recall_ok_count, metrics.turn_sample_count),
            skipped: rate(metrics.recall_skipped_count, metrics.turn_sample_count),
            degraded: rate(metrics.recall_degraded_count, metrics.turn_sample_count),
        };
        let zero_match_bucket_rate = MemoryZeroMatchBucketRate {
            store_empty: rate(
                metrics.zero_match_store_empty_count,
                metrics.turn_sample_count,
            ),
            no_terms: rate(metrics.zero_match_no_terms_count, metrics.turn_sample_count),
            below_min_score: rate(
                metrics.zero_match_below_min_score_count,
                metrics.turn_sample_count,
            ),
            budget_exhausted: rate(
                metrics.zero_match_budget_exhausted_count,
                metrics.turn_sample_count,
            ),
        };
        let adapter_path_rate = MemoryAdapterPathRate {
            fts: rate(metrics.fts_count, metrics.turn_sample_count),
            keyword_fallback: rate(metrics.keyword_fallback_count, metrics.turn_sample_count),
        };
        let selected_memory_count_p50 = percentile(metrics.selected_memory_counts.clone(), 0.50);
        let selected_memory_count_p95 = percentile(metrics.selected_memory_counts.clone(), 0.95);
        let importance_coverage_rate = rate(
            metrics.committed_importance_tag_count,
            metrics.committed_memory_count,
        );
        let deposition_accept_rate = rate(
            metrics.deposition_accepted_write_count,
            metrics.deposition_proposed_count,
        );
        let paraphrase_miss_proxy_rate = rate(
            metrics.paraphrase_proxy_miss_count,
            metrics.on_demand_recall_turn_count,
        );
        let vector_candidate_readiness = determine_vector_candidate_readiness(
            metrics.committed_memory_count,
            metrics.turn_sample_count,
            recall_state_rate.skipped,
            adapter_path_rate.keyword_fallback,
            importance_coverage_rate,
            paraphrase_miss_proxy_rate,
            deposition_accept_rate,
        );

        Ok(Self {
            workspace_id,
            active_window_days,
            archive_window_days,
            generated_at,
            turn_sample_count: metrics.turn_sample_count,
            on_demand_recall_turn_count: metrics.on_demand_recall_turn_count,
            recall_state_rate,
            zero_match_bucket_rate,
            adapter_path_rate,
            selected_memory_count_p50,
            selected_memory_count_p95,
            committed_memory_count: metrics.committed_memory_count,
            committed_importance_tag_count: metrics.committed_importance_tag_count,
            deposition_proposed_count: metrics.deposition_proposed_count,
            deposition_accepted_write_count: metrics.deposition_accepted_write_count,
            importance_coverage_rate,
            deposition_accept_rate,
            paraphrase_miss_proxy_rate,
            vector_candidate_readiness,
            advisory_notes: vec![
                "vector_candidate_readiness is advisory and does not enable vector behavior"
                    .to_owned(),
                "paraphrase_miss_proxy is not semantic labeling".to_owned(),
            ],
            degraded_reason: None,
        })
    }
}

fn rate(numerator: u32, denominator: u32) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        numerator as f64 / denominator as f64
    }
}

fn percentile(mut values: Vec<u32>, quantile: f64) -> u32 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let rank = (quantile * values.len() as f64).ceil() as usize;
    values[rank.saturating_sub(1).min(values.len() - 1)]
}

fn determine_vector_candidate_readiness(
    committed_memory_count: u32,
    turn_sample_count: u32,
    skipped_rate: f64,
    keyword_fallback_rate: f64,
    importance_coverage_rate: f64,
    paraphrase_miss_proxy_rate: f64,
    deposition_accept_rate: f64,
) -> VectorCandidateReadiness {
    if committed_memory_count < 50 || turn_sample_count < 100 {
        return VectorCandidateReadiness::Insufficient;
    }
    if skipped_rate <= 0.15 && keyword_fallback_rate <= 0.20 {
        return VectorCandidateReadiness::Insufficient;
    }
    if importance_coverage_rate >= 0.10
        && paraphrase_miss_proxy_rate > 0.10
        && deposition_accept_rate > 0.0
    {
        VectorCandidateReadiness::CandidateReady
    } else {
        VectorCandidateReadiness::Observe
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryFtsBackfillStatus {
    pub inserted_count: u32,
    pub covered_memory_count: u32,
    pub total_memory_count: u32,
    pub ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryDepositionKind {
    Preference,
    Decision,
    Commitment,
    ToolRule,
    ProjectFact,
}

impl MemoryDepositionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Preference => "preference",
            Self::Decision => "decision",
            Self::Commitment => "commitment",
            Self::ToolRule => "tool_rule",
            Self::ProjectFact => "project_fact",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryDepositionSource {
    RuntimeEventRange,
    ToolOutcome,
    LearningPromotion,
    OperatorRequest,
}

impl MemoryDepositionSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RuntimeEventRange => "runtime_event_range",
            Self::ToolOutcome => "tool_outcome",
            Self::LearningPromotion => "learning_promotion",
            Self::OperatorRequest => "operator_request",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryImportanceSignal {
    ExplicitUserEdict,
    RepeatedToolFailure,
    StableWorkspaceDecision,
}

impl MemoryImportanceSignal {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ExplicitUserEdict => "explicit_user_edict",
            Self::RepeatedToolFailure => "repeated_tool_failure",
            Self::StableWorkspaceDecision => "stable_workspace_decision",
        }
    }

    pub fn recall_boost(self) -> u32 {
        match self {
            Self::ExplicitUserEdict => 8,
            Self::RepeatedToolFailure => 6,
            Self::StableWorkspaceDecision => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryImportanceTag {
    High,
    Medium,
    Low,
}

impl MemoryImportanceTag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    pub fn recall_boost(self) -> u32 {
        match self {
            Self::High => 8,
            Self::Medium => 6,
            Self::Low => 4,
        }
    }

    pub fn from_signal(signal: MemoryImportanceSignal) -> Self {
        match signal {
            MemoryImportanceSignal::ExplicitUserEdict => Self::High,
            MemoryImportanceSignal::RepeatedToolFailure => Self::Medium,
            MemoryImportanceSignal::StableWorkspaceDecision => Self::Low,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryImportanceSource {
    DepositionAccepted,
    OperatorOverride,
    HeuristicExtract,
}

impl MemoryImportanceSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DepositionAccepted => "deposition_accepted",
            Self::OperatorOverride => "operator_override",
            Self::HeuristicExtract => "heuristic_extract",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryImportanceReviewState {
    Proposed,
    Committed,
    Rejected,
    Overridden,
}

impl MemoryImportanceReviewState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Committed => "committed",
            Self::Rejected => "rejected",
            Self::Overridden => "overridden",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryImportanceRecord {
    pub workspace_id: String,
    pub memory_id: MemoryId,
    pub tag: MemoryImportanceTag,
    pub signal: MemoryImportanceSignal,
    pub source: MemoryImportanceSource,
    pub review_state: MemoryImportanceReviewState,
    pub operator_note: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl MemoryImportanceRecord {
    pub fn new_proposal(
        workspace_id: String,
        memory_id: MemoryId,
        tag: MemoryImportanceTag,
        signal: MemoryImportanceSignal,
        source: MemoryImportanceSource,
        now: OffsetDateTime,
    ) -> Result<Self> {
        let record = Self {
            workspace_id,
            memory_id,
            tag,
            signal,
            source,
            review_state: MemoryImportanceReviewState::Proposed,
            operator_note: None,
            created_at: now,
            updated_at: now,
        };
        record.validate()?;
        Ok(record)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "memory importance workspace_id is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryDepositionDecision {
    Propose,
    Accept,
    Reject,
    Skip,
    Degrade,
}

impl MemoryDepositionDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Propose => "propose",
            Self::Accept => "accept",
            Self::Reject => "reject",
            Self::Skip => "skip",
            Self::Degrade => "degrade",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryDepositionState {
    Proposed,
    Accepted,
    Rejected,
    Skipped,
    Degraded,
}

impl MemoryDepositionState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Skipped => "skipped",
            Self::Degraded => "degraded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryDepositionSkipReason {
    PolicyDisabled,
    LowConfidence,
    Duplicate,
    PendingLearningIntent,
    BudgetExceeded,
}

impl MemoryDepositionSkipReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PolicyDisabled => "policy_disabled",
            Self::LowConfidence => "low_confidence",
            Self::Duplicate => "duplicate",
            Self::PendingLearningIntent => "pending_learning_intent",
            Self::BudgetExceeded => "budget_exceeded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryDepositionDegradedReason {
    StoreUnavailable,
    ExtractionFailed,
    ValidationFailed,
    Timeout,
    BudgetExceeded,
    ReentrySuppressed,
}

impl MemoryDepositionDegradedReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StoreUnavailable => "store_unavailable",
            Self::ExtractionFailed => "extraction_failed",
            Self::ValidationFailed => "validation_failed",
            Self::Timeout => "timeout",
            Self::BudgetExceeded => "budget_exceeded",
            Self::ReentrySuppressed => "reentry_suppressed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryArchivistMode {
    Off,
    Deterministic,
    LlmAssisted,
}

impl MemoryArchivistMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Deterministic => "deterministic",
            Self::LlmAssisted => "llm_assisted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryArchivistTrigger {
    ExplicitOnly,
    Threshold,
}

impl MemoryArchivistTrigger {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ExplicitOnly => "explicit_only",
            Self::Threshold => "threshold",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryArchivistPreset {
    Disabled,
    #[default]
    ExplicitOnly,
    BackgroundExplicit,
    Threshold,
}

impl MemoryArchivistPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ExplicitOnly => "explicit_only",
            Self::BackgroundExplicit => "background_explicit",
            Self::Threshold => "threshold",
        }
    }

    pub fn allows_explicit(self) -> bool {
        !matches!(self, Self::Disabled)
    }

    pub fn allows_background_explicit(self) -> bool {
        matches!(self, Self::BackgroundExplicit)
    }

    pub fn allows_threshold(self) -> bool {
        matches!(self, Self::Threshold)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryArchivistThresholds {
    pub enabled: bool,
    pub turn_count: u32,
    pub tool_call_count: u32,
    pub context_pressure_basis_points: u16,
    pub min_token_growth: u32,
    pub min_tool_calls: u32,
    pub min_turns_between: u32,
    pub max_source_events: u32,
    pub max_candidates: u32,
    pub max_preview_chars: u32,
    pub timeout_ms: u64,
}

impl Default for MemoryArchivistThresholds {
    fn default() -> Self {
        Self {
            enabled: false,
            turn_count: 20,
            tool_call_count: 12,
            context_pressure_basis_points: 7_500,
            min_token_growth: 4_000,
            min_tool_calls: 8,
            min_turns_between: 4,
            max_source_events: 64,
            max_candidates: 8,
            max_preview_chars: 512,
            timeout_ms: 2_000,
        }
    }
}

impl MemoryArchivistThresholds {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.turn_count > 0
                || self.tool_call_count > 0
                || self.context_pressure_basis_points > 0,
            "at least one memory archivist threshold is required"
        );
        ensure!(
            self.context_pressure_basis_points <= 10_000,
            "memory archivist context pressure threshold must be at most 10000 basis points"
        );
        ensure!(
            (1..=4_096).contains(&self.max_source_events),
            "memory archivist max_source_events must be between 1 and 4096"
        );
        ensure!(
            (1..=128).contains(&self.max_candidates),
            "memory archivist max_candidates must be between 1 and 128"
        );
        ensure!(
            (1..=16_384).contains(&self.max_preview_chars),
            "memory archivist max_preview_chars must be between 1 and 16384"
        );
        ensure!(
            (1..=60_000).contains(&self.timeout_ms),
            "memory archivist timeout_ms must be between 1 and 60000"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryArchivistThresholdInput {
    pub turn_count: u32,
    pub tool_call_count: u32,
    pub context_pressure_basis_points: Option<u16>,
    pub token_growth: u32,
    pub turns_since_last_archivist: u32,
    pub extraction_in_progress: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryArchivistThresholdOutcome {
    Disabled,
    BelowThreshold,
    TurnCount,
    ToolCallCount,
    ContextPressure,
    PressureUnavailable,
    GrowthToolsTurns,
    ExtractionInProgress,
    TurnsBetween,
    TokenGrowth,
    MinimumToolCallsNotMet,
}

impl MemoryArchivistThresholdOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::BelowThreshold => "below_threshold",
            Self::TurnCount => "turn_count",
            Self::ToolCallCount => "tool_call_count",
            Self::ContextPressure => "context_pressure",
            Self::PressureUnavailable => "pressure_unavailable",
            Self::GrowthToolsTurns => "growth_tools_turns",
            Self::ExtractionInProgress => "extraction_in_progress",
            Self::TurnsBetween => "turns_between",
            Self::TokenGrowth => "token_growth",
            Self::MinimumToolCallsNotMet => "minimum_tool_calls_not_met",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryArchivistThresholdEvaluation {
    pub outcome: MemoryArchivistThresholdOutcome,
    pub fired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryDepositionPolicy {
    pub enabled: bool,
    pub archivist_mode: MemoryArchivistMode,
    pub archivist_trigger: MemoryArchivistTrigger,
    #[serde(default)]
    pub preset: MemoryArchivistPreset,
    #[serde(default)]
    pub thresholds: MemoryArchivistThresholds,
    pub max_source_events: u32,
    pub max_candidates: u32,
    pub max_preview_chars: u32,
    pub duplicate_window: u32,
    pub auto_accept_kinds: Vec<MemoryDepositionKind>,
    pub timeout_ms: u64,
}

impl Default for MemoryDepositionPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            archivist_mode: MemoryArchivistMode::Off,
            archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
            preset: MemoryArchivistPreset::ExplicitOnly,
            thresholds: MemoryArchivistThresholds::default(),
            max_source_events: 64,
            max_candidates: 8,
            max_preview_chars: 512,
            duplicate_window: 100,
            auto_accept_kinds: Vec::new(),
            timeout_ms: 2_000,
        }
    }
}

impl MemoryDepositionPolicy {
    pub fn validate(&self) -> Result<()> {
        if self.preset == MemoryArchivistPreset::Threshold {
            ensure!(
                self.thresholds.enabled,
                "threshold preset requires explicit threshold enablement"
            );
            self.thresholds.validate()?;
        } else {
            ensure!(
                !self.thresholds.enabled,
                "memory archivist thresholds require threshold preset"
            );
        }
        Ok(())
    }
}

pub fn evaluate_memory_archivist_threshold(
    policy: &MemoryDepositionPolicy,
    input: MemoryArchivistThresholdInput,
) -> MemoryArchivistThresholdEvaluation {
    let thresholds = &policy.thresholds;
    let legacy_outcome = || {
        if thresholds.turn_count > 0 && input.turn_count >= thresholds.turn_count {
            MemoryArchivistThresholdOutcome::TurnCount
        } else if thresholds.tool_call_count > 0
            && input.tool_call_count >= thresholds.tool_call_count
        {
            MemoryArchivistThresholdOutcome::ToolCallCount
        } else if thresholds.context_pressure_basis_points > 0 {
            match input.context_pressure_basis_points {
                Some(value) if value >= thresholds.context_pressure_basis_points => {
                    MemoryArchivistThresholdOutcome::ContextPressure
                }
                Some(_) => MemoryArchivistThresholdOutcome::BelowThreshold,
                None => MemoryArchivistThresholdOutcome::PressureUnavailable,
            }
        } else {
            MemoryArchivistThresholdOutcome::BelowThreshold
        }
    };
    let refined_thresholds = thresholds.min_token_growth > 0
        || thresholds.min_tool_calls > 0
        || thresholds.min_turns_between > 0;
    let outcome = if !policy.enabled || !policy.preset.allows_threshold() || !thresholds.enabled {
        MemoryArchivistThresholdOutcome::Disabled
    } else if input.extraction_in_progress {
        MemoryArchivistThresholdOutcome::ExtractionInProgress
    } else if !refined_thresholds {
        legacy_outcome()
    } else if thresholds.min_turns_between > 0
        && input.turns_since_last_archivist < thresholds.min_turns_between
    {
        MemoryArchivistThresholdOutcome::TurnsBetween
    } else if thresholds.min_token_growth > 0 && input.token_growth < thresholds.min_token_growth {
        MemoryArchivistThresholdOutcome::TokenGrowth
    } else if thresholds.min_tool_calls > 0 && input.tool_call_count < thresholds.min_tool_calls {
        MemoryArchivistThresholdOutcome::MinimumToolCallsNotMet
    } else if thresholds.min_token_growth > 0
        || thresholds.min_tool_calls > 0
        || thresholds.min_turns_between > 0
    {
        MemoryArchivistThresholdOutcome::GrowthToolsTurns
    } else {
        legacy_outcome()
    };
    MemoryArchivistThresholdEvaluation {
        fired: matches!(
            outcome,
            MemoryArchivistThresholdOutcome::TurnCount
                | MemoryArchivistThresholdOutcome::ToolCallCount
                | MemoryArchivistThresholdOutcome::ContextPressure
                | MemoryArchivistThresholdOutcome::GrowthToolsTurns
        ),
        outcome,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryDepositionCandidateId(pub Uuid);

#[derive(Debug, Clone)]
pub struct MemoryDepositionAdmission {
    pub candidate: MemoryDepositionCandidate,
    pub accepted_memory: Option<MemoryRecord>,
}

#[derive(Debug, Clone)]
pub struct MemoryDepositionAdmissionReceipt {
    pub candidate: MemoryDepositionCandidate,
    pub inserted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryArchivistProgress {
    pub workspace_id: String,
    pub session_id: SessionId,
    pub scanned_through_sequence: i64,
    pub pending_through_sequence: Option<i64>,
    pub revision: u64,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default)]
pub struct MemoryArchivistWindowMetrics {
    pub payload_utf8_bytes: u64,
    pub completed_turns: u32,
    pub completed_tool_calls: u32,
}

#[derive(Debug, Clone)]
pub struct MemoryArchivistPageItem {
    pub sequence_no: i64,
    pub admission: Option<MemoryDepositionAdmission>,
}

#[derive(Debug, Clone)]
pub struct MemoryArchivistPageCommit {
    pub workspace_id: String,
    pub session_id: SessionId,
    pub expected_revision: Option<u64>,
    pub pending_through_sequence: i64,
    pub items: Vec<MemoryArchivistPageItem>,
    pub max_source_events: usize,
    pub max_candidates: usize,
    pub run: MemoryDepositionRunSummary,
}

#[derive(Debug, Clone)]
pub enum MemoryArchivistPageCommitOutcome {
    Committed {
        progress: MemoryArchivistProgress,
        run: MemoryDepositionRunSummary,
    },
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryDepositionRunId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryDepositionCandidate {
    pub candidate_id: MemoryDepositionCandidateId,
    pub workspace_id: String,
    pub scope: MemoryScope,
    pub kind: MemoryDepositionKind,
    pub state: MemoryDepositionState,
    pub source: MemoryDepositionSource,
    pub rule_sub_key: Option<String>,
    pub duplicate_key: String,
    pub title_preview: String,
    pub content_preview: String,
    pub confidence_label: String,
    #[serde(default)]
    pub importance_signal: Option<MemoryImportanceSignal>,
    pub reason: String,
    pub source_event_ids: Vec<String>,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
    pub skip_reason: Option<MemoryDepositionSkipReason>,
    pub degraded_reason: Option<MemoryDepositionDegradedReason>,
    pub accepted_memory_id: Option<MemoryId>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl MemoryDepositionCandidate {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        workspace_id: String,
        scope: MemoryScope,
        kind: MemoryDepositionKind,
        source: MemoryDepositionSource,
        rule_sub_key: String,
        title_preview: String,
        content_preview: String,
        confidence_label: String,
        now: OffsetDateTime,
    ) -> Result<Self> {
        let rule_sub_key = (!rule_sub_key.trim().is_empty()).then_some(rule_sub_key);
        let duplicate_key = derive_memory_deposition_duplicate_key_v2(
            &workspace_id,
            &scope,
            kind,
            rule_sub_key.as_deref().unwrap_or_default(),
            &content_preview,
        )?;
        let candidate = Self {
            candidate_id: MemoryDepositionCandidateId(Uuid::new_v4()),
            workspace_id,
            scope,
            kind,
            state: MemoryDepositionState::Proposed,
            source,
            rule_sub_key,
            duplicate_key,
            title_preview,
            content_preview,
            confidence_label,
            importance_signal: None,
            reason: "deterministic deposition candidate".to_owned(),
            source_event_ids: Vec::new(),
            source_sequence_start: None,
            source_sequence_end: None,
            skip_reason: None,
            degraded_reason: None,
            accepted_memory_id: None,
            created_at: now,
            updated_at: now,
        };
        candidate.validate()?;
        Ok(candidate)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "memory deposition workspace_id is required"
        );
        ensure!(
            !self.title_preview.trim().is_empty(),
            "memory deposition title_preview is required"
        );
        ensure!(
            !self.content_preview.trim().is_empty(),
            "memory deposition content_preview is required"
        );
        ensure!(
            !self.confidence_label.trim().is_empty(),
            "memory deposition confidence_label is required"
        );
        ensure!(
            !self.duplicate_key.trim().is_empty(),
            "memory deposition duplicate_key is required"
        );
        if matches!(self.kind, MemoryDepositionKind::ToolRule) {
            ensure!(
                self.rule_sub_key
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty()),
                "memory deposition tool_rule requires rule_sub_key"
            );
        }
        ensure!(
            !contains_obvious_secret_marker(&self.title_preview)
                && !contains_obvious_secret_marker(&self.content_preview),
            "memory deposition preview must not contain raw secret markers"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryDepositionRunSummary {
    pub run_id: MemoryDepositionRunId,
    pub workspace_id: String,
    #[serde(default)]
    pub session_id: Option<SessionId>,
    pub trigger: String,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
    pub proposed_count: u32,
    pub skipped_count: u32,
    pub degraded_count: u32,
    #[serde(default)]
    pub degraded_reason: Option<MemoryDepositionDegradedReason>,
    pub duplicate_count: u32,
    pub created_at: OffsetDateTime,
}

impl MemoryDepositionRunSummary {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        workspace_id: String,
        trigger: String,
        source_sequence_start: i64,
        source_sequence_end: i64,
        proposed_count: u32,
        skipped_count: u32,
        duplicate_count: u32,
        now: OffsetDateTime,
    ) -> Result<Self> {
        let summary = Self {
            run_id: MemoryDepositionRunId(Uuid::new_v4()),
            workspace_id,
            trigger,
            session_id: None,
            source_sequence_start: Some(source_sequence_start),
            source_sequence_end: Some(source_sequence_end),
            proposed_count,
            skipped_count,
            degraded_count: 0,
            degraded_reason: None,
            duplicate_count,
            created_at: now,
        };
        summary.validate()?;
        Ok(summary)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "memory deposition run workspace_id is required"
        );
        ensure!(
            !self.trigger.trim().is_empty(),
            "memory deposition run trigger is required"
        );
        if let (Some(start), Some(end)) = (self.source_sequence_start, self.source_sequence_end) {
            ensure!(
                start >= 0,
                "memory deposition run source_sequence_start must be >= 0"
            );
            ensure!(
                end >= start,
                "memory deposition run source_sequence_end must be >= source_sequence_start"
            );
        }
        Ok(())
    }
}

pub fn derive_memory_deposition_duplicate_key(
    scope: &MemoryScope,
    kind: MemoryDepositionKind,
    rule_sub_key: &str,
    content_preview: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content_preview.trim().to_ascii_lowercase().as_bytes());
    let digest = hex_lower(hasher.finalize().as_slice());
    format!(
        "{}:{}:{}:{}",
        scope.as_str(),
        kind.as_str(),
        rule_sub_key.trim(),
        &digest[..16]
    )
}

pub fn derive_memory_deposition_duplicate_key_v2(
    workspace_id: &str,
    scope: &MemoryScope,
    kind: MemoryDepositionKind,
    rule_sub_key: &str,
    content_preview: &str,
) -> Result<String> {
    let namespace = match scope {
        MemoryScope::User => "global-single-user",
        MemoryScope::Workspace if !workspace_id.trim().is_empty() => workspace_id,
        _ => {
            return Err(anyhow!(
                "deposition requires USER or a named WORKSPACE scope"
            ))
        }
    };
    let normalized = content_preview.trim().to_ascii_lowercase();
    let mut hasher = Sha256::new();
    for field in [
        "zen-agent.memory-deposition.v2",
        scope.as_str(),
        namespace,
        kind.as_str(),
        rule_sub_key.trim(),
        normalized.as_str(),
    ] {
        hasher.update((field.len() as u64).to_be_bytes());
        hasher.update(field.as_bytes());
    }
    Ok(format!("v2:{}", hex_lower(hasher.finalize().as_slice())))
}

/// Owner-partitioned deposition duplicate key (`v3`) so `MemoryScope::User` depositions
/// from distinct Team members never collide or expose another user's candidate metadata.
pub fn derive_memory_deposition_duplicate_key_v3(
    owner_id: &crate::UserId,
    workspace_id: &str,
    scope: &MemoryScope,
    kind: MemoryDepositionKind,
    rule_sub_key: &str,
    content_preview: &str,
) -> Result<String> {
    let owner_ns = format!("owner:{}", owner_id.0);
    let namespace = match scope {
        MemoryScope::User => owner_ns.as_str(),
        MemoryScope::Workspace if !workspace_id.trim().is_empty() => workspace_id,
        _ => {
            return Err(anyhow!(
                "deposition requires USER or a named WORKSPACE scope"
            ))
        }
    };
    let normalized = content_preview.trim().to_ascii_lowercase();
    let mut hasher = Sha256::new();
    for field in [
        "zen-agent.memory-deposition.v3",
        scope.as_str(),
        namespace,
        kind.as_str(),
        rule_sub_key.trim(),
        normalized.as_str(),
    ] {
        hasher.update((field.len() as u64).to_be_bytes());
        hasher.update(field.as_bytes());
    }
    Ok(format!("v3:{}", hex_lower(hasher.finalize().as_slice())))
}

fn contains_obvious_secret_marker(value: &str) -> bool {
    // A redacted field name is not a credential. Normalize only for validation;
    // previews themselves retain their original UTF-8 text and punctuation.
    let mut lower = value
        .chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\''))
        .collect::<String>()
        .to_ascii_lowercase();
    for key in [
        "api_key",
        "api-key",
        "token",
        "secret",
        "password",
        "authorization",
    ] {
        for separator in ["=", ":"] {
            let safe = format!("{key}{separator}[redacted]");
            let mut offset = 0;
            while let Some(position) = lower[offset..].find(&safe) {
                let start = offset + position;
                let end = start + safe.len();
                if lower[end..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_')
                {
                    lower.replace_range(start..end, "");
                    offset = start;
                } else {
                    offset = end;
                }
            }
        }
    }
    lower.contains("sk-")
        || lower.contains("api_key")
        || lower.contains("api-key")
        || lower.contains("secret=")
        || lower.contains("token=")
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryEvidenceChunkId(pub String);

impl MemoryEvidenceChunkId {
    pub fn from_content_address(
        normalized_content: &str,
        source_kind: &str,
        source_identity: &str,
        chunk_index: u32,
        normalization_version: &str,
    ) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(normalized_content.as_bytes());
        hasher.update(b"\nsource_kind=");
        hasher.update(source_kind.as_bytes());
        hasher.update(b"\nsource_identity=");
        hasher.update(source_identity.as_bytes());
        hasher.update(b"\nchunk_index=");
        hasher.update(chunk_index.to_string().as_bytes());
        hasher.update(b"\nnormalization_version=");
        hasher.update(normalization_version.as_bytes());
        Self(format!("mev:{}", hex_lower(hasher.finalize().as_slice())))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryEvidenceSourceKind {
    RuntimeEvent,
    TranscriptItem,
    ToolOutputProjection,
    ChannelMessage,
    LearningIntentRouteResult,
    Manual,
}

impl MemoryEvidenceSourceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RuntimeEvent => "RUNTIME_EVENT",
            Self::TranscriptItem => "TRANSCRIPT_ITEM",
            Self::ToolOutputProjection => "TOOL_OUTPUT_PROJECTION",
            Self::ChannelMessage => "CHANNEL_MESSAGE",
            Self::LearningIntentRouteResult => "LEARNING_INTENT_ROUTE_RESULT",
            Self::Manual => "MANUAL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryEvidenceLifecycleState {
    Admitted,
    Dropped,
    Buffered,
    Sealed,
}

impl MemoryEvidenceLifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Admitted => "ADMITTED",
            Self::Dropped => "DROPPED",
            Self::Buffered => "BUFFERED",
            Self::Sealed => "SEALED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryEvidenceReviewState {
    Accepted,
    PendingReview,
    Rejected,
}

impl MemoryEvidenceReviewState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Accepted => "ACCEPTED",
            Self::PendingReview => "PENDING_REVIEW",
            Self::Rejected => "REJECTED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEvidenceProvenance {
    pub source_kind: MemoryEvidenceSourceKind,
    pub source_identity: String,
    pub source_session_id: Option<SessionId>,
    pub source_task_id: Option<TaskId>,
    pub source_goal_id: Option<String>,
    pub source_tool_call_id: Option<String>,
    pub source_channel_id: Option<String>,
    pub source_runtime_event_id: Option<String>,
    pub captured_at: OffsetDateTime,
    pub normalization_version: String,
}

impl MemoryEvidenceProvenance {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.source_identity.trim().is_empty(),
            "memory evidence provenance source_identity is required"
        );
        ensure!(
            !self.normalization_version.trim().is_empty(),
            "memory evidence provenance normalization_version is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEvidenceChunk {
    pub chunk_id: MemoryEvidenceChunkId,
    pub workspace_id: String,
    pub normalized_content: String,
    pub chunk_index: u32,
    pub score: u8,
    pub lifecycle_state: MemoryEvidenceLifecycleState,
    pub review_state: MemoryEvidenceReviewState,
    pub provenance: MemoryEvidenceProvenance,
    pub content_byte_count: usize,
    pub drop_reason: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl MemoryEvidenceChunk {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chunk_id: MemoryEvidenceChunkId,
        workspace_id: impl Into<String>,
        normalized_content: impl Into<String>,
        chunk_index: u32,
        score: u8,
        lifecycle_state: MemoryEvidenceLifecycleState,
        review_state: MemoryEvidenceReviewState,
        provenance: MemoryEvidenceProvenance,
        now: OffsetDateTime,
    ) -> Result<Self> {
        let workspace_id = workspace_id.into();
        let normalized_content = normalized_content.into();
        let content_byte_count = normalized_content.len();
        let chunk = Self {
            chunk_id,
            workspace_id,
            normalized_content,
            chunk_index,
            score,
            lifecycle_state,
            review_state,
            provenance,
            content_byte_count,
            drop_reason: None,
            created_at: now,
            updated_at: now,
        };
        chunk.validate()?;
        Ok(chunk)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.chunk_id.0.trim().is_empty(),
            "memory evidence chunk_id is required"
        );
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "memory evidence workspace_id is required"
        );
        ensure!(
            !self.normalized_content.trim().is_empty(),
            "memory evidence normalized_content is required"
        );
        ensure!(self.score <= 100, "memory evidence score must be <= 100");
        self.provenance.validate()?;
        Ok(())
    }

    pub fn is_prompt_eligible(&self) -> bool {
        matches!(self.lifecycle_state, MemoryEvidenceLifecycleState::Admitted)
            && matches!(self.review_state, MemoryEvidenceReviewState::Accepted)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEvidenceSourceLink {
    pub chunk_id: MemoryEvidenceChunkId,
    pub source_kind: MemoryEvidenceSourceKind,
    pub source_identity: String,
    pub source_detail_json: String,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEvidenceIngestBatch {
    pub workspace_id: String,
    pub chunks: Vec<MemoryEvidenceChunk>,
    pub source_links: Vec<MemoryEvidenceSourceLink>,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEvidenceIngestReceipt {
    pub admitted_count: u32,
    pub dropped_count: u32,
    pub duplicate_count: u32,
    pub chunk_ids: Vec<MemoryEvidenceChunkId>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryEvidenceRetrievalScope {
    Goal,
    Session,
    Workspace,
}

impl MemoryEvidenceRetrievalScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Goal => "GOAL",
            Self::Session => "SESSION",
            Self::Workspace => "WORKSPACE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEvidenceQuery {
    pub workspace_id: String,
    pub scope: MemoryEvidenceRetrievalScope,
    pub goal_id: Option<String>,
    pub session_id: Option<SessionId>,
    pub include_lifecycle_states: Option<Vec<MemoryEvidenceLifecycleState>>,
    pub include_review_states: Option<Vec<MemoryEvidenceReviewState>>,
    pub limit: u32,
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod v0304_memory_scope_tests {
    use super::*;

    #[test]
    fn validate_external_scope_accepts_safe_keys_and_rejects_control_or_traversal() {
        for valid in [
            "project:p_01",
            "repo:org/app",
            "workspace-a",
            "x",
        ] {
            assert!(
                validate_external_scope(valid).is_ok(),
                "expected `{valid}` to be accepted"
            );
        }
        let oversized = format!("project:{}", "a".repeat(121));
        for invalid in [
            "",
            "..",
            "project:..",
            "project:../escape",
            "project:alpha beta",
            "project:alpha\nbeta",
            "project:alpha\u{0007}",
            "Project:Upper",
            "-leading",
            "/absolute",
            oversized.as_str(),
        ] {
            assert!(
                validate_external_scope(invalid).is_err(),
                "expected `{invalid}` to be rejected"
            );
        }
        let mut record = MemoryRecord::new_user(
            "preference".to_owned(),
            "content".to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        );
        assert_eq!(record.authority_level, MemoryAuthorityLevel::AdvisoryPreference);
        assert_eq!(record.external_scope, None);
        record.external_scope = Some("project:p_01".to_owned());
        assert!(record.validate().is_ok());
        record.external_scope = Some("../bad".to_owned());
        assert!(record.validate().is_err());
        let legacy_source = MemoryRecord::new_user(
            "legacy".to_owned(),
            "legacy".to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        );
        let mut legacy_value = serde_json::to_value(&legacy_source).expect("serialize legacy");
        let object = legacy_value.as_object_mut().expect("object");
        assert!(object.remove("authority_level").is_some());
        assert!(!object.contains_key("external_scope"));
        let legacy: MemoryRecord =
            serde_json::from_value(legacy_value).expect("legacy memory record must deserialize with defaults");
        assert_eq!(legacy.authority_level, MemoryAuthorityLevel::AdvisoryPreference);
        assert_eq!(legacy.external_scope, None);
    }
}
