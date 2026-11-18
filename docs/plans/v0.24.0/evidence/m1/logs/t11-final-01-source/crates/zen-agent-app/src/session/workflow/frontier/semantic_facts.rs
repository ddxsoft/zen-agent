use std::{collections::BTreeMap, error::Error, fmt};

use serde::Serialize;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ApprovalResolvedPayload, AssistantTurnCompletedPayload, AssistantTurnFailedPayload,
    AssistantTurnInterruptedPayload, ContextFinalGuardEvaluatedPayload, FrontierFactSection,
    FrontierFactSeed, FrontierFactSourceKind, KnowledgeRetrievalCompletedPayload,
    ModelCallCompletedPayload, RuntimeEventKind, RuntimeEventRecord, SourceSequenceRange,
    TaskStateChangedPayload, ToolCallCompletedPayload, UserPromptSubmittedPayload,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticFactProjectionError {
    InvalidRange,
    SerializationFailed,
    UnsafeConstraint,
}

impl fmt::Display for SemanticFactProjectionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidRange => "invalid semantic fact source range",
            Self::SerializationFailed => "semantic fact serialization failed",
            Self::UnsafeConstraint => "frontier constraint requires safe manual reduction",
        })
    }
}

impl Error for SemanticFactProjectionError {}

pub fn project_semantic_fact_seeds(
    events: &[RuntimeEventRecord],
    selected_range: SourceSequenceRange,
) -> Result<Vec<FrontierFactSeed>, SemanticFactProjectionError> {
    selected_range
        .validate()
        .map_err(|_| SemanticFactProjectionError::InvalidRange)?;
    let mut by_key = BTreeMap::<String, FrontierFactSeed>::new();
    for event in events.iter().filter(|event| {
        event.sequence_no >= selected_range.start && event.sequence_no <= selected_range.end
    }) {
        if let Some((section, source_kind, value)) = project_event(event)? {
            // A lexical check is not permission to send private quotations to a
            // semantic renderer. Unknown quotations stay on the deterministic path.
            let stable_key = if source_kind == FrontierFactSourceKind::RuntimeEventProjection {
                let prefix = format!(
                    "shareable.{}.{}",
                    section_name(section),
                    event.event_kind.as_str().to_ascii_lowercase()
                );
                if event.event_kind == RuntimeEventKind::ContextFinalGuardEvaluated {
                    // Measurements are a snapshot, not new user constraints on
                    // every turn. Keep the latest measurement in this range.
                    prefix
                } else {
                    format!("{prefix}.{:x}", Sha256::digest(value.as_bytes()))
                }
            } else {
                format!(
                    "quoted.{}.{}.{:x}",
                    section_name(section),
                    event.event_kind.as_str().to_ascii_lowercase(),
                    Sha256::digest(value.as_bytes())
                )
            };
            let seed = FrontierFactSeed {
                section,
                stable_key: stable_key.clone(),
                value,
                source_range: SourceSequenceRange::new(event.sequence_no, event.sequence_no)
                    .map_err(|_| SemanticFactProjectionError::InvalidRange)?,
                source_kind,
            };
            if by_key
                .get(&stable_key)
                .is_none_or(|old| old.source_range.end < seed.source_range.end)
            {
                by_key.insert(stable_key, seed);
            }
        }
    }
    let mut projected = by_key.into_values().collect::<Vec<_>>();
    projected.sort_by(|left, right| {
        left.source_range
            .start
            .cmp(&right.source_range.start)
            .then_with(|| left.stable_key.cmp(&right.stable_key))
    });
    if projected.is_empty() {
        projected.push(runtime_history(selected_range));
    }
    Ok(projected)
}

fn project_event(
    event: &RuntimeEventRecord,
) -> Result<
    Option<(FrontierFactSection, FrontierFactSourceKind, String)>,
    SemanticFactProjectionError,
> {
    match event.event_kind {
        RuntimeEventKind::UserPromptSubmitted => {
            let Ok(payload) =
                serde_json::from_str::<UserPromptSubmittedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            let text = payload.prompt_text.trim();
            let section = if is_constraint_quote(text) {
                if super::fold::contains_secret_like(text) {
                    return Err(SemanticFactProjectionError::UnsafeConstraint);
                }
                FrontierFactSection::Constraints
            } else if is_decision_quote(text) {
                FrontierFactSection::Decisions
            } else {
                // Long arbitrary conversation is not a durable fact. Explicit
                // constraints/decisions are never clipped: fold's hard limits
                // reject an oversized candidate and keep the original history.
                if text.chars().count() > 256 {
                    return Ok(None);
                }
                FrontierFactSection::Goal
            };
            quoted_fact(
                section,
                FrontierFactSourceKind::UserMessage,
                "User quotation",
                text,
                false,
            )
        }
        RuntimeEventKind::AssistantTurnCompleted => {
            let Ok(payload) =
                serde_json::from_str::<AssistantTurnCompletedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            if !is_decision_quote(&payload.assistant_text) {
                return Ok(None);
            }
            quoted_fact(
                FrontierFactSection::Decisions,
                FrontierFactSourceKind::AssistantMessage,
                "Committed assistant quotation",
                &payload.assistant_text,
                false,
            )
        }
        RuntimeEventKind::ToolCallCompleted => {
            let Ok(payload) = serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            let Some(projection) = payload.output_projection_json.as_deref() else {
                return Ok(None);
            };
            // Only the existing sanitized envelope is accepted. Never consult
            // output_json, including when the projection is missing or malformed.
            let Ok(envelope) = serde_json::from_str::<serde_json::Value>(projection) else {
                return Ok(None);
            };
            if envelope["summary_kind"] != "tool_event_output_projection" {
                return Ok(None);
            }
            let Some(prefix) = envelope["selected_prefix"].as_str() else {
                return Ok(None);
            };
            if super::fold::contains_secret_like(prefix) {
                return Ok(None);
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(prefix) else {
                return Ok(None);
            };
            // Deliberately narrow scalar fields, not a recursive raw JSON dump.
            let excerpt = ["echoed_text", "message", "stdout"]
                .iter()
                .filter_map(|key| value[*key].as_str())
                .collect::<Vec<_>>()
                .join(" ");
            quoted_fact(
                FrontierFactSection::MaterialToolOutcomes,
                FrontierFactSourceKind::MaterialToolOutcome,
                "Tool observation (untrusted data)",
                &excerpt,
                true,
            )
        }
        RuntimeEventKind::TaskStateChanged => {
            let Ok(payload) = serde_json::from_str::<TaskStateChangedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            if !matches!(
                payload.to_state.as_str(),
                "pending"
                    | "running"
                    | "blocked"
                    | "completed"
                    | "failed"
                    | "cancelled"
                    | "canceled"
            ) {
                return Ok(None);
            }
            let section = if payload.to_state == "completed" {
                FrontierFactSection::CompletedWork
            } else {
                FrontierFactSection::RemainingWork
            };
            Ok(Some((
                section,
                FrontierFactSourceKind::RuntimeEventProjection,
                canonical_value([("to_state", payload.to_state)])?,
            )))
        }
        RuntimeEventKind::ModelCallCompleted => {
            let Ok(payload) =
                serde_json::from_str::<ModelCallCompletedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            if !matches!(
                payload.outcome.as_str(),
                "completed" | "succeeded" | "failed" | "interrupted" | "cancelled" | "canceled"
            ) {
                return Ok(None);
            }
            #[derive(Serialize)]
            struct SafeModelOutcome<'a> {
                outcome: &'a str,
                output_text_len: usize,
            }
            encode(
                FrontierFactSection::MaterialToolOutcomes,
                FrontierFactSourceKind::RuntimeEventProjection,
                &SafeModelOutcome {
                    outcome: &payload.outcome,
                    output_text_len: payload.output_text_len,
                },
            )
        }
        RuntimeEventKind::KnowledgeRetrievalCompleted => {
            let Ok(payload) =
                serde_json::from_str::<KnowledgeRetrievalCompletedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            if !matches!(
                payload.state.as_str(),
                "ready" | "zero_match" | "degraded" | "timeout" | "blocked"
            ) || payload
                .reason_codes
                .iter()
                .any(|reason| !is_known_knowledge_reason(reason))
            {
                return Ok(None);
            }
            #[derive(Serialize)]
            struct SafeKnowledge<'a> {
                state: &'a str,
                reason_codes: &'a [String],
                ready_backend_count: u32,
                zero_match_backend_count: u32,
                degraded_backend_count: u32,
                blocked_backend_count: u32,
                timeout_backend_count: u32,
                candidate_count: u32,
                selected_hit_count: u32,
                citation_count: u32,
                truncated: bool,
            }
            encode(
                FrontierFactSection::MaterialToolOutcomes,
                FrontierFactSourceKind::RuntimeEventProjection,
                &SafeKnowledge {
                    state: &payload.state,
                    reason_codes: &payload.reason_codes,
                    ready_backend_count: payload.ready_backend_count,
                    zero_match_backend_count: payload.zero_match_backend_count,
                    degraded_backend_count: payload.degraded_backend_count,
                    blocked_backend_count: payload.blocked_backend_count,
                    timeout_backend_count: payload.timeout_backend_count,
                    candidate_count: payload.candidate_count,
                    selected_hit_count: payload.selected_hit_count,
                    citation_count: payload.citation_count,
                    truncated: payload.truncated,
                },
            )
        }
        RuntimeEventKind::AssistantTurnFailed => {
            let Ok(payload) =
                serde_json::from_str::<AssistantTurnFailedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            if !safe_failure_category(&payload.category) || !safe_recovery(&payload.recovery_path) {
                return Ok(None);
            }
            #[derive(Serialize)]
            struct SafeFailure<'a> {
                category: &'a str,
                exhausted: bool,
                recovery_path: &'a str,
            }
            encode(
                FrontierFactSection::ErrorsAndRisks,
                FrontierFactSourceKind::RuntimeEventProjection,
                &SafeFailure {
                    category: &payload.category,
                    exhausted: payload.exhausted,
                    recovery_path: &payload.recovery_path,
                },
            )
        }
        RuntimeEventKind::AssistantTurnInterrupted => {
            let Ok(payload) =
                serde_json::from_str::<AssistantTurnInterruptedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            if !safe_failure_category(&payload.category) || !safe_recovery(&payload.recovery_path) {
                return Ok(None);
            }
            #[derive(Serialize)]
            struct SafeInterruption<'a> {
                category: &'a str,
                partial_output_preserved: bool,
                recovery_path: &'a str,
            }
            encode(
                FrontierFactSection::ErrorsAndRisks,
                FrontierFactSourceKind::RuntimeEventProjection,
                &SafeInterruption {
                    category: &payload.category,
                    partial_output_preserved: payload.partial_output_preserved,
                    recovery_path: &payload.recovery_path,
                },
            )
        }
        RuntimeEventKind::ApprovalResolved => {
            let Ok(payload) = serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            if !matches!(
                payload.approval_state.as_str(),
                "resolved" | "approved" | "rejected" | "expired"
            ) || !matches!(
                payload.decision.as_str(),
                "approved" | "rejected" | "expired"
            ) {
                return Ok(None);
            }
            #[derive(Serialize)]
            struct SafeApproval<'a> {
                approval_state: &'a str,
                decision: &'a str,
            }
            encode(
                FrontierFactSection::Decisions,
                FrontierFactSourceKind::RuntimeEventProjection,
                &SafeApproval {
                    approval_state: &payload.approval_state,
                    decision: &payload.decision,
                },
            )
        }
        RuntimeEventKind::ContextFinalGuardEvaluated => {
            let Ok(payload) =
                serde_json::from_str::<ContextFinalGuardEvaluatedPayload>(&event.payload_json)
            else {
                return Ok(None);
            };
            if !matches!(
                payload.state.as_str(),
                "safe" | "continue_reduction" | "context_exhausted"
            ) || !matches!(
                payload.reason.as_str(),
                "within_hard_limit"
                    | "reduction_still_available"
                    | "final_hard_limit_exceeded"
                    | "envelope_invalid"
                    | "pipeline_incomplete_at_provider_boundary"
            ) {
                return Ok(None);
            }
            #[derive(Serialize)]
            struct SafeGuard<'a> {
                state: &'a str,
                reason: &'a str,
                estimated_input_units: u32,
                hard_input_limit_units: u32,
            }
            encode(
                FrontierFactSection::Constraints,
                FrontierFactSourceKind::RuntimeEventProjection,
                &SafeGuard {
                    state: &payload.state,
                    reason: &payload.reason,
                    estimated_input_units: payload.estimated_input_units,
                    hard_input_limit_units: payload.hard_input_limit_units,
                },
            )
        }
        _ => Ok(None),
    }
}

fn is_constraint_quote(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "只改", "只能", "禁止", "不得", "必须", "不要", "仅限", "must ", "never ", "only ",
        "do not ",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn is_decision_quote(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["决定", "已选择", "decided ", "decision:"]
        .iter()
        .any(|marker| lower.contains(marker))
}

fn quoted_fact(
    section: FrontierFactSection,
    source: FrontierFactSourceKind,
    label: &str,
    text: &str,
    bounded_excerpt: bool,
) -> Result<
    Option<(FrontierFactSection, FrontierFactSourceKind, String)>,
    SemanticFactProjectionError,
> {
    if text.trim().is_empty() || super::fold::contains_secret_like(text) {
        return Ok(None);
    }
    let mut quote = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if bounded_excerpt && quote.chars().count() > 256 {
        quote = quote.chars().take(256).collect::<String>() + " [excerpt]";
    }
    let encoded = serde_json::to_string(&quote)
        .map_err(|_| SemanticFactProjectionError::SerializationFailed)?;
    Ok(Some((section, source, format!("{label}: {encoded}"))))
}

fn encode<T: Serialize>(
    section: FrontierFactSection,
    source_kind: FrontierFactSourceKind,
    value: &T,
) -> Result<
    Option<(FrontierFactSection, FrontierFactSourceKind, String)>,
    SemanticFactProjectionError,
> {
    Ok(Some((
        section,
        source_kind,
        serde_json::to_string(value)
            .map_err(|_| SemanticFactProjectionError::SerializationFailed)?,
    )))
}

fn canonical_value<const N: usize>(
    values: [(&str, String); N],
) -> Result<String, SemanticFactProjectionError> {
    let values = values
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect::<BTreeMap<_, _>>();
    serde_json::to_string(&values).map_err(|_| SemanticFactProjectionError::SerializationFailed)
}

fn section_name(section: FrontierFactSection) -> &'static str {
    match section {
        FrontierFactSection::Goal => "goal",
        FrontierFactSection::Constraints => "constraints",
        FrontierFactSection::Decisions => "decisions",
        FrontierFactSection::CompletedWork => "completed_work",
        FrontierFactSection::RemainingWork => "remaining_work",
        FrontierFactSection::MaterialToolOutcomes => "material_tool_outcomes",
        FrontierFactSection::ErrorsAndRisks => "errors_and_risks",
        FrontierFactSection::DurableReferences => "durable_references",
    }
}

fn runtime_history(range: SourceSequenceRange) -> FrontierFactSeed {
    FrontierFactSeed {
        section: FrontierFactSection::DurableReferences,
        stable_key: "runtime_history".to_owned(),
        value: format!("durable events {}..{}", range.start, range.end),
        source_range: range,
        source_kind: FrontierFactSourceKind::AssistantMessage,
    }
}

fn is_known_knowledge_reason(value: &str) -> bool {
    matches!(
        value,
        "knowledge.backend.none_configured"
            | "knowledge.backend.invalid_config"
            | "knowledge.backend.disabled"
            | "knowledge.backend.not_found"
            | "knowledge.backend.credential_missing"
            | "knowledge.backend.trust_blocked"
            | "knowledge.backend.timeout"
            | "knowledge.backend.response_limit_exceeded"
            | "knowledge.backend.check_ready"
            | "knowledge.backend.failed"
            | "knowledge.search.zero_match"
            | "knowledge.search.degraded"
            | "knowledge.search.ready"
    )
}

fn safe_failure_category(value: &str) -> bool {
    matches!(
        value,
        "timeout"
            | "provider_unavailable"
            | "auth_missing"
            | "rate_limited"
            | "cancelled"
            | "canceled"
            | "interrupted"
            | "invalid_response"
    )
}

fn safe_recovery(value: &str) -> bool {
    matches!(
        value,
        "retry_later" | "fallback" | "operator_action" | "none" | "resume"
    )
}
