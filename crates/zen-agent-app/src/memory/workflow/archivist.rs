use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{MemoryImportanceSignal, MemoryScope};

use super::archivist_source::{
    is_explicit_user_preference, preference_authority_allows, MemoryArchivistAuthority,
};
use crate::memory::workflow::deposition::MemoryDepositionProposalInput;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemoryArchivistSourceSummary {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub source_event_id: String,
    pub sequence_no: i64,
    pub summary: String,
    pub source_kind: zen_agent_domain::RuntimeEventKind,
    pub authority: MemoryArchivistAuthority,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemoryArchivistWorkflowInput {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub sources: Vec<MemoryArchivistSourceSummary>,
    pub now: OffsetDateTime,
}

pub(crate) fn build_deterministic_archivist_proposals(
    input: MemoryArchivistWorkflowInput,
) -> Result<Vec<MemoryDepositionProposalInput>> {
    let mut proposals = Vec::new();
    for source in input.sources {
        let lower = source.summary.to_ascii_lowercase();
        let Some((signal, scope, title)) = classify_archivist_source(&source, &lower) else {
            continue;
        };
        proposals.push(MemoryDepositionProposalInput {
            workspace_id: input.workspace_id.clone(),
            scope,
            signal,
            rule_sub_key: None,
            title: title.to_owned(),
            content: source.summary,
            confidence_label: if preference_authority_allows(source.authority) && !source.truncated
            {
                "high"
            } else {
                "low"
            }
            .to_owned(),
            source_event_ids: vec![source.source_event_id],
            source_sequence_start: Some(source.sequence_no),
            source_sequence_end: Some(source.sequence_no),
        });
    }
    Ok(proposals)
}

fn classify_archivist_source(
    source: &MemoryArchivistSourceSummary,
    lower_summary: &str,
) -> Option<(MemoryImportanceSignal, MemoryScope, &'static str)> {
    if source.source_kind == zen_agent_domain::RuntimeEventKind::UserPromptSubmitted
        && preference_authority_allows(source.authority)
        && !source.truncated
        && is_explicit_user_preference(&source.summary)
    {
        return Some((
            MemoryImportanceSignal::ExplicitUserEdict,
            MemoryScope::User,
            "Archivist extracted user preference",
        ));
    }
    if lower_summary.contains("decision:") || lower_summary.contains("we chose") {
        return Some((
            MemoryImportanceSignal::StableWorkspaceDecision,
            MemoryScope::Workspace,
            "Archivist extracted workspace decision",
        ));
    }
    None
}
