use serde::{Deserialize, Serialize};
use zen_agent_domain::{MemoryRecallCitationPayload, MemoryRecallResult};

use crate::session::workflow::prompt_sanitization::sanitize_diagnostic_note;

pub type MemoryRecallCitationSnapshot = MemoryRecallCitationPayload;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryDepositionHygieneSnapshot {
    pub run_retention_limit: u32,
    pub candidate_retention_limit: u32,
    pub duplicate_window: u32,
    pub observed_run_count: u32,
    pub observed_candidate_count: u32,
    pub duplicate_count: u32,
    pub latest_duplicate_reason: Option<String>,
    pub accepted_count: u32,
    pub accepted_sanitized_count: u32,
    pub zero_accepted_run_streak: u32,
    pub misconfiguration_hints: Vec<String>,
    pub degraded_reason: Option<String>,
}

impl MemoryDepositionHygieneSnapshot {
    pub(crate) fn with_degraded_reason(mut self, degraded_reason: Option<String>) -> Self {
        self.degraded_reason = degraded_reason;
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryDepositionDiagnosticsSnapshot {
    pub policy_enabled: bool,
    pub archivist_mode: String,
    pub archivist_trigger: String,
    pub archivist_preset: String,
    pub threshold_opt_in_effective: bool,
    pub threshold_turn_count: u32,
    pub threshold_tool_call_count: u32,
    pub threshold_context_pressure_basis_points: u32,
    pub latest_threshold_outcome: Option<String>,
    pub latest_run_trigger: Option<String>,
    pub latest_run_source_sequence_start: Option<i64>,
    pub latest_run_source_sequence_end: Option<i64>,
    pub proposed_count: u32,
    pub skipped_count: u32,
    pub accepted_count: u32,
    pub degraded_count: u32,
    pub duplicate_count: u32,
    pub latest_candidate_kind: Option<String>,
    pub latest_candidate_state: Option<String>,
    pub latest_skip_reason: Option<String>,
    pub latest_degraded_reason: Option<String>,
    pub latest_confidence_label: Option<String>,
    pub accepted_write_count: u32,
    pub accepted_write_sanitization_posture: String,
    pub confidence_vs_recall_score_note: String,
    pub importance_proposed_count: u32,
    pub importance_committed_count: u32,
    pub importance_rejected_count: u32,
    pub latest_importance_tag: Option<String>,
    pub latest_importance_review_state: Option<String>,
    pub latest_importance_source: Option<String>,
    pub hygiene: MemoryDepositionHygieneSnapshot,
    pub diagnostics_degraded_reason: Option<String>,
}

impl MemoryDepositionDiagnosticsSnapshot {
    pub(crate) fn diagnostics_unavailable() -> Self {
        Self {
            accepted_write_sanitization_posture: "unknown".to_owned(),
            confidence_vs_recall_score_note:
                "deposition confidence and recall score are separate signals".to_owned(),
            diagnostics_degraded_reason: Some("diagnostics_unavailable".to_owned()),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecallToolDiagnosticsSnapshot {
    pub state: String,
    pub reason: String,
    pub citation_count: u32,
    pub summary: Option<String>,
    pub rendered_chars: usize,
    pub diagnostics_degraded_reason: Option<String>,
    pub adapter_path: String,
    pub candidate_count: u32,
    pub scored_count: u32,
    pub post_min_score_count: u32,
    pub selected_count: u32,
    pub zero_match_bucket: Option<String>,
    pub degraded_reason: Option<String>,
    pub top_result_breakdown: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MemoryOperatorDiagnosticsProjection {
    pub deposition: MemoryDepositionDiagnosticsSnapshot,
    pub recall_tool: Option<MemoryRecallToolDiagnosticsSnapshot>,
}

pub(crate) fn select_memory_recall_results_for_prompt(
    results: Vec<MemoryRecallResult>,
    char_budget: usize,
) -> Vec<MemoryRecallResult> {
    #[cfg(test)]
    crate::memory::workflow::recall_execution::selection_probe::record(
        results.iter().map(|r| &r.record.memory_id),
    );
    if char_budget == 0 {
        return Vec::new();
    }

    let mut used = 0usize;
    let mut selected = Vec::new();
    for result in results {
        let cost = result.record.title.chars().count() + result.record.content.chars().count();
        if cost > char_budget || used.saturating_add(cost) > char_budget {
            continue;
        }
        used = used.saturating_add(cost);
        selected.push(result);
    }
    selected
}

pub(crate) fn build_memory_recall_citations(
    results: &[MemoryRecallResult],
) -> Vec<MemoryRecallCitationPayload> {
    results
        .iter()
        .map(|result| MemoryRecallCitationPayload {
            memory_id: result.record.memory_id.0.to_string(),
            scope: result.record.scope.as_str().to_owned(),
            score: result.score,
            reason: result.reason.as_str().to_owned(),
            matched_terms: result
                .matched_terms
                .iter()
                .map(|term| sanitize_compact_token(term))
                .filter(|term| !term.is_empty())
                .collect(),
            title: sanitize_diagnostic_note(&result.record.title),
            updated_at: result.record.updated_at.to_string(),
            degraded_reason: result
                .degraded_reason
                .as_ref()
                .map(|reason| reason.as_str().to_owned()),
        })
        .collect()
}

pub(crate) fn render_memory_recall_summary(
    citations: &[MemoryRecallCitationPayload],
    limit: usize,
    char_budget: usize,
    rendered_chars: usize,
) -> Option<String> {
    let first = citations.first()?;
    let terms = if first.matched_terms.is_empty() {
        "none".to_owned()
    } else {
        first.matched_terms.join("|")
    };
    let mut summary = format!(
        "limit={limit},char_budget={char_budget},rendered_chars={rendered_chars},results={},memory={},scope={},score={},reason={},terms={terms}",
        citations.len(),
        first.memory_id,
        first.scope,
        first.score,
        first.reason,
    );
    if let Some(degraded_reason) = first.degraded_reason.as_deref() {
        summary.push_str(",degraded_reason=");
        summary.push_str(degraded_reason);
    }
    Some(sanitize_diagnostic_note(&summary))
}

// A match can be the entire user prompt. Keep the full citation for recall
// consumers, but never copy its free text into context diagnostics.
pub(crate) fn diagnostic_recall_citations(
    citations: &[MemoryRecallCitationPayload],
) -> Vec<MemoryRecallCitationPayload> {
    citations
        .iter()
        .map(|citation| MemoryRecallCitationPayload {
            memory_id: diagnostic_recall_label(&citation.memory_id),
            scope: diagnostic_recall_label(&citation.scope),
            score: citation.score,
            reason: diagnostic_recall_label(&citation.reason),
            matched_terms: Vec::new(),
            title: String::new(),
            updated_at: diagnostic_recall_label(&citation.updated_at),
            degraded_reason: citation
                .degraded_reason
                .as_deref()
                .map(diagnostic_recall_label),
        })
        .collect()
}

pub(crate) fn diagnostic_recall_label(value: &str) -> String {
    value
        .split(|ch: char| !ch.is_ascii_graphic())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// The summary also appears as one whitespace-delimited token in recovery
// notes. Drop the whole compacted term list, including any delimiters inside
// it. A degradation reason is already recorded in the structured metadata.
pub(crate) fn diagnostic_recall_text(value: &str) -> String {
    if !value.contains("terms=") {
        return value.to_owned();
    }
    value
        .split_whitespace()
        .filter_map(|token| {
            if token.starts_with("terms=") || token.starts_with("memory_recall_summary=terms=") {
                return None;
            }
            Some(token.split_once(",terms=").map_or(token, |(safe, _)| safe))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn render_memory_recall_score_breakdown(
    result: Option<&MemoryRecallResult>,
) -> Option<String> {
    let breakdown = result?.score_breakdown.as_ref()?;
    Some(format!(
        "version={} title_exact={} title_partial={} content_term={} scope_boost={} importance_boost={} recency_boost={} fts_rank_component={} path={}",
        breakdown.scoring_version,
        breakdown.title_exact,
        breakdown.title_partial,
        breakdown.content_term,
        breakdown.scope_boost,
        breakdown.importance_boost,
        breakdown.recency_boost,
        breakdown.fts_rank_component.unwrap_or_default(),
        breakdown.adapter_path.as_str(),
    ))
}

pub(crate) fn memory_records_rendered_chars(results: &[MemoryRecallResult]) -> usize {
    results
        .iter()
        .map(|result| result.record.title.chars().count() + result.record.content.chars().count())
        .sum()
}

fn sanitize_compact_token(value: &str) -> String {
    sanitize_diagnostic_note(value)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;
    use zen_agent_domain::{
        MemoryRecallDegradedReason, MemoryRecallReason, MemoryRecord, MemoryScope,
    };

    fn make_result(title: &str, content: impl Into<String>) -> MemoryRecallResult {
        MemoryRecallResult {
            record: MemoryRecord::new_user(
                title.to_owned(),
                content.into(),
                OffsetDateTime::UNIX_EPOCH,
            ),
            score: 1,
            reason: MemoryRecallReason::ContentTermMatch,
            matched_terms: vec!["concise".to_owned()],
            degraded_reason: Some(MemoryRecallDegradedReason::KeywordFallback),
            score_breakdown: None,
        }
    }

    #[test]
    fn select_memory_recall_results_skips_oversized_memory_and_keeps_later_fit() {
        let selected = select_memory_recall_results_for_prompt(
            vec![
                make_result("oversized", "x".repeat(5000)),
                make_result("short", "concise plan"),
            ],
            64,
        );

        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].record.title, "short");
    }

    #[test]
    fn render_memory_recall_summary_omits_memory_content() {
        let mut result = make_result("Output preference", "Prefer concise plans token=raw");
        result.record.scope = MemoryScope::User;
        let citations = build_memory_recall_citations(&[result]);
        let summary = render_memory_recall_summary(&citations, 12, 4096, 42).unwrap();

        assert!(summary.contains("scope=USER"));
        assert!(summary.contains("terms=concise"));
        assert!(!summary.contains("Prefer concise plans"));
        assert!(!summary.contains("raw"));
    }
}
