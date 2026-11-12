//! Bounded metadata contracts. Runtime observations never become user/eval labels.
use crate::{RetrievalOwner, SessionId};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

pub const KNOWLEDGE_FEEDBACK_MAX_ROWS: u64 = 100_000;
pub const KNOWLEDGE_FEEDBACK_PRUNE_BATCH: u16 = 500;
pub const KNOWLEDGE_USAGE_MAX_BYTES: usize = 16 * 1024;

fn default_usage_days() -> u8 {
    7
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeUsageInput {
    #[serde(default = "default_usage_days")]
    pub days: u8,
}
pub fn knowledge_feedback_input_schema(name: &str) -> Result<crate::ToolInputSchema> {
    use serde_json::json;
    let (required, properties) = match name {
        "knowledge.feedback" => (
            json!(["request_id", "search_id", "label"]),
            json!({
                "request_id":{"type":"string","format":"uuid","description":"Client-generated UUID used for idempotent submission."},
                "search_id":{"type":"string","minLength":1,"maxLength":128},
                "source_id":{"type":"string","minLength":1,"maxLength":128},
                "content_version":{"type":"string","minLength":1,"maxLength":128},
                "label":{"type":"string","enum":["useful","not-useful","incorrect","outdated"],"description":"Agent observation only. Incorrect/outdated require source_id and content_version from a fetched result; never claims user or evaluation authority."}
            }),
        ),
        "knowledge.usage_report" => (
            json!([]),
            json!({"days":{"type":"integer","minimum":1,"maximum":30,"default":7}}),
        ),
        _ => anyhow::bail!("knowledge.feedback_invalid_tool"),
    };
    crate::ToolInputSchema::from_json_schema(
        json!({"type":"object","additionalProperties":false,"required":required,"properties":properties}),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KnowledgeUseKind {
    SearchCompleted,
    FetchSucceeded,
    FetchFailed,
    ConsumedByModel,
    CitedInFinal,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KnowledgeFeedbackOrigin {
    AgentObservation,
    UserFeedback,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KnowledgeFeedbackLabel {
    Useful,
    NotUseful,
    Incorrect,
    Outdated,
}
impl KnowledgeFeedbackLabel {
    pub fn requires_version(self) -> bool {
        matches!(self, Self::Incorrect | Self::Outdated)
    }
}

/// Only trusted orchestration constructs use events, never model parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnowledgeUseEvent {
    pub event_id: String,
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub turn_id: String,
    pub authorization_digest: String,
    pub search_id: String,
    pub source_id: Option<String>,
    pub content_version: Option<String>,
    pub policy_revision: String,
    pub tool_call_id: String,
    pub model_request_id: Option<String>,
    pub completion_event_id: Option<String>,
    pub result_count: Option<u32>,
    pub reason_code: Option<String>,
    pub kind: KnowledgeUseKind,
    pub recorded_at: OffsetDateTime,
}

/// Deliberately has no origin/workspace/note fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeFeedbackInput {
    pub request_id: String,
    pub search_id: String,
    pub source_id: Option<String>,
    pub content_version: Option<String>,
    pub label: KnowledgeFeedbackLabel,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeFeedbackReceipt {
    pub feedback_id: String,
    pub stored: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeUsageQuery {
    pub workspace_id: String,
    pub days: u8,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeSourceUsage {
    pub source_id: String,
    pub content_version: Option<String>,
    pub fetched: u64,
    pub consumed: u64,
    pub cited: u64,
    pub user_incorrect: u64,
    pub user_outdated: u64,
    pub agent_observations: u64,
    pub sample_count: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeUsageReport {
    pub days: u8,
    pub window_start: OffsetDateTime,
    pub window_end: OffsetDateTime,
    pub searches: u64,
    pub no_results: u64,
    pub search_failed: u64,
    pub fetched: u64,
    pub fetch_failed: u64,
    pub consumed: u64,
    pub cited: u64,
    pub user_useful: u64,
    pub user_not_useful: u64,
    pub user_incorrect: u64,
    pub user_outdated: u64,
    pub agent_observations: u64,
    pub dropped_count: u64,
    /// False if the profile filled before this workspace's counter existed.
    pub dropped_count_complete: bool,
    pub sample_count: u64,
    pub sources: Vec<KnowledgeSourceUsage>,
    pub sources_truncated: bool,
}

pub fn validate_knowledge_feedback_id(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.len() <= 128
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-:".contains(&c)),
        "knowledge.feedback_invalid_id"
    );
    Ok(())
}
pub fn validate_knowledge_feedback_owner(owner: &RetrievalOwner) -> Result<()> {
    validate_knowledge_feedback_workspace(&owner.workspace_id)?;
    for id in [&owner.task_id, &owner.turn_id, &owner.authorization_digest] {
        validate_knowledge_feedback_id(id)?;
    }
    Ok(())
}
/// Existing retrieval scopes allow UTF-8 workspace identities. The workspace
/// comes from trusted composition and is never returned as a source/path.
pub fn validate_knowledge_feedback_workspace(value: &str) -> Result<()> {
    ensure!(
        !value.trim().is_empty() && value.len() <= 128 && !value.chars().any(char::is_control),
        "knowledge.feedback_invalid_id"
    );
    Ok(())
}
pub fn knowledge_search_failed(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| {
        !matches!(
            r,
            "knowledge.search.ready" | "knowledge.search.zero_match" | "knowledge.search.degraded"
        )
    })
}
pub fn validate_knowledge_feedback_reason(reason: &str) -> Result<()> {
    let known = crate::KnowledgeReasonCode::from_code_lossy(reason).as_str() == reason
        || matches!(
            reason,
            "knowledge.resource_changed"
                | "knowledge.reference_unavailable"
                | "knowledge.fetch_failed"
                | "knowledge.source_unavailable"
                | "knowledge.disabled"
                | "knowledge.timeout"
                | "retrieval.content_blocked"
                | "retrieval.guard_unavailable"
                | "retrieval.cancelled"
                | "retrieval.timeout"
        );
    ensure!(known, "knowledge.feedback_invalid_reason");
    Ok(())
}
impl KnowledgeUseEvent {
    pub fn owner(&self) -> Result<RetrievalOwner> {
        Ok(RetrievalOwner {
            user_id: crate::UserId::local_single_user(),
            project_id: None,
            workspace_id: self.workspace_id.clone(),
            session_id: SessionId(
                uuid::Uuid::parse_str(&self.session_id)
                    .map_err(|_| anyhow::anyhow!("knowledge.feedback_invalid_id"))?,
            ),
            task_id: self.task_id.clone(),
            turn_id: self.turn_id.clone(),
            authorization_digest: self.authorization_digest.clone(),
        })
    }
    pub fn validate(&self) -> Result<()> {
        validate_knowledge_feedback_owner(&self.owner()?)?;
        for id in [
            &self.event_id,
            &self.search_id,
            &self.policy_revision,
            &self.tool_call_id,
        ] {
            validate_knowledge_feedback_id(id)?;
        }
        for id in [
            &self.source_id,
            &self.content_version,
            &self.model_request_id,
            &self.completion_event_id,
        ]
        .into_iter()
        .flatten()
        {
            validate_knowledge_feedback_id(id)?;
        }
        ensure!(
            self.source_id.is_some() || self.content_version.is_none(),
            "knowledge.feedback_invalid_source"
        );
        if let Some(reason) = &self.reason_code {
            validate_knowledge_feedback_reason(reason)?;
        }
        use KnowledgeUseKind::*;
        let valid = match self.kind {
            SearchCompleted => {
                self.source_id.is_none()
                    && self.result_count.is_some_and(|n| n <= 50)
                    && self.model_request_id.is_none()
                    && self.completion_event_id.is_none()
            }
            FetchSucceeded => {
                self.source_id.is_some()
                    && self.result_count.is_none()
                    && self.reason_code.is_none()
                    && self.model_request_id.is_none()
                    && self.completion_event_id.is_none()
            }
            FetchFailed => {
                self.result_count.is_none()
                    && self.reason_code.is_some()
                    && self.model_request_id.is_none()
                    && self.completion_event_id.is_none()
            }
            ConsumedByModel => {
                self.source_id.is_some()
                    && self.result_count.is_none()
                    && self.reason_code.is_none()
                    && self.model_request_id.is_some()
                    && self.completion_event_id.is_none()
            }
            CitedInFinal => {
                self.source_id.is_some()
                    && self.result_count.is_none()
                    && self.reason_code.is_none()
                    && self.model_request_id.is_some()
                    && self.completion_event_id.is_some()
            }
        };
        ensure!(valid, "knowledge.feedback_invalid_event");
        ensure!(
            self.recorded_at <= OffsetDateTime::now_utc() + time::Duration::minutes(5),
            "knowledge.feedback_invalid_time"
        );
        Ok(())
    }
}
impl KnowledgeFeedbackInput {
    pub fn validate(&self) -> Result<()> {
        // Client request ids are UUIDs, separate from the server receipt id.
        ensure!(
            uuid::Uuid::parse_str(&self.request_id).is_ok(),
            "knowledge.feedback_invalid_request_id"
        );
        validate_knowledge_feedback_id(&self.search_id)?;
        for id in [&self.source_id, &self.content_version]
            .into_iter()
            .flatten()
        {
            validate_knowledge_feedback_id(id)?;
        }
        ensure!(
            self.source_id.is_some() || self.content_version.is_none(),
            "knowledge.feedback_invalid_source"
        );
        ensure!(
            !self.label.requires_version()
                || (self.source_id.is_some() && self.content_version.is_some()),
            "knowledge.feedback_version_required"
        );
        Ok(())
    }
}
impl KnowledgeUsageQuery {
    pub fn validate(&self) -> Result<()> {
        validate_knowledge_feedback_workspace(&self.workspace_id)?;
        ensure!(
            (1..=30).contains(&self.days),
            "knowledge.feedback_invalid_days"
        );
        Ok(())
    }
}
