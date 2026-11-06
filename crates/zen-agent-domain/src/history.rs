//! History evidence contracts. Authority is supplied by trusted composition,
//! never deserialized from a tool request.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{RetrievalOwner, RuntimeEventId, SessionId};

pub const HISTORY_SESSION_LIMIT: usize = 1_024;
pub const HISTORY_SEARCH_BYTES: usize = 16 * 1024;
pub const HISTORY_READ_BYTES: usize = 32 * 1024;
pub const HISTORY_MESSAGE_BYTES: usize = 8 * 1024;
pub const HISTORY_SOURCE_BYTES: usize = 256 * 1024;
pub const HISTORY_SOURCE_PAGE_BYTES: usize = 512 * 1024;

pub fn history_input_schema(name: &str) -> Result<crate::ToolInputSchema> {
    use serde_json::json;
    let handle = json!({"type":"string","minLength":1,"maxLength":256,"description":"Opaque issued handle, maximum 256 UTF-8 bytes."});
    let search_cursor = json!({"type":"string","minLength":1,"maxLength":256,"description":"Opaque next_cursor from this turn, maximum 256 UTF-8 bytes. When paging, keep query, all filters and limit unchanged. To change any argument, start a new search without cursor."});
    let read_cursor = json!({"type":"string","minLength":1,"maxLength":256,"description":"Opaque next_cursor from this turn, maximum 256 UTF-8 bytes. When paging, keep reference, before and after unchanged. To change them, start a new read without cursor."});
    let neighbors = json!({"type":"integer","minimum":0,"maximum":10,"default":3});
    let (properties, required) = match name {
        "native.history.search" => (
            json!({
                "query":{"type":"string","minLength":1,"maxLength":2048,"description":"Literal search, maximum 2048 UTF-8 bytes."},
                "session_id":{"type":"string","format":"uuid","description":"Optional filter within the authorized sessions; grants no access."},
                "after":{"type":"string","format":"date-time"},"before":{"type":"string","format":"date-time"},
                "role":{"type":"string","enum":["user","assistant"]},
                "limit":{"type":"integer","minimum":1,"maximum":20,"default":5},"cursor":search_cursor
            }),
            json!(["query"]),
        ),
        "native.history.read" => (
            json!({"reference":handle,"before":neighbors,"after":neighbors,"cursor":read_cursor}),
            json!(["reference"]),
        ),
        _ => anyhow::bail!("history.unknown_tool"),
    };
    crate::ToolInputSchema::from_json_schema(
        json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryAccessScope {
    pub owner: RetrievalOwner,
    pub allowed_session_ids: Vec<SessionId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "HistorySearchWire")]
pub struct HistorySearch {
    pub query: String,
    pub session_id: Option<SessionId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub after: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub before: Option<OffsetDateTime>,
    pub role: Option<HistoryRole>,
    pub limit: u16,
    pub cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistorySearchWire {
    query: String,
    session_id: Option<SessionId>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    after: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    before: Option<OffsetDateTime>,
    role: Option<HistoryRole>,
    #[serde(default = "search_limit")]
    limit: u16,
    cursor: Option<String>,
}
fn search_limit() -> u16 {
    5
}
fn neighbor_count() -> u8 {
    3
}

fn valid_handle(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

impl HistorySearch {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.query.trim().is_empty() && self.query.len() <= 2048,
            "history.invalid_query"
        );
        ensure!((1..=20).contains(&self.limit), "history.invalid_limit");
        ensure!(
            self.cursor.as_deref().is_none_or(valid_handle),
            "history.invalid_cursor"
        );
        ensure!(
            self.after.zip(self.before).is_none_or(|(a, b)| a < b),
            "history.invalid_time_range"
        );
        Ok(())
    }
}
impl TryFrom<HistorySearchWire> for HistorySearch {
    type Error = anyhow::Error;
    fn try_from(value: HistorySearchWire) -> Result<Self> {
        let result = Self {
            query: value.query,
            session_id: value.session_id,
            after: value.after,
            before: value.before,
            role: value.role,
            limit: value.limit,
            cursor: value.cursor,
        };
        result.validate()?;
        Ok(result)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryAnchor {
    pub session_id: SessionId,
    pub event_id: RuntimeEventId,
    pub sequence_no: i64,
    pub source_digest: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryHit {
    pub anchor: HistoryAnchor,
    pub message_id: String,
    pub role: HistoryRole,
    #[serde(with = "time::serde::rfc3339")]
    pub recorded_at: OffsetDateTime,
    pub excerpt: String,
    pub provenance: String,
    pub lineage: String,
    pub start_byte: u32,
    pub end_byte: u32,
    pub source_bytes: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistorySearchPage {
    pub hits: Vec<HistoryHit>,
    pub next_cursor: Option<String>,
    pub complete: bool,
    pub indexed_through: i64,
    pub incomplete_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "HistoryReadWire")]
pub struct HistoryRead {
    pub reference: String,
    pub before: u8,
    pub after: u8,
    pub cursor: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryReadWire {
    reference: String,
    #[serde(default = "neighbor_count")]
    before: u8,
    #[serde(default = "neighbor_count")]
    after: u8,
    cursor: Option<String>,
}
impl HistoryRead {
    pub fn validate(&self) -> Result<()> {
        ensure!(valid_handle(&self.reference), "history.invalid_reference");
        ensure!(
            self.before <= 10 && self.after <= 10,
            "history.invalid_neighbors"
        );
        ensure!(
            self.cursor.as_deref().is_none_or(valid_handle),
            "history.invalid_cursor"
        );
        Ok(())
    }
}
impl TryFrom<HistoryReadWire> for HistoryRead {
    type Error = anyhow::Error;
    fn try_from(value: HistoryReadWire) -> Result<Self> {
        let result = Self {
            reference: value.reference,
            before: value.before,
            after: value.after,
            cursor: value.cursor,
        };
        result.validate()?;
        Ok(result)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryReadPage {
    pub messages: Vec<HistoryHit>,
    pub next_cursor: Option<String>,
    pub truncated: bool,
    pub unavailable_count: u16,
    pub unavailable_sources: Vec<HistoryUnavailableSource>,
    /// Authority receipts for full-message guarding and return-boundary checks.
    /// Raw event payloads must never enter a model/tool projection.
    #[serde(skip)]
    pub sources: Vec<HistorySourceContent>,
    #[serde(skip)]
    pub continuation: Option<HistoryReadContinuation>,
}

#[derive(Debug, Clone)]
pub struct HistoryReadContinuation {
    pub event_id: RuntimeEventId,
    /// Cursor after the remainder of a message that the content guard blocks.
    pub skip_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryUnavailableSource {
    pub anchor: HistoryAnchor,
    pub reason_code: String,
}

#[derive(Clone)]
pub struct HistorySourceContent {
    pub anchor: HistoryAnchor,
    pub content: String,
    pub event_kind: String,
    pub recorded_at: String,
    pub payload_json: String,
}
impl std::fmt::Debug for HistorySourceContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistorySourceContent")
            .field("anchor", &self.anchor)
            .field("payload_bytes", &self.payload_json.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default)]
pub struct HistoryProjectionProgress {
    pub scanned: u32,
    pub indexed: u32,
    pub skipped: u32,
    pub has_more: bool,
}
