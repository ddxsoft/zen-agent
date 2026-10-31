use crate::ClientError;
use zen_agent_proto::control::{self as wire, knowledge_control_client::KnowledgeControlClient};
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KnowledgeFeedbackReceiptSnapshot {
    pub feedback_id: String,
    pub stored: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KnowledgeSourceUsageSnapshot {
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
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KnowledgeUsageSnapshot {
    pub days: u8,
    pub window_start: String,
    pub window_end: String,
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
    pub dropped_count_complete: bool,
    pub sample_count: u64,
    pub sources: Vec<KnowledgeSourceUsageSnapshot>,
    pub sources_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordKnowledgeFeedbackCommand {
    pub session_id: String,
    pub request_id: String,
    pub search_id: String,
    pub source_id: Option<String>,
    pub content_version: Option<String>,
    pub label: String,
}
fn invalid(message: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "INVALID_ARGUMENT".into(),
        message: message.into(),
    }
}
fn response_invalid() -> ClientError {
    ClientError::InvalidResponse {
        message: "knowledge.feedback_invalid_response".into(),
    }
}
fn id(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 128
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
}
fn uuid(v: &str) -> bool {
    let parts = v.split('-').collect::<Vec<_>>();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}
impl RecordKnowledgeFeedbackCommand {
    pub fn validate(&self) -> Result<(), ClientError> {
        if !uuid(&self.session_id)
            || !uuid(&self.request_id)
            || !id(&self.search_id)
            || self.source_id.as_deref().is_some_and(|v| !id(v))
            || self.content_version.as_deref().is_some_and(|v| !id(v))
            || !matches!(
                self.label.as_str(),
                "useful" | "not-useful" | "incorrect" | "outdated"
            )
            || self.content_version.is_some() && self.source_id.is_none()
            || matches!(self.label.as_str(), "incorrect" | "outdated")
                && (self.source_id.is_none() || self.content_version.is_none())
        {
            return Err(invalid("knowledge.feedback_invalid_input"));
        }
        Ok(())
    }
}
pub async fn record_knowledge_feedback(
    endpoint: String,
    input: RecordKnowledgeFeedbackCommand,
) -> Result<KnowledgeFeedbackReceiptSnapshot, ClientError> {
    input.validate()?;
    let channel = crate::connect::connect_channel(&endpoint).await?;
    let receipt = KnowledgeControlClient::new(channel)
        .record_knowledge_feedback(wire::RecordKnowledgeFeedbackRequest {
            session_id: input.session_id,
            request_id: input.request_id,
            search_id: input.search_id,
            source_id: input.source_id,
            content_version: input.content_version,
            label: input.label,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner()
        .receipt
        .ok_or_else(response_invalid)?;
    if !receipt.stored || !uuid(&receipt.feedback_id) {
        return Err(response_invalid());
    }
    Ok(KnowledgeFeedbackReceiptSnapshot {
        feedback_id: receipt.feedback_id,
        stored: true,
    })
}
pub async fn get_knowledge_usage(
    endpoint: String,
    session_id: String,
    days: u8,
) -> Result<KnowledgeUsageSnapshot, ClientError> {
    if !uuid(&session_id) || !(1..=30).contains(&days) {
        return Err(invalid("knowledge.feedback_invalid_input"));
    }
    let channel = crate::connect::connect_channel(&endpoint).await?;
    let report = KnowledgeControlClient::new(channel)
        .get_knowledge_usage(wire::GetKnowledgeUsageRequest {
            session_id,
            days: u32::from(days),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner()
        .report
        .ok_or_else(response_invalid)?;
    if report.days != u32::from(days) || report.sources.len() > 20 {
        return Err(response_invalid());
    }
    let snapshot = KnowledgeUsageSnapshot {
        days: report.days as u8,
        window_start: report.window_start,
        window_end: report.window_end,
        searches: report.searches,
        no_results: report.no_results,
        search_failed: report.search_failed,
        fetched: report.fetched,
        fetch_failed: report.fetch_failed,
        consumed: report.consumed,
        cited: report.cited,
        user_useful: report.user_useful,
        user_not_useful: report.user_not_useful,
        user_incorrect: report.user_incorrect,
        user_outdated: report.user_outdated,
        agent_observations: report.agent_observations,
        dropped_count: report.dropped_count,
        dropped_count_complete: report.dropped_count_complete,
        sample_count: report.sample_count,
        sources: report
            .sources
            .into_iter()
            .map(|s| KnowledgeSourceUsageSnapshot {
                source_id: s.source_id,
                content_version: s.content_version,
                fetched: s.fetched,
                consumed: s.consumed,
                cited: s.cited,
                user_incorrect: s.user_incorrect,
                user_outdated: s.user_outdated,
                agent_observations: s.agent_observations,
                sample_count: s.sample_count,
            })
            .collect(),
        sources_truncated: report.sources_truncated,
    };
    if snapshot
        .sources
        .iter()
        .any(|s| !id(&s.source_id) || s.content_version.as_deref().is_some_and(|v| !id(v)))
        || snapshot.window_start.len() > 64
        || snapshot.window_end.len() > 64
        || serde_json::to_vec(&snapshot)
            .map_err(|_| response_invalid())?
            .len()
            > 16384
    {
        return Err(response_invalid());
    }
    Ok(snapshot)
}
