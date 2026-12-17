use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    MemoryRecallCitationPayload, MemoryRecallOutcome, MemoryRecallQuery, MemoryScope, SessionId,
};

use crate::memory::diagnostics::{
    build_memory_recall_citations, memory_records_rendered_chars,
    render_memory_recall_score_breakdown, render_memory_recall_summary,
};

pub const MAX_ON_DEMAND_QUERY_CHARS: usize = 512;
pub const MAX_ON_DEMAND_RECALL_LIMIT: usize = 20;
pub const MAX_ON_DEMAND_CHAR_BUDGET: usize = 8192;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelMemoryRecallArgs {
    pub query_text: String,
    pub scopes: Vec<String>,
    pub limit: usize,
    #[serde(default)]
    pub min_score: Option<u32>,
    #[serde(default = "model_recall_budget")]
    pub char_budget: usize,
    #[serde(default)]
    pub external_scope: Option<String>,
}
fn model_recall_budget() -> usize {
    4096
}

#[derive(Debug, Serialize)]
pub(crate) struct ModelMemoryRecallProjection {
    state: &'static str,
    reason: &'static str,
    content_trust: &'static str,
    entries: Vec<ModelMemoryEntry>,
    citations: Vec<ModelMemoryCitation>,
    selected_count: usize,
    candidate_count: u32,
    scored_count: u32,
    post_min_score_count: u32,
    rendered_chars: usize,
}
#[derive(Debug, Serialize)]
struct ModelMemoryEntry {
    memory_id: String,
    scope: String,
    source: String,
    excerpt: String,
    truncated: bool,
}
#[derive(Debug, Serialize)]
struct ModelMemoryCitation {
    memory_id: String,
    scope: String,
    source: String,
}

pub(crate) fn project_model_recall_results(
    outcome: MemoryRecallOutcome,
    limit: usize,
    char_budget: usize,
) -> Result<ModelMemoryRecallProjection> {
    ensure!(
        (1..=MAX_ON_DEMAND_RECALL_LIMIT).contains(&limit)
            && (1..=MAX_ON_DEMAND_CHAR_BUDGET).contains(&char_budget),
        "memory.recall.payload_budget_exceeded"
    );
    let has_candidates = !outcome.results.is_empty();
    let mut projection = ModelMemoryRecallProjection {
        state: "skipped",
        reason: if has_candidates {
            "budget_exhausted"
        } else {
            "no_match"
        },
        content_trust: "untrusted_recalled_data",
        entries: vec![],
        citations: vec![],
        selected_count: 0,
        candidate_count: outcome.diagnostics.candidate_count,
        scored_count: outcome.diagnostics.scored_count,
        post_min_score_count: outcome.diagnostics.post_min_score_count,
        rendered_chars: 0,
    };
    let fits = |value: &ModelMemoryRecallProjection| -> Result<bool> {
        Ok(serde_json::to_string(value)?.chars().count() <= char_budget)
    };
    ensure!(fits(&projection)?, "memory.recall.payload_budget_exceeded");
    for result in outcome.results.into_iter().take(limit) {
        let text = super::redaction::redact_memory_text(&result.record.content);
        let chars = text.chars().collect::<Vec<_>>();
        if chars.is_empty() {
            continue;
        }
        let memory_id = result.record.memory_id.0.to_string();
        let scope = result.record.scope.as_str().to_owned();
        let source = format!("memory:{memory_id}");
        projection.citations.push(ModelMemoryCitation {
            memory_id: memory_id.clone(),
            scope: scope.clone(),
            source: source.clone(),
        });
        projection.entries.push(ModelMemoryEntry {
            memory_id,
            scope,
            source,
            excerpt: String::new(),
            truncated: true,
        });
        projection.selected_count = projection.entries.len();
        projection.state = "ok";
        projection.reason = "matched";
        let index = projection.entries.len() - 1;
        let (mut low, mut high) = (0, chars.len().min(char_budget));
        while low < high {
            let mid = low + (high - low + 1) / 2;
            projection.entries[index].excerpt = chars[..mid].iter().collect();
            projection.entries[index].truncated = mid < chars.len();
            projection.rendered_chars = projection
                .entries
                .iter()
                .map(|e| e.excerpt.chars().count())
                .sum();
            if fits(&projection)? {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        if low == 0 {
            projection.entries.pop();
            projection.citations.pop();
            projection.selected_count = projection.entries.len();
            projection.rendered_chars = projection
                .entries
                .iter()
                .map(|e| e.excerpt.chars().count())
                .sum();
            break;
        }
        projection.entries[index].excerpt = chars[..low].iter().collect();
        projection.entries[index].truncated = low < chars.len();
        projection.rendered_chars = projection
            .entries
            .iter()
            .map(|e| e.excerpt.chars().count())
            .sum();
    }
    if projection.entries.is_empty() {
        projection.state = "skipped";
        projection.reason = if has_candidates {
            "budget_exhausted"
        } else {
            "no_match"
        };
    }
    ensure!(fits(&projection)?, "memory.recall.payload_budget_exceeded");
    Ok(projection)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryOnDemandRecallInput {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub query_text: String,
    pub scopes: Vec<String>,
    pub limit: usize,
    pub min_score: Option<u32>,
    pub char_budget: usize,
    #[serde(default)]
    pub external_scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryOnDemandRecallProjection {
    pub state: String,
    pub reason: String,
    pub summary: Option<String>,
    pub citations: Vec<MemoryRecallCitationPayload>,
    pub rendered_chars: usize,
    pub adapter_path: String,
    pub candidate_count: u32,
    pub scored_count: u32,
    pub post_min_score_count: u32,
    pub selected_count: u32,
    pub zero_match_bucket: Option<String>,
    pub degraded_reason: Option<String>,
    pub top_result_breakdown: Option<String>,
}

pub fn build_on_demand_recall_query(
    input: &MemoryOnDemandRecallInput,
    now: OffsetDateTime,
) -> Result<MemoryRecallQuery> {
    ensure!(
        !input.workspace_id.trim().is_empty(),
        "memory recall workspace_id is required"
    );
    let query_text = input.query_text.trim();
    ensure!(
        !query_text.is_empty(),
        "memory recall query_text is required"
    );
    ensure!(
        query_text.chars().count() <= MAX_ON_DEMAND_QUERY_CHARS,
        "memory recall query_text exceeds maximum length"
    );
    ensure!(
        !input.scopes.is_empty(),
        "memory recall scopes must not be empty"
    );
    ensure!(
        (1..=MAX_ON_DEMAND_RECALL_LIMIT).contains(&input.limit),
        "memory recall limit is out of bounds"
    );
    ensure!(
        (1..=MAX_ON_DEMAND_CHAR_BUDGET).contains(&input.char_budget),
        "memory recall char_budget is out of bounds"
    );

    let scopes = input
        .scopes
        .iter()
        .map(|scope| parse_on_demand_recall_scope(scope))
        .collect::<Result<Vec<_>>>()?;
    let session_id = input
        .session_id
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()?
        .map(SessionId);
    ensure!(
        !scopes.contains(&MemoryScope::Session) || session_id.is_some(),
        "SESSION memory recall scope requires session_id"
    );

    let query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: input.workspace_id.trim().to_owned(),
        session_id,
        scopes,
        external_scope: input.external_scope.clone(),
        prompt: query_text.to_owned(),
        limit: input.limit,
        char_budget: input.char_budget,
        min_score: input.min_score,
        now,
    };
    query.validate()?;
    Ok(query)
}

pub(crate) fn project_finalized_operator_recall_results(
    mut outcome: MemoryRecallOutcome,
    limit: usize,
    char_budget: usize,
) -> MemoryOnDemandRecallProjection {
    let selected = std::mem::take(&mut outcome.results);
    let rendered_chars = memory_records_rendered_chars(&selected);
    let top_result_breakdown = render_memory_recall_score_breakdown(selected.first());
    let mut citations = build_memory_recall_citations(&selected);
    for citation in &mut citations {
        citation.title.clear();
    }

    if citations.is_empty() {
        return MemoryOnDemandRecallProjection {
            state: "skipped".to_owned(),
            reason: "no_matches".to_owned(),
            summary: None,
            citations,
            rendered_chars,
            adapter_path: outcome.diagnostics.adapter_path.as_str().to_owned(),
            candidate_count: outcome.diagnostics.candidate_count,
            scored_count: outcome.diagnostics.scored_count,
            post_min_score_count: outcome.diagnostics.post_min_score_count,
            selected_count: outcome.diagnostics.selected_count,
            zero_match_bucket: outcome
                .diagnostics
                .zero_match_bucket
                .map(|value| value.as_str().to_owned()),
            degraded_reason: outcome
                .diagnostics
                .degraded_reason
                .map(|value| value.as_str().to_owned()),
            top_result_breakdown,
        };
    }

    MemoryOnDemandRecallProjection {
        state: "ok".to_owned(),
        reason: "matched".to_owned(),
        summary: render_memory_recall_summary(&citations, limit, char_budget, rendered_chars),
        citations,
        rendered_chars,
        adapter_path: outcome.diagnostics.adapter_path.as_str().to_owned(),
        candidate_count: outcome.diagnostics.candidate_count,
        scored_count: outcome.diagnostics.scored_count,
        post_min_score_count: outcome.diagnostics.post_min_score_count,
        selected_count: outcome.diagnostics.selected_count,
        zero_match_bucket: outcome
            .diagnostics
            .zero_match_bucket
            .map(|value| value.as_str().to_owned()),
        degraded_reason: outcome
            .diagnostics
            .degraded_reason
            .map(|value| value.as_str().to_owned()),
        top_result_breakdown,
    }
}

fn parse_on_demand_recall_scope(scope: &str) -> Result<MemoryScope> {
    match scope.trim() {
        "USER" => Ok(MemoryScope::User),
        "WORKSPACE" => Ok(MemoryScope::Workspace),
        "SESSION" => Ok(MemoryScope::Session),
        _ => anyhow::bail!("unknown memory recall scope"),
    }
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;
    use zen_agent_domain::{
        MemoryRecallAdapterPath, MemoryRecallDiagnostics, MemoryRecallReason, MemoryRecallResult,
        MemoryRecord, MemoryScope,
    };

    use super::*;

    fn valid_input() -> MemoryOnDemandRecallInput {
        MemoryOnDemandRecallInput {
            workspace_id: "default".to_owned(),
            session_id: Some(uuid::Uuid::nil().to_string()),
            query_text: "concise plans".to_owned(),
            scopes: vec!["USER".to_owned(), "WORKSPACE".to_owned()],
            limit: 5,
            min_score: Some(1),
            external_scope: None,
            char_budget: 2048,
        }
    }

    #[test]
    fn on_demand_recall_validates_and_passes_external_scope() {
        let mut input = valid_input();
        input.external_scope = Some("../escape".to_owned());
        assert!(build_on_demand_recall_query(&input, OffsetDateTime::UNIX_EPOCH).is_err());
        input.external_scope = Some("project:a".to_owned());
        let query = build_on_demand_recall_query(&input, OffsetDateTime::UNIX_EPOCH)
            .expect("valid external scope");
        assert_eq!(query.external_scope.as_deref(), Some("project:a"));
    }

    #[test]
    fn on_demand_recall_rejects_unbounded_or_invalid_input() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut cases = Vec::new();

        let mut empty_query = valid_input();
        empty_query.query_text = "  ".to_owned();
        cases.push(empty_query);

        let mut long_query = valid_input();
        long_query.query_text = "x".repeat(MAX_ON_DEMAND_QUERY_CHARS + 1);
        cases.push(long_query);

        let mut empty_scopes = valid_input();
        empty_scopes.scopes.clear();
        cases.push(empty_scopes);

        for limit in [0, MAX_ON_DEMAND_RECALL_LIMIT + 1] {
            let mut input = valid_input();
            input.limit = limit;
            cases.push(input);
        }

        for char_budget in [0, MAX_ON_DEMAND_CHAR_BUDGET + 1] {
            let mut input = valid_input();
            input.char_budget = char_budget;
            cases.push(input);
        }

        let mut session_without_id = valid_input();
        session_without_id.session_id = None;
        session_without_id.scopes = vec!["SESSION".to_owned()];
        cases.push(session_without_id);

        let mut unknown_scope = valid_input();
        unknown_scope.scopes = vec!["GLOBAL".to_owned()];
        cases.push(unknown_scope);

        for input in cases {
            assert!(build_on_demand_recall_query(&input, now).is_err());
        }
    }

    #[test]
    fn on_demand_recall_projects_metadata_without_raw_content() {
        let mut record = MemoryRecord::new_user(
            "secret=raw-title".to_owned(),
            "secret=raw-secret".to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        );
        record.scope = MemoryScope::User;
        let memory_id = record.memory_id.0.to_string();
        let result = MemoryRecallResult {
            record,
            score: 7,
            reason: MemoryRecallReason::ContentTermMatch,
            matched_terms: vec!["concise".to_owned()],
            degraded_reason: None,
            score_breakdown: None,
        };
        let mut second = result.clone();
        second.record.memory_id = zen_agent_domain::MemoryId(uuid::Uuid::new_v4());
        let results = vec![result, second];
        let result_count = results.len() as u32;
        let mut outcome = MemoryRecallOutcome {
            results,
            diagnostics: MemoryRecallDiagnostics {
                active_channels: Vec::new(),
                execution_status: None,
                adapter_path: MemoryRecallAdapterPath::Fts,
                candidate_count: result_count,
                scored_count: result_count,
                post_min_score_count: result_count,
                selected_count: 0,
                zero_match_bucket: None,
                degraded_reason: None,
            },
        };

        // The projection consumes the pipeline's finalized selection.
        // Caller-limit/selection behavior is covered by the pipeline tests.
        outcome.results.truncate(1);
        outcome.diagnostics.selected_count = 1;
        let projection = project_finalized_operator_recall_results(outcome, 1, 2048);
        let serialized = serde_json::to_string(&projection).expect("projection serializes");

        assert_eq!(projection.state, "ok");
        assert_eq!(projection.reason, "matched");
        assert_eq!(projection.citations.len(), 1);
        assert_eq!(projection.citations[0].memory_id, memory_id);
        assert_eq!(projection.citations[0].scope, "USER");
        assert_eq!(projection.citations[0].score, 7);
        assert_eq!(projection.citations[0].reason, "content_term_match");
        assert_eq!(projection.citations[0].matched_terms, vec!["concise"]);
        assert_eq!(projection.adapter_path, "fts");
        assert_eq!(projection.selected_count, 1);
        assert!(!serialized.contains("raw-title"));
        assert!(!serialized.contains("raw-secret"));
    }
}
