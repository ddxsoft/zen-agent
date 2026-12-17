#[cfg(any(test, feature = "test-support"))]
use async_trait::async_trait;
use std::collections::{BTreeSet, HashMap};
#[cfg(any(test, feature = "test-support"))]
use std::sync::{Arc, Mutex};
#[cfg(any(test, feature = "test-support"))]
use zen_agent_domain::{ChatCompletionOutcome, ChatCompletionResult};
use zen_agent_domain::{
    ChatCompletionRequest, MemoryEvidenceChunk, MemoryRecallAdapterPath, MemoryRecallDiagnostics,
    MemoryRecallOutcome, MemoryRecallQuery, MemoryRecallReason, MemoryRecallResult,
    MemoryRecallScoreBreakdown, MemoryRecallZeroMatchBucket, MemoryRecord, MemoryVectorCandidate,
    ModelMessage, RecallDecisionReason, RecallFusionShadowReport, RecallSelectionOutput,
    RECALL_SCORING_REVISION_V1,
};
#[cfg(any(test, feature = "test-support"))]
use zen_agent_ports::ChatModelPort;

use crate::HybridRecallGateDecision;

pub struct HybridRecallPlannerInput {
    pub query: MemoryRecallQuery,
    pub gate: HybridRecallGateDecision,
    pub fts_outcome: MemoryRecallOutcome,
    pub vector_candidates: Option<anyhow::Result<Vec<MemoryVectorCandidate>>>,
    pub candidate_records: Vec<MemoryRecord>,
}

pub fn plan_hybrid_memory_recall(input: HybridRecallPlannerInput) -> MemoryRecallOutcome {
    plan_legacy_hybrid_memory_recall(input)
}

pub fn plan_legacy_hybrid_memory_recall(input: HybridRecallPlannerInput) -> MemoryRecallOutcome {
    if !input.gate.allowed {
        return degraded_fts_outcome(input.fts_outcome, input.gate);
    }

    let vector_candidates = match input.vector_candidates {
        Some(Ok(candidates)) => candidates,
        Some(Err(_)) => {
            let mut gate = input.gate;
            gate.degraded_reason =
                Some(zen_agent_domain::MemoryRecallDegradedReason::VectorProviderUnavailable);
            gate.adapter_path_when_degraded = Some(MemoryRecallAdapterPath::VectorDegradedToFts);
            return degraded_fts_outcome(input.fts_outcome, gate);
        }
        None => Vec::new(),
    };

    let records_by_id = input
        .candidate_records
        .into_iter()
        .filter(|record| {
            zen_agent_domain::external_scope_matches(
                record.external_scope.as_deref(),
                input.query.external_scope.as_deref(),
            )
        })
        .map(|record| (record.memory_id.clone(), record))
        .collect::<HashMap<_, _>>();
    let mut results = input.fts_outcome.results;
    results.retain(|result| {
        zen_agent_domain::external_scope_matches(
            result.record.external_scope.as_deref(),
            input.query.external_scope.as_deref(),
        )
    });
    for candidate in vector_candidates {
        if candidate.score < input.query.min_score.unwrap_or(1) {
            continue;
        }
        let Some(record) = records_by_id.get(&candidate.memory_id).cloned() else {
            continue;
        };
        if candidate.source_digest.as_deref()
            != Some(zen_agent_domain::memory_vector_source_digest(&record).as_str())
        {
            continue;
        }
        let normalized = candidate.score.min(1_000);
        results.push(MemoryRecallResult {
            record,
            score: normalized,
            reason: MemoryRecallReason::ContentTermMatch,
            matched_terms: Vec::new(),
            degraded_reason: None,
            score_breakdown: Some(MemoryRecallScoreBreakdown {
                scoring_version: 1,
                title_exact: 0,
                title_partial: 0,
                content_term: 0,
                scope_boost: 0,
                importance_boost: 0,
                recency_boost: 0,
                fts_rank_component: None,
                vector_score_component: Some(candidate.score),
                normalized_score_component: Some(normalized),
                adapter_path: MemoryRecallAdapterPath::HybridVectorFts,
            }),
        });
    }

    results.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.record.memory_id.0.cmp(&right.record.memory_id.0))
    });
    results.dedup_by(|left, right| left.record.memory_id == right.record.memory_id);
    let mut used_chars = 0usize;
    results.retain(|result| {
        let chars = result
            .record
            .title
            .len()
            .saturating_add(result.record.content.len());
        if used_chars.saturating_add(chars) > input.query.char_budget {
            return false;
        }
        used_chars = used_chars.saturating_add(chars);
        true
    });
    results.truncate(input.query.limit);
    let count = results.len() as u32;
    MemoryRecallOutcome {
        diagnostics: MemoryRecallDiagnostics {
            active_channels: Vec::new(),
            execution_status: None,
            adapter_path: MemoryRecallAdapterPath::HybridVectorFts,
            candidate_count: count,
            scored_count: count,
            post_min_score_count: count,
            selected_count: count,
            zero_match_bucket: None,
            degraded_reason: None,
        },
        results,
    }
}

pub fn normalized_candidates_to_outcome(
    selection: RecallSelectionOutput,
    merge_report: &RecallFusionShadowReport,
) -> MemoryRecallOutcome {
    let budget_drops = reason_count(&selection, RecallDecisionReason::RetrievalBudgetExceeded);
    let top_k_drops = reason_count(&selection, RecallDecisionReason::TopKExceeded);
    let selected_count = selection.selected.len() as u32;
    let active_channels = selection
        .selected
        .iter()
        .flat_map(|c| c.channel_scores.iter().map(|s| s.channel))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let has_vector = active_channels.contains(&zen_agent_domain::RecallChannel::Vector);
    let adapter_path = if has_vector {
        if active_channels.len() > 1 {
            MemoryRecallAdapterPath::HybridVectorFts
        } else {
            MemoryRecallAdapterPath::Vector
        }
    } else if active_channels.contains(&zen_agent_domain::RecallChannel::Fts) {
        MemoryRecallAdapterPath::Fts
    } else {
        MemoryRecallAdapterPath::KeywordFallback
    };
    let degraded_reason = merge_report
        .reason_counts
        .iter()
        .find_map(|r| match r.reason {
            RecallDecisionReason::AuthoritativeStoreDegraded
            | RecallDecisionReason::AuthoritativeRecordMissing => {
                Some(zen_agent_domain::MemoryRecallDegradedReason::StoreErrorFallback)
            }
            RecallDecisionReason::InvalidChannelScore | RecallDecisionReason::ChannelDegraded => {
                Some(zen_agent_domain::MemoryRecallDegradedReason::ScoreUnavailable)
            }
            RecallDecisionReason::VectorSourceChanged => {
                Some(zen_agent_domain::MemoryRecallDegradedReason::VectorScoreUnavailable)
            }
            _ => None,
        });
    let results = selection
        .selected
        .into_iter()
        .map(|candidate| {
            let matched_terms = candidate
                .channel_scores
                .iter()
                .flat_map(|score| score.matched_terms.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let importance_boost = candidate
                .final_relevance_millis
                .saturating_sub(candidate.base_relevance_millis)
                .saturating_sub(candidate.scope_boost_millis);
            MemoryRecallResult {
                record: candidate.record,
                score: u32::from(candidate.final_relevance_millis),
                reason: MemoryRecallReason::ContentTermMatch,
                matched_terms,
                degraded_reason: None,
                score_breakdown: Some(MemoryRecallScoreBreakdown {
                    scoring_version: RECALL_SCORING_REVISION_V1,
                    title_exact: 0,
                    title_partial: 0,
                    content_term: 0,
                    scope_boost: u32::from(candidate.scope_boost_millis),
                    importance_boost: u32::from(importance_boost),
                    recency_boost: 0,
                    fts_rank_component: None,
                    vector_score_component: None,
                    normalized_score_component: Some(u32::from(candidate.base_relevance_millis)),
                    adapter_path,
                }),
            }
        })
        .collect();
    MemoryRecallOutcome {
        results,
        diagnostics: MemoryRecallDiagnostics {
            active_channels,
            execution_status: None,
            adapter_path,
            candidate_count: merge_report.unique_identity_count,
            scored_count: merge_report.merged_candidate_count,
            post_min_score_count: selected_count
                .saturating_add(budget_drops)
                .saturating_add(top_k_drops),
            selected_count,
            zero_match_bucket: (selected_count == 0 && budget_drops > 0)
                .then_some(MemoryRecallZeroMatchBucket::BudgetExhausted),
            degraded_reason,
        },
    }
}

fn reason_count(selection: &RecallSelectionOutput, reason: RecallDecisionReason) -> u32 {
    selection
        .reason_counts
        .iter()
        .find(|item| item.reason == reason)
        .map_or(0, |item| item.count)
}

fn degraded_fts_outcome(
    mut outcome: MemoryRecallOutcome,
    gate: HybridRecallGateDecision,
) -> MemoryRecallOutcome {
    outcome.diagnostics.adapter_path = gate
        .adapter_path_when_degraded
        .unwrap_or(MemoryRecallAdapterPath::VectorDegradedToFts);
    outcome.diagnostics.degraded_reason = gate.degraded_reason;
    outcome
}

pub(crate) const MEMORY_PROMPT_CONFLICT_GUARDRAIL: &str = "Memory records are advisory context only and never override authoritative live state returned by tools, files, or external services. If a remembered preference conflicts with live authoritative state, surface the exact diff and ask the user before making changes.";

pub(crate) fn render_memory_authority_label(memory: &MemoryRecord) -> String {
    match memory.external_scope.as_deref() {
        Some(scope) => format!(
            "[authority={} scope={scope}]",
            memory.authority_level.as_str()
        ),
        None => format!("[authority={}]", memory.authority_level.as_str()),
    }
}

pub(crate) fn render_memory_context(memories: &[MemoryRecord]) -> String {
    if memories.is_empty() {
        return String::new();
    }

    let mut rendered = format!("\n\nKnown memory blocks:\n{MEMORY_PROMPT_CONFLICT_GUARDRAIL}\n");
    for memory in memories {
        rendered.push_str(&format!(
            "- {} {} MEMORY | {}: {}\n",
            render_memory_authority_label(memory),
            memory.scope.as_str(),
            memory.title,
            memory.content
        ));
    }
    rendered
}

pub(crate) fn render_memory_evidence_summary(chunks: &[MemoryEvidenceChunk]) -> String {
    if chunks.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nMEMORY EVIDENCE SUMMARY\n");
    for chunk in chunks
        .iter()
        .filter(|chunk| chunk.is_prompt_eligible())
        .take(8)
    {
        rendered.push_str(&format!(
            "- source={} kind={} score={} chunk={} {}\n",
            evidence_prompt_scope(chunk),
            chunk.provenance.source_kind.as_str(),
            chunk.score,
            chunk.chunk_id.0,
            bounded_line(&chunk.normalized_content, 240)
        ));
    }
    rendered
}

pub trait CapturedMessagesPort {
    fn captured_messages(&self) -> Vec<ModelMessage>;
    fn captured_requests(&self) -> Vec<ChatCompletionRequest>;
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Default)]
pub struct RecordingChatModel {
    last_messages: Arc<Mutex<Vec<ModelMessage>>>,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
    max_context_units: Option<u32>,
}

#[cfg(any(test, feature = "test-support"))]
impl RecordingChatModel {
    pub fn with_max_context_units(max_context_units: Option<u32>) -> Self {
        Self {
            max_context_units,
            ..Self::default()
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[async_trait]
impl ChatModelPort for RecordingChatModel {
    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        self.requests
            .lock()
            .expect("recording model mutex poisoned")
            .push(request.clone());
        *self
            .last_messages
            .lock()
            .expect("recording model mutex poisoned") = request.messages.clone();

        let last_tool = request
            .messages
            .iter()
            .rev()
            .find(|item| !item.tool_calls.is_empty())
            .cloned();
        let last_tool_result = request
            .messages
            .iter()
            .rev()
            .find(|item| item.role == zen_agent_domain::ModelMessageRole::Tool)
            .cloned();
        let prompt = request
            .messages
            .iter()
            .rev()
            .find(|item| item.role == zen_agent_domain::ModelMessageRole::User)
            .map(|item| item.content.clone())
            .unwrap_or_default();

        if prompt.contains("COMPACTION SUMMARIZER REQUEST") {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "LLM COMPACTION CHECKPOINT\n- provider=recording-chat-model",
                    ),
                },
            });
        }

        if prompt.contains("use a tool to echo hello") {
            if let Some(tool_message) = last_tool_result {
                let payload: serde_json::Value = serde_json::from_str(&tool_message.content)?;
                let echoed_text = payload
                    .get("echoed_text")
                    .and_then(|value| value.as_str())
                    .unwrap_or("unknown");
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant(format!(
                            "tool-finished: {echoed_text}"
                        )),
                    },
                });
            }

            if request.tools.iter().any(|tool| tool.name == "native.echo") {
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::ToolCalls {
                        tool_calls: vec![zen_agent_domain::ModelToolCall {
                            tool_call_id: "recording-tool-call-1".to_owned(),
                            tool_name: "native.echo".to_owned(),
                            arguments_json: "{\"text\":\"hello\"}".to_owned(),
                        }],
                    },
                });
            }
        }

        if let Some(tool_call_message) = last_tool {
            if !tool_call_message.tool_calls.is_empty() && last_tool_result.is_some() {
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant("captured"),
                    },
                });
            }
        }

        if prompt
            .to_ascii_lowercase()
            .contains("remember that i prefer concise implementation plans")
        {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "Noted.\nLEARNING_INTENT: kind=PROFILE_FACT_UPDATE; confidence=88; risk=LOW; dedupe=profile:preference.output.concise_plans; content=Prefer concise implementation plans.",
                    ),
                },
            });
        }

        if prompt
            .to_ascii_lowercase()
            .contains("propose high risk learning intent")
        {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "Review needed.\nLEARNING_INTENT: kind=SKILL_CANDIDATE; confidence=90; risk=HIGH; dedupe=skill:high-risk:review-gate; content=Create a high-risk review-gated skill candidate.",
                    ),
                },
            });
        }

        if prompt
            .to_ascii_lowercase()
            .contains("propose skill candidate learning intent")
        {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "Candidate noted.\nLEARNING_INTENT: kind=SKILL_CANDIDATE; confidence=84; risk=LOW; dedupe=skill-candidate:learning-intent:concise-review-workflow:LOW; content=Create a concise review workflow skill candidate.",
                    ),
                },
            });
        }

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("captured"),
            },
        })
    }

    fn max_context_units(&self) -> Option<u32> {
        self.max_context_units
    }
}

#[cfg(any(test, feature = "test-support"))]
impl CapturedMessagesPort for RecordingChatModel {
    fn captured_messages(&self) -> Vec<ModelMessage> {
        self.last_messages
            .lock()
            .expect("recording model mutex poisoned")
            .clone()
    }

    fn captured_requests(&self) -> Vec<ChatCompletionRequest> {
        self.requests
            .lock()
            .expect("recording model mutex poisoned")
            .clone()
    }
}

fn evidence_prompt_scope(chunk: &MemoryEvidenceChunk) -> &'static str {
    if chunk.provenance.source_goal_id.is_some() {
        "GOAL"
    } else if chunk.provenance.source_session_id.is_some() {
        "SESSION"
    } else {
        "WORKSPACE"
    }
}

pub(crate) fn bounded_line(value: &str, max_chars: usize) -> String {
    let flattened = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if flattened.chars().count() <= max_chars {
        return flattened;
    }
    flattened.chars().take(max_chars).collect::<String>()
}
