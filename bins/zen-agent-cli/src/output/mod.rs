//! CLI output formatters and JSON helpers.
pub mod error;
pub mod events;
pub mod human;
pub mod json;
pub mod jsonl;
pub mod mode;
pub mod plain;
pub mod presentation;
pub mod sink;

pub use error::{CliError, ErrorCategory};
pub use json::*;
pub use jsonl::Sequence;
pub use mode::{color_enabled, resolve_output_mode, ColorMode, OutputMode};
pub use sink::OutputSink;

use anyhow::Result;
use zen_agent_presentation::{
    classify_runtime_event_for_safe_line, project_chat_event, project_runtime_tool_completion,
    ProjectionSession,
};

use crate::client;
use crate::CliTerminalOutput;

pub fn model_recovery_progress(event: &client::RuntimeEventSnapshot) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(&event.payload_json).ok()?;
    match event.event_type.as_str() {
        "ModelRetryScheduled" => Some(format!(
            "retry {attempt}/{total} in {delay_ms}ms",
            attempt = value.get("next_attempt_no")?.as_u64()?,
            total = {
                let attempt = value.get("next_attempt_no")?.as_u64()?;
                let remaining = value
                    .get("remaining_total_attempts")
                    .and_then(|item| item.as_u64())
                    .unwrap_or(0);
                if remaining == 0 {
                    attempt
                } else {
                    attempt.saturating_add(remaining).saturating_sub(1)
                }
            },
            delay_ms = value.get("delay_ms")?.as_u64()?
        )),
        "ProviderClientRebuilt" => Some("provider client rebuilt".to_owned()),
        "ModelFallbackSelected" => Some("fallback route selected".to_owned()),
        _ => None,
    }
}

pub fn model_terminal_output(event: &client::RuntimeEventSnapshot) -> Option<CliTerminalOutput> {
    let value = serde_json::from_str::<serde_json::Value>(&event.payload_json).ok()?;
    match event.event_type.as_str() {
        "AssistantTurnFailed" | "AssistantTurnInterrupted" => {
            let category = value
                .get("category")
                .and_then(|item| item.as_str())
                .unwrap_or("unknown")
                .to_owned();
            Some(CliTerminalOutput {
                message: safe_model_terminal_message(&category).to_owned(),
                category,
                partial_output_preserved: value
                    .get("partial_output_preserved")
                    .and_then(|item| item.as_bool())
                    .unwrap_or(false),
                recovery_path: value
                    .get("recovery_path")
                    .and_then(|item| item.as_str())
                    .unwrap_or_default()
                    .to_owned(),
            })
        }
        _ => None,
    }
}

fn safe_model_terminal_message(category: &str) -> &'static str {
    match category {
        "timeout" => "model request timed out",
        "rate_limited" => "model request was rate limited",
        "unavailable" => "model service is temporarily unavailable",
        "authentication" => "model authentication failed",
        "invalid_request" => "model request was invalid",
        _ => "model call failed",
    }
}

pub fn format_runtime_event_line(event: &client::RuntimeEventSnapshot) -> String {
    if event.event_type == "subagent.spawn.requested" {
        if let Ok(payload) = event.parse_subagent_review() {
            if let Some(plan) = payload["plan_id"]
                .as_str()
                .and_then(|id| uuid::Uuid::parse_str(id).ok())
            {
                let preview = &payload["operator_preview"];
                let preset = match preview["preset"].as_str() {
                    Some("readonly") => "readonly",
                    Some("web_research") => "web_research",
                    _ => "unknown",
                };
                let clean = |value: &str| {
                    let text = value.replace(char::is_control, " ");
                    zen_agent_presentation::redact_conversation_stream_text(&text).0
                };
                let list = |value: &serde_json::Value| {
                    value
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str())
                        .map(clean)
                        .collect::<Vec<_>>()
                        .join(",")
                };
                let title = clean(preview["title"].as_str().unwrap_or_default());
                let mut details =
                    format!("delegation plan {plan} awaits review ({preset}): {title}");
                if let Some(summary) = preview["task_summary"].as_str() {
                    details.push_str(&format!(" [task={:?}]", clean(summary)));
                }
                if let Some(chars) = preview["context_chars"].as_u64() {
                    details.push_str(&format!(" [context_chars={chars}]"));
                }
                let tools = list(&preview["tools"]);
                if !tools.is_empty() {
                    details.push_str(&format!(" [tools={tools}]"));
                }
                if preset == "web_research" {
                    let provider =
                        clean(preview["research_provider"].as_str().unwrap_or("unknown"));
                    let research = &preview["research"];
                    let include = list(&research["include_domains"]);
                    let exclude = list(&research["exclude_domains"]);
                    let include = if include.is_empty() { "all" } else { &include };
                    let exclude = if exclude.is_empty() { "none" } else { &exclude };
                    details.push_str(&format!(
                        " [web={provider}, include={include}, exclude={exclude}]"
                    ));
                    if let Some(advanced) = research["allow_advanced"].as_bool() {
                        details.push_str(&format!(" [advanced={advanced}]"));
                    }
                    let outbound = list(&research["outbound"]);
                    if !outbound.is_empty() {
                        details.push_str(&format!(" [outbound={outbound}]"));
                    }
                    for field in [
                        "web_units",
                        "search_batches",
                        "extract_batches",
                        "continuations",
                    ] {
                        if let Some(value) = preview["research_budget"][field].as_u64() {
                            details.push_str(&format!(" [{field}={value}]"));
                        }
                    }
                }
                let expires = preview["expires_at_us"]
                    .as_i64()
                    .or_else(|| payload["expires_at_us"].as_i64());
                for (label, micros) in [
                    ("approval_expires", expires),
                    ("parent_deadline", preview["parent_deadline_us"].as_i64()),
                ] {
                    if let Some(at) = micros.and_then(|t| {
                        time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(t) * 1000).ok()
                    }) {
                        details.push_str(&format!(" [{label}={at}]"));
                    }
                }
                if let Some(seconds) = preview["child_wall_clock_secs"].as_u64() {
                    details.push_str(&format!(" [execution<={seconds}s after approval]"));
                }
                for field in ["provider", "model", "route_id"] {
                    if let Some(value) = preview[field].as_str() {
                        details.push_str(&format!(" [{field}={}]", clean(value)));
                    }
                }
                if let (Some(steps), Some(input), Some(output)) = (
                    preview["limit"]["model_steps"].as_u64(),
                    preview["limit"]["input_tokens"].as_u64(),
                    preview["limit"]["output_tokens"].as_u64(),
                ) {
                    details.push_str(&format!(
                        " [steps={steps}, input<={input}, output<={output}]"
                    ));
                }
                return format_runtime_event_prefix(event, &details);
            }
        }
    }
    if event.event_type == "ToolCallCompleted" {
        return format_completed_tool_runtime_event(event);
    }
    if let Some(line) = try_format_runtime_event_line_via_presentation(event) {
        return line;
    }
    format_typed_runtime_event_line(event)
}

fn format_completed_tool_runtime_event(event: &client::RuntimeEventSnapshot) -> String {
    let Ok(completion) = event.parse_tool_completion() else {
        return format_runtime_event_prefix(event, "payload_omitted");
    };
    let mut session = ProjectionSession::new("cli:runtime-tool-completion");
    let document = project_runtime_tool_completion(&completion, &mut session);
    presentation::format_runtime_tool_completion_line(event, &document)
        .unwrap_or_else(|_| format_runtime_event_prefix(event, "payload_omitted"))
}

fn try_format_runtime_event_line_via_presentation(
    event: &client::RuntimeEventSnapshot,
) -> Option<String> {
    let input = classify_runtime_event_for_safe_line(event)?;
    let mut session = ProjectionSession::new("cli:runtime-event-line");
    let document = project_chat_event(&input, &mut session);
    presentation::format_chat_runtime_event_line(event, &document).ok()
}

fn format_typed_runtime_event_line(event: &client::RuntimeEventSnapshot) -> String {
    let summary = runtime_event_summary(event);
    format_runtime_event_prefix(event, &summary)
}

fn format_runtime_event_prefix(event: &client::RuntimeEventSnapshot, summary: &str) -> String {
    let replay = if event.replay_kind.is_empty() {
        "SNAPSHOT"
    } else {
        event.replay_kind.as_str()
    };
    let terminal = if event.stream_terminal {
        " terminal"
    } else {
        ""
    };
    format!(
        "{}/{} {}{} {} {}",
        event.sequence_no, event.latest_sequence_no, replay, terminal, event.event_type, summary
    )
}

fn runtime_event_summary(event: &client::RuntimeEventSnapshot) -> String {
    match event.event_type.as_str() {
        "WatchCursorOutOfRange" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .and_then(|value| {
                value
                    .get("reason")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "watch cursor update omitted".to_owned()),
        "AssistantDelta" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .and_then(|value| {
                value
                    .get("delta_text")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "assistant delta omitted".to_owned()),
        "TaskStateChanged" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .map(|value| {
                format!(
                    "{} -> {}",
                    value
                        .get("from_state")
                        .and_then(|state| state.as_str())
                        .unwrap_or(""),
                    value
                        .get("to_state")
                        .and_then(|state| state.as_str())
                        .unwrap_or("")
                )
            })
            .unwrap_or_else(|| "task state update omitted".to_owned()),
        "ModelRetryScheduled" | "ProviderClientRebuilt" | "ModelFallbackSelected" => {
            model_recovery_progress(event).unwrap_or_else(|| "model recovery update".to_owned())
        }
        "AssistantTurnFailed" | "AssistantTurnInterrupted" => model_terminal_output(event)
            .map(|terminal| {
                format!(
                    "category={} message={} partial_output_preserved={} recovery_path={}",
                    terminal.category,
                    terminal.message,
                    terminal.partial_output_preserved,
                    terminal.recovery_path
                )
            })
            .unwrap_or_else(|| "model terminal event".to_owned()),
        "ToolCallCompleted" => "payload_omitted".to_owned(),
        _ => "payload_omitted".to_owned(),
    }
}

fn runtime_event_json_summary(event: &client::RuntimeEventSnapshot) -> String {
    match event.event_type.as_str() {
        "WatchCursorOutOfRange" | "AssistantDelta" | "TaskStateChanged" => {
            runtime_event_summary(event)
        }
        _ => String::new(),
    }
}

fn task_event_json_summary(event: &client::TaskEventSnapshot) -> String {
    match event.event_type.as_str() {
        "TaskStateChanged" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .map(|value| {
                format!(
                    "{} -> {}",
                    value
                        .get("from_state")
                        .and_then(|state| state.as_str())
                        .unwrap_or(""),
                    value
                        .get("to_state")
                        .and_then(|state| state.as_str())
                        .unwrap_or("")
                )
            })
            .unwrap_or_default(),
        _ => String::new(),
    }
}

pub fn format_operator_error(message: &str) -> String {
    let category = if message.contains("prompt.turn_busy") {
        "turn"
    } else if message.contains("unknown_or_invisible_tool")
        || message.contains("not a visible tool")
    {
        "tool"
    } else if message.contains("approval") {
        "approval"
    } else if message.contains("context")
        || message.contains("compression")
        || message.contains("memory")
    {
        "context"
    } else if message.contains("provider")
        || message.contains("model")
        || message.contains("api key")
        || message.contains("OPENAI_API_KEY")
    {
        "provider/profile"
    } else if message.contains("task") || message.contains("session") {
        "runtime"
    } else {
        "unknown"
    };
    if category == "turn" {
        format!(
            "category: {category}\nerror: {message}\nhint: zen interrupt-session <session_id>\n"
        )
    } else {
        format!("category: {category}\nerror: {message}\n")
    }
}

pub fn format_approval_command_output(
    snapshot: &client::ApprovalResponseSnapshot,
    next_pending: Option<(&str, Option<&str>)>,
) -> String {
    let mut out = format!(
        concat!(
            "approval_request_id: {approval_request_id}\n",
            "approval_state: {approval_state}\n",
            "effective_scope: {effective_scope}\n",
            "task_id: {task_id}\n",
            "task_state: {task_state}\n"
        ),
        approval_request_id = snapshot.approval_request_id,
        approval_state = snapshot.approval_state,
        effective_scope = approval_scope_label(snapshot.effective_scope),
        task_id = snapshot.task_id,
        task_state = snapshot.task_lifecycle_state,
    );
    if let Some((next_id, next_command)) = next_pending {
        out.push_str(&format!("next_approval_request_id: {next_id}\n"));
        if let Some(command) = next_command.filter(|value| !value.trim().is_empty()) {
            out.push_str(&format!("next_command: {command}\n"));
        }
        out.push_str(
            "hint: task_id is not an approval id; use next_approval_request_id with zen approve\n",
        );
    }
    out
}

fn approval_scope_label(scope: client::ApprovalScopeSnapshot) -> &'static str {
    match scope {
        client::ApprovalScopeSnapshot::Once => "once",
        client::ApprovalScopeSnapshot::Session => "session",
        client::ApprovalScopeSnapshot::ExactRule => "exact-rule",
        client::ApprovalScopeSnapshot::Unspecified | client::ApprovalScopeSnapshot::Unknown(_) => {
            "unknown"
        }
    }
}

pub fn format_diagnostics(snapshot: &client::SessionDiagnosticsSnapshot) -> String {
    let mut lines = Vec::new();
    let context = match (
        snapshot.latest_context_pressure_state.as_deref(),
        snapshot.latest_context_used_units,
        snapshot.latest_context_max_units,
    ) {
        (Some(state), Some(used), Some(max)) => format!("{state} {used}/{max}"),
        (Some(state), _, _) => state.to_owned(),
        _ => String::new(),
    };
    let memory_recall = match (
        snapshot.memory_recall_state.as_deref(),
        snapshot.memory_recall_count,
    ) {
        (Some(state), Some(count)) => format!("{state} {count}"),
        (Some(state), None) => state.to_owned(),
        _ => String::new(),
    };
    let memory_write = snapshot.memory_write_state.clone().unwrap_or_default();
    let recovery = snapshot
        .recovery_projection_state
        .clone()
        .unwrap_or_default();
    let profile_context = match (
        snapshot.profile_context_state.as_deref(),
        snapshot.profile_context_count,
    ) {
        (Some(state), Some(count)) => format!("{state} {count}"),
        (Some(state), None) => state.to_owned(),
        _ => String::new(),
    };
    let latest_experience = match (
        snapshot.latest_experience_extraction_status.as_deref(),
        snapshot.latest_experience_outcome.as_deref(),
        snapshot.latest_experience_summary.as_deref(),
    ) {
        (Some(status), Some(outcome), Some(summary)) => {
            format!("{status} {outcome} {summary}")
        }
        (Some(status), Some(outcome), None) => format!("{status} {outcome}"),
        (Some(status), None, _) => status.to_owned(),
        _ => String::new(),
    };
    let active_skill_versions = match snapshot.active_skill_version_count {
        Some(count) if !snapshot.latest_active_skill_version_ids.is_empty() => format!(
            "{} {}",
            count,
            snapshot.latest_active_skill_version_ids.join(",")
        ),
        Some(count) => count.to_string(),
        None => String::new(),
    };
    let skill_context = snapshot.skill_context_state.clone().unwrap_or_default();
    let learning_intents = match (
        snapshot.learning_intent_count,
        snapshot.pending_learning_intent_count,
        snapshot.latest_learning_intent_kind.as_deref(),
        snapshot.latest_learning_intent_state.as_deref(),
        snapshot.latest_learning_route_target.as_deref(),
        snapshot.learning_degraded_reason.as_deref(),
    ) {
        (Some(total), pending, Some(kind), Some(state), Some(target), degraded) => format!(
            "total={total} pending={} latest={kind}/{state} route_target={target} degraded={}",
            pending.unwrap_or(0),
            degraded.unwrap_or("")
        ),
        (Some(total), pending, Some(kind), Some(state), None, degraded) => format!(
            "total={total} pending={} latest={kind}/{state} degraded={}",
            pending.unwrap_or(0),
            degraded.unwrap_or("")
        ),
        (Some(total), pending, _, _, _, _) => {
            format!("total={total} pending={}", pending.unwrap_or(0))
        }
        _ => String::new(),
    };
    let compression = format_compression_retry_surface(snapshot);
    let provider_error = match (
        snapshot.latest_provider_error_category.as_deref(),
        snapshot.latest_provider_error_provider.as_deref(),
        snapshot.latest_provider_error_model.as_deref(),
        snapshot.latest_provider_error_message.as_deref(),
        snapshot.latest_provider_error_note.as_deref(),
    ) {
        (Some(category), Some(provider), Some(model), Some(message), Some(note)) => {
            format!("{category} {provider}/{model} {message} | {note}")
        }
        (Some(category), _, _, Some(message), _) => format!("{category} {message}"),
        (Some(category), _, _, None, _) => category.to_owned(),
        _ => String::new(),
    };
    let active_provider = snapshot.active_provider.clone().unwrap_or_default();
    let active_model = snapshot.active_model.clone().unwrap_or_default();
    let active_capabilities = match (
        snapshot.active_streaming_state.as_deref(),
        snapshot.active_tool_calls_state.as_deref(),
        snapshot.active_max_context_units,
    ) {
        (Some(streaming), Some(tools), Some(max)) => {
            format!("streaming={streaming} tool_calls={tools} max_context={max}")
        }
        (Some(streaming), Some(tools), None) => {
            format!("streaming={streaming} tool_calls={tools}")
        }
        _ => String::new(),
    };
    lines.push(format!("context: {context}"));
    lines.push(format!(
        "context_effective_units before={} after={} apply={} degraded={}",
        snapshot
            .context_effective_units_before
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_owned()),
        snapshot
            .context_effective_units_after
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_owned()),
        snapshot
            .reduction_apply_mode
            .as_deref()
            .unwrap_or("unknown"),
        snapshot
            .reduction_apply_degraded_reason
            .as_deref()
            .unwrap_or("none")
    ));
    lines.push(format!("latest_experience: {latest_experience}"));
    lines.push(format!("profile context: {profile_context}"));
    lines.push(format!("active skill versions: {active_skill_versions}"));
    lines.push(format!("skill context: {skill_context}"));
    lines.push(format!("learning intents: {learning_intents}"));
    lines.push(format!("memory recall: {memory_recall}"));
    lines.push(format!(
        "memory recall summary: {}",
        snapshot
            .latest_memory_recall_summary
            .as_deref()
            .unwrap_or("")
    ));
    lines.push(format!(
        "memory recall citations: {}",
        format_memory_recall_citations(&snapshot.memory_recall_citations)
    ));
    lines.push(format!(
        "memory recall diagnostics: path={} candidates={} scored={} post_min_score={} selected={} zero_match={} degraded_reason={}",
        snapshot.memory_recall_adapter_path.as_deref().unwrap_or(""),
        snapshot.memory_recall_candidate_count.unwrap_or_default(),
        snapshot.memory_recall_scored_count.unwrap_or_default(),
        snapshot.memory_recall_post_min_score_count.unwrap_or_default(),
        snapshot.memory_recall_selected_count.unwrap_or_default(),
        snapshot.memory_recall_zero_match_bucket.as_deref().unwrap_or(""),
        snapshot.memory_recall_degraded_reason.as_deref().unwrap_or("")
    ));
    lines.push(format!(
        "memory recall breakdown: {}",
        snapshot
            .memory_recall_top_result_breakdown
            .as_deref()
            .unwrap_or("")
    ));
    if let Some(state) = snapshot.tool_rule_projection_state.as_deref() {
        lines.push(format!(
            "tool rule projection: state={} count={} rendered_chars={} truncated={} note={}",
            state,
            snapshot.tool_rule_projection_count.unwrap_or_default(),
            snapshot
                .tool_rule_projection_rendered_chars
                .unwrap_or_default(),
            snapshot.tool_rule_projection_truncated.unwrap_or_default(),
            snapshot.tool_rule_projection_note.as_deref().unwrap_or("")
        ));
    }
    if let Some(deposition) = snapshot.memory_deposition.as_ref() {
        lines.push(format!(
            "memory deposition: enabled={} mode={} trigger={} run={} source={}..{} proposed={} skipped={} accepted={} degraded={} duplicate={} latest={}/{} skip={} confidence={} degraded_reason={} accepted_writes={} sanitization={}",
            deposition.policy_enabled,
            deposition.archivist_mode,
            deposition.archivist_trigger,
            deposition.latest_run_trigger.as_deref().unwrap_or(""),
            deposition
                .latest_run_source_sequence_start
                .map(|value| value.to_string())
                .unwrap_or_default(),
            deposition
                .latest_run_source_sequence_end
                .map(|value| value.to_string())
                .unwrap_or_default(),
            deposition.proposed_count,
            deposition.skipped_count,
            deposition.accepted_count,
            deposition.degraded_count,
            deposition.duplicate_count,
            deposition.latest_candidate_kind.as_deref().unwrap_or(""),
            deposition.latest_candidate_state.as_deref().unwrap_or(""),
            deposition.latest_skip_reason.as_deref().unwrap_or(""),
            deposition.latest_confidence_label.as_deref().unwrap_or(""),
            deposition.latest_degraded_reason.as_deref().unwrap_or(""),
            deposition.accepted_write_count,
            deposition.accepted_write_sanitization_posture,
        ));
        lines.push(format!(
            "memory deposition note: {}",
            deposition.confidence_vs_recall_score_note
        ));
        lines.push(format!(
            "memory deposition preset: preset={} threshold_opt_in={} threshold_turns={} threshold_tools={} threshold_pressure_bp={} latest_threshold_outcome={}",
            deposition.archivist_preset,
            deposition.threshold_opt_in_effective,
            deposition.threshold_turn_count,
            deposition.threshold_tool_call_count,
            deposition.threshold_context_pressure_basis_points,
            deposition.latest_threshold_outcome.as_deref().unwrap_or("")
        ));
        if let Some(hygiene) = deposition.hygiene.as_ref() {
            lines.push(format!(
                "deposition hygiene: runs={} candidates={} duplicates={} zero_accepted_streak={} hints={}",
                hygiene.observed_run_count,
                hygiene.observed_candidate_count,
                hygiene.duplicate_count,
                hygiene.zero_accepted_run_streak,
                hygiene.misconfiguration_hints.join(",")
            ));
        }
    }
    if let Some(recall) = snapshot.memory_recall_tool.as_ref() {
        lines.push(format!(
            "memory recall tool: state={} reason={} citations={} rendered_chars={} summary={} path={} candidates={} scored={} post_min_score={} selected={} zero_match={} degraded_reason={} breakdown={}",
            recall.state,
            recall.reason,
            recall.citation_count,
            recall.rendered_chars,
            recall.summary.as_deref().unwrap_or("")
            ,recall.adapter_path
            ,recall.candidate_count
            ,recall.scored_count
            ,recall.post_min_score_count
            ,recall.selected_count
            ,recall.zero_match_bucket.as_deref().unwrap_or("")
            ,recall.degraded_reason.as_deref().unwrap_or("")
            ,recall.top_result_breakdown.as_deref().unwrap_or("")
        ));
    }
    lines.push(format!("memory write: {memory_write}"));
    lines.push(format!("recovery: {recovery}"));
    lines.push(format!("compression: {compression}"));
    lines.push(format!("active_provider: {active_provider}"));
    lines.push(format!("active_model: {active_model}"));
    lines.push(format!("active_capabilities: {active_capabilities}"));
    lines.push(format!("provider_error: {provider_error}"));
    lines.push(format!(
        "streaming_evidence: thinking_count={} thinking={} usage={} cost={}",
        snapshot.latest_thinking_delta_count.unwrap_or_default(),
        snapshot
            .latest_thinking_event_summary
            .as_deref()
            .unwrap_or(""),
        snapshot
            .latest_provider_usage_summary
            .as_deref()
            .unwrap_or(""),
        snapshot
            .latest_provider_cost_summary
            .as_deref()
            .unwrap_or("")
    ));
    if let Some(failure_chain) = snapshot.latest_failure_chain.as_deref() {
        lines.push(failure_chain.to_owned());
    }
    if let Some(stuck_reason) = snapshot.latest_stuck_reason.as_deref() {
        lines.push(stuck_reason.to_owned());
    }
    if let Some(recovery_path) = snapshot.latest_recovery_path.as_deref() {
        lines.push(recovery_path.to_owned());
    }
    if let Some(rebuild_source) = snapshot.latest_replay_rebuild_source.as_deref() {
        lines.push(rebuild_source.to_owned());
    }
    if !snapshot.latest_tool_name.is_empty() || !snapshot.latest_tool_outcome.is_empty() {
        lines.push(format!(
            "latest tool: {} {} contract={} not_executed={} message={}",
            snapshot.latest_tool_name,
            snapshot.latest_tool_outcome,
            snapshot.latest_tool_contract_kind,
            snapshot.latest_tool_not_executed,
            snapshot.latest_tool_message
        ));
    }
    if let Some(tool_diagnostics) = &snapshot.tool_diagnostics {
        lines.push(format!(
            "tools: registered={} visible={} conflicts={}",
            tool_diagnostics.registered_tool_count,
            tool_diagnostics.visible_tool_count,
            tool_diagnostics.conflict_count
        ));
        if !tool_diagnostics.toolsets.is_empty() {
            lines.push(format!(
                "toolsets: {}",
                tool_diagnostics.toolsets.join(", ")
            ));
        }
        if let Some(mcp) = &tool_diagnostics.mcp_runtime {
            lines.push(format!(
                "mcp: servers={} active={} degraded={} conflicts={}",
                mcp.configured_server_count,
                mcp.active_connection_count,
                mcp.degraded_connection_count,
                mcp.conflict_count
            ));
            for server in &mcp.servers {
                lines.push(format!(
                    "mcp.server {} transport={} endpoint={} network={} tls={} state={} catalog={} trust={} read_only={} tools={} resources={} reason={} runtime={}",
                    server.server_id,
                    empty_or(&server.transport, "unknown"),
                    empty_or(&server.endpoint_summary, "none"),
                    empty_or(&server.network_egress_posture, "unknown"),
                    empty_or(&server.tls_policy, "unknown"),
                    server.connection_state,
                    server.catalog_state,
                    if server.trust_state.is_empty() {
                        "unknown"
                    } else {
                        &server.trust_state
                    },
                    server.read_only,
                    server.tool_count,
                    server.resource_count,
                    if server.reason_code.is_empty() {
                        "none"
                    } else {
                        &server.reason_code
                    },
                    format_runtime_evidence_fields(
                        &server.latest_runtime_kind,
                        &server.latest_runtime_source,
                        &server.latest_runtime_state,
                        &server.latest_runtime_version,
                        &server.latest_runtime_path_label,
                        &server.latest_runtime_reason_code,
                    )
                ));
            }
            if let Some(read) = &mcp.latest_resource_read {
                lines.push(format!(
                    "mcp.latest_resource_read {} transport={} outcome={} original={} returned={} truncated={} reason={} truncation={}",
                    read.server_id,
                    empty_or(&read.transport, "unknown"),
                    read.outcome,
                    read.original_bytes,
                    read.returned_bytes,
                    read.truncated,
                    read.reason_code,
                    if read.truncation_reason_code.is_empty() {
                        "none"
                    } else {
                        &read.truncation_reason_code
                    }
                ));
            }
            if let Some(invoke) = &mcp.latest_tool_invoke {
                lines.push(format!(
                    "mcp.latest_tool_invoke {} transport={} raw={} outcome={} original={} returned={} truncated={} reason={} truncation={}",
                    invoke.normalized_tool_name,
                    empty_or(&invoke.transport, "unknown"),
                    invoke.raw_tool_name,
                    invoke.outcome,
                    invoke.original_bytes,
                    invoke.returned_bytes,
                    invoke.truncated,
                    invoke.reason_code,
                    if invoke.truncation_reason_code.is_empty() {
                        "none"
                    } else {
                        &invoke.truncation_reason_code
                    }
                ));
            }
        }
        if !tool_diagnostics.executable_sources.is_empty() {
            lines.push("executable_sources:".to_owned());
            for source in &tool_diagnostics.executable_sources {
                lines.push(format!(
                    "  {} {} state={} tools={} trust={} sandbox={} env_names={} config_keys={} next_action={} conflicts={} owners={} runtime={}",
                    source.source_id,
                    source.source_kind,
                    source.state,
                    source.normalized_tool_names.join(","),
                    source.trust_policy_ref.as_deref().unwrap_or("none"),
                    source.required_sandbox_capabilities.join(","),
                    source.required_env_names.join(","),
                    source.required_config_keys.join(","),
                    source.next_action.as_deref().unwrap_or("none"),
                    source.conflict_tool_names.join(","),
                    source.conflict_source_names.join(","),
                    format_runtime_evidence_fields(
                        &source.latest_runtime_kind,
                        &source.latest_runtime_source,
                        &source.latest_runtime_state,
                        &source.latest_runtime_version,
                        &source.latest_runtime_path_label,
                        &source.latest_runtime_reason_code,
                    )
                ));
            }
        }
        for tool in &tool_diagnostics.tools {
            lines.push(format!(
                "tool: {} source={} category={} permission={} toolset={} availability={} visibility={}",
                tool.name,
                tool.source,
                tool.category,
                tool.permission_level,
                tool.toolset,
                tool.availability,
                tool.visibility_reason_code
            ));
        }
    }
    if let Some(ecosystem) = &snapshot.local_ecosystem {
        lines.push(format!(
            "ecosystem: sources={} visible={} hidden={} invalid={} trust_blocked={} degraded={} conflicted={} side_effects={}",
            ecosystem.source_count,
            ecosystem.visible_tool_count,
            ecosystem.hidden_tool_count,
            ecosystem.invalid_count,
            ecosystem.trust_blocked_count,
            ecosystem.degraded_count,
            ecosystem.conflicted_count,
            ecosystem.side_effects
        ));
        for source in &ecosystem.sources {
            lines.push(format!(
                "ecosystem.source {} kind={} state={} reason={}",
                source.source_id, source.source_kind, source.state, source.reason_code
            ));
        }
        for action in &ecosystem.next_actions {
            lines.push(format!("ecosystem.next_action {action}"));
        }
    }
    append_context_evidence_v2(&mut lines, snapshot);
    lines.join("\n") + "\n"
}

fn append_context_evidence_v2(
    lines: &mut Vec<String>,
    snapshot: &client::SessionDiagnosticsSnapshot,
) {
    let Some(evidence) = snapshot.context_control_evidence_v2.as_ref() else {
        return;
    };

    lines.push("context_evidence_v2:".to_owned());
    lines.push(format!(
        "  schema_revision={} authority={} conflicts={} degraded={}",
        evidence.schema_revision,
        snapshot
            .context_evidence_authority_source
            .as_deref()
            .unwrap_or("unknown"),
        snapshot.context_evidence_conflict_count,
        snapshot
            .context_evidence_degraded_reason
            .as_deref()
            .unwrap_or("none")
    ));
    if let Some(section) = evidence.budget.as_ref() {
        let evaluated = section.final_guard_evaluation == "evaluated";
        lines.push(format!(
            "  budget: pressure={} effective_input={} hard_limit={} guard={}{}",
            evidence_label_or(&section.pressure_state, "unknown"),
            context_unit_label(section.effective_estimated_input_units, evaluated),
            // Every valid envelope has a strictly positive hard limit.
            context_unit_label(section.hard_input_limit_units, false),
            format_context_guard(
                &section.final_guard_evaluation,
                section.final_guard_state.as_deref(),
                section.final_guard_reason.as_ref(),
            ),
            format_context_allowed(section.provider_call_allowed)
        ));
    }
    if let Some(section) = evidence.assembly.as_ref() {
        let reasons = if section.decision_reason_counts.is_empty() {
            "none".to_owned()
        } else {
            section
                .decision_reason_counts
                .iter()
                .map(|value| format!("{}:{}", value.reason.canonical_name(), value.count))
                .collect::<Vec<_>>()
                .join(",")
        };
        lines.push(format!(
            "  assembly: source={} policy={} candidates={} selected={} dropped={} reasons={} reduction={}",
            evidence_label_or(&section.request_source, "unknown"),
            evidence_label_or(&section.policy_source, "unknown"),
            section.candidate_count,
            section.selected_candidate_count,
            section.dropped_candidate_count,
            reasons,
            section.requires_reduction
        ));
    }
    if let Some(section) = evidence.reduction.as_ref() {
        let evaluated = section.final_guard_evaluation == "evaluated";
        lines.push(format!(
            "  reduction: mode={} units={}/{} stages={} degraded={} guard={}{}",
            evidence_label_or(&section.apply_mode, "unknown"),
            context_unit_label(
                section.effective_units_before,
                evaluated && !section.apply_mode.is_empty()
            ),
            context_unit_label(section.effective_units_after, evaluated),
            section.applied_stages.len(),
            section.degraded_reasons.len(),
            format_context_guard(
                &section.final_guard_evaluation,
                section.final_guard_state.as_deref(),
                section.final_guard_reason.as_ref(),
            ),
            format_context_allowed(section.provider_call_allowed)
        ));
    }
    if let Some(section) = evidence.frontier.as_ref() {
        let range = match (section.source_sequence_start, section.source_sequence_end) {
            (Some(start), Some(end)) => format!("{start}..{end}"),
            _ => "-".to_owned(),
        };
        lines.push(format!(
            "  frontier: configured={} effective={} selection={} reason={} range={} cas={}/{}",
            evidence_label_or(&section.configured_mode, "unknown"),
            evidence_label_or(&section.effective_mode, "unknown"),
            evidence_label_or(&section.selection, "unknown"),
            section.resolution_reason.canonical_name(),
            range,
            evidence_label_or(&section.cas_outcome, "unknown"),
            section.cas_count
        ));
        if let Some(semantic) = section.semantic_fold.as_ref() {
            lines.push(format!(
                "  semantic_fold: evaluation={} mode={} state={} reason={} policy_revision={} classes={} digest={} summary={}/{} usage={}/{}/{} cost={}/{} latency_us={}",
                semantic_output_label(&semantic.evaluation),
                semantic_output_label(&semantic.mode),
                semantic_output_label(&semantic.attempt_state),
                semantic
                    .fallback_reason
                    .as_deref()
                    .map(semantic_output_label)
                    .unwrap_or("none"),
                semantic.outbound_policy_revision,
                if semantic.outbound_data_classes.is_empty() {
                    "none".to_owned()
                } else {
                    semantic
                        .outbound_data_classes
                        .iter()
                        .map(|value| semantic_output_label(value))
                        .collect::<Vec<_>>()
                        .join(",")
                },
                semantic_digest_prefix(semantic.outbound_digest_sha256.as_deref()),
                display_optional_number(semantic.summary_bytes),
                display_optional_number(semantic.summary_units),
                display_optional_number(semantic.input_tokens),
                display_optional_number(semantic.output_tokens),
                display_optional_number(semantic.total_tokens),
                semantic_output_label(&semantic.cost_state),
                display_optional_number(semantic.estimated_cost_micros),
                display_optional_number(semantic.latency_micros),
            ));
        }
    }
    if let Some(section) = evidence.recall.as_ref() {
        lines.push(format!(
            "  recall: path={} candidates={} post_gate={} selected={} reason={}",
            evidence_label_or(&section.production_path, "unknown"),
            section.merged_candidate_count,
            section.post_gate_count,
            section.selected_count,
            section.runtime_reason.canonical_name()
        ));
    }
    if let Some(section) = evidence.calibration.as_ref() {
        if section.evaluation == "not_evaluated" {
            lines.push("  calibration: evaluation=not_evaluated".to_owned());
        } else {
            let route = match (section.provider_id.as_deref(), section.model_id.as_deref()) {
                (Some(provider), Some(model)) => format!("{provider}/{model}"),
                _ => "-".to_owned(),
            };
            lines.push(format!(
                "  calibration: evaluation={} state={} route={} raw={} effective={} ratio={} reason={}",
                evidence_label_or(&section.evaluation, "unknown"),
                section.state.as_deref().unwrap_or("none"),
                route,
                section.raw_estimated_input_units,
                section.effective_estimated_input_units,
                section
                    .effective_ratio_millis
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "-".to_owned()),
                section
                    .runtime_reason
                    .as_ref()
                    .map(|reason| reason.canonical_name())
                    .unwrap_or("none")
            ));
        }
    }
}

fn semantic_output_label(value: &str) -> &str {
    if !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        value
    } else {
        "unknown"
    }
}

fn semantic_digest_prefix(value: Option<&str>) -> String {
    value
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(|digest| digest.chars().take(12).collect())
        .unwrap_or_else(|| "-".to_owned())
}

fn display_optional_number<T: std::fmt::Display>(value: Option<T>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "-".to_owned())
}

fn evidence_label_or<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() {
        fallback
    } else {
        value
    }
}

// The legacy transport encodes absent numbers as zero. A final guard alone
// can supply the final estimate without a preceding reduction measurement.
fn context_unit_label(units: u32, measured: bool) -> String {
    if units == 0 && !measured {
        "unknown".to_owned()
    } else {
        units.to_string()
    }
}

fn format_context_guard(
    evaluation: &str,
    state: Option<&str>,
    reason: Option<&client::ContextEvidenceReasonSnapshot>,
) -> String {
    if evaluation == "not_evaluated" {
        return "not_evaluated".to_owned();
    }
    format!(
        "{}/{}/{}",
        evidence_label_or(evaluation, "unknown"),
        state.unwrap_or("none"),
        reason
            .map(|reason| reason.canonical_name())
            .unwrap_or("none")
    )
}

fn format_context_allowed(allowed: Option<bool>) -> String {
    allowed
        .map(|value| format!(" allowed={value}"))
        .unwrap_or_default()
}

fn format_compression_retry_surface(snapshot: &client::SessionDiagnosticsSnapshot) -> String {
    let mut parts = Vec::new();
    if let Some(layer) = snapshot.latest_checkpoint_layer.as_deref() {
        parts.push(format!("checkpoint={layer}"));
    }
    if let (Some(start), Some(end)) = (
        snapshot.latest_checkpoint_source_sequence_start,
        snapshot.latest_checkpoint_source_sequence_end,
    ) {
        parts.push(format!("source={start}..{end}"));
    }
    if let Some(gap) = snapshot.latest_checkpoint_gap {
        parts.push(format!("gap={gap}"));
    }
    if let Some(state) = snapshot.latest_retry_state.as_deref() {
        parts.push(format!("retry={state}"));
    }
    if let Some(mode) = snapshot.llm_compaction_active_mode.as_deref() {
        parts.push(format!("llm_mode={mode}"));
    }
    if let Some(state) = snapshot.llm_compaction_breaker_state.as_deref() {
        parts.push(format!("breaker={state}"));
    }
    if let Some(state) = snapshot.latest_llm_compaction_attempt_state.as_deref() {
        let layer = snapshot
            .latest_llm_compaction_attempt_layer
            .as_deref()
            .unwrap_or("-");
        parts.push(format!("llm_attempt={state}:{layer}"));
    }
    if let Some(reason) = snapshot.latest_llm_compaction_fallback_reason.as_deref() {
        parts.push(format!("fallback={reason}"));
    }
    if parts.is_empty() {
        snapshot
            .latest_compression_summary
            .clone()
            .unwrap_or_default()
    } else {
        parts.join(" ")
    }
}

pub fn format_profile_facts(facts: &[client::ProfileFactSnapshot]) -> String {
    facts
        .iter()
        .map(|fact| {
            format!(
                concat!(
                    "profile_fact_id: {profile_fact_id}\n",
                    "profile_key: {profile_key}\n",
                    "kind: {kind}\n",
                    "scope: {scope}\n",
                    "state: {state}\n",
                    "confidence: {confidence}\n",
                    "stable_evidence_count: {stable_evidence_count}\n",
                    "source_count: {source_count}\n",
                    "workspace_id: {workspace_id}\n",
                    "value: {value}\n",
                    "disabled_reason: {disabled_reason}\n"
                ),
                profile_fact_id = fact.profile_fact_id,
                profile_key = fact.profile_key,
                kind = fact.kind,
                scope = fact.scope,
                state = fact.state,
                confidence = fact.confidence,
                stable_evidence_count = fact.stable_evidence_count,
                source_count = fact.source_experience_ids.len(),
                workspace_id = fact.workspace_id.clone().unwrap_or_default(),
                value = fact.value,
                disabled_reason = fact.disabled_reason.clone().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_profile_explanation(
    profile_fact_id: &str,
    explanation: &str,
    source_experience_ids: &[String],
) -> String {
    format!(
        concat!(
            "profile_fact_id: {profile_fact_id}\n",
            "explanation: {explanation}\n",
            "source_experience_ids: {source_experience_ids}\n"
        ),
        profile_fact_id = profile_fact_id,
        explanation = explanation,
        source_experience_ids = source_experience_ids.join(","),
    )
}

pub fn format_skill_candidate_list(candidates: &[client::SkillCandidateSnapshot]) -> String {
    candidates
        .iter()
        .map(|candidate| {
            format!(
                concat!(
                    "skill_candidate_id: {skill_candidate_id}\n",
                    "state: {state}\n",
                    "risk_label: {risk_label}\n",
                    "confidence: {confidence}\n",
                    "title: {title}\n",
                    "dedupe_key: {dedupe_key}\n",
                    "source_count: {source_count}\n",
                    "review_decision: {review_decision}\n"
                ),
                skill_candidate_id = candidate.skill_candidate_id,
                state = candidate.state,
                risk_label = candidate.risk_label,
                confidence = candidate.confidence,
                title = candidate.title,
                dedupe_key = candidate.dedupe_key,
                source_count = candidate.source_links.len(),
                review_decision = candidate.review_decision.clone().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_learning_intents(intents: &[client::LearningIntentSnapshot]) -> String {
    intents
        .iter()
        .map(|intent| {
            let sources = intent
                .source_links
                .iter()
                .map(|source| format!("{}:{}", source.source_kind, source.source_id))
                .collect::<Vec<_>>()
                .join(",");
            let (route_target, route_target_id, route_status, route_degraded_reason) = intent
                .route_result
                .as_ref()
                .map(|route| {
                    (
                        route.target.as_str(),
                        route.target_id.as_str(),
                        route.status.as_str(),
                        route.degraded_reason.as_deref().unwrap_or(""),
                    )
                })
                .unwrap_or(("", "", "", ""));
            format!(
                concat!(
                    "learning_intent_id: {learning_intent_id}\n",
                    "workspace_id: {workspace_id}\n",
                    "kind: {kind}\n",
                    "review_state: {review_state}\n",
                    "risk_label: {risk_label}\n",
                    "confidence: {confidence}\n",
                    "dedupe_key: {dedupe_key}\n",
                    "source_session_id: {source_session_id}\n",
                    "source_task_id: {source_task_id}\n",
                    "source_goal_id: {source_goal_id}\n",
                    "source_links: {sources}\n",
                    "route_target: {route_target}\n",
                    "route_target_id: {route_target_id}\n",
                    "route_status: {route_status}\n",
                    "route_degraded_reason: {route_degraded_reason}\n",
                    "proposed_content: {proposed_content}\n"
                ),
                learning_intent_id = intent.learning_intent_id,
                workspace_id = intent.workspace_id,
                kind = intent.kind,
                review_state = intent.review_state,
                risk_label = intent.risk_label,
                confidence = intent.confidence,
                dedupe_key = intent.dedupe_key,
                source_session_id = intent.source_session_id,
                source_task_id = intent.source_task_id,
                source_goal_id = intent.source_goal_id,
                sources = sources,
                route_target = route_target,
                route_target_id = route_target_id,
                route_status = route_status,
                route_degraded_reason = route_degraded_reason,
                proposed_content = intent.proposed_content,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_skill_registry_entries(entries: &[client::SkillRegistryEntrySnapshot]) -> String {
    entries
        .iter()
        .map(|entry| {
            let versions = entry
                .versions
                .iter()
                .map(|version| {
                    format!(
                        concat!(
                            "skill_version_id: {}\n",
                            "version: {}\n",
                            "rollout_state: {}\n",
                            "usage_count: {}\n",
                            "successful_usage_count: {}\n",
                            "failed_usage_count: {}\n",
                            "metrics: usage={} success={} failed={}\n",
                            "latest_outcome: {}\n",
                            "filesystem_provenance_kind: {}\n",
                            "filesystem_package_name: {}\n",
                            "filesystem_package_version: {}\n",
                            "filesystem_package_path: {}\n",
                            "filesystem_operator_note: {}"
                        ),
                        version.skill_version_id,
                        version.version,
                        version.rollout_state,
                        version.usage_count,
                        version.successful_usage_count,
                        version.failed_usage_count,
                        version.usage_count,
                        version.successful_usage_count,
                        version.failed_usage_count,
                        version.latest_outcome.clone().unwrap_or_default(),
                        version
                            .filesystem_provenance_kind
                            .clone()
                            .unwrap_or_default(),
                        version.filesystem_package_name.clone().unwrap_or_default(),
                        version
                            .filesystem_package_version
                            .clone()
                            .unwrap_or_default(),
                        version.filesystem_package_path.clone().unwrap_or_default(),
                        version.filesystem_operator_note.clone().unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                concat!(
                    "skill_registry_entry_id: {skill_registry_entry_id}\n",
                    "stable_name: {stable_name}\n",
                    "state: {state}\n",
                    "active_version_id: {active_version_id}\n",
                    "version_count: {version_count}\n",
                    "{versions}\n"
                ),
                skill_registry_entry_id = entry.skill_registry_entry_id,
                stable_name = entry.stable_name,
                state = entry.state,
                active_version_id = entry.active_version_id.clone().unwrap_or_default(),
                version_count = entry.versions.len(),
                versions = versions,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_skill_package_export(export: &client::SkillPackageExportSnapshot) -> String {
    format!(
        concat!(
            "skill_registry_entry_id: {skill_registry_entry_id}\n",
            "skill_version_id: {skill_version_id}\n",
            "stable_name: {stable_name}\n",
            "package_dir: {package_dir}\n",
            "skill_md_relative_path: {skill_md_relative_path}\n",
            "content_hash: {content_hash}\n",
            "operator_note: {operator_note}\n",
            "overwritten: {overwritten}\n"
        ),
        skill_registry_entry_id = export.skill_registry_entry_id,
        skill_version_id = export.skill_version_id,
        stable_name = export.stable_name,
        package_dir = export.package_dir,
        skill_md_relative_path = export.skill_md_relative_path,
        content_hash = export.content_hash,
        operator_note = export.operator_note,
        overwritten = export.overwritten,
    )
}

pub fn format_provider_status(snapshot: &client::ProviderStatusSnapshot) -> String {
    let tool_name_policy_warning = if matches!(
        snapshot.api_format.as_str(),
        "openai_compatible" | "anthropic_compatible"
    ) && snapshot.effective_tool_name_policy == "passthrough"
    {
        "passthrough tool names may be rejected by this provider"
    } else {
        ""
    };
    let fallback_routes = if snapshot.fallback_routes.is_empty() {
        "none".to_owned()
    } else {
        snapshot
            .fallback_routes
            .iter()
            .map(|route| format!("{}/{}", route.provider, route.model))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let latest_provider_error = if snapshot.latest_provider_error_category.is_empty() {
        String::new()
    } else if snapshot.latest_provider_error_message.is_empty() {
        snapshot.latest_provider_error_category.clone()
    } else {
        format!(
            "{}: {}",
            snapshot.latest_provider_error_category, snapshot.latest_provider_error_message
        )
    };
    format!(
        concat!(
            "provider: {provider}\n",
            "provider_family: {provider_family}\n",
            "api_format: {api_format}\n",
            "configured_tool_name_policy: {configured_tool_name_policy}\n",
            "effective_tool_name_policy: {effective_tool_name_policy}\n",
            "tool_name_policy_warning: {tool_name_policy_warning}\n",
            "api_version: {api_version}\n",
            "active_model: {active_model}\n",
            "base_url: {base_url}\n",
            "api_key_env: {api_key_env}\n",
            "timeout_secs: {timeout_secs}\n",
            "streaming: {streaming}\n",
            "tool_calls: {tool_calls}\n",
            "max_context_units: {max_context_units}\n",
            "unsupported_feature_reason: {unsupported_feature_reason}\n",
            "streaming_state: {streaming_state}\n",
            "streaming_unsupported_reason: {streaming_unsupported_reason}\n",
            "tool_calls_state: {tool_calls_state}\n",
            "tool_calls_unsupported_reason: {tool_calls_unsupported_reason}\n",
            "runtime_implementation: {runtime_implementation}\n",
            "active_route: {active_route}\n",
            "fallback_routes: {fallback_routes}\n",
            "streaming_mode: {streaming_mode}\n",
            "catalog_validation_state: {catalog_validation_state}\n",
            "rollback_hint: {rollback_hint}\n",
            "latest_provider_check: {latest_provider_check}\n",
            "latest_provider_fallback: {latest_provider_fallback}\n",
            "latest_provider_error: {latest_provider_error}\n"
        ),
        provider = snapshot.provider,
        provider_family = snapshot.provider_family,
        api_format = snapshot.api_format,
        configured_tool_name_policy = snapshot.configured_tool_name_policy,
        effective_tool_name_policy = snapshot.effective_tool_name_policy,
        tool_name_policy_warning = tool_name_policy_warning,
        api_version = snapshot.api_version.clone().unwrap_or_default(),
        active_model = snapshot.active_model,
        base_url = snapshot.base_url.clone().unwrap_or_default(),
        api_key_env = snapshot.api_key_env.clone().unwrap_or_default(),
        timeout_secs = snapshot.timeout_secs,
        streaming = snapshot.streaming,
        tool_calls = snapshot.tool_calls,
        max_context_units = snapshot
            .max_context_units
            .map(|value| value.to_string())
            .unwrap_or_default(),
        unsupported_feature_reason = snapshot
            .unsupported_feature_reason
            .clone()
            .unwrap_or_default(),
        streaming_state = snapshot.streaming_state,
        streaming_unsupported_reason = snapshot
            .streaming_unsupported_reason
            .clone()
            .unwrap_or_default(),
        tool_calls_state = snapshot.tool_calls_state,
        tool_calls_unsupported_reason = snapshot
            .tool_calls_unsupported_reason
            .clone()
            .unwrap_or_default(),
        runtime_implementation = snapshot.runtime_implementation,
        active_route = snapshot.active_route_summary,
        fallback_routes = fallback_routes,
        streaming_mode = snapshot.streaming_mode,
        catalog_validation_state = snapshot.catalog_validation_state,
        rollback_hint = snapshot.rollback_hint,
        latest_provider_check = snapshot.latest_provider_check_status,
        latest_provider_fallback = snapshot.latest_provider_fallback_summary,
        latest_provider_error = latest_provider_error,
    )
}

pub fn format_managed_runtime_statuses(
    snapshots: &[client::ManagedRuntimeStatusSnapshot],
) -> String {
    if snapshots.is_empty() {
        return "managed runtimes: none\n".to_owned();
    }
    snapshots
        .iter()
        .map(|runtime| {
            let latest_bootstrap = match (
                runtime.latest_bootstrap_state.as_deref(),
                runtime.latest_bootstrap_reason_code.as_deref(),
                runtime.latest_bootstrap_source.as_deref(),
            ) {
                (None, None, None) => "none".to_owned(),
                (state, reason, source) => format!(
                    "state:{} reason:{} source:{} cache:{} checksum:{} source_label:{} path_label:{}",
                    state.unwrap_or(""),
                    reason.unwrap_or(""),
                    source.unwrap_or(""),
                    runtime
                        .latest_bootstrap_cache_key
                        .as_deref()
                        .unwrap_or(""),
                    runtime
                        .latest_bootstrap_checksum_state
                        .as_deref()
                        .unwrap_or(""),
                    runtime
                        .latest_bootstrap_download_source_label
                        .as_deref()
                        .unwrap_or(""),
                    runtime
                        .latest_bootstrap_path_label
                        .as_deref()
                        .unwrap_or(""),
                ),
            };
            format!(
                concat!(
                    "runtime {kind} enabled={enabled} required={required} state={state} ",
                    "source={source} reason={reason} resolved={resolved} path_label={path_label} ",
                    "cache={cache} checksum={checksum} source_label={source_label} ",
                    "side_effects={side_effects} latest_bootstrap={latest_bootstrap} hint={hint}"
                ),
                kind = runtime.runtime_kind,
                enabled = runtime.enabled,
                required = runtime.required_version,
                state = runtime.resolution_state,
                source = runtime.resolution_source,
                reason = runtime.reason_code,
                resolved = runtime.resolved_version.as_deref().unwrap_or(""),
                path_label = runtime.path_label.as_deref().unwrap_or(""),
                cache = runtime.cache_key.as_deref().unwrap_or(""),
                checksum = runtime.checksum_state.as_deref().unwrap_or(""),
                source_label = runtime.download_source_label.as_deref().unwrap_or(""),
                side_effects = runtime.side_effects,
                latest_bootstrap = latest_bootstrap,
                hint = runtime.operator_hint.as_deref().unwrap_or(""),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn format_managed_runtime_bootstrap_result(
    evidence_json: &str,
    resolved_evidence_json: &str,
) -> String {
    format!("bootstrap_evidence: {evidence_json}\nresolved_evidence: {resolved_evidence_json}\n")
}

pub fn format_runtime_source_policies(policies: &[client::RuntimeSourcePolicySnapshot]) -> String {
    if policies.is_empty() {
        return "runtime source policies: none\n".to_owned();
    }
    policies
        .iter()
        .map(|policy| {
            let rules = if policy.rules.is_empty() {
                "rules=none".to_owned()
            } else {
                policy
                    .rules
                    .iter()
                    .map(|rule| {
                        format!(
                            "source_label={} prefix={} checksum_required={} platforms={}",
                            rule.source_label,
                            rule.url_prefix,
                            rule.required_checksum,
                            rule.supported_platforms.join(",")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            format!(
                "policy {} enabled={} offline={} {}",
                policy.policy_id, policy.enabled, policy.offline_mode, rules
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn format_dependency_preparation_status(
    snapshot: &client::DependencyPreparationSnapshot,
) -> String {
    format!(
        "dependency manager={} state={} reason={} manifest={} lockfile={} dependency_root={} hint={}\n",
        snapshot.manager,
        snapshot.state,
        snapshot.reason_code,
        snapshot.manifest_path_label,
        snapshot.lockfile_path_label.as_deref().unwrap_or(""),
        snapshot.dependency_root_label.as_deref().unwrap_or(""),
        snapshot.operator_hint.as_deref().unwrap_or("")
    )
}

pub fn format_dependency_preparation_proposal(
    proposal: &client::DependencyPreparationProposalSnapshot,
) -> String {
    let command = proposal
        .command
        .as_ref()
        .map(|command| format!("{} {}", command.executable, command.args.join(" ")))
        .unwrap_or_else(|| "none".to_owned());
    format!(
        concat!(
            "dependency proposal={} manager={} state={} reason={} command={} working_dir={} ",
            "impact={} sandbox={} approval={} run_policy={} review={}\n"
        ),
        proposal.proposal_id,
        proposal.manager,
        proposal.state,
        proposal.reason_code,
        command,
        proposal
            .command
            .as_ref()
            .map(|command| command.working_dir_label.as_str())
            .unwrap_or(""),
        proposal.workspace_impact_summary,
        proposal.required_sandbox_capabilities.join(","),
        proposal.requires_approval,
        proposal.run_policy,
        proposal.review_decision.as_deref().unwrap_or("")
    )
}

pub fn format_dependency_preparation_run_result(
    result: &client::DependencyPreparationRunResult,
) -> String {
    format!(
        "dependency run proposal={} state={} reason={} message={}\n",
        result.proposal_id, result.state, result.reason_code, result.message
    )
}

pub fn format_runtime_cache_entries(entries: &[client::RuntimeCacheEntrySnapshot]) -> String {
    if entries.is_empty() {
        return "runtime cache: none\n".to_owned();
    }
    entries
        .iter()
        .map(|entry| {
            format!(
                concat!(
                    "cache {cache_key} kind={kind} required={required} resolved={resolved} ",
                    "manifest={manifest} verification={verification} checksum={checksum} ",
                    "source_label={source_label} path_label={path_label} reason={reason} hint={hint}"
                ),
                cache_key = entry.cache_key,
                kind = entry.runtime_kind,
                required = entry.required_version,
                resolved = entry.resolved_version.as_deref().unwrap_or(""),
                manifest = entry.manifest_status,
                verification = entry.verification_state.as_deref().unwrap_or(""),
                checksum = entry.checksum_state.as_deref().unwrap_or(""),
                source_label = entry.source_label.as_deref().unwrap_or(""),
                path_label = entry.path_label,
                reason = entry.reason_code,
                hint = entry.operator_hint.as_deref().unwrap_or(""),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn format_runtime_cache_prune_proposal(
    proposal: &client::RuntimeCachePruneProposalSnapshot,
) -> String {
    let entries = proposal
        .entries
        .iter()
        .map(|entry| entry.cache_key.as_str())
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "runtime cache prune proposal={} dry_run={} reason={} requires_operator_intent={} entries={}\n",
        proposal.proposal_id,
        proposal.dry_run,
        proposal.reason_code,
        proposal.requires_operator_intent,
        entries,
    )
}

pub fn format_runtime_cache_cleanup_evidence(
    evidence: &client::RuntimeCacheCleanupEvidenceSnapshot,
) -> String {
    format!(
        "runtime cache cleanup proposal={} applied={} reason={} deleted={} skipped={} hint={}\n",
        evidence.proposal_id,
        evidence.applied,
        evidence.reason_code,
        evidence.deleted_cache_keys.join(","),
        evidence.skipped_cache_keys.join(","),
        evidence.operator_hint.as_deref().unwrap_or(""),
    )
}

pub fn format_provider_check(snapshot: &client::ProviderCheckEvidenceSnapshot) -> String {
    format!(
        concat!(
            "provider: {provider}\n",
            "provider_family: {provider_family}\n",
            "profile_name: {profile_name}\n",
            "profile_id: {profile_id}\n",
            "active_model: {active_model}\n",
            "api_format: {api_format}\n",
            "api_version: {api_version}\n",
            "base_url_host_summary: {base_url_host_summary}\n",
            "transport: {transport}\n",
            "credential_ref: {credential_ref}\n",
            "trust_state: {trust_state}\n",
            "endpoint_posture: {endpoint_posture}\n",
            "redaction_marker: {redaction_marker}\n",
            "checked_at: {checked_at}\n",
            "status: {status}\n",
            "reason_code: {reason_code}\n",
            "message: {message}\n"
        ),
        provider = snapshot.provider,
        provider_family = snapshot.provider_family,
        profile_name = snapshot.profile_name,
        profile_id = snapshot.profile_id,
        active_model = snapshot.active_model,
        api_format = snapshot.api_format,
        api_version = snapshot.api_version.clone().unwrap_or_default(),
        base_url_host_summary = snapshot.base_url_host_summary.clone().unwrap_or_default(),
        transport = snapshot.transport,
        credential_ref = snapshot.credential_ref.clone().unwrap_or_default(),
        trust_state = snapshot.trust_state,
        endpoint_posture = snapshot.endpoint_posture,
        redaction_marker = snapshot.redaction_marker,
        checked_at = snapshot.checked_at,
        status = snapshot.status,
        reason_code = snapshot.reason_code,
        message = snapshot.message,
    )
}

pub fn format_models(models: &[client::ModelDescriptorSnapshot]) -> String {
    models
        .iter()
        .map(|model| {
            format!(
                concat!(
                    "model: {model}\n",
                    "display_name: {display_name}\n",
                    "max_context_units: {max_context_units}\n",
                    "supports_tools: {supports_tools}\n",
                    "supports_streaming: {supports_streaming}\n",
                    "streaming_state: {streaming_state}\n",
                    "streaming_unsupported_reason: {streaming_unsupported_reason}\n",
                    "tool_calls_state: {tool_calls_state}\n",
                    "tool_calls_unsupported_reason: {tool_calls_unsupported_reason}\n"
                ),
                model = model.model,
                display_name = model.display_name,
                max_context_units = model
                    .max_context_units
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                supports_tools = model.supports_tools,
                supports_streaming = model.supports_streaming,
                streaming_state = model.streaming_state,
                streaming_unsupported_reason = model
                    .streaming_unsupported_reason
                    .clone()
                    .unwrap_or_default(),
                tool_calls_state = model.tool_calls_state,
                tool_calls_unsupported_reason = model
                    .tool_calls_unsupported_reason
                    .clone()
                    .unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_provider_profiles(
    active_profile_name: &str,
    profiles: &[client::ProviderProfileSnapshot],
) -> String {
    let mut lines = vec![format!("active_profile: {active_profile_name}")];
    for profile in profiles {
        lines.push(format!(
            concat!(
                "profile: {profile_name}\n",
                "provider: {provider}\n",
                "provider_family: {provider_family}\n",
                "api_format: {api_format}\n",
                "api_version: {api_version}\n",
                "endpoint_posture: {endpoint_posture}\n",
                "auth_source: {auth_source}\n",
                "credential_ref: {credential_ref}\n",
                "base_url_host_summary: {base_url_host_summary}\n",
                "default_model: {default_model}\n",
                "active_model: {active_model}\n",
                "allowed_model_count: {allowed_model_count}\n",
                "tool_calls_state: {tool_calls_state}\n",
                "streaming_state: {streaming_state}\n",
                "max_context_units: {max_context_units}\n",
                "auto_compact_threshold: {auto_compact_threshold}\n",
                "readiness_state: {readiness_state}\n",
                "trust_policy_ref: {trust_policy_ref}\n",
                "latest_check: {latest_check}\n"
            ),
            profile_name = profile.profile_name,
            provider = profile.provider,
            provider_family = profile.provider_family,
            api_format = profile.api_format,
            api_version = profile.api_version.clone().unwrap_or_default(),
            endpoint_posture = profile.endpoint_posture,
            auth_source = profile.auth_source,
            credential_ref = profile.credential_ref.clone().unwrap_or_default(),
            base_url_host_summary = profile.base_url_host_summary.clone().unwrap_or_default(),
            default_model = profile.default_model,
            active_model = profile.active_model,
            allowed_model_count = profile.allowed_model_count,
            tool_calls_state = profile.tool_calls_state,
            streaming_state = profile.streaming_state,
            max_context_units = profile.max_context_units,
            auto_compact_threshold = profile.auto_compact_threshold,
            readiness_state = profile.readiness_state,
            trust_policy_ref = profile.trust_policy_ref.clone().unwrap_or_default(),
            latest_check = profile
                .latest_check
                .as_ref()
                .map(|check| check.reason_code.clone())
                .unwrap_or_default(),
        ));
    }
    lines.join("\n")
}

fn format_memory_recall_citations(citations: &[client::MemoryRecallCitationSnapshot]) -> String {
    citations
        .iter()
        .take(3)
        .map(|citation| {
            let terms = if citation.matched_terms.is_empty() {
                "none".to_owned()
            } else {
                citation.matched_terms.join("|")
            };
            format!(
                "{} scope={} score={} reason={} terms={} title={}",
                citation.memory_id,
                citation.scope,
                citation.score,
                citation.reason,
                terms,
                citation.title
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn format_external_source_trust_policies(
    policies: &[client::ExternalSourceTrustPolicySnapshot],
) -> String {
    policies
        .iter()
        .map(|policy| {
            format!(
                concat!(
                    "source_kind: {source_kind}\n",
                    "source_id: {source_id}\n",
                    "readiness_state: {readiness_state}\n",
                    "allowed_credential_scopes: {credential_scopes}\n",
                    "allowed_tool_permission_levels: {tool_permissions}\n",
                    "allowed_transports: {transports}\n",
                    "allow_network_egress: {allow_network_egress}\n",
                    "allow_local_process: {allow_local_process}\n",
                    "secret_injection_mode: {secret_injection_mode}\n",
                    "diagnostics_visibility: {diagnostics_visibility}\n",
                    "approval_requirement_override: {approval_requirement_override}\n",
                    "redaction_policy_ref: {redaction_policy_ref}\n"
                ),
                source_kind = policy.source_kind,
                source_id = policy.source_id,
                readiness_state = policy.readiness_state,
                credential_scopes = policy.allowed_credential_scopes.join(","),
                tool_permissions = policy.allowed_tool_permission_levels.join(","),
                transports = policy.allowed_transports.join(","),
                allow_network_egress = policy.allow_network_egress,
                allow_local_process = policy.allow_local_process,
                secret_injection_mode = policy.secret_injection_mode,
                diagnostics_visibility = policy.diagnostics_visibility,
                approval_requirement_override = policy
                    .approval_requirement_override
                    .clone()
                    .unwrap_or_default(),
                redaction_policy_ref = policy.redaction_policy_ref.clone().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_channels(channels: &[client::ChannelSnapshot]) -> String {
    channels
        .iter()
        .map(|channel| {
            format!(
                concat!(
                    "adapter_id: {adapter_id}\n",
                    "kind: {kind}\n",
                    "state: {state}\n",
                    "risk_class: {risk_class}\n",
                    "capabilities: {capabilities}\n"
                ),
                adapter_id = channel.adapter_id,
                kind = channel.kind,
                state = channel.state,
                risk_class = channel.risk_class,
                capabilities = channel.capabilities.join(","),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_channel_thread_bindings(bindings: &[client::ChannelThreadBindingSnapshot]) -> String {
    bindings
        .iter()
        .map(|binding| {
            format!(
                concat!(
                    "thread_binding_id: {thread_binding_id}\n",
                    "adapter_id: {adapter_id}\n",
                    "external_thread_id: {external_thread_id}\n",
                    "session_id: {session_id}\n",
                    "state: {state}\n"
                ),
                thread_binding_id = binding.thread_binding_id,
                adapter_id = binding.adapter_id,
                external_thread_id = binding.external_thread_id,
                session_id = binding.session_id,
                state = binding.state,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_channel_bindings(snapshot: &client::ChannelBindingsSnapshot) -> String {
    let identity = snapshot
        .identity_bindings
        .iter()
        .map(|binding| {
            format!(
                concat!(
                    "identity_binding_id: {identity_binding_id}\n",
                    "adapter_id: {adapter_id}\n",
                    "external_user_id: {external_user_id}\n",
                    "state: {state}\n"
                ),
                identity_binding_id = binding.identity_binding_id,
                adapter_id = binding.adapter_id,
                external_user_id = binding.external_user_id,
                state = binding.state,
            )
        })
        .collect::<Vec<_>>();
    let thread = snapshot
        .thread_bindings
        .iter()
        .map(|binding| {
            format!(
                concat!(
                    "thread_binding_id: {thread_binding_id}\n",
                    "adapter_id: {adapter_id}\n",
                    "external_thread_id: {external_thread_id}\n",
                    "session_id: {session_id}\n",
                    "state: {state}\n"
                ),
                thread_binding_id = binding.thread_binding_id,
                adapter_id = binding.adapter_id,
                external_thread_id = binding.external_thread_id,
                session_id = binding.session_id,
                state = binding.state,
            )
        })
        .collect::<Vec<_>>();
    [identity, thread]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_channel_binding_decisions(
    decisions: &[client::ChannelBindingDecisionSnapshot],
) -> String {
    decisions
        .iter()
        .map(|decision| {
            format!(
                concat!(
                    "binding_decision_id: {binding_decision_id}\n",
                    "adapter_id: {adapter_id}\n",
                    "external_user_id: {external_user_id}\n",
                    "external_thread_id: {external_thread_id}\n",
                    "decision_kind: {decision_kind}\n",
                    "reason: {reason}\n",
                    "operator_id: {operator_id}\n",
                    "created_at: {created_at}\n"
                ),
                binding_decision_id = decision.binding_decision_id,
                adapter_id = decision.adapter_id,
                external_user_id = decision.external_user_id,
                external_thread_id = decision.external_thread_id,
                decision_kind = decision.decision_kind,
                reason = decision.reason,
                operator_id = decision.operator_id,
                created_at = decision.created_at,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_channel_ingress_diagnostics(
    diagnostics: &[client::ChannelIngressDiagnosticSnapshot],
) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| {
            format!(
                concat!(
                    "ingress_diagnostic_id: {ingress_diagnostic_id}\n",
                    "adapter_id: {adapter_id}\n",
                    "external_message_id: {external_message_id}\n",
                    "external_thread_id: {external_thread_id}\n",
                    "external_user_id: {external_user_id}\n",
                    "binding_state: {binding_state}\n",
                    "duplicate_reason: {duplicate_reason}\n",
                    "out_of_order_reason: {out_of_order_reason}\n",
                    "attachment_skipped_reason: {attachment_skipped_reason}\n",
                    "payload_hash: {payload_hash}\n",
                    "cursor: {cursor}\n",
                    "received_at: {received_at}\n",
                    "normalized_at: {normalized_at}\n",
                    "binding_decision_id: {binding_decision_id}\n"
                ),
                ingress_diagnostic_id = diagnostic.ingress_diagnostic_id,
                adapter_id = diagnostic.adapter_id,
                external_message_id = diagnostic.external_message_id,
                external_thread_id = diagnostic.external_thread_id,
                external_user_id = diagnostic.external_user_id,
                binding_state = diagnostic.binding_state,
                duplicate_reason = diagnostic.duplicate_reason,
                out_of_order_reason = diagnostic.out_of_order_reason,
                attachment_skipped_reason = diagnostic.attachment_skipped_reason,
                payload_hash = diagnostic.payload_hash,
                cursor = diagnostic.cursor,
                received_at = diagnostic.received_at,
                normalized_at = diagnostic.normalized_at,
                binding_decision_id = diagnostic.binding_decision_id,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_channel_delivery_attempts(
    attempts: &[client::ChannelDeliveryAttemptSnapshot],
) -> String {
    attempts
        .iter()
        .map(|attempt| {
            format!(
                concat!(
                    "delivery_attempt_id: {delivery_attempt_id}\n",
                    "egress_event_id: {egress_event_id}\n",
                    "state: {state}\n",
                    "details: {details}\n",
                    "retry_count: {retry_count}/{max_attempts}\n",
                    "next_attempt_at: {next_attempt_at}\n",
                    "last_error: {last_error}\n",
                    "terminal_reason: {terminal_reason}\n",
                    "adapter_payload_hash: {adapter_payload_hash}\n"
                ),
                delivery_attempt_id = attempt.delivery_attempt_id,
                egress_event_id = attempt.egress_event_id,
                state = attempt.state,
                details = attempt.details,
                retry_count = attempt.retry_count,
                max_attempts = attempt.max_attempts,
                next_attempt_at = attempt.next_attempt_at,
                last_error = attempt.last_error,
                terminal_reason = attempt.terminal_reason,
                adapter_payload_hash = attempt.adapter_payload_hash,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_channel_delivery_tick_result(
    snapshot: &client::ChannelDeliveryTickSnapshot,
) -> String {
    format!(
        concat!(
            "processed_attempts: {processed_attempts}\n",
            "sent: {sent}\n",
            "retry_scheduled: {retry_scheduled}\n",
            "degraded: {degraded}\n",
            "failed: {failed}\n"
        ),
        processed_attempts = snapshot.processed_attempts,
        sent = snapshot.sent,
        retry_scheduled = snapshot.retry_scheduled,
        degraded = snapshot.degraded,
        failed = snapshot.failed,
    )
}

pub fn format_channel_delivery_worker_status(
    status: &client::ChannelDeliveryWorkerStatusSnapshot,
) -> String {
    format!(
        concat!(
            "channel_delivery_worker.enabled: {}\n",
            "channel_delivery_worker.lease_name: {}\n",
            "channel_delivery_worker.lease_acquired: {}\n",
            "channel_delivery_worker.holder: {}\n",
            "channel_delivery_worker.held_by_current_process: {}\n",
            "channel_delivery_worker.contention_state: {}\n",
            "channel_delivery_worker.backoff_reason: {}\n",
            "channel_delivery_worker.heartbeat_at: {}\n",
            "channel_delivery_worker.expires_at: {}\n",
            "channel_delivery_worker.last_tick_started_at: {}\n",
            "channel_delivery_worker.last_tick_finished_at: {}\n",
            "channel_delivery_worker.last_tick: {}\n"
        ),
        status.enabled,
        status.lease_name,
        status.lease_acquired,
        status.holder_summary,
        status.held_by_current_process,
        status.contention_state,
        status.backoff_reason,
        status.heartbeat_at,
        status.expires_at,
        status.last_tick_started_at,
        status.last_tick_finished_at,
        status.last_tick_result_summary,
    )
}

pub fn format_channel_test_result(result: &client::ChannelTestResultSnapshot) -> String {
    format!(
        concat!(
            "adapter_id: {adapter_id}\n",
            "status: {status}\n",
            "details: {details}\n"
        ),
        adapter_id = result.adapter_id,
        status = result.status,
        details = result.details,
    )
}

pub fn format_channel_transport_test_result(
    result: &client::ChannelTransportTestResultSnapshot,
) -> String {
    format!(
        concat!(
            "adapter_id: {adapter_id}\n",
            "status: {status}\n",
            "details: {details}\n",
            "checked_at: {checked_at}\n"
        ),
        adapter_id = result.adapter_id,
        status = result.status,
        details = result.details,
        checked_at = result.checked_at,
    )
}

pub fn format_feishu_check(snapshot: &client::FeishuCheckSnapshot) -> String {
    format!(
        concat!(
            "adapter_id: {adapter_id}\n",
            "state: {state}\n",
            "reason_code: {reason_code}\n",
            "transport: {transport}\n",
            "endpoint_host_summary: {endpoint_host_summary}\n",
            "credential_refs: {credential_refs}\n",
            "trust_posture: {trust_posture}\n",
            "network_egress_posture: {network_egress_posture}\n",
            "message: {message}\n",
            "checked_at: {checked_at}\n",
            "redaction_marker: {redaction_marker}\n"
        ),
        adapter_id = snapshot.adapter_id,
        state = snapshot.state,
        reason_code = snapshot.reason_code,
        transport = snapshot.transport,
        endpoint_host_summary = snapshot.endpoint_host_summary,
        credential_refs = snapshot.credential_ref_summary.join(","),
        trust_posture = snapshot.trust_posture,
        network_egress_posture = snapshot.network_egress_posture,
        message = snapshot.message.clone().unwrap_or_default(),
        checked_at = snapshot.checked_at,
        redaction_marker = snapshot.redaction_marker,
    )
}

pub fn format_channel_transport_poll_result(
    snapshot: &client::ChannelTransportPollSnapshot,
) -> String {
    format!(
        concat!(
            "adapter_id: {adapter_id}\n",
            "cursor: {cursor}\n",
            "next_cursor: {next_cursor}\n",
            "polled_messages: {polled_messages}\n",
            "accepted_messages: {accepted_messages}\n",
            "review_needed: {review_needed}\n",
            "duplicate_messages: {duplicate_messages}\n",
            "degraded_reason: {degraded_reason}\n"
        ),
        adapter_id = snapshot.adapter_id,
        cursor = snapshot.cursor,
        next_cursor = snapshot.next_cursor,
        polled_messages = snapshot.polled_messages,
        accepted_messages = snapshot.accepted_messages,
        review_needed = snapshot.review_needed,
        duplicate_messages = snapshot.duplicate_messages,
        degraded_reason = snapshot.degraded_reason,
    )
}

pub fn format_autonomy_level(snapshot: &client::AutonomyLevelSnapshot) -> String {
    format!(
        "workspace_id: {}\nlevel: {}\n",
        snapshot.workspace_id, snapshot.level
    )
}

pub fn format_delegation_scopes(scopes: &[client::DelegationScopeSnapshot]) -> String {
    scopes
        .iter()
        .map(|scope| {
            format!(
                concat!(
                    "delegation_scope_id: {delegation_scope_id}\n",
                    "workspace_id: {workspace_id}\n",
                    "goal_id: {goal_id}\n",
                    "autonomy_level: {autonomy_level}\n",
                    "allowed_actions: {allowed_actions}\n",
                    "allowed_tools: {allowed_tools}\n",
                    "allowed_channels: {allowed_channels}\n",
                    "state: {state}\n",
                    "grant_reason: {grant_reason}\n",
                    "revoke_reason: {revoke_reason}\n"
                ),
                delegation_scope_id = scope.delegation_scope_id,
                workspace_id = scope.workspace_id,
                goal_id = scope.goal_id,
                autonomy_level = scope.autonomy_level,
                allowed_actions = scope.allowed_actions.join(","),
                allowed_tools = scope.allowed_tools.join(","),
                allowed_channels = scope.allowed_channels.join(","),
                state = scope.state,
                grant_reason = scope.grant_reason,
                revoke_reason = scope.revoke_reason,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_autonomy_decision(decision: &client::AutonomyDecisionSnapshot) -> String {
    format!(
        concat!(
            "decision_kind: {decision_kind}\n",
            "action_kind: {action_kind}\n",
            "reason: {reason}\n"
        ),
        decision_kind = decision.decision_kind,
        action_kind = decision.action_kind,
        reason = decision.reason,
    )
}

pub fn format_autonomy_audit_events(events: &[client::AutonomyAuditEventSnapshot]) -> String {
    events
        .iter()
        .map(|event| {
            format!(
                concat!(
                    "autonomy_audit_event_id: {autonomy_audit_event_id}\n",
                    "workspace_id: {workspace_id}\n",
                    "event_kind: {event_kind}\n",
                    "delegation_scope_id: {delegation_scope_id}\n",
                    "decision_kind: {decision_kind}\n",
                    "action_kind: {action_kind}\n",
                    "reason: {reason}\n",
                    "evidence: {evidence}\n"
                ),
                autonomy_audit_event_id = event.autonomy_audit_event_id,
                workspace_id = event.workspace_id,
                event_kind = event.event_kind,
                delegation_scope_id = event.delegation_scope_id,
                decision_kind = event.decision_kind,
                action_kind = event.action_kind,
                reason = event.reason,
                evidence = event.evidence,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_channel_ingress_submit(result: &client::ChannelIngressSubmitSnapshot) -> String {
    format!(
        concat!(
            "session_id: {session_id}\n",
            "task_id: {task_id}\n",
            "task_state: {task_state}\n",
            "created_session: {created_session}\n",
            "duplicate_ingress: {duplicate_ingress}\n",
            "binding_state: {binding_state}\n",
            "binding_decision_id: {binding_decision_id}\n",
            "ingress_diagnostic_id: {ingress_diagnostic_id}\n",
            "duplicate_reason: {duplicate_reason}\n"
        ),
        session_id = result.session_id,
        task_id = result.task_id,
        task_state = result.task_lifecycle_state,
        created_session = result.created_session,
        duplicate_ingress = result.duplicate_ingress,
        binding_state = result.binding_state,
        binding_decision_id = result.binding_decision_id,
        ingress_diagnostic_id = result.ingress_diagnostic_id,
        duplicate_reason = result.duplicate_reason,
    )
}

pub fn format_stewardship_goals(goals: &[client::StewardshipGoalSnapshot]) -> String {
    goals
        .iter()
        .map(|goal| {
            format!(
                concat!(
                    "goal_id: {goal_id}\n",
                    "title: {title}\n",
                    "state: {state}\n",
                    "success_criteria: {success_criteria}\n",
                    "stewardship_scope: {stewardship_scope}\n"
                ),
                goal_id = goal.goal_id,
                title = goal.title,
                state = goal.state,
                success_criteria = goal.success_criteria,
                stewardship_scope = goal.stewardship_scope,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_follow_ups(follow_ups: &[client::FollowUpTaskSnapshot]) -> String {
    follow_ups
        .iter()
        .map(|follow_up| {
            format!(
                concat!(
                    "follow_up_task_id: {follow_up_task_id}\n",
                    "goal_id: {goal_id}\n",
                    "session_id: {session_id}\n",
                    "state: {state}\n",
                    "action_summary: {action_summary}\n",
                    "ready_reason: {ready_reason}\n",
                    "cancel_reason: {cancel_reason}\n"
                ),
                follow_up_task_id = follow_up.follow_up_task_id,
                goal_id = follow_up.goal_id,
                session_id = follow_up.session_id,
                state = follow_up.state,
                action_summary = follow_up.action_summary,
                ready_reason = follow_up.ready_reason,
                cancel_reason = follow_up.cancel_reason,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_watch_triggers(triggers: &[client::WatchTriggerSnapshot]) -> String {
    triggers
        .iter()
        .map(|trigger| {
            format!(
                concat!(
                    "watch_trigger_id: {watch_trigger_id}\n",
                    "goal_id: {goal_id}\n",
                    "follow_up_task_id: {follow_up_task_id}\n",
                    "kind: {kind}\n",
                    "state: {state}\n",
                    "due_at: {due_at}\n",
                    "channel_adapter_id: {channel_adapter_id}\n",
                    "external_thread_id: {external_thread_id}\n",
                    "task_id: {task_id}\n",
                    "recurrence: {recurrence}\n",
                    "next_due: {next_due}\n",
                    "last_fired: {last_fired}\n",
                    "gate: {gate}\n",
                    "gate_reason: {gate_reason}\n",
                    "run_count: {run_count}\n",
                    "failure_count: {failure_count}\n",
                    "fire_reason: {fire_reason}\n",
                    "cancel_reason: {cancel_reason}\n",
                    "degraded_reason: {degraded_reason}\n"
                ),
                watch_trigger_id = trigger.watch_trigger_id,
                goal_id = trigger.goal_id,
                follow_up_task_id = trigger.follow_up_task_id,
                kind = trigger.kind,
                state = trigger.state,
                due_at = trigger.due_at,
                channel_adapter_id = trigger.channel_adapter_id,
                external_thread_id = trigger.external_thread_id,
                task_id = trigger.task_id,
                recurrence = trigger.recurrence_summary,
                next_due = trigger.next_due_at,
                last_fired = trigger.last_fired_at,
                gate = trigger.scheduler_gate_policy,
                gate_reason = trigger.scheduler_gate_reason,
                run_count = trigger.run_count,
                failure_count = trigger.failure_count,
                fire_reason = trigger.fire_reason,
                cancel_reason = trigger.cancel_reason,
                degraded_reason = trigger.degraded_reason,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_schedule_intent_line(intent: &client::ScheduleIntentSnapshot) -> String {
    format!(
        "{} | {} | {} | next_due={} | review={} | autonomy={} | watch_trigger_created={}",
        intent.state,
        intent.recurrence_summary,
        intent.schedule_intent_id,
        intent.next_due_at,
        intent.review_state,
        intent.required_autonomy_level,
        intent.watch_trigger_created
    )
}

pub fn format_schedule_intents(intents: &[client::ScheduleIntentSnapshot]) -> String {
    if intents.is_empty() {
        return "schedule intents: none\n".to_owned();
    }
    intents
        .iter()
        .map(format_schedule_intent_line)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn format_schedule_preview(preview: &client::ScheduleRunPreviewSnapshot) -> String {
    format!(
        concat!(
            "schedule_intent_id: {schedule_intent_id}\n",
            "watch_trigger_id: {watch_trigger_id}\n",
            "workspace_id: {workspace_id}\n",
            "goal_id: {goal_id}\n",
            "action_summary: {action_summary}\n",
            "recurrence_summary: {recurrence_summary}\n",
            "timezone: {timezone}\n",
            "next_due_at: {next_due_at}\n",
            "upcoming_due_at: {upcoming_due_at}\n",
            "scheduler_gate_policy: {scheduler_gate_policy}\n",
            "scheduler_gate_reason: {scheduler_gate_reason}\n",
            "missed_run_policy: {missed_run_policy}\n",
            "missed_run_outcome: {missed_run_outcome}\n",
            "retry_policy: {retry_policy}\n",
            "retry_posture: {retry_posture}\n",
            "reason_code: {reason_code}\n",
            "blocked_reason: {blocked_reason}\n",
            "degraded_reason: {degraded_reason}\n",
            "side_effects: {side_effects}\n",
            "redaction_marker: {redaction_marker}\n"
        ),
        schedule_intent_id = preview.schedule_intent_id,
        watch_trigger_id = preview.watch_trigger_id,
        workspace_id = preview.workspace_id,
        goal_id = preview.goal_id,
        action_summary = preview.action_summary,
        recurrence_summary = preview.recurrence_summary,
        timezone = preview.timezone,
        next_due_at = preview.next_due_at,
        upcoming_due_at = preview.upcoming_due_at.join(","),
        scheduler_gate_policy = preview.scheduler_gate_policy,
        scheduler_gate_reason = preview.scheduler_gate_reason,
        missed_run_policy = preview.missed_run_policy,
        missed_run_outcome = preview.missed_run_outcome,
        retry_policy = preview.retry_policy,
        retry_posture = preview.retry_posture,
        reason_code = preview.reason_code,
        blocked_reason = preview.blocked_reason,
        degraded_reason = preview.degraded_reason,
        side_effects = preview.side_effects,
        redaction_marker = preview.redaction_marker,
    )
}

pub fn format_schedule_previews(previews: &[client::ScheduleRunPreviewSnapshot]) -> String {
    if previews.is_empty() {
        return "schedule previews: none\n".to_owned();
    }
    previews
        .iter()
        .map(format_schedule_preview)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_goal_memory_links(links: &[client::GoalMemoryLinkSnapshot]) -> String {
    links
        .iter()
        .map(|link| {
            format!(
                concat!(
                    "goal_memory_link_id: {goal_memory_link_id}\n",
                    "goal_id: {goal_id}\n",
                    "kind: {kind}\n",
                    "source_id: {source_id}\n",
                    "source_description: {source_description}\n"
                ),
                goal_memory_link_id = link.goal_memory_link_id,
                goal_id = link.goal_id,
                kind = link.kind,
                source_id = link.source_id,
                source_description = link.source_description,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_scheduled_automation_runs(runs: &[client::ScheduledAutomationRunSnapshot]) -> String {
    if runs.is_empty() {
        return "scheduled_automation_runs: none\n".to_owned();
    }
    runs.iter()
        .map(|run| {
            format!(
                concat!(
                    "scheduled_automation_run_id: {id}\n",
                    "goal_id: {goal_id}\n",
                    "watch_trigger_id: {watch_trigger_id}\n",
                    "kind: {kind}\n",
                    "state: {state}\n",
                    "autonomy_decision_kind: {decision}\n",
                    "delivery_attempt_id: {delivery}\n",
                    "tool_call_id: {tool}\n",
                    "approval_request_id: {approval}\n",
                    "blocked_reason: {blocked}\n",
                    "degraded_reason: {degraded}\n",
                    "graph_evidence_pointer: {graph_evidence_pointer}\n"
                ),
                id = run.scheduled_automation_run_id,
                goal_id = run.goal_id,
                watch_trigger_id = run.watch_trigger_id,
                kind = run.kind,
                state = run.state,
                decision = run.autonomy_decision_kind,
                delivery = run.delivery_attempt_id,
                tool = run.tool_call_id,
                approval = run.approval_request_id,
                blocked = run.blocked_reason,
                degraded = run.degraded_reason,
                graph_evidence_pointer = run.graph_evidence_pointer,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_scheduled_automation_tick_result(
    result: &client::ScheduledAutomationTickResult,
) -> String {
    format!(
        concat!(
            "inspected_count: {inspected}\n",
            "observed_count: {observed}\n",
            "draft_created_count: {drafts}\n",
            "approval_created_count: {approvals}\n",
            "delivery_queued_count: {deliveries}\n",
            "tool_executed_count: {tools}\n",
            "blocked_count: {blocked}\n",
            "degraded_count: {degraded}\n",
            "deduped_count: {deduped}\n",
            "missed_count: {missed}\n",
            "retry_scheduled_count: {retry_scheduled}\n"
        ),
        inspected = result.inspected_count,
        observed = result.observed_count,
        drafts = result.draft_created_count,
        approvals = result.approval_created_count,
        deliveries = result.delivery_queued_count,
        tools = result.tool_executed_count,
        blocked = result.blocked_count,
        degraded = result.degraded_count,
        deduped = result.deduped_count,
        missed = result.missed_count,
        retry_scheduled = result.retry_scheduled_count,
    )
}

pub fn format_memory_evidence(chunks: &[client::MemoryEvidenceSnapshot]) -> String {
    chunks
        .iter()
        .map(|chunk| {
            format!(
                concat!(
                    "chunk_id: {chunk_id}\n",
                    "workspace_id: {workspace_id}\n",
                    "chunk_index: {chunk_index}\n",
                    "score: {score}\n",
                    "lifecycle_state: {lifecycle_state}\n",
                    "review_state: {review_state}\n",
                    "source_kind: {source_kind}\n",
                    "source_identity: {source_identity}\n",
                    "source_session_id: {source_session_id}\n",
                    "source_task_id: {source_task_id}\n",
                    "source_goal_id: {source_goal_id}\n",
                    "normalized_content: {normalized_content}\n"
                ),
                chunk_id = chunk.chunk_id,
                workspace_id = chunk.workspace_id,
                chunk_index = chunk.chunk_index,
                score = chunk.score,
                lifecycle_state = chunk.lifecycle_state,
                review_state = chunk.review_state,
                source_kind = chunk.provenance.source_kind,
                source_identity = chunk.provenance.source_identity,
                source_session_id = chunk.provenance.source_session_id,
                source_task_id = chunk.provenance.source_task_id,
                source_goal_id = chunk.provenance.source_goal_id,
                normalized_content = chunk.normalized_content,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_aggregated_diagnostics(snapshot: &client::AggregatedDiagnosticsSnapshot) -> String {
    let link_lines = snapshot
        .goal_memory_links
        .iter()
        .map(|link| {
            format!(
                "- {} {} {}",
                link.kind, link.source_id, link.source_description
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        concat!(
            "scope_kind: {scope_kind}\n",
            "session_id: {session_id}\n",
            "goal_id: {goal_id}\n",
            "channel_adapter_id: {channel_adapter_id}\n",
            "active_goal_id: {active_goal_id}\n",
            "latest_task_id: {latest_task_id}\n",
            "latest_channel_adapter_id: {latest_channel_adapter_id}\n",
            "latest_channel_thread_id: {latest_channel_thread_id}\n",
            "latest_channel_message_id: {latest_channel_message_id}\n",
            "latest_channel_delivery_state: {latest_channel_delivery_state}\n",
            "latest_autonomy_decision_kind: {latest_autonomy_decision_kind}\n",
            "latest_draft_status: {latest_draft_status}\n",
            "latest_draft_task_id: {latest_draft_task_id}\n",
            "follow_up_count: {follow_up_count}\n",
            "ready_follow_up_count: {ready_follow_up_count}\n",
            "watch_trigger_count: {watch_trigger_count}\n",
            "goal_memory_link_count: {goal_memory_link_count}\n",
            "memory_evidence: total={memory_evidence_chunk_count} pending={memory_evidence_pending_review_count} latest={latest_memory_evidence_chunk_id} source={latest_memory_evidence_source_kind} lifecycle={latest_memory_evidence_lifecycle_state} degraded={memory_evidence_degraded_reason}\n",
            "learning_intents: total={learning_intent_count} pending={pending_learning_intent_count} latest={latest_learning_intent_kind}/{latest_learning_intent_state} route_target={latest_learning_route_target} degraded={learning_degraded_reason}\n",
            "prompt_guard: verdict={latest_prompt_guard_verdict} reason={latest_prompt_guard_reason_code}\n",
            "tool_compaction: rule={latest_tool_compaction_rule_id} bytes={latest_tool_compaction_original_bytes}/{latest_tool_compaction_compacted_bytes} reason={latest_tool_compaction_reason} degraded={tool_compaction_degraded_reason}\n",
            "tools: registered={tool_registered_count} visible={tool_visible_count} conflicts={tool_conflict_count} toolsets={toolsets}\n",
            "schedule_intent_count: {schedule_intent_count}\n",
            "schedule_intents: total={schedule_intent_count} pending={pending_schedule_intent_count} latest={latest_schedule_intent_id} state={latest_schedule_intent_state} next_due={latest_schedule_next_due_at} degraded={schedule_intent_degraded_reason}\n",
            "pending_schedule_intent_count: {pending_schedule_intent_count}\n",
            "latest_schedule_intent_id: {latest_schedule_intent_id}\n",
            "latest_schedule_intent_state: {latest_schedule_intent_state}\n",
            "latest_schedule_next_due_at: {latest_schedule_next_due_at}\n",
            "schedule_intent_degraded_reason: {schedule_intent_degraded_reason}\n",
            "recurring_trigger_count: {recurring_trigger_count}\n",
            "due_recurring_trigger_count: {due_recurring_trigger_count}\n",
            "latest_recurring_trigger_id: {latest_recurring_trigger_id}\n",
            "latest_recurring_next_due_at: {latest_recurring_next_due_at}\n",
            "latest_recurring_last_fired_at: {latest_recurring_last_fired_at}\n",
            "latest_scheduler_gate_policy: {latest_scheduler_gate_policy}\n",
            "latest_scheduler_gate_reason: {latest_scheduler_gate_reason}\n",
            "scheduler_gate: policy={latest_scheduler_gate_policy} reason={latest_scheduler_gate_reason}\n",
            "recurring_trigger_degraded_reason: {recurring_trigger_degraded_reason}\n",
            "scheduled_automation_run_count: {scheduled_automation_run_count}\n",
            "scheduled_automation: total={scheduled_automation_run_count} latest={latest_scheduled_automation_run_id} state={latest_scheduled_automation_state} kind={latest_scheduled_automation_kind} decision={latest_scheduled_automation_autonomy_decision_kind} delivery={latest_scheduled_automation_delivery_attempt_id} tool={latest_scheduled_automation_tool_call_id} approval={latest_scheduled_automation_approval_request_id} degraded={scheduled_automation_degraded_reason}\n",
            "latest_scheduled_automation_run_id: {latest_scheduled_automation_run_id}\n",
            "latest_scheduled_automation_state: {latest_scheduled_automation_state}\n",
            "latest_scheduled_automation_kind: {latest_scheduled_automation_kind}\n",
            "latest_scheduled_automation_autonomy_decision_kind: {latest_scheduled_automation_autonomy_decision_kind}\n",
            "latest_scheduled_automation_delivery_attempt_id: {latest_scheduled_automation_delivery_attempt_id}\n",
            "latest_scheduled_automation_tool_call_id: {latest_scheduled_automation_tool_call_id}\n",
            "latest_scheduled_automation_approval_request_id: {latest_scheduled_automation_approval_request_id}\n",
            "scheduled_automation_degraded_reason: {scheduled_automation_degraded_reason}\n",
            "degraded_sections: {degraded_sections}\n",
            "goal_memory_links:\n{link_lines}\n"
        ),
        scope_kind = snapshot.scope_kind,
        session_id = snapshot.session_id.as_deref().unwrap_or(""),
        goal_id = snapshot.goal_id.as_deref().unwrap_or(""),
        channel_adapter_id = snapshot.channel_adapter_id.as_deref().unwrap_or(""),
        active_goal_id = snapshot.active_goal_id.as_deref().unwrap_or(""),
        latest_task_id = snapshot.latest_task_id.as_deref().unwrap_or(""),
        latest_channel_adapter_id = snapshot.latest_channel_adapter_id.as_deref().unwrap_or(""),
        latest_channel_thread_id = snapshot.latest_channel_thread_id.as_deref().unwrap_or(""),
        latest_channel_message_id = snapshot.latest_channel_message_id.as_deref().unwrap_or(""),
        latest_channel_delivery_state = snapshot
            .latest_channel_delivery_state
            .as_deref()
            .unwrap_or(""),
        latest_autonomy_decision_kind = snapshot
            .latest_autonomy_decision_kind
            .as_deref()
            .unwrap_or(""),
        latest_draft_status = snapshot.latest_draft_status.as_deref().unwrap_or(""),
        latest_draft_task_id = snapshot.latest_draft_task_id.as_deref().unwrap_or(""),
        follow_up_count = snapshot.follow_up_count,
        ready_follow_up_count = snapshot.ready_follow_up_count,
        watch_trigger_count = snapshot.watch_trigger_count,
        goal_memory_link_count = snapshot.goal_memory_link_count,
        memory_evidence_chunk_count = snapshot.memory_evidence_chunk_count,
        memory_evidence_pending_review_count = snapshot.memory_evidence_pending_review_count,
        latest_memory_evidence_chunk_id = snapshot
            .latest_memory_evidence_chunk_id
            .as_deref()
            .unwrap_or(""),
        latest_memory_evidence_source_kind = snapshot
            .latest_memory_evidence_source_kind
            .as_deref()
            .unwrap_or(""),
        latest_memory_evidence_lifecycle_state = snapshot
            .latest_memory_evidence_lifecycle_state
            .as_deref()
            .unwrap_or(""),
        memory_evidence_degraded_reason = snapshot
            .memory_evidence_degraded_reason
            .as_deref()
            .unwrap_or(""),
        learning_intent_count = snapshot.learning_intent_count,
        pending_learning_intent_count = snapshot.pending_learning_intent_count,
        latest_learning_intent_kind = snapshot
            .latest_learning_intent_kind
            .as_deref()
            .unwrap_or(""),
        latest_learning_intent_state = snapshot
            .latest_learning_intent_state
            .as_deref()
            .unwrap_or(""),
        latest_learning_route_target = snapshot
            .latest_learning_route_target
            .as_deref()
            .unwrap_or(""),
        learning_degraded_reason = snapshot.learning_degraded_reason.as_deref().unwrap_or(""),
        latest_prompt_guard_verdict = snapshot
            .latest_prompt_guard_verdict
            .as_deref()
            .unwrap_or(""),
        latest_prompt_guard_reason_code = snapshot
            .latest_prompt_guard_reason_code
            .as_deref()
            .unwrap_or(""),
        latest_tool_compaction_rule_id = snapshot
            .latest_tool_compaction_rule_id
            .as_deref()
            .unwrap_or(""),
        latest_tool_compaction_original_bytes = snapshot
            .latest_tool_compaction_original_bytes
            .unwrap_or_default(),
        latest_tool_compaction_compacted_bytes = snapshot
            .latest_tool_compaction_compacted_bytes
            .unwrap_or_default(),
        latest_tool_compaction_reason = snapshot
            .latest_tool_compaction_reason
            .as_deref()
            .unwrap_or(""),
        tool_compaction_degraded_reason = snapshot
            .tool_compaction_degraded_reason
            .as_deref()
            .unwrap_or(""),
        tool_registered_count = snapshot.tool_registered_count,
        tool_visible_count = snapshot.tool_visible_count,
        tool_conflict_count = snapshot.tool_conflict_count,
        toolsets = snapshot.toolsets.join(", "),
        schedule_intent_count = snapshot.schedule_intent_count,
        pending_schedule_intent_count = snapshot.pending_schedule_intent_count,
        latest_schedule_intent_id = snapshot.latest_schedule_intent_id.as_deref().unwrap_or(""),
        latest_schedule_intent_state = snapshot
            .latest_schedule_intent_state
            .as_deref()
            .unwrap_or(""),
        latest_schedule_next_due_at = snapshot
            .latest_schedule_next_due_at
            .as_deref()
            .unwrap_or(""),
        schedule_intent_degraded_reason = snapshot
            .schedule_intent_degraded_reason
            .as_deref()
            .unwrap_or(""),
        recurring_trigger_count = snapshot.recurring_trigger_count,
        due_recurring_trigger_count = snapshot.due_recurring_trigger_count,
        latest_recurring_trigger_id = snapshot
            .latest_recurring_trigger_id
            .as_deref()
            .unwrap_or(""),
        latest_recurring_next_due_at = snapshot
            .latest_recurring_next_due_at
            .as_deref()
            .unwrap_or(""),
        latest_recurring_last_fired_at = snapshot
            .latest_recurring_last_fired_at
            .as_deref()
            .unwrap_or(""),
        latest_scheduler_gate_policy = snapshot
            .latest_scheduler_gate_policy
            .as_deref()
            .unwrap_or(""),
        latest_scheduler_gate_reason = snapshot
            .latest_scheduler_gate_reason
            .as_deref()
            .unwrap_or(""),
        recurring_trigger_degraded_reason = snapshot
            .recurring_trigger_degraded_reason
            .as_deref()
            .unwrap_or(""),
        scheduled_automation_run_count = snapshot.scheduled_automation_run_count,
        latest_scheduled_automation_run_id = snapshot
            .latest_scheduled_automation_run_id
            .as_deref()
            .unwrap_or(""),
        latest_scheduled_automation_state = snapshot
            .latest_scheduled_automation_state
            .as_deref()
            .unwrap_or(""),
        latest_scheduled_automation_kind = snapshot
            .latest_scheduled_automation_kind
            .as_deref()
            .unwrap_or(""),
        latest_scheduled_automation_autonomy_decision_kind = snapshot
            .latest_scheduled_automation_autonomy_decision_kind
            .as_deref()
            .unwrap_or(""),
        latest_scheduled_automation_delivery_attempt_id = snapshot
            .latest_scheduled_automation_delivery_attempt_id
            .as_deref()
            .unwrap_or(""),
        latest_scheduled_automation_tool_call_id = snapshot
            .latest_scheduled_automation_tool_call_id
            .as_deref()
            .unwrap_or(""),
        latest_scheduled_automation_approval_request_id = snapshot
            .latest_scheduled_automation_approval_request_id
            .as_deref()
            .unwrap_or(""),
        scheduled_automation_degraded_reason = snapshot
            .scheduled_automation_degraded_reason
            .as_deref()
            .unwrap_or(""),
        degraded_sections = snapshot.degraded_sections.join(","),
        link_lines = link_lines,
    )
}

pub fn format_reduction_metrics_rollups(
    rollups: &[client::ReductionMetricsRollupSnapshot],
) -> String {
    let mut lines = vec![format!("reduction_metrics_rollups: {}", rollups.len())];
    for rollup in rollups {
        lines.push(format!(
            concat!(
                "workspace_id={workspace_id} policy_digest={policy_digest} ",
                "policy_source={policy_source} provider={provider} model={model} ",
                "max_units={max_units} invocation={invocation} schema={schema} ",
                "window={window_start}..{window_end} eligible={eligible} ",
                "apply_success={apply_success} noop={noop} context_exhausted={context_exhausted} ",
                "compaction_disabled={compaction_disabled} replay_baseline_skip={replay_baseline_skip} ",
                "degraded_reason_nonzero={degraded_reason_nonzero} ",
                "llm_attempt_count={llm_attempt_count} llm_breaker_open_count={llm_breaker_open_count} ",
                "llm_validation_failure_count={llm_validation_failure_count} llm_provider_timeout_count={llm_provider_timeout_count} ",
                "p95_effective_units_ratio_x100={p95} insufficient_data={insufficient_data} ",
                "insufficient_data_reason={insufficient_data_reason}"
            ),
            workspace_id = rollup.workspace_id,
            policy_digest = rollup.policy_digest,
            policy_source = rollup.policy_source,
            provider = rollup.provider,
            model = rollup.model,
            max_units = rollup.effective_max_context_units,
            invocation = rollup.invocation_kind,
            schema = rollup.sample_schema_revision,
            window_start = rollup.window_start_unix_secs,
            window_end = rollup.window_end_unix_secs,
            eligible = rollup.eligible_invocation_count,
            apply_success = rollup.apply_success_count,
            noop = rollup.noop_count,
            context_exhausted = rollup.context_exhausted_count,
            compaction_disabled = rollup.compaction_disabled_count,
            replay_baseline_skip = rollup.replay_baseline_skip_count,
            degraded_reason_nonzero = rollup.degraded_reason_nonzero_count,
            llm_attempt_count = rollup.llm_attempt_count,
            llm_breaker_open_count = rollup.llm_breaker_open_count,
            llm_validation_failure_count = rollup.llm_validation_failure_count,
            llm_provider_timeout_count = rollup.llm_provider_timeout_count,
            p95 = rollup
                .effective_units_ratio_p95_x100
                .map(|value| value.to_string())
                .unwrap_or_else(|| "n/a".to_owned()),
            insufficient_data = rollup.insufficient_data,
            insufficient_data_reason = rollup.insufficient_data_reason.as_deref().unwrap_or("")
        ));
    }
    lines.push(String::new());
    lines.join("\n")
}

pub fn format_canary_promotion_records(
    records: &[client::CanaryPromotionRecordSnapshot],
) -> String {
    let mut lines = vec![format!("canary_promotion_records: {}", records.len())];
    for record in records {
        lines.push(format!(
            concat!(
                "record_id={record_id} workspace_id={workspace_id} ",
                "baseline_policy_digest={baseline_policy_digest} canary_policy_digest={canary_policy_digest} ",
                "baseline_policy_source={baseline_policy_source} canary_policy_source={canary_policy_source} ",
                "provider={provider} model={model} max_units={max_units} invocation={invocation} schema={schema} ",
                "baseline_window={baseline_window_start}..{baseline_window_end} canary_window={canary_window_start}..{canary_window_end} ",
                "baseline_eligible={baseline_eligible} canary_eligible={canary_eligible} ",
                "baseline_context_exhausted_bps={baseline_context_exhausted_bps} canary_context_exhausted_bps={canary_context_exhausted_bps} ",
                "baseline_compaction_disabled_bps={baseline_compaction_disabled_bps} canary_compaction_disabled_bps={canary_compaction_disabled_bps} ",
                "baseline_replay_baseline_skip_bps={baseline_replay_baseline_skip_bps} canary_replay_baseline_skip_bps={canary_replay_baseline_skip_bps} ",
                "baseline_llm_attempt_count={baseline_llm_attempt_count} canary_llm_attempt_count={canary_llm_attempt_count} ",
                "baseline_llm_breaker_open_count={baseline_llm_breaker_open_count} canary_llm_breaker_open_count={canary_llm_breaker_open_count} ",
                "baseline_llm_validation_failure_count={baseline_llm_validation_failure_count} canary_llm_validation_failure_count={canary_llm_validation_failure_count} ",
                "baseline_llm_provider_timeout_count={baseline_llm_provider_timeout_count} canary_llm_provider_timeout_count={canary_llm_provider_timeout_count} ",
                "baseline_p95_effective_units_ratio_x100={baseline_p95} canary_p95_effective_units_ratio_x100={canary_p95} ",
                "pressure_improvement_x100={pressure_improvement} degraded_reason_nonzero={degraded_reason_nonzero} ",
                "slo_verdict={slo_verdict} insufficient_data_reason={insufficient_data_reason} ",
                "rollback_owner={rollback_owner} recorded_at_unix_secs={recorded_at}"
            ),
            record_id = record.record_id,
            workspace_id = record.workspace_id,
            baseline_policy_digest = record.baseline_policy_digest,
            canary_policy_digest = record.canary_policy_digest,
            baseline_policy_source = record.baseline_policy_source,
            canary_policy_source = record.canary_policy_source,
            provider = record.provider,
            model = record.model,
            max_units = record.effective_max_context_units,
            invocation = record.invocation_kind,
            schema = record.sample_schema_revision,
            baseline_window_start = record.baseline_window_start_unix_secs,
            baseline_window_end = record.baseline_window_end_unix_secs,
            canary_window_start = record.canary_window_start_unix_secs,
            canary_window_end = record.canary_window_end_unix_secs,
            baseline_eligible = record.baseline_eligible_invocation_count,
            canary_eligible = record.canary_eligible_invocation_count,
            baseline_context_exhausted_bps = record.baseline_context_exhausted_rate_bps,
            canary_context_exhausted_bps = record.canary_context_exhausted_rate_bps,
            baseline_compaction_disabled_bps = record.baseline_compaction_disabled_rate_bps,
            canary_compaction_disabled_bps = record.canary_compaction_disabled_rate_bps,
            baseline_replay_baseline_skip_bps = record.baseline_replay_baseline_skip_rate_bps,
            canary_replay_baseline_skip_bps = record.canary_replay_baseline_skip_rate_bps,
            baseline_llm_attempt_count = record.baseline_llm_attempt_count,
            canary_llm_attempt_count = record.canary_llm_attempt_count,
            baseline_llm_breaker_open_count = record.baseline_llm_breaker_open_count,
            canary_llm_breaker_open_count = record.canary_llm_breaker_open_count,
            baseline_llm_validation_failure_count = record.baseline_llm_validation_failure_count,
            canary_llm_validation_failure_count = record.canary_llm_validation_failure_count,
            baseline_llm_provider_timeout_count = record.baseline_llm_provider_timeout_count,
            canary_llm_provider_timeout_count = record.canary_llm_provider_timeout_count,
            baseline_p95 = optional_u32(record.baseline_pressure_p95_x100),
            canary_p95 = optional_u32(record.canary_pressure_p95_x100),
            pressure_improvement = record
                .pressure_improvement_x100
                .map(|value| value.to_string())
                .unwrap_or_else(|| "n/a".to_owned()),
            degraded_reason_nonzero = record.degraded_reason_nonzero,
            slo_verdict = record.slo_verdict,
            insufficient_data_reason = record.insufficient_data_reason.as_deref().unwrap_or(""),
            rollback_owner = record.rollback_owner,
            recorded_at = record.recorded_at_unix_secs
        ));
    }
    lines.push(String::new());
    lines.join("\n")
}

fn optional_u32(value: Option<u32>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "n/a".to_owned())
}

pub fn format_readiness(snapshot: &client::ReadinessSnapshot) -> String {
    let mut session = zen_agent_presentation::ProjectionSession::new("cli:readiness");
    let document = zen_agent_presentation::project_readiness(snapshot, &mut session);
    presentation::format_readiness(&document)
        .expect("readiness projector must emit a readiness status block")
}

pub fn format_readiness_json(snapshot: &client::ReadinessSnapshot) -> Result<String> {
    let checks = snapshot
        .checks
        .iter()
        .map(|check| {
            serde_json::json!({
                "check_id": check.check_id,
                "category": check.category,
                "state": check.state,
                "reason_code": check.reason_code,
                "message": check.message,
                "evidence_json": check.evidence_json,
                "next_action": check.next_action,
            })
        })
        .collect::<Vec<_>>();
    Ok(serde_json::to_string_pretty(&serde_json::json!({
        "snapshot_id": snapshot.snapshot_id,
        "generated_at": snapshot.generated_at,
        "workspace_id": snapshot.workspace_id,
        "session_id": snapshot.session_id,
        "overall_state": snapshot.overall_state,
        "checks": checks,
        "summary": {
            "ready_count": snapshot.summary.ready_count,
            "warning_count": snapshot.summary.warning_count,
            "blocked_count": snapshot.summary.blocked_count,
        },
        "next_actions": snapshot.next_actions,
        "side_effects": snapshot.side_effects,
    }))? + "\n")
}

pub fn format_scheduler_health_label(value: &client::SchedulerHealth) -> String {
    match value {
        client::SchedulerHealth::Unspecified => "UNSPECIFIED".to_owned(),
        client::SchedulerHealth::Disabled => "DISABLED".to_owned(),
        client::SchedulerHealth::Healthy => "HEALTHY".to_owned(),
        client::SchedulerHealth::Degraded => "DEGRADED".to_owned(),
        client::SchedulerHealth::Stalled => "STALLED".to_owned(),
        client::SchedulerHealth::RecoveryRequired => "RECOVERY_REQUIRED".to_owned(),
        client::SchedulerHealth::Unknown(code) => code.clone(),
    }
}

pub fn format_scheduler_status(snapshot: &client::SchedulerStatus) -> String {
    let mut lines = Vec::new();
    lines.push(format!("observed_at: {}", snapshot.observed_at));
    lines.push(format!(
        "health: {}",
        format_scheduler_health_label(&snapshot.health)
    ));
    lines.push(format!("enabled: {}", snapshot.enabled));
    lines.push(format!(
        "started_at: {}",
        snapshot.started_at.as_deref().unwrap_or("none")
    ));
    if !snapshot.health_reasons.is_empty() {
        lines.push("health_reasons:".to_owned());
        lines.extend(snapshot.health_reasons.iter().map(|reason| {
            format!(
                "- {}{}",
                reason.code,
                reason
                    .worker_kind
                    .as_ref()
                    .map(|kind| format!(" worker={kind}"))
                    .unwrap_or_default()
            )
        }));
    }
    if let Some(queue) = &snapshot.queue {
        lines.push(format!(
            "queue: due={} running={} retry_scheduled={} recovery_required={} dead_lettered={} oldest_due_age_ms={} leases active={} expired={}",
            queue.due_count,
            queue.running_count,
            queue.retry_scheduled_count,
            queue.recovery_required_count,
            queue.dead_lettered_count,
            queue
                .oldest_due_age_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_owned()),
            queue.active_lease_count,
            queue.expired_lease_count,
        ));
    }
    if let Some(process) = &snapshot.process {
        lines.push(format!(
            "process: claimed={} executed={} failed={} retry_scheduled={} dead_lettered={} recovery_required={} stale_fence={} claim_conflict={} deduplicated={} skipped_overlap={}",
            process.claimed_count,
            process.executed_count,
            process.failed_count,
            process.retry_scheduled_count,
            process.dead_lettered_count,
            process.recovery_required_count,
            process.stale_fence_count,
            process.claim_conflict_count,
            process.deduplicated_count,
            process.skipped_overlap_count,
        ));
    }
    for worker in &snapshot.workers {
        lines.push(format!(
            "worker {} state={} completed={} failed={} skipped_overlap={} throttle={} last_tick={} last_success={} last_heartbeat={} last_error={} last_duration_ms={}",
            worker.kind,
            format_scheduler_worker_state_label(&worker.state),
            worker.completed_tick_count,
            worker.failed_tick_count,
            worker.skipped_overlap_count,
            worker.throttle_multiplier,
            worker.last_tick_at.as_deref().unwrap_or("none"),
            worker.last_success_at.as_deref().unwrap_or("none"),
            worker.last_heartbeat_at.as_deref().unwrap_or("none"),
            worker.last_error_code.as_deref().unwrap_or("none"),
            worker
                .last_duration_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_owned()),
        ));
    }
    lines.join("\n") + "\n"
}

pub fn format_scheduler_status_json(snapshot: &client::SchedulerStatus) -> Result<String> {
    Ok(serde_json::to_string_pretty(snapshot)? + "\n")
}

pub fn format_scheduler_queue(items: &[client::SchedulerQueueItem]) -> String {
    items
        .iter()
        .map(format_scheduler_queue_item)
        .collect::<Vec<_>>()
        .join("")
}

pub fn format_scheduler_queue_json(items: &[client::SchedulerQueueItem]) -> Result<String> {
    Ok(serde_json::to_string_pretty(items)? + "\n")
}

pub fn format_scheduler_work_detail(detail: &client::SchedulerWorkDetail) -> String {
    let mut out = format_scheduler_queue_item(&detail.item);
    out.push_str(&format!(
        "safe_summary: {}\n",
        detail.safe_summary.as_deref().unwrap_or("none")
    ));
    out
}

pub fn format_scheduler_work_detail_json(detail: &client::SchedulerWorkDetail) -> Result<String> {
    Ok(serde_json::to_string_pretty(detail)? + "\n")
}

pub fn format_scheduler_operation(operation: &client::SchedulerOperation) -> String {
    let mut out = format!(
        "result: {}\n",
        format_scheduler_operation_result_label(&operation.result)
    );
    if let Some(detail) = &operation.work {
        out.push_str(&format_scheduler_work_detail(detail));
    }
    out
}

pub fn format_scheduler_operation_json(operation: &client::SchedulerOperation) -> Result<String> {
    Ok(serde_json::to_string_pretty(operation)? + "\n")
}

pub fn format_scheduler_recovery_previews(previews: &[client::SchedulerRecoveryPreview]) -> String {
    previews
        .iter()
        .map(|preview| {
            format!(
                "{} {} {} {} expected_updated_at={} reason={} disposition={} expires_at={}\n",
                preview.preview_token,
                preview.work.kind,
                preview.work.work_id,
                format_scheduler_execution_state_label(&preview.expected_state),
                preview.expected_updated_at,
                preview.recovery_reason_code,
                format_scheduler_retry_disposition_label(&preview.proposed_disposition),
                preview.expires_at,
            )
        })
        .collect()
}

pub fn format_scheduler_recovery_previews_json(
    previews: &[client::SchedulerRecoveryPreview],
) -> Result<String> {
    Ok(serde_json::to_string_pretty(previews)? + "\n")
}

fn format_scheduler_queue_item(item: &client::SchedulerQueueItem) -> String {
    format!(
        "{} {} {} business={} action={} due={} attempts={}/{} lease={} lease_expires={} heartbeat={} error={} failure={} recovery={} updated_at={}\n",
        item.work.kind,
        item.work.work_id,
        format_scheduler_execution_state_label(&item.execution_state),
        item.business_state_code,
        item.action_state_code.as_deref().unwrap_or("none"),
        item.effective_due_at.as_deref().unwrap_or("none"),
        item.attempt_count,
        item.max_attempts,
        format_scheduler_lease_state_label(&item.lease_state),
        item.lease_expires_at.as_deref().unwrap_or("none"),
        item.last_heartbeat_at.as_deref().unwrap_or("none"),
        item.last_error_code.as_deref().unwrap_or("none"),
        item.failure_class_code.as_deref().unwrap_or("none"),
        item.recovery_note_code.as_deref().unwrap_or("none"),
        item.updated_at,
    )
}

fn format_scheduler_worker_state_label(value: &client::SchedulerWorkerState) -> String {
    match value {
        client::SchedulerWorkerState::Unspecified => "UNSPECIFIED".to_owned(),
        client::SchedulerWorkerState::Disabled => "DISABLED".to_owned(),
        client::SchedulerWorkerState::Unavailable => "UNAVAILABLE".to_owned(),
        client::SchedulerWorkerState::Starting => "STARTING".to_owned(),
        client::SchedulerWorkerState::Idle => "IDLE".to_owned(),
        client::SchedulerWorkerState::Running => "RUNNING".to_owned(),
        client::SchedulerWorkerState::Throttled => "THROTTLED".to_owned(),
        client::SchedulerWorkerState::Stopping => "STOPPING".to_owned(),
        client::SchedulerWorkerState::Stopped => "STOPPED".to_owned(),
        client::SchedulerWorkerState::Unknown(code) => code.clone(),
    }
}

fn format_scheduler_execution_state_label(value: &client::SchedulerExecutionState) -> String {
    match value {
        client::SchedulerExecutionState::Unspecified => "UNSPECIFIED".to_owned(),
        client::SchedulerExecutionState::Ready => "READY".to_owned(),
        client::SchedulerExecutionState::Claimed => "CLAIMED".to_owned(),
        client::SchedulerExecutionState::Executing => "EXECUTING".to_owned(),
        client::SchedulerExecutionState::Succeeded => "SUCCEEDED".to_owned(),
        client::SchedulerExecutionState::RetryScheduled => "RETRY_SCHEDULED".to_owned(),
        client::SchedulerExecutionState::DeadLettered => "DEAD_LETTERED".to_owned(),
        client::SchedulerExecutionState::RecoveryRequired => "RECOVERY_REQUIRED".to_owned(),
        client::SchedulerExecutionState::Canceled => "CANCELED".to_owned(),
        client::SchedulerExecutionState::Unknown(code) => code.clone(),
    }
}

fn format_scheduler_lease_state_label(value: &client::SchedulerLeaseState) -> String {
    match value {
        client::SchedulerLeaseState::Unspecified => "UNSPECIFIED".to_owned(),
        client::SchedulerLeaseState::None => "NONE".to_owned(),
        client::SchedulerLeaseState::Active => "ACTIVE".to_owned(),
        client::SchedulerLeaseState::Expired => "EXPIRED".to_owned(),
        client::SchedulerLeaseState::Unknown(code) => code.clone(),
    }
}

fn format_scheduler_operation_result_label(value: &client::SchedulerOperationResult) -> String {
    match value {
        client::SchedulerOperationResult::Unspecified => "UNSPECIFIED".to_owned(),
        client::SchedulerOperationResult::Applied => "APPLIED".to_owned(),
        client::SchedulerOperationResult::NotFound => "NOT_FOUND".to_owned(),
        client::SchedulerOperationResult::InvalidState => "INVALID_STATE".to_owned(),
        client::SchedulerOperationResult::StaleExpectation => "STALE_EXPECTATION".to_owned(),
        client::SchedulerOperationResult::PreviewExpired => "PREVIEW_EXPIRED".to_owned(),
        client::SchedulerOperationResult::UnsupportedKind => "UNSUPPORTED_KIND".to_owned(),
        client::SchedulerOperationResult::Unknown(code) => code.clone(),
    }
}

fn format_scheduler_retry_disposition_label(value: &client::SchedulerRetryDisposition) -> String {
    match value {
        client::SchedulerRetryDisposition::Unspecified => "UNSPECIFIED".to_owned(),
        client::SchedulerRetryDisposition::NoRetry => "NO_RETRY".to_owned(),
        client::SchedulerRetryDisposition::RetryScheduled => "RETRY_SCHEDULED".to_owned(),
        client::SchedulerRetryDisposition::DeadLettered => "DEAD_LETTERED".to_owned(),
        client::SchedulerRetryDisposition::RecoveryRequired => "RECOVERY_REQUIRED".to_owned(),
        client::SchedulerRetryDisposition::Unknown(code) => code.clone(),
    }
}

const KNOWLEDGE_LABEL_LIMIT: usize = 160;
const KNOWLEDGE_EXCERPT_LIMIT: usize = 500;

fn sanitize_knowledge_text(value: &str, limit: usize) -> String {
    let redacted = zen_agent_client::redact_sensitive(value);
    let normalized = redacted
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>();
    let mut chars = normalized.chars();
    let prefix = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn sanitize_knowledge_identity(value: &str) -> String {
    sanitize_knowledge_text(value, usize::MAX)
}

fn sanitize_knowledge_source(source: &mut client::KnowledgeSourceSnapshot) {
    source.backend_id = source
        .backend_id
        .take()
        .map(|value| sanitize_knowledge_identity(&value));
    source.source_scope = sanitize_knowledge_text(&source.source_scope, KNOWLEDGE_LABEL_LIMIT);
    source.source_label = sanitize_knowledge_text(&source.source_label, KNOWLEDGE_LABEL_LIMIT);
    source.state = sanitize_knowledge_text(&source.state, KNOWLEDGE_LABEL_LIMIT);
    source.shadowed_sources = source
        .shadowed_sources
        .iter()
        .map(|value| sanitize_knowledge_text(value, KNOWLEDGE_LABEL_LIMIT))
        .collect();
    source.prompt_retrieval = source
        .prompt_retrieval
        .take()
        .map(|value| sanitize_knowledge_text(&value, KNOWLEDGE_LABEL_LIMIT));
    source.reason_code = sanitize_knowledge_text(&source.reason_code, KNOWLEDGE_LABEL_LIMIT);
}

pub(crate) fn sanitize_knowledge_check(check: &mut client::KnowledgeCheckSnapshot) {
    check.backend_id = sanitize_knowledge_identity(&check.backend_id);
    check.state = sanitize_knowledge_text(&check.state, KNOWLEDGE_LABEL_LIMIT);
    check.reason_code = sanitize_knowledge_text(&check.reason_code, KNOWLEDGE_LABEL_LIMIT);
    check.latency_bucket = sanitize_knowledge_text(&check.latency_bucket, KNOWLEDGE_LABEL_LIMIT);
    check.checked_at = sanitize_knowledge_text(&check.checked_at, KNOWLEDGE_LABEL_LIMIT);
}

pub(crate) fn sanitize_knowledge_backend(
    mut backend: client::KnowledgeBackendSnapshot,
) -> client::KnowledgeBackendSnapshot {
    backend.backend_id = sanitize_knowledge_identity(&backend.backend_id);
    backend.display_name = sanitize_knowledge_text(&backend.display_name, KNOWLEDGE_LABEL_LIMIT);
    backend.adapter_kind = sanitize_knowledge_text(&backend.adapter_kind, KNOWLEDGE_LABEL_LIMIT);
    backend.prompt_retrieval =
        sanitize_knowledge_text(&backend.prompt_retrieval, KNOWLEDGE_LABEL_LIMIT);
    backend.source_scope = sanitize_knowledge_text(&backend.source_scope, KNOWLEDGE_LABEL_LIMIT);
    backend.location_label =
        sanitize_knowledge_text(&backend.location_label, KNOWLEDGE_LABEL_LIMIT);
    if let Some(source) = backend.source.as_mut() {
        sanitize_knowledge_source(source);
    }
    if let Some(check) = backend.latest_check.as_mut() {
        sanitize_knowledge_check(check);
    }
    backend
}

pub(crate) fn sanitize_knowledge_list(
    mut snapshot: client::KnowledgeListSnapshot,
) -> client::KnowledgeListSnapshot {
    snapshot.backends = snapshot
        .backends
        .into_iter()
        .map(sanitize_knowledge_backend)
        .collect();
    for source in snapshot
        .sources
        .iter_mut()
        .chain(snapshot.invalid_sources.iter_mut())
    {
        sanitize_knowledge_source(source);
    }
    for error in &mut snapshot.validation_errors {
        error.backend_id = error
            .backend_id
            .take()
            .map(|value| sanitize_knowledge_identity(&value));
        error.reason_code = sanitize_knowledge_text(&error.reason_code, KNOWLEDGE_LABEL_LIMIT);
        error.message = sanitize_knowledge_text(&error.message, KNOWLEDGE_EXCERPT_LIMIT);
    }
    snapshot
}

pub(crate) fn sanitize_knowledge_search(
    mut snapshot: client::KnowledgeSearchSnapshot,
) -> client::KnowledgeSearchSnapshot {
    for hit in &mut snapshot.hits {
        hit.citation.reference.backend_id =
            sanitize_knowledge_identity(&hit.citation.reference.backend_id);
        hit.citation.reference.source_id =
            sanitize_knowledge_identity(&hit.citation.reference.source_id);
        hit.citation.reference.document_id =
            sanitize_knowledge_identity(&hit.citation.reference.document_id);
        hit.citation.reference.chunk_id = hit
            .citation
            .reference
            .chunk_id
            .take()
            .map(|value| sanitize_knowledge_identity(&value));
        hit.citation.reference.uri = hit
            .citation
            .reference
            .uri
            .take()
            .map(|value| sanitize_knowledge_text(&value, KNOWLEDGE_LABEL_LIMIT));
        hit.citation.reference.content_digest = hit
            .citation
            .reference
            .content_digest
            .take()
            .map(|value| sanitize_knowledge_text(&value, KNOWLEDGE_LABEL_LIMIT));
        hit.citation.title = sanitize_knowledge_text(&hit.citation.title, KNOWLEDGE_LABEL_LIMIT);
        hit.excerpt = sanitize_knowledge_text(&hit.excerpt, KNOWLEDGE_EXCERPT_LIMIT);
        hit.updated_at = hit
            .updated_at
            .take()
            .map(|value| sanitize_knowledge_text(&value, KNOWLEDGE_LABEL_LIMIT));
        hit.metadata = hit
            .metadata
            .iter()
            .map(|(key, value)| {
                (
                    sanitize_knowledge_text(key, KNOWLEDGE_LABEL_LIMIT),
                    sanitize_knowledge_text(value, KNOWLEDGE_LABEL_LIMIT),
                )
            })
            .collect();
    }
    let diagnostics = &mut snapshot.diagnostics;
    diagnostics.state = sanitize_knowledge_text(&diagnostics.state, KNOWLEDGE_LABEL_LIMIT);
    diagnostics.reason_code =
        sanitize_knowledge_text(&diagnostics.reason_code, KNOWLEDGE_LABEL_LIMIT);
    diagnostics.latency_bucket =
        sanitize_knowledge_text(&diagnostics.latency_bucket, KNOWLEDGE_LABEL_LIMIT);
    for item in &mut diagnostics.backend_diagnostics {
        item.backend_id = sanitize_knowledge_identity(&item.backend_id);
        item.state = sanitize_knowledge_text(&item.state, KNOWLEDGE_LABEL_LIMIT);
        item.reason_code = sanitize_knowledge_text(&item.reason_code, KNOWLEDGE_LABEL_LIMIT);
        item.latency_bucket = sanitize_knowledge_text(&item.latency_bucket, KNOWLEDGE_LABEL_LIMIT);
    }
    snapshot
}

pub fn format_knowledge_list(snapshot: &client::KnowledgeListSnapshot) -> String {
    let snapshot = sanitize_knowledge_list(snapshot.clone());
    if snapshot.backends.is_empty() && snapshot.validation_errors.is_empty() {
        return "knowledge_backends: none configured\n".to_owned();
    }
    let mut lines = vec![format!("knowledge_backends: {}", snapshot.backends.len())];
    for backend in snapshot.backends {
        let validation = backend
            .source
            .as_ref()
            .map(|source| source.state.as_str())
            .unwrap_or("valid");
        let (state, checked_at) = backend
            .latest_check
            .as_ref()
            .map(|check| (check.state.as_str(), check.checked_at.as_str()))
            .unwrap_or(("not_checked", "none"));
        lines.push(format!(
            "- id={} enabled={} required={} prompt={} validation={} readiness={} checked_at={}",
            backend.backend_id,
            backend.enabled,
            backend.required,
            backend.prompt_retrieval,
            validation,
            state,
            checked_at
        ));
    }
    for error in snapshot.validation_errors {
        lines.push(format!(
            "- invalid backend={} reason={} message={}",
            error.backend_id.as_deref().unwrap_or("unknown"),
            error.reason_code,
            error.message
        ));
    }
    format!("{}\n", lines.join("\n"))
}

pub fn format_knowledge_inspect(snapshot: &client::KnowledgeBackendSnapshot) -> String {
    let backend = sanitize_knowledge_backend(snapshot.clone());
    let mut lines = vec![
        format!("backend_id: {}", backend.backend_id),
        format!("display_name: {}", backend.display_name),
        format!("adapter_kind: {}", backend.adapter_kind),
        format!(
            "policy: enabled={} required={} prompt={}",
            backend.enabled, backend.required, backend.prompt_retrieval
        ),
        format!("source_scope: {}", backend.source_scope),
        format!("location: {}", backend.location_label),
        format!(
            "permissions: network={} local_process={}",
            backend.allow_network, backend.allow_local_process
        ),
        format!(
            "capabilities: keyword={} vector={} hybrid={} metadata_filter={} fetch={} freshness={} citations={} max_query_bytes={} max_top_k={} max_result_count={} max_result_bytes={}",
            backend.capabilities.keyword,
            backend.capabilities.vector,
            backend.capabilities.hybrid,
            backend.capabilities.metadata_filter,
            backend.capabilities.fetch,
            backend.capabilities.freshness,
            backend.capabilities.citations,
            backend.capabilities.max_query_bytes,
            backend.capabilities.max_top_k,
            backend.capabilities.max_result_count,
            backend.capabilities.max_result_bytes
        ),
    ];
    if let Some(source) = backend.source {
        lines.push(format!(
            "source: scope={} label={} state={} reason={}",
            source.source_scope, source.source_label, source.state, source.reason_code
        ));
        lines.push(format!(
            "shadowed_sources: {}",
            if source.shadowed_sources.is_empty() {
                "none".to_owned()
            } else {
                source.shadowed_sources.join(",")
            }
        ));
    }
    if let Some(check) = backend.latest_check {
        lines.push(format!(
            "latest_check: state={} reason={} checked_at={}",
            check.state, check.reason_code, check.checked_at
        ));
    }
    format!("{}\n", lines.join("\n"))
}

pub fn format_knowledge_check(snapshot: &client::KnowledgeCheckSnapshot) -> String {
    let mut snapshot = snapshot.clone();
    sanitize_knowledge_check(&mut snapshot);
    format!(
        "backend_id: {}\nstate: {}\nreason: {}\ncounts: inspected={} readable={} failed={}\nlatency: {}\nchecked_at: {}\n",
        snapshot.backend_id,
        snapshot.state,
        snapshot.reason_code,
        snapshot.inspected_count,
        snapshot.readable_count,
        snapshot.failure_count,
        snapshot.latency_bucket,
        snapshot.checked_at
    )
}

pub fn format_knowledge_search(snapshot: &client::KnowledgeSearchSnapshot) -> String {
    let snapshot = sanitize_knowledge_search(snapshot.clone());
    let mut lines = vec![format!("knowledge_hits: {}", snapshot.hits.len())];
    for (index, hit) in snapshot.hits.iter().enumerate() {
        let reference = &hit.citation.reference;
        lines.push(format!(
            "{}. {} [backend={} source={} document={} chunk={}]",
            index + 1,
            hit.citation.title,
            reference.backend_id,
            reference.source_id,
            reference.document_id,
            reference.chunk_id.as_deref().unwrap_or("none")
        ));
        lines.push(format!("   excerpt: {}", hit.excerpt));
    }
    lines.push(format!(
        "diagnostics: state={} reason={} selected={} candidates={} degraded={} timeouts={} truncated={}",
        snapshot.diagnostics.state,
        snapshot.diagnostics.reason_code,
        snapshot.diagnostics.selected_hit_count,
        snapshot.diagnostics.candidate_count,
        snapshot.diagnostics.degraded_backend_count,
        snapshot.diagnostics.timeout_backend_count,
        snapshot.diagnostics.truncated
    ));
    format!("{}\n", lines.join("\n"))
}

fn format_knowledge_json<T: serde::Serialize>(snapshot: &T) -> Result<String> {
    crate::output::success_envelope(serde_json::to_value(snapshot)?)
}

pub fn format_knowledge_list_json(snapshot: &client::KnowledgeListSnapshot) -> Result<String> {
    format_knowledge_json(&sanitize_knowledge_list(snapshot.clone()))
}

pub fn format_knowledge_inspect_json(
    snapshot: &client::KnowledgeBackendSnapshot,
) -> Result<String> {
    format_knowledge_json(&sanitize_knowledge_backend(snapshot.clone()))
}

pub fn format_knowledge_check_json(snapshot: &client::KnowledgeCheckSnapshot) -> Result<String> {
    let mut snapshot = snapshot.clone();
    sanitize_knowledge_check(&mut snapshot);
    format_knowledge_json(&snapshot)
}

pub fn format_knowledge_search_json(snapshot: &client::KnowledgeSearchSnapshot) -> Result<String> {
    format_knowledge_json(&sanitize_knowledge_search(snapshot.clone()))
}

pub fn format_follow_up_explanation(follow_up_task_id: &str, explanation: &str) -> String {
    format!("follow_up_task_id: {follow_up_task_id}\nexplanation: {explanation}\n")
}

pub fn format_draft_follow_up_resume(snapshot: &client::DraftFollowUpResumeSnapshot) -> String {
    format!(
        concat!(
            "follow_up_task_id: {follow_up_task_id}\n",
            "goal_id: {goal_id}\n",
            "source_session_id: {source_session_id}\n",
            "draft_status: {status}\n",
            "autonomy_decision_kind: {autonomy_decision_kind}\n",
            "draft_task_id: {draft_task_id}\n",
            "blocked_reason: {blocked_reason}\n",
            "delegation_scope_id: {delegation_scope_id}\n",
            "channel_adapter_id: {channel_adapter_id}\n",
            "external_thread_id: {external_thread_id}\n",
            "source_channel_message_id: {source_channel_message_id}\n",
            "trigger_evidence: {trigger_evidence}\n"
        ),
        follow_up_task_id = snapshot.follow_up_task_id,
        goal_id = snapshot.goal_id,
        source_session_id = snapshot.source_session_id,
        status = snapshot.status,
        autonomy_decision_kind = snapshot.autonomy_decision_kind,
        draft_task_id = snapshot.draft_task_id,
        blocked_reason = snapshot.blocked_reason,
        delegation_scope_id = snapshot.delegation_scope_id,
        channel_adapter_id = snapshot.channel_adapter_id,
        external_thread_id = snapshot.external_thread_id,
        source_channel_message_id = snapshot.source_channel_message_id,
        trigger_evidence = snapshot.trigger_evidence,
    )
}

pub fn format_mcp_server_list(servers: &[client::McpServerOperatorSnapshot]) -> String {
    let mut lines = vec!["server  transport  enabled  state  reason  latest_check".to_owned()];
    for server in servers {
        let latest_check = server
            .latest_check
            .as_ref()
            .map(|check| check.reason_code.as_str())
            .filter(|reason| !reason.is_empty())
            .unwrap_or("none");
        lines.push(format!(
            "{}  {}  {}  {}  {}  {}",
            server.server_id,
            empty_as_none(&server.transport),
            server.enabled,
            server.runtime_state,
            empty_as_none(&server.reason_code),
            latest_check
        ));
    }
    lines.join("\n") + "\n"
}

pub fn format_mcp_server_inspect(server: &client::McpServerOperatorSnapshot) -> String {
    let latest_check = server
        .latest_check
        .as_ref()
        .map(format_mcp_check_compact)
        .unwrap_or_else(|| "none".to_owned());
    format!(
        concat!(
            "MCP Server:\n",
            "  id: {id}\n",
            "  display_name: {display_name}\n",
            "  enabled: {enabled}\n",
            "  transport: {transport}\n",
            "  endpoint: {endpoint}\n",
            "  network: {network}\n",
            "  tls: {tls}\n",
            "  state: {state}\n",
            "  reason: {reason}\n",
            "  catalog_digest: {catalog_digest}\n",
            "  trust: {trust}\n",
            "  operator_attest_read_only: {operator_attest_read_only}\n",
            "  read_only_source: {read_only_source}\n",
            "  runtime: {runtime}\n",
            "  credential refs: {credential_refs}\n",
            "  grant_status: {grant_status}\n",
            "  active_mutation_grants: {active_mutation_grants}\n",
            "  mutation_scope: {mutation_scope}\n",
            "  descriptor_hint_conflicts: {descriptor_hint_conflicts}\n",
            "  latest check: {latest_check}\n",
            "  authorization: {authorization}\n",
            "  next action: {next_action}\n"
        ),
        id = server.server_id,
        display_name = server.display_name,
        enabled = server.enabled,
        transport = server.transport,
        endpoint = empty_as_none(&server.endpoint_summary),
        network = empty_as_none(&server.network_egress_posture),
        tls = empty_as_none(&server.tls_policy),
        state = server.runtime_state,
        reason = empty_as_none(&server.reason_code),
        catalog_digest = empty_as_none(&server.catalog_digest),
        trust = empty_as_none(&server.trust_state),
        operator_attest_read_only = server.operator_attest_read_only,
        read_only_source = empty_as_none(&server.read_only_source),
        runtime = format_runtime_evidence_fields(
            &server.runtime_kind,
            &server.runtime_source,
            &server.runtime_resolution_state,
            &server.runtime_version,
            &server.runtime_path_label,
            &server.runtime_reason_code,
        ),
        credential_refs = join_or_none(&server.credential_refs),
        grant_status = optional_as_none(server.grant_status.as_deref()),
        active_mutation_grants = server.active_mutation_grant_count,
        mutation_scope = optional_as_none(server.mutation_scope.as_deref()),
        descriptor_hint_conflicts = join_or_none(&server.descriptor_hint_conflicts),
        latest_check = latest_check,
        authorization = format_mcp_authorization_projection(server),
        next_action = empty_as_none(&server.next_action),
    )
}

pub fn format_mcp_check_evidence(evidence: &client::McpServerCheckEvidenceSnapshot) -> String {
    format!(
        concat!(
            "MCP Check:\n",
            "  server: {server}\n",
            "  state: {state}\n",
            "  reason: {reason}\n",
            "  message: {message}\n",
            "  transport: {transport}\n",
            "  endpoint: {endpoint}\n",
            "  network: {network}\n",
            "  tls: {tls}\n",
            "  response_bound: {response_bound}\n",
            "  transport_error: {transport_error}\n",
            "  runtime: {runtime}\n",
            "  credential refs: {credential_refs}\n",
            "  grant_status: {grant_status}\n",
            "  active_mutation_grants: {active_mutation_grants}\n",
            "  mutation_scope: {mutation_scope}\n",
            "  descriptor_hint_conflicts: {descriptor_hint_conflicts}\n",
            "  startup: {startup}\n",
            "  tools: {tools}\n",
            "  resources: {resources}\n",
            "  degraded_tools: {degraded_tools}\n",
            "  degraded_resources: {degraded_resources}\n",
            "  checked_at: {checked_at}\n"
        ),
        server = evidence.server_id,
        state = evidence.runtime_state,
        reason = empty_as_none(&evidence.reason_code),
        message = empty_as_none(&evidence.message),
        transport = empty_as_none(&evidence.transport),
        endpoint = empty_as_none(&evidence.endpoint_summary),
        network = empty_as_none(&evidence.network_egress_posture),
        tls = empty_as_none(&evidence.tls_policy),
        response_bound = evidence.response_byte_bound,
        transport_error = empty_as_none(&evidence.transport_error_category),
        runtime = format_runtime_evidence_fields(
            &evidence.runtime_kind,
            &evidence.runtime_source,
            &evidence.runtime_resolution_state,
            &evidence.runtime_version,
            &evidence.runtime_path_label,
            &evidence.runtime_reason_code,
        ),
        credential_refs = join_or_none(&evidence.credential_refs),
        grant_status = optional_as_none(evidence.grant_status.as_deref()),
        active_mutation_grants = evidence.active_mutation_grant_count,
        mutation_scope = optional_as_none(evidence.mutation_scope.as_deref()),
        descriptor_hint_conflicts = join_or_none(&evidence.descriptor_hint_conflicts),
        startup = empty_as_none(&evidence.startup_result),
        tools = evidence.tool_count,
        resources = evidence.resource_count,
        degraded_tools = evidence.degraded_tool_count,
        degraded_resources = evidence.degraded_resource_count,
        checked_at = empty_as_none(&evidence.checked_at),
    )
}

pub fn format_mcp_registry_apply(snapshot: &client::McpRegistryApplySnapshot) -> String {
    format!(
        "state: {}\nreason_code: {}\nconfig_revision: {}\nnext_action: {}\nredaction_marker: {}",
        snapshot.state,
        snapshot.reason_code,
        snapshot.config_revision.as_deref().unwrap_or_default(),
        snapshot.next_action,
        snapshot.redaction_marker,
    )
}

pub fn format_mcp_mutation_approval(snapshot: &client::ApprovalRequestSnapshot) -> String {
    let action = serde_json::from_str::<serde_json::Value>(&snapshot.requested_action)
        .unwrap_or(serde_json::Value::Null);
    let tool_name = action
        .get("tool_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let binding_digest = action
        .get("mcp_approval_binding_digest")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let preview = action
        .get("mcp_preview_summary_json")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("REDACTED");
    format!(
        "approval_request_id: {}\nstate: {}\ntool_name: {}\nbinding_digest: {}\npreview: {}\nsandbox: {}\nrisk: {}",
        snapshot.approval_request_id,
        snapshot.approval_state,
        tool_name,
        binding_digest,
        preview,
        snapshot.sandbox_profile_name,
        snapshot.risk_reason,
    )
}

fn format_mcp_authorization_projection(server: &client::McpServerOperatorSnapshot) -> String {
    match server.authorization_state.as_deref() {
        Some(state) => format!(
            "state:{} reason:{} expiry:{}",
            state,
            server
                .authorization_reason_code
                .as_deref()
                .unwrap_or("none"),
            server.authorization_expiry.as_deref().unwrap_or("none"),
        ),
        None => "none".to_owned(),
    }
}

pub fn format_mcp_authorization_start(
    authorization: &client::McpServerAuthorizationStartSnapshot,
) -> String {
    format!(
        concat!(
            "MCP Authorization:\n",
            "  server: {server}\n",
            "  grant: {grant}\n",
            "{pkce_fields}",
            "  verification URI: {verification_uri}\n",
            "  user code: {user_code}\n",
            "  expires at: {expires_at}\n",
            "  poll interval: {poll_interval}s\n",
            "  job: {job_id}\n",
            "  state: {state}\n",
            "  reason: {reason}\n"
        ),
        server = authorization.server_id,
        grant = empty_or(&authorization.grant_type, "device_authorization"),
        pkce_fields = format_pkce_authorization_start_fields(authorization),
        verification_uri = authorization.verification_uri,
        user_code = authorization.user_code,
        expires_at = authorization.expires_at,
        poll_interval = authorization.poll_interval_secs,
        job_id = authorization.job_id,
        state = authorization.state,
        reason = authorization.reason_code,
    )
}

pub fn format_mcp_authorization_status(authorization: &client::McpAuthorizationSnapshot) -> String {
    format!(
        concat!(
            "MCP Authorization:\n",
            "  server: {server}\n",
            "  grant: {grant}\n",
            "  state: {state}\n",
            "  reason: {reason}\n",
            "  job: {job_id}\n",
            "  job state: {job_state}\n",
            "  binding: {binding}\n",
            "  next action: {next_action}\n"
        ),
        server = authorization.server_id,
        grant = empty_or(&authorization.grant_type, "device_authorization"),
        state = authorization.state,
        reason = authorization.reason_code,
        job_id = authorization.job_id,
        job_state = authorization.job_state,
        binding = empty_as_none(&authorization.binding_digest),
        next_action = authorization.next_action,
    )
}

fn format_pkce_authorization_start_fields(
    authorization: &client::McpServerAuthorizationStartSnapshot,
) -> String {
    if authorization.grant_type != "authorization_code_pkce" {
        return String::new();
    }
    format!(
        "  authorization URL: {}\n  redirect URI: {}\n  callback: {}\n  binding: {}\n",
        authorization.authorization_url,
        authorization.redirect_uri,
        authorization.callback_address,
        empty_as_none(&authorization.binding_digest)
    )
}

fn format_runtime_evidence_fields(
    runtime_kind: &str,
    runtime_source: &str,
    runtime_state: &str,
    runtime_version: &str,
    runtime_path_label: &str,
    runtime_reason_code: &str,
) -> String {
    if runtime_kind.is_empty()
        && runtime_source.is_empty()
        && runtime_state.is_empty()
        && runtime_version.is_empty()
        && runtime_path_label.is_empty()
        && runtime_reason_code.is_empty()
    {
        return "none".to_owned();
    }
    format!(
        "kind={} source={} state={} version={} path_label={} reason={}",
        empty_as_none(runtime_kind),
        empty_as_none(runtime_source),
        empty_as_none(runtime_state),
        empty_as_none(runtime_version),
        empty_as_none(runtime_path_label),
        empty_as_none(runtime_reason_code)
    )
}

pub fn format_remote_registry_list(
    registries: &[client::RemoteRegistrySourceOperatorSnapshot],
) -> String {
    let mut lines =
        vec!["registry  enabled  transport  latest  entries  blocked  redaction".to_owned()];
    for registry in registries {
        lines.push(format!(
            "{}  {}  {}  {}  {}  {}  {}",
            registry.registry_id,
            registry.enabled,
            empty_as_none(&registry.transport),
            registry
                .latest_refresh_reason_code
                .as_deref()
                .unwrap_or("none"),
            registry.latest_refresh_entry_count,
            registry.latest_refresh_blocked_entry_count,
            empty_as_none(&registry.redaction_marker)
        ));
    }
    lines.join("\n") + "\n"
}

pub fn format_remote_registry_inspect(
    registry: &client::RemoteRegistrySourceOperatorSnapshot,
) -> String {
    format!(
        concat!(
            "Remote Registry:\n",
            "  id: {id}\n",
            "  display_name: {display_name}\n",
            "  enabled: {enabled}\n",
            "  transport: {transport}\n",
            "  index: {index}\n",
            "  trust: {trust}\n",
            "  credential: {credential}\n",
            "  latest: {latest}\n",
            "  entries: {entries}\n",
            "  blocked: {blocked}\n",
            "  redaction: {redaction}\n",
            "  next action: {next_action}\n"
        ),
        id = registry.registry_id,
        display_name = registry.display_name,
        enabled = registry.enabled,
        transport = registry.transport,
        index = registry.index_url_summary,
        trust = registry.trust_policy_ref.as_deref().unwrap_or("none"),
        credential = registry.credential_ref.as_deref().unwrap_or("none"),
        latest = registry
            .latest_refresh_reason_code
            .as_deref()
            .unwrap_or("none"),
        entries = registry.latest_refresh_entry_count,
        blocked = registry.latest_refresh_blocked_entry_count,
        redaction = empty_as_none(&registry.redaction_marker),
        next_action = registry.next_action.as_deref().unwrap_or("none"),
    )
}

pub fn format_remote_registry_refresh(refresh: &client::RemoteRegistryRefreshSnapshot) -> String {
    format!(
        "registry: {}\nreason: {}\nentries: {}\nblocked: {}\ndegraded: {}\nredaction: {}\n",
        refresh.registry_id,
        refresh.reason_code,
        refresh.entry_count,
        refresh.blocked_entry_count,
        refresh.degraded_entry_count,
        empty_as_none(&refresh.redaction_marker)
    )
}

pub fn format_remote_catalog_entries(
    entries: &[client::RemoteCatalogEntryOperatorSnapshot],
) -> String {
    let mut lines = vec!["entry  kind  state  publisher  version  reason  redaction".to_owned()];
    for entry in entries {
        lines.push(format!(
            "{}  {}  {}  {}  {}  {}  {}",
            entry.entry_id,
            entry.kind,
            entry.state,
            entry.publisher,
            entry.version,
            entry.reason_code,
            entry.redaction_marker
        ));
    }
    lines.join("\n") + "\n"
}

pub fn format_remote_catalog_entry_inspect(
    entry: &client::RemoteCatalogEntryOperatorSnapshot,
) -> String {
    format!(
        concat!(
            "Remote Catalog Entry:\n",
            "  registry: {registry}\n",
            "  entry: {entry}\n",
            "  kind: {kind}\n",
            "  state: {state}\n",
            "  name: {name}\n",
            "  publisher: {publisher}\n",
            "  version: {version}\n",
            "  digest: {digest_algorithm}:{digest}\n",
            "  license: {license}\n",
            "  credentials: {credentials}\n",
            "  transports: {transports}\n",
            "  sandbox: {sandbox}\n",
            "  approval: {approval}\n",
            "  budget: {budget}\n",
            "  warnings: {warnings}\n",
            "  redaction: {redaction}\n"
        ),
        registry = entry.registry_id,
        entry = entry.entry_id,
        kind = entry.kind,
        state = entry.state,
        name = entry.name,
        publisher = entry.publisher,
        version = entry.version,
        digest_algorithm = entry.digest_algorithm,
        digest = entry.digest,
        license = entry.license,
        credentials = join_or_none(&entry.required_credentials),
        transports = join_or_none(&entry.required_transports),
        sandbox = empty_as_none(&entry.sandbox_projection),
        approval = empty_as_none(&entry.approval_projection),
        budget = empty_as_none(&entry.budget_projection),
        warnings = join_or_none(&entry.compatibility_warnings),
        redaction = empty_as_none(&entry.redaction_marker),
    )
}

pub fn format_remote_registry_install_review(
    review: &client::RemoteRegistryInstallReviewSnapshot,
) -> String {
    format!(
        concat!(
            "Remote Registry Review:\n",
            "  review: {review}\n",
            "  registry: {registry}\n",
            "  entry: {entry}\n",
            "  name: {name}\n",
            "  decision: {decision}\n",
            "  target: {target}\n",
            "  target_summary: {target_summary}\n",
            "  stageable: {stageable}\n",
            "  credentials: {credentials}\n",
            "  transports: {transports}\n",
            "  sandbox: {sandbox}\n",
            "  approval: {approval}\n",
            "  budget: {budget}\n",
            "  redaction: {redaction}\n"
        ),
        review = review.review_id,
        registry = review.registry_id,
        entry = review.entry_id,
        name = review.entry_name,
        decision = review.decision,
        target = review.target_kind,
        target_summary = review.target_summary,
        stageable = review.stageable,
        credentials = join_or_none(&review.required_credentials),
        transports = join_or_none(&review.required_transports),
        sandbox = empty_as_none(&review.sandbox_projection),
        approval = empty_as_none(&review.approval_projection),
        budget = empty_as_none(&review.budget_projection),
        redaction = empty_as_none(&review.redaction_marker),
    )
}

pub fn format_remote_registry_staged_proposals(
    proposals: &[client::RemoteRegistryStagedProposalSnapshot],
) -> String {
    let mut lines = vec!["proposal  registry  entry  target  state  redaction".to_owned()];
    for proposal in proposals {
        lines.push(format!(
            "{}  {}  {}  {}  {}  {}",
            proposal.proposal_id,
            proposal.registry_id,
            proposal.entry_id,
            proposal.target_kind,
            proposal.state,
            proposal.redaction_marker
        ));
    }
    lines.join("\n") + "\n"
}

pub fn format_executable_source_lifecycle(
    source: &client::ExecutableSourceLifecycleSnapshot,
) -> String {
    let latest = source
        .latest_transition
        .as_ref()
        .map(|transition| {
            if transition.reason_code.is_empty() {
                transition.action.clone()
            } else {
                transition.reason_code.clone()
            }
        })
        .unwrap_or_else(|| "none".to_owned());
    format!(
        concat!(
            "Executable Source:\n",
            "  source: {source_kind}/{source_id}\n",
            "  state: {state}\n",
            "  recoverable: {recoverable}\n",
            "  rollback: {rollback}\n",
            "  latest transition: {latest}\n",
            "  next action: {next_action}\n"
        ),
        source_kind = source.source_kind,
        source_id = source.source_id,
        state = source.state,
        recoverable = source.recoverable,
        rollback = empty_as_none(&source.rollback_posture),
        latest = latest,
        next_action = empty_as_none(&source.next_action),
    )
}

fn format_mcp_check_compact(evidence: &client::McpServerCheckEvidenceSnapshot) -> String {
    format!(
        "tools={} resources={} startup={}",
        evidence.tool_count,
        evidence.resource_count,
        empty_as_none(&evidence.startup_result)
    )
}

fn empty_as_none(value: &str) -> &str {
    if value.is_empty() {
        "none"
    } else {
        value
    }
}

fn optional_as_none(value: Option<&str>) -> &str {
    value.map(empty_as_none).unwrap_or("none")
}

fn empty_or<'a>(value: &'a str, fallback: &'static str) -> &'a str {
    if value.is_empty() {
        fallback
    } else {
        value
    }
}

fn join_or_none(values: &[String]) -> String {
    if values.is_empty() {
        "none".to_owned()
    } else {
        values.join(",")
    }
}

pub fn format_skill_catalog_list(snapshot: &client::SkillCatalogProjectionSnapshot) -> String {
    snapshot
        .entries
        .iter()
        .map(|entry| {
            format!(
                "skill: {}\n  display_name: {}\n  availability: {}\n  reasons: {}\n  next_action: {}\n  source: {}/{}\n  format: {}\n  scan_verdict: {}\n  lifecycle: registry={} active={} rollback={} readiness={}\n  summary: {}",
                entry.identity.stable_name,
                entry.display_name,
                entry.availability.as_str(),
                entry
                    .reason_codes
                    .iter()
                    .map(|reason| reason.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
                entry.next_action.as_str(),
                entry.identity.source_kind.as_str(),
                entry.identity.root_label,
                entry.format.as_str(),
                entry.scan_verdict.as_str(),
                entry.lifecycle.has_registry_entry,
                entry.lifecycle.has_active_version,
                entry.lifecycle.rollback_available,
                entry.lifecycle.readiness_posture,
                entry.human_summary,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_skill_catalog_explain(snapshot: &client::SkillCatalogExplainSnapshot) -> String {
    let entry = &snapshot.entry;
    let mut out = format!(
        "skill: {}\ngenerated_at: {}\nworkspace_id: {}\ndisplay_name: {}\ndescription: {}\navailability: {}\nreasons: {}\nnext_action: {}\nsource: {}/{}\nformat: {}\nruntime_state: {}\nscan_verdict: {}\nlifecycle: registry={} active={} rollback={} readiness={}\ndiagnostics: posture={} issues={} severity={}\nreadiness: posture={} missing_kinds={} missing_names={}\neffectiveness: posture={} usage={} success={} failure={}\nsummary: {}\nshadowed_sources: {}\n",
        entry.identity.stable_name,
        snapshot.generated_at,
        snapshot.scope.workspace_id,
        entry.display_name,
        entry.description,
        entry.availability.as_str(),
        entry
            .reason_codes
            .iter()
            .map(|reason| reason.as_str())
            .collect::<Vec<_>>()
            .join(","),
        entry.next_action.as_str(),
        entry.identity.source_kind.as_str(),
        entry.identity.root_label,
        entry.format.as_str(),
        entry.runtime_state,
        entry.scan_verdict.as_str(),
        entry.lifecycle.has_registry_entry,
        entry.lifecycle.has_active_version,
        entry.lifecycle.rollback_available,
        entry.lifecycle.readiness_posture,
        entry.diagnostics.posture,
        entry.diagnostics.issue_count,
        entry.diagnostics.highest_severity.as_deref().unwrap_or(""),
        entry.readiness.posture,
        entry.readiness.missing_requirement_kinds.join(","),
        entry.readiness.missing_requirement_names.join(","),
        entry.effectiveness.posture,
        entry.effectiveness.usage_count,
        entry.effectiveness.success_count,
        entry.effectiveness.failure_count,
        entry.human_summary,
        entry
            .shadowed_sources
            .iter()
            .map(|source| format!("{}/{}", source.source_kind.as_str(), source.root_label))
            .collect::<Vec<_>>()
            .join(","),
    );
    if let Some(feedback) = &entry.effectiveness.feedback {
        out.push_str("effectiveness_feedback:\n");
        out.push_str(&crate::format_skill_effectiveness_feedback(feedback));
    }
    out
}

pub fn format_skill_daily_plan(snapshot: &client::SkillDailyPlanSnapshot) -> String {
    let mut out = format!(
        "mode: {}\ncatalog_generated_at: {}\ngenerated_at: {}\nsummary: {}\n",
        snapshot.mode.as_str(),
        snapshot.catalog_generated_at,
        snapshot.generated_at,
        snapshot.human_summary,
    );
    for name in &snapshot.active_skill_names {
        out.push_str(&format!("active_skill: {name}\n"));
    }
    for name in &snapshot.unknown_active_skill_names {
        out.push_str(&format!("unknown_active_skill: {name}\n"));
    }
    for item in &snapshot.items {
        out.push_str(&format!(
            "skill: {}\ndisplay_name: {}\navailability: {}\n",
            item.stable_name,
            item.display_name,
            item.availability.as_str(),
        ));
        if let Some(posture) = &item.recommendation_posture {
            out.push_str(&format!("recommendation_posture: {}\n", posture.as_str()));
        }
        if let Some(score) = item.recommendation_score {
            out.push_str(&format!("score: {score}\n"));
        }
        if let Some(feedback) = &item.effectiveness {
            out.push_str("effectiveness_feedback:\n");
            out.push_str(&crate::format_skill_effectiveness_feedback(feedback));
        }
        for reason in &item.reason_codes {
            out.push_str(&format!("reason: {}\n", reason.as_str()));
        }
        out.push_str(&format!("next_action: {}\n", item.next_action.as_str()));
        if let Some(hint) = &item.command_hint {
            out.push_str(&format!("command_hint: {hint} [display only]\n"));
        }
        out.push_str(&format!(
            "requires_confirmation: {}\nis_directly_usable: {}\nitem_summary: {}\n",
            item.requires_confirmation, item.is_directly_usable, item.human_summary,
        ));
    }
    if let Some(next_action) = &snapshot.next_action {
        out.push_str(&format!("plan_next_action: {}\n", next_action.as_str()));
    }
    out
}

pub fn format_skill_daily_plan_json(
    snapshot: &client::SkillDailyPlanSnapshot,
) -> anyhow::Result<String> {
    let mut value = serde_json::to_value(snapshot)?;
    crate::strip_skill_feedback_evidence_identifiers(&mut value);
    crate::output::success_envelope(value)
}

pub fn format_memory_importance_records(records: &[client::MemoryImportanceSnapshot]) -> String {
    if records.is_empty() {
        return "memory importance: none\n".to_owned();
    }
    let mut lines = vec!["memory importance:".to_owned()];
    for record in records {
        lines.push(format!(
            "{} tag={} signal={} source={} state={} updated_at={} note={}",
            record.memory_id,
            record.tag,
            record.signal,
            record.source,
            record.review_state,
            record.updated_at,
            record.operator_note.as_deref().unwrap_or("")
        ));
    }
    lines.join("\n") + "\n"
}

pub fn format_memory_quality_snapshot(snapshot: &client::MemoryQualitySnapshot) -> String {
    let mut lines = vec![format!(
        "memory quality: workspace={} active={} archived={} deposition_pending={} deposition_accepted={} deposition_skipped={} deposition_rejected={} committed_importance={} skipped_deposition_rate={} recall_zero_match_rate={} recall_degraded_rate={} recall_keyword_fallback_rate={} recall_high_confidence_rate={} vector_candidate_readiness={}",
        snapshot.workspace_id,
        snapshot.active_memory_count,
        snapshot.archived_memory_count,
        snapshot.deposition_pending_count,
        snapshot.deposition_accepted_count,
        snapshot.deposition_skipped_count,
        snapshot.deposition_rejected_count,
        snapshot.committed_importance_count,
        format_basis_points(snapshot.skipped_deposition_rate_basis_points),
        format_basis_points(snapshot.recall_zero_match_rate_basis_points),
        format_basis_points(snapshot.recall_degraded_rate_basis_points),
        format_basis_points(snapshot.recall_keyword_fallback_rate_basis_points),
        format_basis_points(snapshot.recall_high_confidence_rate_basis_points),
        snapshot.vector_candidate_readiness,
    )];
    if !snapshot.advisory_notes.is_empty() {
        lines.push(format!(
            "advisory_notes: {}",
            snapshot.advisory_notes.join("; ")
        ));
    }
    if let Some(reason) = snapshot.degraded_reason.as_deref() {
        lines.push(format!("degraded_reason: {reason}"));
    }
    lines.join("\n") + "\n"
}

fn format_basis_points(value: u32) -> String {
    format!("{}.{:02}%", value / 100, value % 100)
}

pub fn format_memory_recall_on_demand(snapshot: &client::MemoryRecallOnDemandSnapshot) -> String {
    format_memory_recall_on_demand_with_options(snapshot, false)
}

pub fn format_memory_recall_on_demand_with_options(
    snapshot: &client::MemoryRecallOnDemandSnapshot,
    verbose_breakdown: bool,
) -> String {
    let citations = if snapshot.citations.is_empty() {
        "none".to_owned()
    } else {
        format_memory_recall_citations(&snapshot.citations)
    };
    let mut rendered = format!(
        "state: {}\nreason: {}\nsummary: {}\nrendered_chars: {}\ncitations: {}\n",
        snapshot.state,
        snapshot.reason,
        snapshot.summary.as_deref().unwrap_or(""),
        snapshot.rendered_chars,
        citations,
    );
    if verbose_breakdown {
        rendered.push_str(&format!(
            "path: {}\ncandidates: {}\nscored: {}\npost_min_score: {}\nselected: {}\nzero_match: {}\ndegraded_reason: {}\ntop_result_breakdown: {}\n",
            snapshot.adapter_path,
            snapshot.candidate_count,
            snapshot.scored_count,
            snapshot.post_min_score_count,
            snapshot.selected_count,
            snapshot.zero_match_bucket.as_deref().unwrap_or(""),
            snapshot.degraded_reason.as_deref().unwrap_or(""),
            snapshot.top_result_breakdown.as_deref().unwrap_or(""),
        ));
    }
    rendered
}

pub(crate) fn is_terminal_prompt_event(event: &client::RuntimeEventSnapshot) -> bool {
    match event.event_type.as_str() {
        "AssistantTurnCompleted"
        | "AssistantTurnFailed"
        | "AssistantTurnInterrupted"
        | "ApprovalRequired" => true,
        "TaskStateChanged" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .and_then(|value| {
                value
                    .get("to_state")
                    .and_then(|state| state.as_str())
                    .map(str::to_owned)
            })
            .map(|state| matches!(state.as_str(), "COMPLETED" | "FAILED" | "CANCELED"))
            .unwrap_or(false),
        _ => false,
    }
}

pub(crate) fn status_json_value(snapshot: client::ControlPlaneStatusSnapshot) -> serde_json::Value {
    serde_json::json!({
        "service": {
            "name": snapshot.service_name,
            "status": snapshot.status
        },
        "runtime": {
            "crate_version": snapshot.crate_version,
            "protocol_version": snapshot.protocol_version,
            "phase": snapshot.phase
        },
        "providers": {
            "session_store_ready": snapshot.session_store_ready,
            "supported_rpcs": snapshot.supported_rpcs
        }
    })
}

pub(crate) fn tasks_json_value(tasks: Vec<client::TaskSnapshot>) -> serde_json::Value {
    serde_json::json!({
        "tasks": tasks.into_iter().map(|task| {
            serde_json::json!({
                "task_id": task.task_id,
                "session_id": task.session_id,
                "workspace_id": task.workspace_id,
                "lifecycle_state": task.lifecycle_state,
                "input_text": task.input_text,
                "task_event_count": task.task_event_count,
                "last_event_type": task.last_event_type,
                "latest_approval_request_id": task.latest_approval_request_id,
                "latest_approval_request_state": task.latest_approval_request_state,
                "latest_background_job_id": task.latest_background_job_id,
                "latest_background_job_state": task.latest_background_job_state
            })
        }).collect::<Vec<_>>()
    })
}

pub(crate) fn transcript_json_value(
    snapshot: client::SessionTranscriptSnapshot,
) -> serde_json::Value {
    serde_json::json!({
        "session_id": snapshot.session_id,
        "runtime_event_count": snapshot.runtime_event_count,
        "last_event_type": snapshot.last_event_type,
        "messages": snapshot.items.into_iter().map(|item| {
            serde_json::json!({
                "sequence_no": item.sequence_no,
                "role": item.role,
                "text": item.text,
                "source_event_type": item.source_event_type,
                "recorded_at": item.recorded_at
            })
        }).collect::<Vec<_>>()
    })
}

fn runtime_events_json(events: Vec<client::RuntimeEventSnapshot>) -> Vec<serde_json::Value> {
    events
        .into_iter()
        .map(|event| {
            let summary = runtime_event_json_summary(&event);
            serde_json::json!({
                "session_id": event.session_id,
                "sequence_no": event.sequence_no,
                "event_type": event.event_type,
                "summary": summary,
                "recorded_at": event.recorded_at,
                "requested_after_sequence_no": event.requested_after_sequence_no,
                "latest_sequence_no": event.latest_sequence_no,
                "replay_kind": event.replay_kind,
                "stream_terminal": event.stream_terminal
            })
        })
        .collect()
}

pub fn session_diagnostics_json_value(
    mut snapshot: client::SessionDiagnosticsSnapshot,
) -> serde_json::Value {
    if let Some(semantic) = snapshot
        .context_control_evidence_v2
        .as_mut()
        .and_then(|evidence| evidence.frontier.as_mut())
        .and_then(|frontier| frontier.semantic_fold.as_mut())
    {
        semantic.evaluation = semantic_output_label(&semantic.evaluation).to_owned();
        semantic.mode = semantic_output_label(&semantic.mode).to_owned();
        semantic.attempt_state = semantic_output_label(&semantic.attempt_state).to_owned();
        semantic.fallback_reason = semantic
            .fallback_reason
            .as_deref()
            .map(semantic_output_label)
            .map(str::to_owned);
        semantic.outbound_policy_decision = semantic
            .outbound_policy_decision
            .as_deref()
            .map(semantic_output_label)
            .map(str::to_owned);
        semantic.outbound_data_classes = semantic
            .outbound_data_classes
            .iter()
            .map(|value| semantic_output_label(value).to_owned())
            .collect();
        semantic.cost_state = semantic_output_label(&semantic.cost_state).to_owned();
        semantic.outbound_digest_sha256 = semantic
            .outbound_digest_sha256
            .take()
            .filter(|digest| {
                digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
            .map(|digest| digest.to_ascii_lowercase());
    }
    let context_evidence_v2 = snapshot
        .context_control_evidence_v2
        .as_ref()
        .and_then(|evidence| serde_json::to_value(evidence).ok())
        .unwrap_or(serde_json::Value::Null);
    serde_json::json!({
        "session_id": snapshot.session.session_id,
        "diagnostics": {
            "session": {
                "lifecycle_state": snapshot.session.lifecycle_state,
                "workspace_id": snapshot.session.workspace_id,
                "runtime_event_count": snapshot.session.runtime_event_count,
                "last_event_type": snapshot.session.last_event_type
            },
            "latest_task_id": snapshot.latest_task.as_ref().map(|task| task.task_id.clone()),
            "latest_approval_request_id": snapshot.latest_approval.as_ref().map(|approval| approval.approval_request_id.clone()),
            "latest_background_job_id": snapshot.latest_background_job.as_ref().map(|job| job.background_job_id.clone()),
            "budget_usage": {
                "consumed_tool_units": snapshot.budget_usage.consumed_tool_units,
                "max_tool_units": snapshot.budget_usage.max_tool_units
            },
            "context": {
                "latest_context_pressure_state": snapshot.latest_context_pressure_state,
                "latest_context_used_units": snapshot.latest_context_used_units,
                "latest_context_max_units": snapshot.latest_context_max_units
            },
            "provider": {
                "active_provider": snapshot.active_provider,
                "active_model": snapshot.active_model,
                "latest_provider_error_category": snapshot.latest_provider_error_category,
                "latest_provider_error_message": snapshot.latest_provider_error_message
            },
            "context_evidence_v2": context_evidence_v2,
            "context_evidence_authority_source": snapshot.context_evidence_authority_source,
            "context_evidence_conflict_count": snapshot.context_evidence_conflict_count,
            "context_evidence_degraded_reason": snapshot.context_evidence_degraded_reason
        },
        "events": runtime_events_json(snapshot.runtime_events)
    })
}

pub(crate) fn task_diagnostics_json_value(
    snapshot: client::TaskDiagnosticsSnapshot,
) -> serde_json::Value {
    serde_json::json!({
        "task_id": snapshot.task.task_id,
        "lifecycle": {
            "session_id": snapshot.task.session_id,
            "workspace_id": snapshot.task.workspace_id,
            "lifecycle_state": snapshot.task.lifecycle_state,
            "input_text": snapshot.task.input_text,
            "task_event_count": snapshot.task.task_event_count,
            "last_event_type": snapshot.task.last_event_type,
            "latest_approval_request_id": snapshot.task.latest_approval_request_id,
            "latest_approval_request_state": snapshot.task.latest_approval_request_state,
            "latest_background_job_id": snapshot.task.latest_background_job_id,
            "latest_background_job_state": snapshot.task.latest_background_job_state
        },
        "events": snapshot.task_events.into_iter().map(|event| {
            let summary = task_event_json_summary(&event);
            serde_json::json!({
                "task_id": event.task_id,
                "sequence_no": event.sequence_no,
                "event_type": event.event_type,
                "summary": summary,
                "recorded_at": event.recorded_at
            })
        }).collect::<Vec<_>>(),
        "diagnostics": {
            "latest_approval_request_id": snapshot.latest_approval.as_ref().map(|approval| approval.approval_request_id.clone()),
            "latest_background_job_count": snapshot.background_jobs.len(),
            "tool_call_count": snapshot.tool_calls.len(),
            "latest_failure_chain": snapshot.latest_failure_chain,
            "latest_stuck_reason": snapshot.latest_stuck_reason,
            "latest_recovery_path": snapshot.latest_recovery_path,
            "latest_replay_rebuild_source": snapshot.latest_replay_rebuild_source
        }
    })
}

pub fn format_task_graph(graph: &client::TaskGraphDiagnosticsSnapshot) -> String {
    let children = graph
        .children
        .iter()
        .map(|child| {
            format!(
                "- {} state={} progress={} relationship={} policy={} reason={}",
                child.task_id,
                child.lifecycle_state,
                child.progress_state,
                child.relationship_kind,
                child.propagation_policy,
                child.operator_reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        concat!(
            "root_task_id: {root_task_id}\n",
            "inspected_task_id: {inspected_task_id}\n",
            "parent_task_id: {parent_task_id}\n",
            "graph_depth: {graph_depth}\n",
            "child_count: {child_count}\n",
            "running_child_count: {running_child_count}\n",
            "completed_child_count: {completed_child_count}\n",
            "failed_child_count: {failed_child_count}\n",
            "canceled_child_count: {canceled_child_count}\n",
            "waiting_approval_child_count: {waiting_approval_child_count}\n",
            "progress_state: {progress_state}\n",
            "parent_propagation_state: {parent_propagation_state}\n",
            "resume_readiness: {resume_readiness}\n",
            "latest_child_failure: {latest_child_failure}\n",
            "latest_child_approval: {latest_child_approval}\n",
            "redaction_marker: {redaction_marker}\n",
            "children:\n{children}"
        ),
        root_task_id = graph.root_task_id,
        inspected_task_id = graph.inspected_task_id,
        parent_task_id = graph.parent_task_id.as_deref().unwrap_or(""),
        graph_depth = graph.graph_depth,
        child_count = graph.child_count,
        running_child_count = graph.running_child_count,
        completed_child_count = graph.completed_child_count,
        failed_child_count = graph.failed_child_count,
        canceled_child_count = graph.canceled_child_count,
        waiting_approval_child_count = graph.waiting_approval_child_count,
        progress_state = graph.progress_state,
        parent_propagation_state = graph.parent_propagation_state,
        resume_readiness = graph.resume_readiness,
        latest_child_failure = graph.latest_child_failure.as_deref().unwrap_or(""),
        latest_child_approval = graph.latest_child_approval.as_deref().unwrap_or(""),
        redaction_marker = graph.redaction_marker,
        children = children,
    )
}

pub fn format_delegated_task_plan(plan: &client::DelegatedTaskPlanSnapshot) -> String {
    let scope = plan.scope.as_ref();
    format!(
        concat!(
            "plan_id: {plan_id}\n",
            "parent_task_id: {parent_task_id}\n",
            "state: {state}\n",
            "child_task_id: {child_task_id}\n",
            "propagation_policy: {propagation_policy}\n",
            "review_reason: {review_reason}\n",
            "scope_goal: {scope_goal}\n",
            "scope_toolsets: {scope_toolsets}\n",
            "scope_sandbox: {scope_sandbox}\n",
            "scope_budget_cap_units: {scope_budget_cap_units}\n",
            "scope_approval_posture: {scope_approval_posture}\n",
            "redaction_marker: {redaction_marker}\n"
        ),
        plan_id = plan.plan_id,
        parent_task_id = plan.parent_task_id,
        state = plan.state,
        child_task_id = plan.child_task_id.as_deref().unwrap_or(""),
        propagation_policy = plan.propagation_policy,
        review_reason = plan.review_reason,
        scope_goal = scope.map(|scope| scope.goal.as_str()).unwrap_or(""),
        scope_toolsets = scope
            .map(|scope| scope.allowed_toolsets.join(","))
            .unwrap_or_default(),
        scope_sandbox = scope
            .map(|scope| scope.sandbox_capabilities.join(","))
            .unwrap_or_default(),
        scope_budget_cap_units = scope
            .map(|scope| scope.budget_cap_units)
            .unwrap_or_default(),
        scope_approval_posture = scope
            .map(|scope| scope.approval_posture.as_str())
            .unwrap_or(""),
        redaction_marker = plan.redaction_marker,
    )
}

pub fn format_task_graph_resume_projection(
    projection: &client::TaskGraphResumeProjectionSnapshot,
) -> String {
    format!(
        concat!(
            "parent_task_id: {parent_task_id}\n",
            "progress_state: {progress_state}\n",
            "completed_child_count: {completed_child_count}\n",
            "failed_child_count: {failed_child_count}\n",
            "canceled_child_count: {canceled_child_count}\n",
            "child_completion_summary:\n{child_completion_summary}\n",
            "child_failure_summary:\n{child_failure_summary}\n",
            "bounded_output_summary:\n{bounded_output_summary}\n",
            "redaction_marker: {redaction_marker}\n"
        ),
        parent_task_id = projection.parent_task_id,
        progress_state = projection.progress_state,
        completed_child_count = projection.completed_child_count,
        failed_child_count = projection.failed_child_count,
        canceled_child_count = projection.canceled_child_count,
        child_completion_summary = projection.child_completion_summary.join("\n"),
        child_failure_summary = projection.child_failure_summary.join("\n"),
        bounded_output_summary = projection.bounded_output_summary.join("\n"),
        redaction_marker = projection.redaction_marker,
    )
}

pub fn format_skill_authoring_create(snapshot: &client::SkillAuthoringCreateSnapshot) -> String {
    let mut out = String::new();
    out.push_str(&format!("posture: {}\n", snapshot.posture.as_str()));
    if let Some(reason) = &snapshot.failure_reason {
        out.push_str(&format!("failure_reason: {}\n", reason.as_str()));
    }
    out.push_str(&format!(
        "check_counts: errors={} warnings={} infos={}\n",
        snapshot.check.counts.errors, snapshot.check.counts.warnings, snapshot.check.counts.infos
    ));
    out.push_str(&format!("next_action: {}\n", snapshot.next_action.as_str()));
    out
}

pub fn format_skill_authoring_check(snapshot: &client::SkillAuthoringCheckSnapshot) -> String {
    let mut out = String::new();
    out.push_str(&format!("posture: {}\n", snapshot.posture.as_str()));
    out.push_str(&format!(
        "check_counts: errors={} warnings={} infos={}\n",
        snapshot.counts.errors, snapshot.counts.warnings, snapshot.counts.infos
    ));
    for issue in &snapshot.issues {
        out.push_str(&format!(
            "issue: {} [{}] {}\n",
            issue.code.as_str(),
            issue.severity.as_str(),
            issue.message
        ));
    }
    out.push_str(&format!("next_action: {}\n", snapshot.next_action.as_str()));
    out
}

pub fn format_skill_authoring_dry_run(snapshot: &client::SkillAuthoringDryRunSnapshot) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "simulation_posture: {}\n",
        snapshot.simulation_posture.as_str()
    ));
    out.push_str(&format!(
        "rendered_preview: {}\n",
        snapshot.rendered_preview
    ));
    out.push_str(&format!(
        "side_effects: {}\n",
        snapshot.side_effects.as_str()
    ));
    for req in &snapshot.would_require {
        out.push_str(&format!(
            "would_require: {} ({})\n",
            req.kind.as_str(),
            req.reason.as_str()
        ));
    }
    out
}

pub fn format_skill_authoring_dry_run_json(
    snapshot: &client::SkillAuthoringDryRunSnapshot,
) -> anyhow::Result<String> {
    crate::output::success_envelope(skill_authoring_dry_run_data(snapshot))
}

pub(crate) fn skill_authoring_dry_run_data(
    snapshot: &client::SkillAuthoringDryRunSnapshot,
) -> serde_json::Value {
    serde_json::json!({
        "simulation_posture": snapshot.simulation_posture.as_str(),
        "would_require": snapshot.would_require.iter().map(|r| serde_json::json!({
            "kind": r.kind.as_str(),
            "reason": r.reason.as_str(),
        })).collect::<Vec<_>>(),
    })
}

pub(crate) fn format_session_skill_state_command(
    state: &zen_agent_client::SessionSkillStateSnapshot,
    json: bool,
) -> Result<String> {
    if json {
        Ok(format!("{}\n", serde_json::to_string_pretty(state)?))
    } else {
        Ok(format_session_skill_state_text(state))
    }
}

pub(crate) fn format_session_skill_state_text(
    state: &zen_agent_client::SessionSkillStateSnapshot,
) -> String {
    let mut output = format!(
        "session: {}\nrevision: {}\n",
        state.session_id, state.revision
    );
    for attachment in &state.active {
        output.push_str(&format!(
            "active_session_skill: {} attached_by={}\n",
            attachment.stable_skill_name,
            attachment.attached_by.as_str()
        ));
    }
    if state.active.is_empty() {
        output.push_str("active_session_skill: none\n");
    }
    for proposal in &state.pending {
        output.push_str(&format!(
            "pending_skill_proposal: {} {} status={}\n",
            proposal.proposal_id,
            proposal.stable_skill_name,
            proposal.status.as_str()
        ));
    }
    output
}

pub fn format_program_list(snapshot: &client::ProgramListSnapshot) -> String {
    let mut output = format!("registry_digest: {}\n", snapshot.registry_digest);
    if snapshot.programs.is_empty() {
        output.push_str("programs: none\n");
    } else {
        for program in &snapshot.programs {
            output.push_str(&format!(
                "program: {} ({}) write_enabled={} network={} timeout_secs={} read_subcommands=[{}] env_names=[{}] secret_names=[{}]\n",
                program.program_id,
                program.display_name,
                program.write_enabled,
                program.network_mode,
                program.max_timeout_secs,
                program.read_subcommands.join(", "),
                program.env_names.join(", "),
                program.secret_names.join(", "),
            ));
        }
    }
    for diag in &snapshot.diagnostics {
        output.push_str(&format!(
            "diagnostic: program={} reason={} message={}\n",
            diag.program_id.as_deref().unwrap_or("<registry>"),
            diag.reason_code,
            diag.message,
        ));
    }
    output
}

pub fn format_program_list_json(snapshot: &client::ProgramListSnapshot) -> anyhow::Result<String> {
    crate::output::success_envelope(serde_json::to_value(snapshot)?)
}

pub fn format_program_runs(snapshot: &client::ProgramRunListSnapshot) -> String {
    if snapshot.runs.is_empty() {
        return "program_runs: none\n".to_owned();
    }
    let mut output = String::new();
    for run in &snapshot.runs {
        output.push_str(&format!(
            "run: {} program={} subcommand={} class={} intent={} recovery_of={} state={} outcome={} elapsed_ms={}{}\n",
            run.run_id,
            run.program_id,
            run.subcommand,
            run.classification,
            run.intent_id,
            run.recovery_of.as_deref().unwrap_or("none"),
            run.state,
            run.outcome.as_deref().unwrap_or("none"),
            run.elapsed_ms
                .map(|ms| ms.to_string())
                .unwrap_or_else(|| "none".to_owned()),
            run.handle_id
                .as_deref()
                .map(|id| format!(" handle={id}"))
                .unwrap_or_default(),
        ));
    }
    output
}

fn parse_redacted_optional_json(raw: Option<&str>) -> serde_json::Value {
    raw.and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .map(|value| zen_agent_presentation::redact_conversation_json(&value))
        .unwrap_or(serde_json::Value::Null)
}

pub fn program_runs_json_data(snapshot: &client::ProgramRunListSnapshot) -> serde_json::Value {
    let runs: Vec<serde_json::Value> = snapshot
        .runs
        .iter()
        .map(|run| {
            let link = parse_redacted_optional_json(run.link_json.as_deref());
            let artifact_refs = parse_redacted_optional_json(run.artifact_refs_json.as_deref());
            let safe_argv: Vec<String> = run
                .argv
                .iter()
                .map(|arg| zen_agent_presentation::redact_conversation_text(arg).0)
                .collect();
            serde_json::json!({
                "run_id": run.run_id,
                "workspace_id": run.workspace_id,
                "session_id": run.session_id,
                "task_id": run.task_id,
                "program_id": run.program_id,
                "registry_digest": run.registry_digest,
                "subcommand": run.subcommand,
                "classification": run.classification,
                "argv": safe_argv,
                "argv_digest": run.argv_digest,
                "intent_id": run.intent_id,
                "recovery_of": run.recovery_of,
                "handle_id": run.handle_id,
                "state": run.state,
                "outcome": run.outcome,
                "exit_code": run.exit_code,
                "elapsed_ms": run.elapsed_ms,
                "link": link,
                "artifact_refs": artifact_refs,
                "started_at": run.started_at,
                "finished_at": run.finished_at,
            })
        })
        .collect();
    serde_json::json!({ "runs": runs })
}

pub fn format_program_runs_json(
    snapshot: &client::ProgramRunListSnapshot,
) -> anyhow::Result<String> {
    crate::output::success_envelope(program_runs_json_data(snapshot))
}

pub fn format_program_digest_refresh(
    report: &crate::program_ops::ProgramDigestRefreshReport,
) -> String {
    format!(
        "program: {} changed={} old_sha256={} new_sha256={}\nnotice: {}\n",
        report.program_id,
        report.changed,
        report.old_sha256,
        report.new_sha256,
        report.restart_notice,
    )
}

pub fn format_program_digest_refresh_json(
    report: &crate::program_ops::ProgramDigestRefreshReport,
) -> anyhow::Result<String> {
    crate::output::success_envelope(serde_json::to_value(report)?)
}

pub fn format_program_schema_validation(
    report: &crate::program_ops::ProgramSchemaValidationReport,
) -> String {
    let mut output = format!(
        "program: {} ok={} missing_in_schema=[{}] extra_in_schema=[{}]\n",
        report.program_id,
        report.ok,
        report.missing_in_schema.join(", "),
        report.extra_in_schema.join(", "),
    );
    for issue in &report.contract_issues {
        output.push_str(&format!("contract issue: {issue}\n"));
    }
    for conflict in &report.classification_conflicts {
        output.push_str(&format!(
            "classification_conflict: subcommand={} configured={} schema_expected={}\n",
            conflict.subcommand, conflict.configured, conflict.schema_expected,
        ));
    }
    output
}

pub fn format_program_doctor(report: &crate::program_ops::ProgramDoctorReport) -> String {
    let mut output = format!("program: {} ok={}\n", report.program_id, report.ok);
    for check in &report.checks {
        output.push_str(&format!(
            "check: {} status={} message={}\n",
            check.name, check.status, check.message,
        ));
        if let Some(suggestion) = &check.suggestion {
            output.push_str(&format!("suggestion: {suggestion}\n"));
        }
    }
    output
}

pub fn format_program_doctor_json(
    report: &crate::program_ops::ProgramDoctorReport,
) -> anyhow::Result<String> {
    crate::output::success_envelope(serde_json::to_value(report)?)
}

pub fn format_skill_stage_status(snapshot: &client::SessionSkillStateSnapshot) -> String {
    let stage = snapshot.active_stage.as_deref().unwrap_or("-");
    let active = snapshot
        .active
        .iter()
        .map(|attachment| attachment.stable_skill_name.as_str())
        .collect::<Vec<_>>();
    let active_label = if active.is_empty() {
        "-".to_owned()
    } else {
        active.join(",")
    };
    format!(
        "skill_stage: session_id={} revision={} active_stage={} active_skills={} pending={}\n",
        snapshot.session_id,
        snapshot.revision,
        stage,
        active_label,
        snapshot.pending.len(),
    )
}

pub fn format_skill_stage_update(snapshot: &client::SessionSkillMutationSnapshot) -> String {
    format!(
        "skill_stage: session_id={} revision={} active_stage={} posture={} reason_code={} summary={}\n",
        snapshot.state.session_id,
        snapshot.state.revision,
        snapshot.state.active_stage.as_deref().unwrap_or("-"),
        snapshot.posture.as_str(),
        snapshot.reason_code,
        snapshot.human_summary,
    )
}

pub fn format_skill_eval_report(report: &zen_agent_domain::SkillEvalReport) -> String {
    let mode = match report.mode {
        zen_agent_domain::SkillEvalMode::ContractOnly => "contract_only",
        zen_agent_domain::SkillEvalMode::Predictions => "predictions",
        zen_agent_domain::SkillEvalMode::LiveModel => "live_model",
    };
    let mut output = format!(
        "skill_eval: schema_version={} mode={} skill={} version={} generated_at={}\n",
        report.schema_version, mode, report.skill.name, report.skill.version, report.generated_at
    );
    if let Some(manifest) = report.skill.manifest_sha256.as_deref() {
        output.push_str(&format!("manifest_sha256: {manifest}\n"));
    }
    if let Some(model) = report.model.as_ref() {
        output.push_str(&format!(
            "model: provider={} model={}\n",
            model.provider, model.model
        ));
    }
    output.push_str(&format!(
        "summary: total={} passed={} failed={} schema_valid={} assertion_passed={} pass_rate_bps={} total_tokens={} total_latency_ms={}\n",
        report.summary.total_cases,
        report.summary.passed_cases,
        report.summary.failed_cases,
        report.summary.schema_valid_cases,
        report.summary.assertion_passed_cases,
        report.summary.pass_rate_bps,
        report.summary.total_tokens,
        report.summary.total_latency_ms,
    ));
    for case in &report.cases {
        output.push_str(&format!(
            "case: {} passed={} input_schema_valid={} output_schema_valid={} assertions_passed={} assertions_failed={} latency_ms={} total_tokens={}\n",
            case.name,
            case.passed,
            case.input_schema_valid,
            case.output_schema_valid,
            case.assertions_passed,
            case.assertions_failed,
            case.latency_ms,
            case.total_tokens,
        ));
        for reason in &case.failure_reasons {
            output.push_str(&format!("  failure: {reason}\n"));
        }
    }
    if let Some(diff) = report.baseline_diff.as_ref() {
        output.push_str(&format!(
            "baseline_diff: regressed_cases={} fixed_cases={} added_cases={} missing_cases={} pass_rate_delta_bps={} token_delta={} latency_delta_ms={} manifest_changed={}\n",
            diff.regressed_cases.join(","),
            diff.fixed_cases.join(","),
            diff.added_cases.join(","),
            diff.missing_cases.join(","),
            diff.pass_rate_delta_bps,
            diff.token_delta,
            diff.latency_delta_ms,
            diff.manifest_changed,
        ));
    }
    output
}

pub fn format_ops_metrics(report: &client::OpsMetricsReport) -> String {
    let filter = &report.filter;
    let mut output = format!(
        "Ops metrics ({}) generated_at={}\n",
        report.schema_version, report.generated_at
    );
    output.push_str(&format!(
        "filter: workspace={} session={} intent={} since={} until={}\n",
        filter.workspace_id.as_deref().unwrap_or("-"),
        filter.session_id.as_deref().unwrap_or("-"),
        filter.intent_id.as_deref().unwrap_or("-"),
        filter.since.as_deref().unwrap_or("-"),
        filter.until.as_deref().unwrap_or("-"),
    ));
    output.push_str(&format!(
        "llm_usage: model_calls={} input_tokens={} output_tokens={} total_tokens={}\n",
        report.llm_usage.model_calls,
        report.llm_usage.input_tokens,
        report.llm_usage.output_tokens,
        report.llm_usage.total_tokens,
    ));
    for row in &report.llm_usage.by_provider_model {
        output.push_str(&format!(
            "  provider_model: provider={} model={} calls={} total_tokens={}\n",
            row.provider, row.model, row.calls, row.total_tokens
        ));
    }
    let human = &report.human_interaction;
    output.push_str(&format!(
        "human_interaction: approval_requests_total={} approved_once={} approved_session={} denied={} reused_or_auto={} approval_wait_ms_total={} approval_wait_ms_p50={} approval_wait_ms_max={} pending_approvals={}\n",
        human.approval_requests_total,
        human.approval_approved_once,
        human.approval_approved_session,
        human.approval_denied,
        human.approval_reused_or_auto,
        human.approval_wait_ms_total,
        human.approval_wait_ms_p50,
        human.approval_wait_ms_max,
        human.pending_approvals,
    ));
    let autonomy = &report.autonomy;
    output.push_str(&format!(
        "autonomy: turns_completed={} turns_interrupted_or_cancelled={} turns_failed={} autonomous_active_ms_total={} max_continuous_autonomous_ms={}\n",
        autonomy.turns_completed,
        autonomy.turns_interrupted_or_cancelled,
        autonomy.turns_failed,
        autonomy.autonomous_active_ms_total,
        autonomy.max_continuous_autonomous_ms,
    ));
    output.push_str(&format!(
        "pause_reasons: approval_gate={} stop_directive={} user_cancel={} runtime_error={}\n",
        autonomy.pause_reasons.approval_gate,
        autonomy.pause_reasons.stop_directive,
        autonomy.pause_reasons.user_cancel,
        autonomy.pause_reasons.runtime_error,
    ));
    let managed = &report.managed_programs;
    output.push_str(&format!(
        "managed_programs: runs_total={} read_runs={} write_runs={} succeeded={} outcome_unknown={} recovered={} reconcile_blocked_writes={} async_promotions={} program_elapsed_ms_total={}\n",
        managed.runs_total,
        managed.read_runs,
        managed.write_runs,
        managed.succeeded,
        managed.outcome_unknown,
        managed.recovered,
        managed.reconcile_blocked_writes,
        managed.async_promotions,
        managed.program_elapsed_ms_total,
    ));
    for row in &report.by_skill_version {
        let manifest_prefix = row.manifest_sha256.chars().take(19).collect::<String>();
        output.push_str(&format!(
            "  skill_version: {}@{} ({}) {}/{} tasks={} tokens={} succeeded={} failed_or_unknown={}\n",
            row.skill_name,
            row.package_version,
            manifest_prefix,
            row.provider,
            row.model,
            row.task_count,
            row.total_tokens,
            row.program_runs_succeeded,
            row.program_runs_failed_or_unknown,
        ));
    }
    output.push_str(&format!("truncated={}\n", report.truncated));
    output
}

pub fn format_ops_metrics_json(report: &client::OpsMetricsReport) -> anyhow::Result<String> {
    crate::output::success_envelope(serde_json::to_value(report)?)
}

#[cfg(test)]
mod ops_metrics_output_tests {
    use super::*;

    fn sample_report() -> client::OpsMetricsReport {
        serde_json::from_value(serde_json::json!({
            "schema_version": "zen.ops.metrics/v1",
            "generated_at": "2026-12-17T08:00:00Z",
            "filter": {"workspace_id": "ws1", "session_id": null, "intent_id": null, "since": null, "until": null},
            "llm_usage": {
                "model_calls": 2,
                "input_tokens": 300,
                "output_tokens": 50,
                "total_tokens": 350,
                "by_provider_model": [{"provider": "provider-a", "model": "model-x", "calls": 2, "total_tokens": 350}]
            },
            "human_interaction": {
                "approval_requests_total": 3,
                "approval_approved_once": 1,
                "approval_approved_session": 1,
                "approval_denied": 0,
                "approval_reused_or_auto": 1,
                "approval_wait_ms_total": 40000,
                "approval_wait_ms_p50": 20000,
                "approval_wait_ms_max": 30000,
                "pending_approvals": 1
            },
            "autonomy": {
                "turns_completed": 2,
                "turns_interrupted_or_cancelled": 1,
                "turns_failed": 0,
                "autonomous_active_ms_total": 9000,
                "max_continuous_autonomous_ms": 5000,
                "pause_reasons": {"approval_gate": 3, "stop_directive": 1, "user_cancel": 1, "runtime_error": 0}
            },
            "managed_programs": {
                "runs_total": 3,
                "read_runs": 1,
                "write_runs": 2,
                "succeeded": 2,
                "outcome_unknown": 1,
                "recovered": 1,
                "reconcile_blocked_writes": 1,
                "async_promotions": 1,
                "program_elapsed_ms_total": 6000
            },
            "truncated": false
        }))
        .expect("sample report")
    }

    #[test]
    fn format_ops_metrics_renders_human_summary_without_sensitive_fields() {
        let report = sample_report();
        let rendered = format_ops_metrics(&report);
        for expected in [
            "zen.ops.metrics/v1",
            "total_tokens=350",
            "approval_wait_ms_total=40000",
            "autonomous_active_ms_total=9000",
            "runs_total=3",
            "recovered=1",
            "provider-a",
            "model-x",
        ] {
            assert!(
                rendered.contains(expected),
                "missing `{expected}` in:\n{rendered}"
            );
        }
        assert!(!rendered.to_ascii_lowercase().contains("prompt"));
        assert!(!rendered.contains("password"));
        assert!(!rendered.contains("secret"));
    }

    #[test]
    fn format_ops_metrics_json_emits_success_envelope_with_report() -> anyhow::Result<()> {
        let report = sample_report();
        let rendered = format_ops_metrics_json(&report)?;
        let value: serde_json::Value = serde_json::from_str(&rendered)?;
        assert_eq!(value["ok"], true);
        assert_eq!(value["data"]["schema_version"], "zen.ops.metrics/v1");
        assert_eq!(value["data"]["llm_usage"]["total_tokens"], 350);
        assert_eq!(value["data"]["managed_programs"]["recovered"], 1);
        Ok(())
    }

    #[test]
    fn format_ops_metrics_renders_skill_version_attribution_rows() {
        let mut report = sample_report();
        report.by_skill_version = vec![zen_agent_domain::SkillVersionAttributionSummary {
            skill_name: "reviewer".to_owned(),
            package_version: "0.8.0".to_owned(),
            manifest_sha256: "sha256:0123456789abcdef".to_owned(),
            provider: "p1".to_owned(),
            model: "m1".to_owned(),
            task_count: 2,
            total_tokens: 1200,
            program_runs_succeeded: 1,
            program_runs_failed_or_unknown: 1,
        }];
        let rendered = format_ops_metrics(&report);
        assert!(
            rendered.contains(
                "skill_version: reviewer@0.8.0 (sha256:0123456789ab) p1/m1 tasks=2 tokens=1200 succeeded=1 failed_or_unknown=1"
            ),
            "{rendered}"
        );
        let empty = format_ops_metrics(&sample_report());
        assert!(!empty.contains("skill_version:"), "{empty}");
    }
}

pub fn execpolicy_inspect_json_value(
    loaded: &zen_agent_adapters::LoadedExecPolicy,
) -> serde_json::Value {
    let families: Vec<serde_json::Value> = loaded
        .policy
        .rules
        .iter()
        .map(|rule| {
            serde_json::json!({
                "family": rule.family,
                "executable": rule.executable,
                "subcommand_prefixes": rule.subcommand_prefixes,
                "denied_flags": rule.denied_flags,
                "version_only": rule.version_only,
            })
        })
        .collect();
    serde_json::json!({
        "enabled": loaded.policy.enabled,
        "execpolicy_digest": loaded.digest.as_str(),
        "argument_matching": "exact",
        "families": families,
        "diagnostic": loaded.diagnostic,
    })
}

pub fn format_execpolicy_inspect(loaded: &zen_agent_adapters::LoadedExecPolicy) -> String {
    let mut output = String::new();
    output.push_str(&format!("Exec policy: enabled={}\n", loaded.policy.enabled));
    output.push_str(&format!("execpolicy_digest: {}\n", loaded.digest.as_str()));
    for rule in &loaded.policy.rules {
        let exact_args = if rule.version_only {
            "--version | -V | -version".to_owned()
        } else if rule.subcommand_prefixes.is_empty() {
            "(none)".to_owned()
        } else {
            rule.subcommand_prefixes
                .iter()
                .map(|prefix| prefix.join(" "))
                .collect::<Vec<_>>()
                .join(" | ")
        };
        output.push_str(&format!(
            "family: {} executable={} version_only={} exact_args={} denied_flags={}\n",
            rule.family,
            rule.executable,
            rule.version_only,
            exact_args,
            rule.denied_flags.join(",")
        ));
    }
    if let Some(diagnostic) = &loaded.diagnostic {
        output.push_str(&format!("diagnostic: {diagnostic}\n"));
    }
    output
}

pub fn format_execpolicy_inspect_json(
    loaded: &zen_agent_adapters::LoadedExecPolicy,
) -> anyhow::Result<String> {
    crate::output::success_envelope(execpolicy_inspect_json_value(loaded))
}

pub fn workbench_status_json_value(
    report: &crate::dispatch::WorkbenchStatusReport,
) -> serde_json::Value {
    serde_json::json!({
        "configured": report.configured,
        "enabled": report.enabled,
        "running": report.running,
        "pid": report.pid,
        "pid_alive": report.pid_alive,
        "listen_address": report.listen_address,
        "base_url": report.base_url,
        "static_ui_enabled": report.static_ui_enabled,
        "ui_url": report.ui_url,
        "allowed_origins": report.allowed_origins,
        "token_present": report.token_present,
        "runtime_file_permissions_ok": report.runtime_file_permissions_ok,
        "diagnostics": report.diagnostics,
    })
}

pub fn format_workbench_status(report: &crate::dispatch::WorkbenchStatusReport) -> String {
    let pid = report
        .pid
        .map(|pid| pid.to_string())
        .unwrap_or_else(|| "none".to_owned());
    let listen_address = report.listen_address.as_deref().unwrap_or("none");
    let base_url = report.base_url.as_deref().unwrap_or("none");
    let ui_url = report.ui_url.as_deref().unwrap_or("none");
    let allowed_origins = if report.allowed_origins.is_empty() {
        "none".to_owned()
    } else {
        report.allowed_origins.join(",")
    };
    let mut output = format!(
        "Workbench: configured={} enabled={} running={} pid={} pid_alive={} listen_address={} base_url={} static_ui_enabled={} ui_url={} allowed_origins={} token_present={} runtime_file_permissions_ok={}\n",
        report.configured,
        report.enabled,
        report.running,
        pid,
        report.pid_alive,
        listen_address,
        base_url,
        report.static_ui_enabled,
        ui_url,
        allowed_origins,
        report.token_present,
        report.runtime_file_permissions_ok,
    );
    for diagnostic in &report.diagnostics {
        output.push_str(&format!("diagnostic: {diagnostic}\n"));
    }
    output
}

pub fn format_workbench_status_json(
    report: &crate::dispatch::WorkbenchStatusReport,
) -> anyhow::Result<String> {
    crate::output::success_envelope(workbench_status_json_value(report))
}

#[cfg(test)]
mod execpolicy_inspect_output_tests {
    use super::*;

    fn sample_loaded() -> zen_agent_adapters::LoadedExecPolicy {
        let mut policy = zen_agent_domain::ExecPolicy::builtin();
        policy.rules.push(zen_agent_domain::ReadOnlyRule {
            family: "custom_docs_read".to_owned(),
            executable: "pandoc".to_owned(),
            subcommand_prefixes: vec![vec!["--version".to_owned()]],
            denied_flags: vec!["-o".to_owned()],
            version_only: false,
        });
        let digest = policy.digest();
        zen_agent_adapters::LoadedExecPolicy {
            policy,
            digest,
            diagnostic: None,
        }
    }

    #[test]
    fn format_execpolicy_inspect_lists_families_digest_and_diagnostic_without_leaking_paths() {
        let loaded = sample_loaded();
        let human = format_execpolicy_inspect(&loaded);
        assert!(human.contains("enabled=true"));
        assert!(human.contains(loaded.digest.as_str()));
        assert!(human.contains("family: git_read executable=git"));
        assert!(human.contains("family: custom_docs_read executable=pandoc"));
        assert!(human.contains("exact_args=--version"));
        assert!(human.contains("--version"));
        assert!(!human.contains("diagnostic:"));

        let json = format_execpolicy_inspect_json(&loaded).expect("json");
        let value: serde_json::Value = serde_json::from_str(&json).expect("envelope");
        assert_eq!(value["ok"], true);
        assert_eq!(value["data"]["enabled"], true);
        assert_eq!(value["data"]["execpolicy_digest"], loaded.digest.as_str());
        assert_eq!(value["data"]["argument_matching"], "exact");
        assert_eq!(value["data"]["diagnostic"], serde_json::Value::Null);
        let families = value["data"]["families"].as_array().expect("families");
        assert!(families
            .iter()
            .any(|row| { row["family"] == "custom_docs_read" && row["executable"] == "pandoc" }));

        let mut failed = zen_agent_domain::ExecPolicy::disabled();
        failed.enabled = false;
        let digest = failed.digest();
        let failed = zen_agent_adapters::LoadedExecPolicy {
            policy: failed,
            digest,
            diagnostic: Some("execpolicy.config_invalid".to_owned()),
        };
        let human = format_execpolicy_inspect(&failed);
        assert!(human.contains("enabled=false"));
        assert!(human.contains("diagnostic: execpolicy.config_invalid"));
        let json = format_execpolicy_inspect_json(&failed).expect("failed json");
        let value: serde_json::Value = serde_json::from_str(&json).expect("envelope");
        assert_eq!(value["data"]["enabled"], false);
        assert_eq!(value["data"]["diagnostic"], "execpolicy.config_invalid");
        assert_eq!(value["data"]["families"].as_array().map(Vec::len), Some(0));
        for rendered in [human, json] {
            assert!(!rendered.contains("profile"));
            assert!(!rendered.contains("C:\\"));
            assert!(!rendered.contains("/home/"));
        }
    }
}

#[cfg(test)]
mod mcp_grant_output_tests {
    use super::*;

    fn server_snapshot() -> client::McpServerOperatorSnapshot {
        client::McpServerOperatorSnapshot {
            server_id: "doc_writer".to_owned(),
            display_name: "Workspace Doc Writer".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            endpoint_summary: String::new(),
            network_egress_posture: "not_required".to_owned(),
            tls_policy: "not_applicable".to_owned(),
            runtime_state: "blocked".to_owned(),
            reason_code: "mcp.stdio_session_context_required".to_owned(),
            config_digest: "sha256:config".to_owned(),
            catalog_digest: String::new(),
            startup_policy: "manual".to_owned(),
            read_only: false,
            operator_attest_read_only: false,
            read_only_source: "none".to_owned(),
            credential_refs: vec!["DOCS_TOKEN".to_owned()],
            trust_state: "trusted".to_owned(),
            allowed_tool_name_prefixes: Vec::new(),
            allowed_resource_uri_prefixes: Vec::new(),
            latest_check: None,
            next_action: "check".to_owned(),
            runtime_kind: String::new(),
            runtime_source: String::new(),
            runtime_resolution_state: String::new(),
            runtime_version: String::new(),
            runtime_path_label: String::new(),
            runtime_reason_code: String::new(),
            authorization_state: None,
            authorization_reason_code: None,
            authorization_expiry: None,
            authorization_redaction_marker: None,
            grant_status: Some("ready".to_owned()),
            active_mutation_grant_count: 1,
            mutation_scope: Some("docs/out".to_owned()),
            descriptor_hint_conflicts: vec!["write_doc".to_owned()],
            mutation_risk_class: Some("write_workspace".to_owned()),
            network_scope: None,
        }
    }

    fn evidence_snapshot() -> client::McpServerCheckEvidenceSnapshot {
        client::McpServerCheckEvidenceSnapshot {
            evidence_id: "evidence-1".to_owned(),
            workspace_id: "default".to_owned(),
            server_id: "doc_writer".to_owned(),
            config_digest: "sha256:config".to_owned(),
            runtime_state: "blocked".to_owned(),
            reason_code: "mcp.stdio_session_context_required".to_owned(),
            message: "ready".to_owned(),
            credential_refs: vec!["DOCS_TOKEN".to_owned()],
            trust_state: "trusted".to_owned(),
            startup_result: "session_context_required".to_owned(),
            timeout_ms: 5_000,
            tool_count: 0,
            resource_count: 0,
            degraded_resource_count: 0,
            degraded_tool_count: 0,
            transport: "stdio".to_owned(),
            endpoint_summary: String::new(),
            network_egress_posture: "not_required".to_owned(),
            tls_policy: "not_applicable".to_owned(),
            response_byte_bound: 65_536,
            transport_error_category: String::new(),
            redaction_marker: "credential_refs_only".to_owned(),
            checked_at: "2026-12-23T00:00:00Z".to_owned(),
            runtime_kind: String::new(),
            runtime_source: String::new(),
            runtime_resolution_state: String::new(),
            runtime_version: String::new(),
            runtime_path_label: String::new(),
            runtime_reason_code: String::new(),
            grant_status: Some("ready".to_owned()),
            active_mutation_grant_count: 1,
            mutation_scope: Some("docs/out".to_owned()),
            descriptor_hint_conflicts: vec!["write_doc".to_owned()],
        }
    }

    #[test]
    fn mcp_inspect_and_check_formatters_print_grant_fields_without_secrets() {
        let inspected = format_mcp_server_inspect(&server_snapshot());
        assert!(inspected.contains("grant_status: ready"));
        assert!(inspected.contains("active_mutation_grants: 1"));
        assert!(inspected.contains("mutation_scope: docs/out"));
        assert!(inspected.contains("descriptor_hint_conflicts: write_doc"));
        assert!(!inspected.contains("DOCS_TOKEN_VALUE"));

        let checked = format_mcp_check_evidence(&evidence_snapshot());
        assert!(checked.contains("grant_status: ready"));
        assert!(checked.contains("active_mutation_grants: 1"));
        assert!(checked.contains("mutation_scope: docs/out"));
        assert!(checked.contains("descriptor_hint_conflicts: write_doc"));
        assert!(!checked.contains("DOCS_TOKEN_VALUE"));
    }
}
