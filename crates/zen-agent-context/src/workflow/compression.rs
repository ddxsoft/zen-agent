use anyhow::Result;
use uuid::Uuid;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, CompactionCheckpointRecord, CompressionLayer,
    LlmCompactionAttemptState, LlmCompactionMode, LlmCompactionValidationFailure, ModelMessage,
    ModelMessageRole, ReactiveRetryAttemptRecordedPayload, RuntimeEventKind, RuntimeEventRecord,
    SessionId, ToolCallCompletedPayload, UserPromptSubmittedPayload,
};

const MAX_SUMMARY_BYTES: usize = 2 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionWorkflowDecision {
    pub layer: CompressionLayer,
    pub trigger_reason: String,
    pub source_sequence_start: i64,
    pub source_sequence_end: i64,
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub input_units: usize,
    pub output_units: usize,
    pub retained_fact_count: usize,
    pub dropped_noise_count: usize,
    pub retention_policy: String,
    pub dropped_policy: String,
    pub summary_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionSummarizerRequest {
    pub layer: CompressionLayer,
    pub source_sequence_start: i64,
    pub source_sequence_end: i64,
    pub source_summaries: Vec<String>,
    pub retention_policy: String,
    pub dropped_policy: String,
    pub max_input_units: u32,
    pub max_output_units: u32,
    pub provider_label: Option<String>,
    pub model_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionSummarizerResult {
    pub mode: LlmCompactionMode,
    pub attempt_state: LlmCompactionAttemptState,
    pub summary_text: String,
    pub retained_fact_count: usize,
    pub dropped_noise_count: usize,
    pub input_units: u32,
    pub output_units: u32,
    pub provider_label: Option<String>,
    pub model_label: Option<String>,
    pub fallback_reason: Option<String>,
    pub validation_failure: Option<LlmCompactionValidationFailure>,
    pub requested_tool_call: bool,
}

impl CompactionSummarizerRequest {
    pub fn validate(&self) -> Result<()> {
        // A provider-visible retry can summarize an in-memory selection that
        // has no verifiable journal range. It cannot create a checkpoint.
        let unsequenced_retry = self.layer == CompressionLayer::ReactiveRetryCompaction
            && (self.source_sequence_start, self.source_sequence_end) == (0, 0);
        if self.source_sequence_start < 1 && !unsequenced_retry {
            anyhow::bail!("compaction summarizer source_sequence_start must be >= 1");
        }
        if self.source_sequence_end < self.source_sequence_start {
            anyhow::bail!(
                "compaction summarizer source_sequence_end must be >= source_sequence_start"
            );
        }
        if self.source_summaries.is_empty() {
            anyhow::bail!("compaction summarizer source_summaries must not be empty");
        }
        if self.retention_policy.trim().is_empty() {
            anyhow::bail!("compaction summarizer retention_policy must not be empty");
        }
        if self.dropped_policy.trim().is_empty() {
            anyhow::bail!("compaction summarizer dropped_policy must not be empty");
        }
        if self.max_input_units == 0 {
            anyhow::bail!("compaction summarizer max_input_units must be > 0");
        }
        if self.max_output_units == 0 {
            anyhow::bail!("compaction summarizer max_output_units must be > 0");
        }
        if self.max_output_units >= self.max_input_units {
            anyhow::bail!("compaction summarizer max_output_units must be < max_input_units");
        }
        Ok(())
    }
}

impl CompactionSummarizerResult {
    pub fn validate(
        &self,
        max_output_units: u32,
    ) -> std::result::Result<(), LlmCompactionValidationFailure> {
        if self.summary_text.trim().is_empty() {
            return Err(LlmCompactionValidationFailure::EmptySummary);
        }
        if self.output_units > max_output_units {
            return Err(LlmCompactionValidationFailure::OutputOversize);
        }
        if super::frontier::contains_secret_like(&self.summary_text) {
            return Err(LlmCompactionValidationFailure::UnsafeSecretLikeOutput);
        }
        if self.requested_tool_call {
            return Err(LlmCompactionValidationFailure::ToolCallRequested);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactiveRetryCompactionDecision {
    pub layer: CompressionLayer,
    pub retry_attempt_id: String,
    pub trigger_error: String,
    pub before_checkpoint_id: Option<String>,
    pub attempt_no: u32,
    pub result_state: String,
    pub input_units_before: u32,
    pub input_units_after: u32,
    pub summary_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedReactiveRetryCompaction {
    pub checkpoint: CompactionCheckpointRecord,
    pub prepared_payload: ReactiveRetryAttemptRecordedPayload,
    pub retry_messages: Vec<ModelMessage>,
}

impl PreparedReactiveRetryCompaction {
    pub fn result_payload(&self, result_state: &str) -> ReactiveRetryAttemptRecordedPayload {
        ReactiveRetryAttemptRecordedPayload {
            result_state: result_state.to_owned(),
            ..self.prepared_payload.clone()
        }
    }

    pub fn replace_summary_text(&mut self, previous: &str, replacement: &str) {
        if previous == replacement {
            return;
        }
        if let Some(system_message) = self
            .retry_messages
            .first_mut()
            .filter(|message| message.role == ModelMessageRole::System)
        {
            system_message.content = system_message.content.replace(previous, replacement);
        }
    }
}

pub fn deterministic_compaction_summary(
    request: &CompactionSummarizerRequest,
) -> Result<CompactionSummarizerResult> {
    request.validate()?;
    let summary_text = bounded_summary(format!(
        "DETERMINISTIC COMPACTION CHECKPOINT\n- layer={}\n- source_range={}..{}\n- retention_policy={}\n- dropped_policy={}\n- source_summaries={}",
        request.layer.as_str(),
        request.source_sequence_start,
        request.source_sequence_end,
        sanitize_bounded_line(&request.retention_policy),
        sanitize_bounded_line(&request.dropped_policy),
        request
            .source_summaries
            .iter()
            .map(|summary| sanitize_bounded_line(summary))
            .collect::<Vec<_>>()
            .join("; ")
    ));
    let output_units = estimate_text_units(&summary_text).min(request.max_output_units);
    let result = CompactionSummarizerResult {
        mode: LlmCompactionMode::Deterministic,
        attempt_state: LlmCompactionAttemptState::Succeeded,
        summary_text,
        retained_fact_count: request.source_summaries.len().max(1),
        dropped_noise_count: 1,
        input_units: request.max_input_units,
        output_units,
        provider_label: None,
        model_label: None,
        fallback_reason: None,
        validation_failure: None,
        requested_tool_call: false,
    };
    result
        .validate(request.max_output_units)
        .map_err(|failure| {
            anyhow::anyhow!(
                "deterministic compaction summary failed validation: {}",
                failure.as_str()
            )
        })?;
    Ok(result)
}

pub fn stub_llm_compaction_summary(
    request: &CompactionSummarizerRequest,
    llm_output: &str,
) -> Result<CompactionSummarizerResult> {
    request.validate()?;
    let mut llm_result = CompactionSummarizerResult {
        mode: LlmCompactionMode::LlmAssisted,
        attempt_state: LlmCompactionAttemptState::Succeeded,
        summary_text: bounded_summary(llm_output.to_owned()),
        retained_fact_count: request.source_summaries.len().max(1),
        dropped_noise_count: 1,
        input_units: request.max_input_units,
        output_units: estimate_text_units(llm_output),
        provider_label: Some(
            request
                .provider_label
                .clone()
                .unwrap_or_else(|| "stub".to_owned()),
        ),
        model_label: Some(
            request
                .model_label
                .clone()
                .unwrap_or_else(|| "stub-llm-compactor".to_owned()),
        ),
        fallback_reason: None,
        validation_failure: None,
        requested_tool_call: false,
    };

    if let Err(failure) = llm_result.validate(request.max_output_units) {
        let mut fallback = deterministic_compaction_summary(request)?;
        fallback.mode = LlmCompactionMode::Fallback;
        fallback.attempt_state = LlmCompactionAttemptState::FellBack;
        fallback.fallback_reason = Some(failure.as_str().to_owned());
        fallback.validation_failure = Some(failure);
        llm_result = fallback;
    }

    Ok(llm_result)
}

pub fn build_microcompact_decision(
    events: &[RuntimeEventRecord],
) -> Result<Option<CompressionWorkflowDecision>> {
    let mut tool_events = Vec::new();
    let mut truncated_count = 0usize;
    let mut repeated_noise_count = 0usize;

    for event in events {
        if event.event_kind != RuntimeEventKind::ToolCallCompleted {
            continue;
        }

        let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json)?;
        let normalized = normalize_noise_text(&payload.output_json);
        if output_has_truncation_evidence(&payload.output_json) {
            truncated_count += 1;
        }
        if normalized.contains("repeated_tool_noise")
            || normalized.matches("noise").count() >= 3
            || normalized.matches("diagnostic").count() >= 3
        {
            repeated_noise_count += 1;
        }
        tool_events.push((event, payload, normalized));
    }

    if tool_events.is_empty() || (truncated_count == 0 && repeated_noise_count < 2) {
        return Ok(None);
    }

    let source_sequence_start = tool_events
        .first()
        .map(|(event, _, _)| event.sequence_no)
        .unwrap_or(1);
    let source_sequence_end = tool_events
        .last()
        .map(|(event, _, _)| event.sequence_no)
        .unwrap_or(source_sequence_start);
    let input_bytes = payload_bytes_for_range(events, source_sequence_start, source_sequence_end);
    let retained_fact_count = tool_events
        .iter()
        .map(|(_, payload, _)| payload.tool_name.as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        .max(1);
    let dropped_noise_count = truncated_count.max(repeated_noise_count).max(1);
    let trigger_reason = if truncated_count > 0 {
        "truncated_tool_output"
    } else {
        "repeated_tool_noise"
    };
    let summary_text = bounded_summary(format!(
        "MICROCOMPACT CHECKPOINT\n- layer=microcompact\n- trigger_reason={trigger_reason}\n- source_range={source_sequence_start}..{source_sequence_end}\n- retained_facts=tool_names:{}\n- dropped_noise=repeated_tool_noise count={dropped_noise_count}",
        tool_events
            .iter()
            .map(|(_, payload, _)| payload.tool_name.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(",")
    ));

    Ok(Some(decision(
        CompressionLayer::Microcompact,
        trigger_reason,
        source_sequence_start,
        source_sequence_end,
        input_bytes,
        retained_fact_count,
        dropped_noise_count,
        "retain_tool_outcomes_and_compaction_evidence",
        "drop_repeated_tool_noise",
        summary_text,
    )))
}

pub fn build_session_memory_checkpoint_decision(
    events: &[RuntimeEventRecord],
) -> Result<Option<CompressionWorkflowDecision>> {
    let mut turn_events = Vec::new();
    let mut facts = Vec::new();

    for event in events {
        match event.event_kind {
            RuntimeEventKind::UserPromptSubmitted => {
                let payload: UserPromptSubmittedPayload =
                    serde_json::from_str(&event.payload_json)?;
                if super::frontier::contains_secret_like(&payload.prompt_text) {
                    return Ok(None);
                }
                collect_task_facts(&payload.prompt_text, &mut facts);
                turn_events.push((event.sequence_no, payload.prompt_text));
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                let payload: AssistantTurnCompletedPayload =
                    serde_json::from_str(&event.payload_json)?;
                if super::frontier::contains_secret_like(&payload.assistant_text) {
                    return Ok(None);
                }
                collect_task_facts(&payload.assistant_text, &mut facts);
                turn_events.push((event.sequence_no, payload.assistant_text));
            }
            _ => {}
        }
    }

    if turn_events.len() < 2 && facts.is_empty() {
        return Ok(None);
    }

    let source_sequence_start = turn_events
        .first()
        .map(|(sequence_no, _)| *sequence_no)
        .unwrap_or(1);
    let source_sequence_end = turn_events
        .last()
        .map(|(sequence_no, _)| *sequence_no)
        .unwrap_or(source_sequence_start);
    let input_bytes = payload_bytes_for_range(events, source_sequence_start, source_sequence_end);
    if facts.is_empty() {
        facts.push("current_task_goal: continue current session task".to_owned());
        facts.push("completed_steps: prior turns available in source range".to_owned());
    }
    facts.sort();
    facts.dedup();

    let summary_text = bounded_summary(format!(
        "SESSION MEMORY CHECKPOINT\n- layer=session_memory_checkpoint\n- source_range={source_sequence_start}..{source_sequence_end}\n- current_task_goal={}\n- completed_steps={}\n- retained_fact_count={}",
        sanitize_bounded_line(
            fact_value(&facts, "current_task_goal").unwrap_or("continue current session task")
        ),
        sanitize_bounded_line(
            fact_value(&facts, "completed_steps").unwrap_or("prior turns available in source range")
        ),
        facts.len()
    ));

    Ok(Some(decision(
        CompressionLayer::SessionMemoryCheckpoint,
        "task_fact_checkpoint",
        source_sequence_start,
        source_sequence_end,
        input_bytes,
        facts.len().max(1),
        turn_events.len().saturating_sub(facts.len()).max(1),
        "retain_task_facts_constraints_decisions",
        "drop_repeated_low_fact_context",
        summary_text,
    )))
}

pub fn build_reactive_retry_compaction_decision(
    task_id: &str,
    trigger_error: &str,
    latest_checkpoint: Option<&CompactionCheckpointRecord>,
    input_units_before: u32,
    input_units_after: u32,
) -> Result<ReactiveRetryCompactionDecision> {
    anyhow::ensure!(
        input_units_after > 0 && input_units_after < input_units_before,
        "context.retry_no_reduction"
    );
    let before_checkpoint_id = latest_checkpoint
        .as_ref()
        .map(|checkpoint| checkpoint.evidence.checkpoint_id.0.to_string());
    let source_range = latest_checkpoint
        .as_ref()
        .map(|checkpoint| {
            format!(
                "{}..{}",
                checkpoint.evidence.source_sequence_start, checkpoint.evidence.source_sequence_end
            )
        })
        .unwrap_or_else(|| "unknown".to_owned());
    let summary_text = bounded_summary(format!(
        "REACTIVE RETRY COMPACTION\n- layer=reactive_retry_compaction\n- task_id={task_id}\n- trigger_error={}\n- source_range={source_range}\n- input_units_before={input_units_before}\n- input_units_after={input_units_after}",
        sanitize_bounded_line(trigger_error)
    ));

    Ok(ReactiveRetryCompactionDecision {
        layer: CompressionLayer::ReactiveRetryCompaction,
        retry_attempt_id: Uuid::new_v4().to_string(),
        trigger_error: sanitize_bounded_line(trigger_error),
        before_checkpoint_id,
        attempt_no: 1,
        result_state: "prepared".to_owned(),
        input_units_before,
        input_units_after,
        summary_text,
    })
}

pub fn checkpoint_record_from_reactive_retry_decision(
    session_id: SessionId,
    decision: &ReactiveRetryCompactionDecision,
    source_range: Option<(i64, i64)>,
) -> Result<CompactionCheckpointRecord> {
    let (source_sequence_start, source_sequence_end) =
        source_range.ok_or_else(|| anyhow::anyhow!("context.retry_coverage_unknown"))?;
    let input_units = decision.input_units_before.max(1) as usize;
    let output_units = decision
        .input_units_after
        .min(decision.input_units_before)
        .max(1) as usize;
    let input_bytes = (input_units * 4).max(decision.summary_text.len() + 1);
    let output_bytes = (output_units * 4).min(input_bytes.saturating_sub(1)).max(1);
    CompactionCheckpointRecord::new(
        session_id,
        decision.layer,
        decision.trigger_error.clone(),
        source_sequence_start,
        source_sequence_end,
        input_bytes,
        output_bytes,
        input_units,
        output_units,
        "retain_checkpoint_context_for_single_retry",
        "drop_redundant_prompt_context_for_retry",
        None,
        Some(decision.retry_attempt_id.clone()),
    )
}

/// Compatibility entry point. A message slice and an earlier checkpoint cannot
/// prove which journal events were removed, or measure the provider's request.
/// Use `reactive_retry_removals` with the frozen provider request instead.
pub fn prepare_reactive_retry_compaction(
    _session_id: SessionId,
    _task_id: &str,
    _trigger_error: &str,
    _latest_checkpoint: Option<&CompactionCheckpointRecord>,
    _messages: &[ModelMessage],
) -> Result<PreparedReactiveRetryCompaction> {
    anyhow::bail!("context.retry_coverage_unknown")
}

/// Ranges refer to the already projected request. Apply them cumulatively,
/// stopping once the full request fits. Never split an assistant tool batch.
pub fn reactive_retry_removals(messages: &[ModelMessage]) -> Vec<std::ops::Range<usize>> {
    use crate::context_planning::{
        candidate::frontier_tail_candidates, estimator::CharFallbackContextUnitEstimator,
    };

    let users: Vec<_> = messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| (message.role == ModelMessageRole::User).then_some(index))
        .collect();
    if users.len() < 2 {
        return Vec::new();
    }
    let candidates = frontier_tail_candidates(messages, &CharFallbackContextUnitEstimator);
    let mut tail = candidates.iter();
    let protected: Vec<_> = messages
        .iter()
        .map(|message| {
            message.role == ModelMessageRole::System
                || tail.next().is_none_or(|candidate| candidate.required)
        })
        .collect();
    let mut duplicates = Vec::new();
    let mut batches = Vec::new();
    let mut turns = Vec::new();
    // The last user and the entire active turn are outside these ranges.
    for pair in users.windows(2) {
        let turn = pair[0]..pair[1];
        if protected[turn.clone()].contains(&true) {
            continue;
        }
        if users.windows(2).any(|later| {
            later[0] > turn.start && messages[later[0]..later[1]] == messages[turn.clone()]
        }) {
            duplicates.push(turn);
            continue;
        }
        for index in turn.clone() {
            if !messages[index].tool_calls.is_empty() {
                let end = (index + 1..turn.end)
                    .find(|&i| messages[i].role != ModelMessageRole::Tool)
                    .unwrap_or(turn.end);
                if end > index + 1 {
                    batches.push(index..end);
                }
            }
        }
        turns.push(turn);
    }
    duplicates.extend(batches);
    duplicates.extend(turns);
    duplicates
}

pub fn checkpoint_record_from_decision(
    session_id: SessionId,
    decision: &CompressionWorkflowDecision,
    source_projection_id: Option<String>,
) -> Result<CompactionCheckpointRecord> {
    CompactionCheckpointRecord::new(
        session_id,
        decision.layer,
        decision.trigger_reason.clone(),
        decision.source_sequence_start,
        decision.source_sequence_end,
        decision.input_bytes,
        decision.output_bytes,
        decision.input_units,
        decision.output_units,
        decision.retention_policy.clone(),
        decision.dropped_policy.clone(),
        source_projection_id,
        None,
    )
}

fn estimate_text_units(text: &str) -> u32 {
    text.chars().count().div_ceil(4).max(1) as u32
}

#[allow(clippy::too_many_arguments)]
fn decision(
    layer: CompressionLayer,
    trigger_reason: impl Into<String>,
    source_sequence_start: i64,
    source_sequence_end: i64,
    input_bytes: usize,
    retained_fact_count: usize,
    dropped_noise_count: usize,
    retention_policy: impl Into<String>,
    dropped_policy: impl Into<String>,
    summary_text: String,
) -> CompressionWorkflowDecision {
    let input_bytes = input_bytes.max(summary_text.len() + 1);
    let output_bytes = summary_text.len().min(input_bytes.saturating_sub(1));
    let input_units = approximate_units(input_bytes).max(approximate_units(output_bytes) + 1);
    let output_units = approximate_units(output_bytes);

    CompressionWorkflowDecision {
        layer,
        trigger_reason: trigger_reason.into(),
        source_sequence_start,
        source_sequence_end,
        input_bytes,
        output_bytes,
        input_units,
        output_units,
        retained_fact_count,
        dropped_noise_count,
        retention_policy: retention_policy.into(),
        dropped_policy: dropped_policy.into(),
        summary_text,
    }
}

fn output_has_truncation_evidence(output_json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(output_json)
        .ok()
        .map(|value| {
            value
                .get("truncated")
                .and_then(|flag| flag.as_bool())
                .unwrap_or(false)
                || value
                    .get("stdout_truncated")
                    .and_then(|flag| flag.as_bool())
                    .unwrap_or(false)
                || value
                    .get("stderr_truncated")
                    .and_then(|flag| flag.as_bool())
                    .unwrap_or(false)
        })
        .unwrap_or_else(|| output_json.contains("truncated"))
}

fn normalize_noise_text(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
}

fn sanitize_bounded_line(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take(256)
        .collect::<String>()
}

fn collect_task_facts(text: &str, facts: &mut Vec<String>) {
    for key in [
        "current_task_goal",
        "completed_steps",
        "constraint",
        "constraints",
        "decision",
    ] {
        if let Some(value) = extract_labeled_value(text, key) {
            facts.push(format!("{key}: {value}"));
        }
    }
}

fn extract_labeled_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let start = text.find(key)?;
    let after_key = &text[start + key.len()..];
    let value = after_key.strip_prefix(':')?.trim();
    let end = value.find(';').unwrap_or(value.len());
    let value = value[..end].trim();
    (!value.is_empty()).then_some(value)
}

fn fact_value<'a>(facts: &'a [String], key: &str) -> Option<&'a str> {
    facts
        .iter()
        .find_map(|fact| fact.strip_prefix(&format!("{key}: ")))
}

fn payload_bytes_for_range(
    events: &[RuntimeEventRecord],
    source_sequence_start: i64,
    source_sequence_end: i64,
) -> usize {
    events
        .iter()
        .filter(|event| {
            event.sequence_no >= source_sequence_start && event.sequence_no <= source_sequence_end
        })
        .map(|event| event.payload_json.len())
        .sum::<usize>()
        .max(1)
}

fn approximate_units(bytes: usize) -> usize {
    (bytes / 4).max(1)
}

fn bounded_summary(summary: String) -> String {
    if summary.len() <= MAX_SUMMARY_BYTES {
        return summary;
    }

    let mut end = MAX_SUMMARY_BYTES;
    while !summary.is_char_boundary(end) {
        end -= 1;
    }
    summary[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::RuntimeEventId;

    #[test]
    fn review_budget_retry_keeps_explicit_goals_without_pinning_generic_dialogue() {
        let messages = [
            ModelMessage::user(format!("current_task_goal: {}", "x".repeat(500))),
            ModelMessage::assistant("prior answer"),
            ModelMessage::user(format!("Example of a goal: {}", "y".repeat(500))),
            ModelMessage::assistant("other answer"),
            ModelMessage::user("current"),
        ];
        assert_eq!(reactive_retry_removals(&messages), vec![2..4]);
    }

    fn summarizer_request_for_test() -> CompactionSummarizerRequest {
        CompactionSummarizerRequest {
            layer: zen_agent_domain::CompressionLayer::Microcompact,
            source_sequence_start: 2,
            source_sequence_end: 8,
            source_summaries: vec![
                "tool native.echo produced repeated diagnostic noise".to_owned(),
                "operator decision: keep bounded facts".to_owned(),
            ],
            retention_policy: "retain_tool_outcomes_and_compaction_evidence".to_owned(),
            dropped_policy: "drop_repeated_tool_noise".to_owned(),
            max_input_units: 4096,
            max_output_units: 1024,
            provider_label: Some("stub".to_owned()),
            model_label: Some("stub-llm-compactor".to_owned()),
        }
    }

    fn repeated_tool_noise_events_for_test() -> Result<Vec<RuntimeEventRecord>> {
        let session_id = SessionId(Uuid::new_v4());
        let mut events = vec![runtime_event(
            &session_id,
            1,
            RuntimeEventKind::SessionStarted,
            "{}".to_owned(),
        )];

        for sequence_no in 2..=7 {
            events.push(runtime_event(
                &session_id,
                sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: format!("tool-{sequence_no}"),
                    task_id: format!("task-{sequence_no}"),
                    turn_id: String::new(),
                    tool_name: "native.echo".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    output_json: serde_json::json!({
                        "contract_kind": "tool_succeeded",
                        "truncated": true,
                        "stdout": "repeated_tool_noise repeated_tool_noise repeated_tool_noise repeated_tool_noise",
                        "summary": "repeated_tool_noise"
                    })
                    .to_string(),
                    output_projection_json: None,
                })?,
            ));
        }

        Ok(events)
    }

    fn task_fact_events_for_test() -> Result<Vec<RuntimeEventRecord>> {
        let session_id = SessionId(Uuid::new_v4());
        Ok(vec![
            runtime_event(
                &session_id,
                1,
                RuntimeEventKind::SessionStarted,
                "{}".to_owned(),
            ),
            runtime_event(
                &session_id,
                2,
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: String::new(),
                    prompt_text: "current_task_goal: implement M2 checkpoint workflow; constraint: do not write profile memory".to_owned(),
                })?,
            ),
            runtime_event(
                &session_id,
                3,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: String::new(),
                    turn_id: String::new(),
                    assistant_text:
                        "completed_steps: wrote failing tests and kept checkpoint summaries bounded"
                            .to_owned(),
                })?,
            ),
            runtime_event(
                &session_id,
                4,
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: String::new(),
                    prompt_text:
                        "decision: persist source-linked evidence only, no long-term memory/profile write"
                            .to_owned(),
                })?,
            ),
            runtime_event(
                &session_id,
                5,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: String::new(),
                    turn_id: String::new(),
                    assistant_text:
                        "completed_steps: implementation remains in session workflow compression module"
                            .to_owned(),
                })?,
            ),
        ])
    }

    fn runtime_event(
        session_id: &SessionId,
        sequence_no: i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> RuntimeEventRecord {
        RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no,
            event_kind,
            payload_json,
            recorded_at: time::OffsetDateTime::now_utc(),
        }
    }

    fn reactive_retry_source_decision_for_test() -> CompressionWorkflowDecision {
        CompressionWorkflowDecision {
            layer: zen_agent_domain::CompressionLayer::Microcompact,
            trigger_reason: "truncated_tool_output".to_owned(),
            source_sequence_start: 2,
            source_sequence_end: 8,
            input_bytes: 4096,
            output_bytes: 1024,
            input_units: 1000,
            output_units: 250,
            retained_fact_count: 2,
            dropped_noise_count: 5,
            retention_policy: "retain_tool_outcomes_and_compaction_evidence".to_owned(),
            dropped_policy: "drop_repeated_tool_noise".to_owned(),
            summary_text: "MICROCOMPACT CHECKPOINT\n- retained bounded facts".to_owned(),
        }
    }

    #[test]
    fn compaction_summarizer_request_validates_source_range_and_unit_budget() -> Result<()> {
        let request = CompactionSummarizerRequest {
            layer: zen_agent_domain::CompressionLayer::Microcompact,
            source_sequence_start: 2,
            source_sequence_end: 8,
            source_summaries: vec!["tool output was truncated".to_owned()],
            retention_policy: "retain_tool_outcomes_and_compaction_evidence".to_owned(),
            dropped_policy: "drop_repeated_tool_noise".to_owned(),
            max_input_units: 4096,
            max_output_units: 1024,
            provider_label: None,
            model_label: None,
        };
        request.validate().expect("valid request");

        let mut invalid_range = request.clone();
        invalid_range.source_sequence_end = 1;
        assert!(invalid_range
            .validate()
            .expect_err("range should fail")
            .to_string()
            .contains("source_sequence_end"));

        let mut invalid_units = request;
        invalid_units.max_output_units = invalid_units.max_input_units;
        assert!(invalid_units
            .validate()
            .expect_err("unit budget should fail")
            .to_string()
            .contains("max_output_units"));
        Ok(())
    }

    #[test]
    fn compaction_summarizer_result_rejects_empty_oversize_secret_and_tool_call_outputs() {
        let valid = CompactionSummarizerResult {
            mode: zen_agent_domain::LlmCompactionMode::LlmAssisted,
            attempt_state: zen_agent_domain::LlmCompactionAttemptState::Succeeded,
            summary_text: "LLM COMPACTION CHECKPOINT\n- retained bounded facts".to_owned(),
            retained_fact_count: 2,
            dropped_noise_count: 3,
            input_units: 1000,
            output_units: 120,
            provider_label: Some("stub".to_owned()),
            model_label: Some("stub-model".to_owned()),
            fallback_reason: None,
            validation_failure: None,
            requested_tool_call: false,
        };
        valid.validate(200).expect("valid result");

        let mut empty = valid.clone();
        empty.summary_text.clear();
        assert_eq!(
            empty.validate(200).expect_err("empty summary").as_str(),
            "empty_summary"
        );

        let mut oversize = valid.clone();
        oversize.output_units = 201;
        assert_eq!(
            oversize.validate(200).expect_err("oversize").as_str(),
            "output_oversize"
        );

        let mut secret = valid.clone();
        secret.summary_text = "api_key=secret-value".to_owned();
        assert_eq!(
            secret.validate(200).expect_err("secret").as_str(),
            "unsafe_secret_like_output"
        );

        let mut tool = valid;
        tool.requested_tool_call = true;
        assert_eq!(
            tool.validate(200).expect_err("tool call").as_str(),
            "tool_call_requested"
        );
    }

    #[test]
    fn deterministic_compaction_summarizer_returns_bounded_fallback_result() -> Result<()> {
        let request = summarizer_request_for_test();
        let result = deterministic_compaction_summary(&request)?;

        assert_eq!(result.mode.as_str(), "deterministic");
        assert_eq!(result.attempt_state.as_str(), "succeeded");
        assert!(result
            .summary_text
            .contains("DETERMINISTIC COMPACTION CHECKPOINT"));
        assert!(result.summary_text.contains("retention_policy="));
        assert!(result.output_units <= request.max_output_units);
        assert_eq!(result.provider_label, None);
        assert_eq!(result.model_label, None);
        result
            .validate(request.max_output_units)
            .expect("deterministic summary should validate");
        Ok(())
    }

    #[test]
    fn stub_llm_compaction_summarizer_returns_provider_evidence_when_enabled() -> Result<()> {
        let request = summarizer_request_for_test();
        let result = stub_llm_compaction_summary(
            &request,
            "LLM COMPACTION CHECKPOINT\n- retained decision facts",
        )?;

        assert_eq!(result.mode.as_str(), "llm_assisted");
        assert_eq!(result.attempt_state.as_str(), "succeeded");
        assert_eq!(result.provider_label.as_deref(), Some("stub"));
        assert_eq!(result.model_label.as_deref(), Some("stub-llm-compactor"));
        assert!(result.summary_text.contains("LLM COMPACTION CHECKPOINT"));
        result
            .validate(request.max_output_units)
            .expect("stub LLM summary should validate");
        Ok(())
    }

    #[test]
    fn stub_llm_compaction_summarizer_falls_back_to_deterministic_on_invalid_output() -> Result<()>
    {
        let request = summarizer_request_for_test();
        let result = stub_llm_compaction_summary(&request, "secret=raw-secret-value")?;

        assert_eq!(result.mode.as_str(), "fallback");
        assert_eq!(result.attempt_state.as_str(), "fell_back");
        assert_eq!(
            result
                .validation_failure
                .expect("validation failure")
                .as_str(),
            "unsafe_secret_like_output"
        );
        assert_eq!(
            result.fallback_reason.as_deref(),
            Some("unsafe_secret_like_output")
        );
        assert!(result
            .summary_text
            .contains("DETERMINISTIC COMPACTION CHECKPOINT"));
        Ok(())
    }

    #[test]
    fn microcompact_workflow_summarizes_repeated_tool_noise_with_source_range() -> Result<()> {
        let events = repeated_tool_noise_events_for_test()?;
        let decision = build_microcompact_decision(&events)?.expect("microcompact decision");

        assert_eq!(decision.layer.as_str(), "microcompact");
        assert_eq!(decision.source_sequence_start, 2);
        assert_eq!(decision.source_sequence_end, 7);
        assert!(decision.summary_text.contains("MICROCOMPACT CHECKPOINT"));
        assert!(decision.summary_text.contains("repeated_tool_noise"));
        assert!(decision.input_bytes > decision.output_bytes);
        assert!(decision.input_units > decision.output_units);
        assert!(decision.retained_fact_count >= 1);
        assert!(decision.dropped_noise_count >= 1);
        Ok(())
    }

    #[test]
    fn legacy_compaction_rejects_credential_assignments_before_and_after_rendering() -> Result<()> {
        let mut events = task_fact_events_for_test()?;
        events[1].payload_json = serde_json::to_string(&UserPromptSubmittedPayload {
            turn_id: String::new(),
            prompt_text: "current_task_goal: never log token : PRIVATE_SENTINEL".into(),
        })?;
        assert!(build_session_memory_checkpoint_decision(&events)?.is_none());
        let request = summarizer_request_for_test();
        let result = stub_llm_compaction_summary(&request, "password : PRIVATE_SENTINEL")?;
        assert_eq!(
            result.validation_failure,
            Some(LlmCompactionValidationFailure::UnsafeSecretLikeOutput)
        );
        Ok(())
    }

    #[test]
    fn session_checkpoint_workflow_extracts_task_facts_without_profile_write() -> Result<()> {
        let events = task_fact_events_for_test()?;
        let decision = build_session_memory_checkpoint_decision(&events)?
            .expect("session checkpoint decision");

        assert_eq!(decision.layer.as_str(), "session_memory_checkpoint");
        assert!(decision.summary_text.contains("SESSION MEMORY CHECKPOINT"));
        assert!(decision.summary_text.contains("current_task_goal"));
        assert!(decision.summary_text.contains("completed_steps"));
        assert_eq!(
            decision.retention_policy,
            "retain_task_facts_constraints_decisions"
        );
        assert_eq!(decision.dropped_policy, "drop_repeated_low_fact_context");
        Ok(())
    }

    #[test]
    fn reactive_retry_decision_uses_latest_checkpoint_and_bounds_units() -> Result<()> {
        let checkpoint = checkpoint_record_from_decision(
            SessionId(Uuid::new_v4()),
            &reactive_retry_source_decision_for_test(),
            Some("projection-1".to_owned()),
        )?;

        let decision = build_reactive_retry_compaction_decision(
            "task-1",
            "maximum context length exceeded",
            Some(&checkpoint),
            9000,
            4200,
        )?;

        assert_eq!(decision.layer.as_str(), "reactive_retry_compaction");
        assert_eq!(decision.attempt_no, 1);
        assert_eq!(decision.result_state, "prepared");
        assert!(decision.input_units_before > decision.input_units_after);
        assert!(decision.summary_text.contains("REACTIVE RETRY COMPACTION"));
        assert!(!decision.summary_text.contains("raw transcript"));
        Ok(())
    }
}
