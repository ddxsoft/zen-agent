use super::{archivist::MemoryArchivistSourceSummary, redaction::redact_memory_text};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zen_agent_domain::{
    PromptGuardVerdictRecordedPayload, RuntimeEventKind, RuntimeEventRecord,
    UserPromptSubmittedPayload,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MemoryArchivistAuthority {
    LocalUser,
    BoundUser,
    ReviewedOperator,
    Untrusted,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MemoryArchivistPromptProvenance {
    pub task_id: String,
    pub authority: MemoryArchivistAuthority,
}

#[derive(Deserialize)]
struct ArchivistUserPrompt {
    #[serde(flatten)]
    prompt: UserPromptSubmittedPayload,
    #[serde(default)]
    memory_provenance_v1: Option<MemoryArchivistPromptProvenance>,
}

pub(crate) fn preference_authority_allows(authority: MemoryArchivistAuthority) -> bool {
    matches!(
        authority,
        MemoryArchivistAuthority::LocalUser
            | MemoryArchivistAuthority::BoundUser
            | MemoryArchivistAuthority::ReviewedOperator
    )
}

pub(crate) fn is_explicit_user_preference(text: &str) -> bool {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    if text.lines().count() != 1
        || text.contains(['"', '\'', '`', '>'])
        || lower
            .split_whitespace()
            .any(|word| matches!(word, "not" | "don't" | "never"))
        || text.contains("不希望")
        || text.contains("不偏好")
    {
        return false;
    }
    ["i prefer ", "my preference is ", "我偏好", "我希望以后"]
        .iter()
        .any(|prefix| {
            lower
                .strip_prefix(prefix)
                .is_some_and(|tail| !tail.trim().is_empty())
        })
}

// Provenance is stamped by the submit boundary, outside prompt_text. It must
// also have a matching task's successful guard verdict; historical gaps fail closed.
pub(crate) fn build_archivist_sources(
    workspace_id: &str,
    session_id: Option<String>,
    events: &[RuntimeEventRecord],
) -> Vec<MemoryArchivistSourceSummary> {
    let mut guards: HashMap<&str, &PromptGuardVerdictRecordedPayload> = HashMap::new();
    let verdicts = events
        .iter()
        .filter(|event| event.event_kind == RuntimeEventKind::PromptGuardVerdictRecorded)
        .filter_map(|event| {
            serde_json::from_str::<PromptGuardVerdictRecordedPayload>(&event.payload_json).ok()
        })
        .filter(|guard| {
            matches!(
                guard.source_kind.as_str(),
                "USER_PROMPT" | "CHANNEL_INGRESS"
            )
        })
        .collect::<Vec<_>>();
    for verdict in &verdicts {
        guards.insert(&verdict.task_id, verdict);
    }
    events
        .iter()
        .filter_map(|event| {
            if event.event_kind != RuntimeEventKind::UserPromptSubmitted {
                return None;
            }
            let payload: ArchivistUserPrompt = serde_json::from_str(&event.payload_json).ok()?;
            let authority = payload
                .memory_provenance_v1
                .as_ref()
                .and_then(|proof| {
                    let guard = guards.get(proof.task_id.as_str())?;
                    (guard.outcome == "ALLOW"
                        && match proof.authority {
                            MemoryArchivistAuthority::LocalUser => {
                                guard.source_kind == "USER_PROMPT"
                            }
                            MemoryArchivistAuthority::BoundUser => {
                                guard.source_kind == "CHANNEL_INGRESS"
                            }
                            _ => false,
                        })
                    .then_some(proof.authority)
                })
                .unwrap_or(MemoryArchivistAuthority::Unknown);
            let cleaned = redact_memory_text(&payload.prompt.prompt_text);
            let truncated = cleaned.chars().count() > 512;
            Some(MemoryArchivistSourceSummary {
                workspace_id: workspace_id.to_owned(),
                session_id: session_id.clone(),
                source_event_id: event.event_id.0.to_string(),
                sequence_no: event.sequence_no,
                summary: cleaned.chars().take(512).collect(),
                source_kind: event.event_kind.clone(),
                authority,
                truncated,
            })
        })
        .collect()
}
