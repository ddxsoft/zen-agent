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
        }
    }

    pub fn validate(&self) -> Result<()> {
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
pub enum MemoryRecallDegradedReason {
    FtsUnavailable,
    KeywordFallback,
    EmptyQuery,
    StoreErrorFallback,
    ScoreUnavailable,
}

impl MemoryRecallDegradedReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FtsUnavailable => "fts_unavailable",
            Self::KeywordFallback => "keyword_fallback",
            Self::EmptyQuery => "empty_query",
            Self::StoreErrorFallback => "store_error_fallback",
            Self::ScoreUnavailable => "score_unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecallQuery {
    pub workspace_id: String,
    pub session_id: Option<SessionId>,
    pub scopes: Vec<MemoryScope>,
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
        let content_byte_count = normalized_content.as_bytes().len();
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
