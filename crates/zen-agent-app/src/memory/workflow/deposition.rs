use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use zen_agent_domain::{
    MemoryDepositionCandidate, MemoryDepositionKind, MemoryDepositionSkipReason,
    MemoryDepositionSource, MemoryDepositionState, MemoryImportanceSignal, MemoryScope,
};

use crate::memory::workflow::write::sanitize_memory_write_text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryDepositionProposalInput {
    pub workspace_id: String,
    pub scope: MemoryScope,
    pub signal: MemoryImportanceSignal,
    pub rule_sub_key: Option<String>,
    pub title: String,
    pub content: String,
    pub confidence_label: String,
    pub source_event_ids: Vec<String>,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
}

pub(crate) fn build_memory_deposition_candidate(
    input: MemoryDepositionProposalInput,
    max_preview_chars: usize,
    now: OffsetDateTime,
) -> Result<MemoryDepositionCandidate> {
    let kind = match input.signal {
        MemoryImportanceSignal::ExplicitUserEdict => {
            if input.scope != MemoryScope::User {
                return Err(anyhow!(
                    "explicit user edict deposition must use USER scope"
                ));
            }
            MemoryDepositionKind::Preference
        }
        MemoryImportanceSignal::RepeatedToolFailure => {
            if input.scope != MemoryScope::Workspace {
                return Err(anyhow!(
                    "repeated tool failure deposition must use WORKSPACE scope"
                ));
            }
            if input
                .rule_sub_key
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                return Err(anyhow!(
                    "repeated tool failure deposition requires rule_sub_key"
                ));
            }
            MemoryDepositionKind::ToolRule
        }
        MemoryImportanceSignal::StableWorkspaceDecision => {
            if input.scope != MemoryScope::Workspace {
                return Err(anyhow!(
                    "stable workspace decision deposition must use WORKSPACE scope"
                ));
            }
            MemoryDepositionKind::Decision
        }
    };

    let title = bounded_preview(
        &sanitize_deposition_preview(&input.title),
        max_preview_chars,
    );
    let content = bounded_preview(
        &sanitize_deposition_preview(&input.content),
        max_preview_chars,
    );
    let confidence_label = input.confidence_label.trim().to_ascii_lowercase();
    let rule_sub_key = input.rule_sub_key.unwrap_or_default();
    let mut candidate = MemoryDepositionCandidate::new(
        input.workspace_id,
        input.scope,
        kind,
        MemoryDepositionSource::ToolOutcome,
        rule_sub_key,
        title,
        content,
        confidence_label,
        now,
    )?;
    candidate.source_event_ids = input.source_event_ids;
    candidate.source_sequence_start = input.source_sequence_start;
    candidate.source_sequence_end = input.source_sequence_end;
    candidate.importance_signal = Some(input.signal);
    if candidate.confidence_label == "low" {
        candidate.state = MemoryDepositionState::Skipped;
        candidate.skip_reason = Some(MemoryDepositionSkipReason::LowConfidence);
    }
    candidate.validate()?;
    Ok(candidate)
}

fn bounded_preview(value: &str, max_chars: usize) -> String {
    let trimmed = value.trim();
    if max_chars == 0 {
        return String::new();
    }
    trimmed.chars().take(max_chars).collect()
}

fn sanitize_deposition_preview(value: &str) -> String {
    sanitize_memory_write_text(value)
        .split_whitespace()
        .map(|token| {
            let lower = token.to_ascii_lowercase();
            if lower.contains("api_key=")
                || lower.contains("api-key=")
                || lower.contains("secret=")
                || lower.contains("token=")
            {
                "[REDACTED]"
            } else {
                token
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
