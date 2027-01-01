use anyhow::Result;
use async_trait::async_trait;
use serde_json::json;
use zen_agent_domain::{
    ContextReductionPolicy, ToolOutputCompactionEvidence, ToolOutputCompactionRule,
    ToolOutputReductionTier,
};
use zen_agent_ports::{
    ToolOutputCompactionRequest, ToolOutputCompactionResult, ToolOutputCompactorPort,
};

/// Cap for the unbounded animation CLI envelope payload fields (`data` and
/// `stderr`) that pass through `native.shell.run` compaction.
const ENVELOPE_FIELD_CAP_BYTES: usize = 8 * 1024;
/// Cap for secondary animation CLI envelope metadata fields so oversized
/// `context`, `firstBlocker`, `error`, or `nextActions` cannot bloat context.
const ENVELOPE_METADATA_CAP_BYTES: usize = 4 * 1024;
/// Cap for `fixed_program_result/v1` `stdout_prefix` and `stderr_tail`.
const FIXED_PROGRAM_STREAM_CAP_BYTES: usize = 2048;
/// Cap for one `fixed_program_result/v1` `link.fields` value. Larger values are
/// the only payload the over-budget squeeze may drop: `link` identity keys and
/// `run_id`/`intent_id`/`recovery_of`/`next_read`/`outcome` are never trimmed.
const FIXED_PROGRAM_LINK_FIELD_CAP_BYTES: usize = 1024;
/// Result ceiling for one `native.program.output_read` slice. A slice is already
/// byte-bounded and carries the `next_offset_bytes` pagination cursor, so a
/// projection that rewrote it would corrupt continuation.
const PROGRAM_OUTPUT_SLICE_CAP_BYTES: usize = 64 * 1024;
/// Newest progress lines retained by a `fixed_program_poll/v1` projection.
const FIXED_PROGRAM_PROGRESS_TAIL_CAP: usize = 20;
/// Newest progress lines retained by a `shell_async_handle/v1` or
/// `shell_poll/v1` projection before budget squeezing.
const SHELL_ASYNC_PROGRESS_TAIL_CAP: usize = 20;

#[derive(Debug, Default, Clone)]
pub struct BuiltinToolOutputCompactor;

#[async_trait]
impl ToolOutputCompactorPort for BuiltinToolOutputCompactor {
    async fn compact_tool_output(
        &self,
        request: ToolOutputCompactionRequest,
    ) -> Result<ToolOutputCompactionResult> {
        let original_byte_count = request.original_output_json.len();
        let (tier, rule, compacted_output_json, degraded_reason) = reduce_tool_output_projection(
            &request.tool_name,
            &request.original_output_json,
            &request.reduction_policy,
        )?;
        let compacted_byte_count = compacted_output_json.len();
        let evidence = ToolOutputCompactionEvidence::new(
            request.tool_call_id,
            request.tool_name,
            rule,
            original_byte_count,
            compacted_byte_count,
            degraded_reason,
        )?
        .with_reduction_tier(tier);

        Ok(ToolOutputCompactionResult {
            compacted_output_json,
            evidence,
        })
    }
}

pub fn reduce_tool_output_projection(
    tool_name: &str,
    original_output_json: &str,
    policy: &ContextReductionPolicy,
) -> Result<(
    ToolOutputReductionTier,
    ToolOutputCompactionRule,
    String,
    Option<String>,
)> {
    if matches!(
        tool_name,
        "native.web.search"
            | "native.web.fetch"
            | "knowledge.search"
            | "knowledge.fetch"
            | "knowledge.feedback"
            | "knowledge.usage_report"
            | "native.history.search"
            | "native.history.read"
    ) {
        let bound = match tool_name {
            "knowledge.feedback" => 4096,
            "knowledge.usage_report" => 16384,
            "native.history.search" => 16384,
            "native.history.read" => 32768,
            _ => 65536,
        };
        if original_output_json.len() > bound
            || !serde_json::from_str::<serde_json::Value>(original_output_json)
                .is_ok_and(|v| v.is_object())
        {
            anyhow::bail!("retrieval.result_invalid");
        }
        return Ok((
            ToolOutputReductionTier::InlineBudget,
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
            None,
        ));
    }
    let budget = if policy.new_reduction_stages_enabled && policy.tool_result_budget_bytes > 0 {
        policy.tool_result_budget_bytes
    } else {
        8192
    };
    // A `native.program.output_read` slice is already session-scoped and
    // byte-bounded, and its `offset_bytes`/`next_offset_bytes` cursor is only
    // meaningful for the exact bytes it returned. Anything at or below the
    // 64 KiB result ceiling therefore passes through verbatim; larger payloads
    // still fall through to the generic bounded reduction below.
    if matches!(
        tool_name,
        "native.program.output_read" | "native.shell.output_read"
    ) && original_output_json.len() <= PROGRAM_OUTPUT_SLICE_CAP_BYTES
        && serde_json::from_str::<serde_json::Value>(original_output_json)
            .is_ok_and(|value| value.is_object())
    {
        return Ok((
            ToolOutputReductionTier::InlineBudget,
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
            None,
        ));
    }
    if matches!(
        tool_name,
        "native.fs.read" | "native.fs.list" | "native.fs.glob" | "native.fs.grep"
    ) {
        if let Some(output) = filesystem_projection(original_output_json, budget)? {
            if output == original_output_json {
                return Ok((
                    ToolOutputReductionTier::InlineBudget,
                    ToolOutputCompactionRule::None,
                    output,
                    None,
                ));
            }
            return Ok((
                ToolOutputReductionTier::RuleCompaction,
                ToolOutputCompactionRule::JsonFieldPrune,
                output,
                None,
            ));
        }
    }
    if tool_name == "native.shell.run" {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(original_output_json) {
            if !shell_has_preserved_fields(&parsed) {
                if let Some(envelope) = animation_cli_envelope(&parsed) {
                    return Ok((
                        ToolOutputReductionTier::RuleCompaction,
                        ToolOutputCompactionRule::JsonFieldPrune,
                        envelope,
                        None,
                    ));
                }
            }
        }
    }
    if tool_name == "native.program.run" || tool_name.starts_with("native.program.run:") {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(original_output_json) {
            if let Some((tier, rule, compacted)) =
                fixed_program_result_envelope(original_output_json, &parsed, budget)
            {
                return Ok((tier, rule, compacted, None));
            }
            // An async promotion returns `fixed_program_async_handle/v1` instead
            // of the terminal result; its `handle_id` is the only continuation
            // token, so it must survive verbatim.
            if let Some((tier, rule, compacted)) =
                fixed_program_async_control_envelope(original_output_json, &parsed, budget)
            {
                return Ok((tier, rule, compacted, None));
            }
        }
    }
    if tool_name == "native.program.poll" || tool_name == "native.program.cancel" {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(original_output_json) {
            if let Some((tier, rule, compacted)) =
                fixed_program_async_control_envelope(original_output_json, &parsed, budget)
            {
                return Ok((tier, rule, compacted, None));
            }
        }
    }
    if matches!(
        tool_name,
        "native.shell.run" | "native.shell.poll" | "native.shell.cancel"
    ) || tool_name.starts_with("native.shell.run:")
    {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(original_output_json) {
            if let Some((tier, rule, compacted)) =
                shell_async_control_envelope(original_output_json, &parsed, budget)
            {
                return Ok((tier, rule, compacted, None));
            }
        }
    }
    if tool_name.starts_with("mcp.") {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(original_output_json) {
            if let Some((tier, rule, compacted)) =
                mcp_tool_output_envelope(original_output_json, &parsed, budget)
            {
                return Ok((tier, rule, compacted, None));
            }
        }
    }
    if tool_name == "skill.read_reference" {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(original_output_json) {
            if let Some((tier, rule, compacted)) =
                skill_reference_result_envelope(original_output_json, &parsed)
            {
                return Ok((tier, rule, compacted, None));
            }
        }
    }
    if !policy.new_reduction_stages_enabled || policy.tool_result_budget_bytes == 0 {
        let (rule, compacted) = compact_output(tool_name, original_output_json, budget)?;
        let tier = if matches!(rule, ToolOutputCompactionRule::None) {
            ToolOutputReductionTier::InlineBudget
        } else {
            ToolOutputReductionTier::RuleCompaction
        };
        return Ok((tier, rule, compacted, None));
    }

    if original_output_json.len() <= policy.tool_result_budget_bytes {
        return Ok((
            ToolOutputReductionTier::InlineBudget,
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
            None,
        ));
    }

    if policy.deterministic_tool_rules_enabled {
        match compact_output(tool_name, original_output_json, budget) {
            Ok((rule, compacted))
                if !matches!(rule, ToolOutputCompactionRule::None)
                    && compacted.len() <= original_output_json.len() =>
            {
                return Ok((
                    ToolOutputReductionTier::RuleCompaction,
                    rule,
                    compacted,
                    None,
                ));
            }
            Ok(_) => {}
            Err(_) => {
                return Ok((
                    ToolOutputReductionTier::HardTruncate,
                    ToolOutputCompactionRule::ShellOutputHeadTail,
                    hard_truncate_projection(original_output_json, policy.tool_result_budget_bytes),
                    Some("tool_result_compaction_failed".to_owned()),
                ));
            }
        }
    }

    if policy.prefer_markdown_tool_output {
        let markdown = markdown_projection(
            tool_name,
            original_output_json,
            policy.tool_result_budget_bytes,
        );
        if markdown.len() <= original_output_json.len() {
            return Ok((
                ToolOutputReductionTier::MarkdownProjection,
                ToolOutputCompactionRule::JsonFieldPrune,
                markdown,
                None,
            ));
        }
    }

    Ok((
        ToolOutputReductionTier::HardTruncate,
        ToolOutputCompactionRule::ShellOutputHeadTail,
        hard_truncate_projection(original_output_json, policy.tool_result_budget_bytes),
        None,
    ))
}

fn markdown_projection(tool_name: &str, original_output_json: &str, budget: usize) -> String {
    let parsed: serde_json::Value =
        serde_json::from_str(original_output_json).unwrap_or_else(|_| serde_json::json!({}));
    let _ = tool_name;
    let mut lines = Vec::new();
    if let Some(title) = parsed.get("title").and_then(|value| value.as_str()) {
        lines.push(format!("# {title}"));
    }
    if lines.is_empty() {
        if let Some(items) = parsed.get("items").and_then(|value| value.as_array()) {
            for item in items.iter().take(5) {
                lines.push(format!("- {}", item.as_str().unwrap_or("[item]")));
            }
        }
    }
    let markdown = lines.join("\n");
    serde_json::json!({
        "markdown_projection": truncate_chars(&markdown, budget.max(64)),
    })
    .to_string()
}

fn hard_truncate_projection(original_output_json: &str, budget: usize) -> String {
    let detailed = serde_json::json!({
        "summary_kind": "tool_result_hard_truncated",
        "selected_prefix": sanitize_tool_output_preview(
            &truncate_chars(original_output_json, budget.max(32))
        ),
        "original_bytes": original_output_json.len(),
        "reason": "tool_result_budget_exceeded",
        "redaction_status": redaction_status(original_output_json),
    })
    .to_string();
    if detailed.len() <= original_output_json.len() {
        return detailed;
    }

    let compact = serde_json::json!({
        "summary_kind": "tool_result_hard_truncated",
    })
    .to_string();
    if compact.len() <= original_output_json.len() {
        compact
    } else {
        ".".to_owned()
    }
}

pub fn sanitized_tool_output_failure_projection(
    original_output_json: &str,
    reason: &str,
    budget: usize,
) -> String {
    let detailed = serde_json::json!({
        "summary_kind": "tool_result_compaction_failed",
        "selected_prefix": sanitize_tool_output_preview(
            &truncate_chars(original_output_json, budget.max(32))
        ),
        "original_bytes": original_output_json.len(),
        "reason": reason,
        "redaction_status": redaction_status(original_output_json),
    })
    .to_string();
    if detailed.len() <= original_output_json.len() {
        return detailed;
    }

    let compact = serde_json::json!({
        "summary_kind": "tool_result_compaction_failed",
        "reason": reason,
    })
    .to_string();
    if compact.len() <= original_output_json.len() {
        compact
    } else {
        ".".to_owned()
    }
}

pub fn bounded_sanitized_tool_output_projection(
    original_output_json: &str,
    max_bytes: usize,
) -> String {
    const MIN_PROJECTION_BYTES: usize = 128;
    const EMPTY_PROJECTION: &str = r#"{"summary_kind":"tool_event_output_projection"}"#;

    let max_bytes = max_bytes.max(MIN_PROJECTION_BYTES);
    match filesystem_projection(original_output_json, max_bytes) {
        Ok(Some(output)) => return output,
        Err(error) => {
            return json!({"status":"failed","reason_code":error.to_string()}).to_string()
        }
        Ok(None) => {}
    }
    let normalized = original_output_json.replace('\0', " ");
    let sanitized = sanitize_tool_output_preview(&normalized);
    let mut prefix = truncate_utf8_bytes(&sanitized, max_bytes.saturating_sub(128));

    loop {
        let candidate = serde_json::json!({
            "summary_kind": "tool_event_output_projection",
            "selected_prefix": prefix,
            "original_bytes": original_output_json.len(),
            "truncated": prefix.len() < sanitized.len(),
            "redaction_status": redaction_status(original_output_json),
        })
        .to_string();
        if candidate.len() <= max_bytes {
            return candidate;
        }
        if prefix.is_empty() {
            return EMPTY_PROJECTION.to_owned();
        }
        let overflow = candidate.len().saturating_sub(max_bytes).max(1);
        let next_len = prefix.len().saturating_sub(overflow);
        prefix = truncate_utf8_bytes(&prefix, next_len);
    }
}

fn truncate_utf8_bytes(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes.min(value.len());
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn sanitize_tool_output_preview(value: &str) -> String {
    value
        .split_whitespace()
        .map(|token| {
            if contains_secret_like_value(token) {
                "[REDACTED]".to_owned()
            } else {
                token.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn redaction_status(value: &str) -> &'static str {
    if contains_secret_like_value(value) {
        "[REDACTED]"
    } else {
        "none"
    }
}

fn contains_secret_like_value(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("api_key=")
        || lower.contains("token=")
        || lower.contains("secret=")
        || lower.contains("access_token=")
        || lower.contains("bearer ")
        || lower.contains("sk-")
        || lower.contains("ossaccesskeyid=")
        || lower.contains("x-amz-signature=")
        || lower.contains("signature=")
        || lower.contains("security-token=")
        || lower.contains("x-oss-credential=")
        || lower.contains("x-amz-credential=")
        || lower.contains("sig=")
        || contains_url_userinfo(value)
}

fn contains_url_userinfo(value: &str) -> bool {
    let mut search = 0usize;
    while let Some(relative) = value[search..].find("://") {
        let after_scheme = search + relative + 3;
        let rest = &value[after_scheme..];
        let authority_end = rest.find(['/', '?', '#', ' ', '"']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if let Some((userinfo, _)) = authority.rsplit_once('@') {
            if userinfo.contains(':') {
                return true;
            }
        }
        search = after_scheme;
    }
    false
}

fn animation_cli_envelope(parsed: &serde_json::Value) -> Option<String> {
    let stdout = parsed.get("stdout")?.as_str()?;
    let envelope: serde_json::Value = serde_json::from_str(stdout).ok()?;
    let schema = envelope
        .get("schemaVersion")
        .or_else(|| envelope.get("schema_version"))?
        .as_str()?;
    if !schema.starts_with("animation.cli.result/v") {
        return None;
    }
    // `data`, `stderr`, and metadata objects are unbounded in raw shell output,
    // so cap every field while keeping small driver fields intact.
    // Optional truncation/stderr fields are omitted when empty/false so small
    // envelopes stay compact under default reduction policy.
    let (data, data_truncated) =
        capped_envelope_value(envelope.get("data"), ENVELOPE_FIELD_CAP_BYTES);
    let (context, context_truncated) =
        capped_envelope_value(envelope.get("context"), ENVELOPE_METADATA_CAP_BYTES);
    let (first_blocker, blocker_truncated) =
        capped_envelope_value(envelope.get("firstBlocker"), ENVELOPE_METADATA_CAP_BYTES);
    let (error, error_truncated) =
        capped_envelope_value(envelope.get("error"), ENVELOPE_METADATA_CAP_BYTES);
    let (next_actions, actions_truncated) =
        capped_envelope_value(envelope.get("nextActions"), ENVELOPE_METADATA_CAP_BYTES);
    let metadata_truncated =
        context_truncated || blocker_truncated || error_truncated || actions_truncated;
    let stdout_truncated = parsed
        .get("stdout_truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let stderr = parsed
        .get("stderr")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let stderr_truncated = stderr.len() > ENVELOPE_FIELD_CAP_BYTES
        || parsed
            .get("stderr_truncated")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
    let mut projection = json!({
        "summary_kind": "animation_cli_envelope",
        "status": envelope.get("status"),
        "context": context,
        "data": data,
        "first_blocker": first_blocker,
        "error": error,
        "next_actions": next_actions,
        "exit_code": parsed.get("exit_code"),
    });
    if data_truncated {
        projection["data_truncated"] = json!(true);
    }
    if metadata_truncated {
        projection["metadata_truncated"] = json!(true);
    }
    if stdout_truncated {
        projection["stdout_truncated"] = json!(true);
    }
    if stderr_truncated {
        projection["stderr_truncated"] = json!(true);
    }
    // Keep the stderr tail available for failed runs without ever emitting an
    // empty field that inflates the projection.
    if !stderr.is_empty() {
        projection["stderr"] = json!(truncate_utf8_bytes(stderr, ENVELOPE_FIELD_CAP_BYTES));
    }
    Some(projection.to_string())
}

fn capped_envelope_value(
    value: Option<&serde_json::Value>,
    cap_bytes: usize,
) -> (serde_json::Value, bool) {
    let Some(value) = value else {
        return (serde_json::Value::Null, false);
    };
    let text = match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    if text.len() <= cap_bytes {
        return (value.clone(), false);
    }
    (
        serde_json::Value::String(truncate_utf8_bytes(&text, cap_bytes)),
        true,
    )
}

fn truncate_utf8_tail_bytes(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut start = value.len().saturating_sub(max_bytes);
    while start < value.len() && !value.is_char_boundary(start) {
        start += 1;
    }
    value[start..].to_owned()
}

fn fixed_program_result_envelope(
    original_output_json: &str,
    parsed: &serde_json::Value,
    budget: usize,
) -> Option<(ToolOutputReductionTier, ToolOutputCompactionRule, String)> {
    if parsed.get("contract_kind").and_then(|v| v.as_str()) != Some("fixed_program_result/v1") {
        return None;
    }
    let mut out = parsed.as_object()?.clone();
    let mut changed = false;

    if let Some(serde_json::Value::String(text)) = out.get("stdout_prefix") {
        if text.len() > FIXED_PROGRAM_STREAM_CAP_BYTES {
            let suffix = "... [truncated]";
            let head_cap = FIXED_PROGRAM_STREAM_CAP_BYTES.saturating_sub(suffix.len());
            let capped = format!("{}{}", truncate_utf8_bytes(text, head_cap), suffix);
            out.insert(
                "stdout_prefix".to_owned(),
                serde_json::Value::String(capped),
            );
            changed = true;
        }
    }
    if let Some(serde_json::Value::String(text)) = out.get("stderr_tail") {
        if text.len() > FIXED_PROGRAM_STREAM_CAP_BYTES {
            let prefix = "[truncated] ...";
            let tail_cap = FIXED_PROGRAM_STREAM_CAP_BYTES.saturating_sub(prefix.len());
            let capped = format!("{}{}", prefix, truncate_utf8_tail_bytes(text, tail_cap));
            out.insert("stderr_tail".to_owned(), serde_json::Value::String(capped));
            changed = true;
        }
    }

    match out.get_mut("envelope") {
        Some(serde_json::Value::Object(env_map)) => {
            let keys: Vec<String> = env_map.keys().cloned().collect();
            for key in keys {
                let cap = if key == "data" {
                    ENVELOPE_FIELD_CAP_BYTES
                } else {
                    ENVELOPE_METADATA_CAP_BYTES
                };
                let (capped_val, was_truncated) = capped_envelope_value(env_map.get(&key), cap);
                if was_truncated {
                    env_map.insert(key, capped_val);
                    changed = true;
                }
            }
        }
        Some(other) if !other.is_null() => {
            let (capped_val, was_truncated) =
                capped_envelope_value(Some(other), ENVELOPE_FIELD_CAP_BYTES);
            if was_truncated {
                *other = capped_val;
                changed = true;
            }
        }
        _ => {}
    }

    // Over-budget squeeze: `link.fields` is the only mutable payload. The link
    // identity keys and the run/outcome fields must survive verbatim.
    if trim_fixed_program_link_fields(&mut out, budget) {
        changed = true;
    }
    // Safety directives and the untrusted-content boundary marker are never
    // trimmed or rewritten by any compaction stage.
    for protected in ["stop_directive", "content_trust"] {
        if let Some(value) = parsed.get(protected) {
            out.insert(protected.to_owned(), value.clone());
        }
    }

    if changed {
        Some((
            ToolOutputReductionTier::RuleCompaction,
            ToolOutputCompactionRule::JsonFieldPrune,
            serde_json::Value::Object(out).to_string(),
        ))
    } else {
        Some((
            ToolOutputReductionTier::InlineBudget,
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
        ))
    }
}

/// Caps one `progress_tail` array to the newest
/// [`FIXED_PROGRAM_PROGRESS_TAIL_CAP`] entries.
fn cap_fixed_program_progress_tail(
    object: &mut serde_json::Map<String, serde_json::Value>,
    changed: &mut bool,
) {
    if let Some(serde_json::Value::Array(lines)) = object.get("progress_tail") {
        if lines.len() > FIXED_PROGRAM_PROGRESS_TAIL_CAP {
            let retained = lines
                .iter()
                .skip(lines.len() - FIXED_PROGRAM_PROGRESS_TAIL_CAP)
                .cloned()
                .collect::<Vec<_>>();
            object.insert(
                "progress_tail".to_owned(),
                serde_json::Value::Array(retained),
            );
            *changed = true;
        }
    }
}

/// Caps the heavy `stdout_prefix` / `stderr_tail` fields of one terminal
/// managed-program result object.
fn cap_fixed_program_result_streams(
    result: &mut serde_json::Map<String, serde_json::Value>,
    changed: &mut bool,
) {
    if let Some(serde_json::Value::String(text)) = result.get("stdout_prefix") {
        if text.len() > FIXED_PROGRAM_STREAM_CAP_BYTES {
            let suffix = "... [truncated]";
            let head_cap = FIXED_PROGRAM_STREAM_CAP_BYTES.saturating_sub(suffix.len());
            result.insert(
                "stdout_prefix".to_owned(),
                serde_json::Value::String(format!(
                    "{}{}",
                    truncate_utf8_bytes(text, head_cap),
                    suffix
                )),
            );
            *changed = true;
        }
    }
    if let Some(serde_json::Value::String(text)) = result.get("stderr_tail") {
        if text.len() > FIXED_PROGRAM_STREAM_CAP_BYTES {
            let prefix = "[truncated] ...";
            let tail_cap = FIXED_PROGRAM_STREAM_CAP_BYTES.saturating_sub(prefix.len());
            result.insert(
                "stderr_tail".to_owned(),
                serde_json::Value::String(format!(
                    "{}{}",
                    prefix,
                    truncate_utf8_tail_bytes(text, tail_cap)
                )),
            );
            *changed = true;
        }
    }
}

/// Bounds a managed-async control envelope (`fixed_program_async_handle/v1`,
/// `fixed_program_poll/v1`, `fixed_program_poll_batch/v1`,
/// `fixed_program_cancel/v1`) without dropping the continuation tokens:
/// `handle_id`, `run_id`, `outcome`, and the terminal `result` identity fields
/// survive verbatim. Only the newest progress tail and the heavy terminal stream
/// fields may be capped.
fn fixed_program_async_control_envelope(
    original_output_json: &str,
    parsed: &serde_json::Value,
    budget: usize,
) -> Option<(ToolOutputReductionTier, ToolOutputCompactionRule, String)> {
    let contract_kind = parsed.get("contract_kind")?.as_str()?;
    if !matches!(
        contract_kind,
        "fixed_program_async_handle/v1"
            | "fixed_program_poll/v1"
            | "fixed_program_poll_batch/v1"
            | "fixed_program_cancel/v1"
    ) {
        return None;
    }
    let mut out = parsed.as_object()?.clone();
    let mut changed = false;
    let is_batch = contract_kind == "fixed_program_poll_batch/v1";

    if is_batch {
        if let Some(serde_json::Value::Array(completed)) = out.get_mut("completed") {
            for item in completed {
                if let Some(serde_json::Value::Object(result)) = item.get_mut("result") {
                    cap_fixed_program_result_streams(result, &mut changed);
                }
            }
        }
        if let Some(serde_json::Value::Array(running)) = out.get_mut("running") {
            for item in running {
                if let Some(entry) = item.as_object_mut() {
                    cap_fixed_program_progress_tail(entry, &mut changed);
                }
            }
        }
        if serde_json::to_string(&out).map_or(usize::MAX, |text| text.len()) > budget {
            if let Some(serde_json::Value::Array(completed)) = out.get_mut("completed") {
                for item in completed.iter_mut() {
                    if let Some(serde_json::Value::Object(result)) = item.get_mut("result") {
                        if trim_fixed_program_link_fields(result, budget) {
                            changed = true;
                        }
                    }
                }
            }
        }
    } else {
        if let Some(serde_json::Value::Array(_)) = out.get("progress_tail") {
            cap_fixed_program_progress_tail(&mut out, &mut changed);
        }
        if let Some(serde_json::Value::Object(result)) = out.get_mut("result") {
            cap_fixed_program_result_streams(result, &mut changed);
        }
        if serde_json::to_string(&out).map_or(usize::MAX, |text| text.len()) > budget {
            if let Some(serde_json::Value::Object(result)) = out.get_mut("result") {
                if trim_fixed_program_link_fields(result, budget) {
                    changed = true;
                }
            }
        }
    }
    if let Some(value) = parsed.get("content_trust") {
        out.insert("content_trust".to_owned(), value.clone());
    }
    if !is_batch {
        if let (Some(parsed_result), Some(result)) = (
            parsed.get("result").and_then(|value| value.as_object()),
            out.get_mut("result")
                .and_then(|value| value.as_object_mut()),
        ) {
            for protected in ["stop_directive", "content_trust"] {
                if let Some(value) = parsed_result.get(protected) {
                    result.insert(protected.to_owned(), value.clone());
                }
            }
        }
    }

    if changed {
        Some((
            ToolOutputReductionTier::RuleCompaction,
            ToolOutputCompactionRule::JsonFieldPrune,
            serde_json::Value::Object(out).to_string(),
        ))
    } else {
        Some((
            ToolOutputReductionTier::InlineBudget,
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
        ))
    }
}

/// Bounds the background-shell control envelopes (`shell_async_handle/v1` from a
/// promoted `native.shell.run`, `shell_poll/v1`, `shell_poll_batch/v1`, and
/// `shell_cancel/v1`) without ever dropping continuation/control fields or
/// falling back to `ShellOutputHeadTail` / `hard_truncate_projection`.
///
/// The trimming ladder is progressive and only ever rewrites text payloads:
/// 1. cap `progress_tail` to the newest [`SHELL_ASYNC_PROGRESS_TAIL_CAP`] lines;
/// 2. drop the oldest `progress_tail` entries (flat and batch `running[*]`);
/// 3. shrink flat `stdout`/`stderr` (and batch `completed[*].{stdout,stderr}`);
/// 4. as a last resort drop non-contract metadata (`error`, `command_preview`,
///    `elapsed_ms`, `throttled`, `wait_secs`) and empty `stdout`/`stderr`/
///    `progress_tail` fields.
///
/// `contract_kind`, `handle_id`, `status`, `exit_code`, `timeout_secs`,
/// `cwd_relative`, `output_artifacts`, `execpolicy_family`, `completed`,
/// `running`, `lost`, and `content_trust` are never removed, and the returned
/// projection is always valid JSON.
fn shell_async_control_envelope(
    original_output_json: &str,
    parsed: &serde_json::Value,
    budget: usize,
) -> Option<(ToolOutputReductionTier, ToolOutputCompactionRule, String)> {
    let contract_kind = parsed.get("contract_kind")?.as_str()?;
    if !matches!(
        contract_kind,
        "shell_async_handle/v1" | "shell_poll/v1" | "shell_poll_batch/v1" | "shell_cancel/v1"
    ) {
        return None;
    }
    let mut out = parsed.as_object()?.clone();
    let mut changed = false;
    let is_batch = contract_kind == "shell_poll_batch/v1";

    if is_batch {
        if let Some(serde_json::Value::Array(running)) = out.get_mut("running") {
            for item in running {
                if let Some(entry) = item.as_object_mut() {
                    cap_shell_async_progress_tail(entry, &mut changed);
                }
            }
        }
    } else {
        cap_shell_async_progress_tail(&mut out, &mut changed);
    }

    let mut guard = 0usize;
    while shell_async_serialized_len(&out) > budget && guard < 512 {
        guard += 1;
        if trim_one_shell_async_progress_entry(&mut out, is_batch) {
            changed = true;
            continue;
        }
        let excess = shell_async_serialized_len(&out).saturating_sub(budget);
        if shrink_one_shell_async_stream(&mut out, is_batch, excess) {
            changed = true;
            continue;
        }
        if strip_one_shell_async_optional_field(&mut out, is_batch) {
            changed = true;
            continue;
        }
        break;
    }

    if let Some(value) = parsed.get("content_trust") {
        out.insert("content_trust".to_owned(), value.clone());
    }

    if changed {
        Some((
            ToolOutputReductionTier::RuleCompaction,
            ToolOutputCompactionRule::JsonFieldPrune,
            serde_json::Value::Object(out).to_string(),
        ))
    } else {
        Some((
            ToolOutputReductionTier::InlineBudget,
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
        ))
    }
}

fn shell_async_serialized_len(out: &serde_json::Map<String, serde_json::Value>) -> usize {
    serde_json::to_string(out).map_or(usize::MAX, |text| text.len())
}

/// Caps one `progress_tail` array to the newest
/// [`SHELL_ASYNC_PROGRESS_TAIL_CAP`] entries.
fn cap_shell_async_progress_tail(
    object: &mut serde_json::Map<String, serde_json::Value>,
    changed: &mut bool,
) {
    if let Some(serde_json::Value::Array(lines)) = object.get("progress_tail") {
        if lines.len() > SHELL_ASYNC_PROGRESS_TAIL_CAP {
            let retained = lines
                .iter()
                .skip(lines.len() - SHELL_ASYNC_PROGRESS_TAIL_CAP)
                .cloned()
                .collect::<Vec<_>>();
            object.insert(
                "progress_tail".to_owned(),
                serde_json::Value::Array(retained),
            );
            *changed = true;
        }
    }
}

/// Drops the oldest `progress_tail` entry from the flat envelope or the largest
/// batch `running[*].progress_tail`, keeping the newest lines.
fn trim_one_shell_async_progress_entry(
    out: &mut serde_json::Map<String, serde_json::Value>,
    is_batch: bool,
) -> bool {
    if is_batch {
        let Some(serde_json::Value::Array(running)) = out.get_mut("running") else {
            return false;
        };
        let mut target: Option<(usize, usize)> = None;
        for (index, row) in running.iter().enumerate() {
            if let Some(serde_json::Value::Array(lines)) = row.get("progress_tail") {
                if !lines.is_empty() && target.map_or(true, |(_, len)| lines.len() > len) {
                    target = Some((index, lines.len()));
                }
            }
        }
        let Some((index, _)) = target else {
            return false;
        };
        let Some(serde_json::Value::Array(lines)) = running[index].get_mut("progress_tail") else {
            return false;
        };
        lines.remove(0);
        true
    } else {
        let Some(serde_json::Value::Array(lines)) = out.get_mut("progress_tail") else {
            return false;
        };
        if lines.is_empty() {
            return false;
        }
        lines.remove(0);
        true
    }
}

enum ShellAsyncStreamSlot {
    Root(&'static str),
    CompletedRow(usize, &'static str),
}

fn shell_async_stream_slots(
    out: &serde_json::Map<String, serde_json::Value>,
    is_batch: bool,
) -> Vec<(ShellAsyncStreamSlot, usize)> {
    let mut slots = Vec::new();
    if is_batch {
        if let Some(serde_json::Value::Array(completed)) = out.get("completed") {
            for (index, row) in completed.iter().enumerate() {
                for key in ["stdout", "stderr"] {
                    if let Some(len) = row
                        .get(key)
                        .and_then(serde_json::Value::as_str)
                        .map(str::len)
                    {
                        if len > 0 {
                            slots.push((ShellAsyncStreamSlot::CompletedRow(index, key), len));
                        }
                    }
                }
            }
        }
    } else {
        for key in ["stdout", "stderr"] {
            if let Some(len) = out
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::len)
            {
                if len > 0 {
                    slots.push((ShellAsyncStreamSlot::Root(key), len));
                }
            }
        }
    }
    slots
}

fn shell_async_stream_mut<'a>(
    out: &'a mut serde_json::Map<String, serde_json::Value>,
    slot: &ShellAsyncStreamSlot,
) -> Option<&'a mut String> {
    let value = match slot {
        ShellAsyncStreamSlot::Root(key) => out.get_mut(*key)?,
        ShellAsyncStreamSlot::CompletedRow(index, key) => {
            out.get_mut("completed")?.get_mut(*index)?.get_mut(*key)?
        }
    };
    match value {
        serde_json::Value::String(text) => Some(text),
        _ => None,
    }
}

/// Shrinks the largest remaining flat or batch-completed text stream by the
/// measured overage (halving it while it alone exceeds the overage) so both
/// streams share the remaining budget instead of starving in field order.
fn shrink_one_shell_async_stream(
    out: &mut serde_json::Map<String, serde_json::Value>,
    is_batch: bool,
    excess: usize,
) -> bool {
    let Some((slot, len)) = shell_async_stream_slots(out, is_batch)
        .into_iter()
        .max_by_key(|(_, len)| *len)
    else {
        return false;
    };
    let shrink = if excess >= len {
        (len / 2).max(1)
    } else {
        excess.max(1).min(len)
    };
    let new_len = len.saturating_sub(shrink);
    let Some(text) = shell_async_stream_mut(out, &slot) else {
        return false;
    };
    let truncated = truncate_utf8_bytes(text, new_len);
    *text = truncated;
    true
}

/// Last-resort squeeze for budgets too tight to hold even empty text streams:
/// removes only non-contract metadata and empty stream/progress fields, never
/// the control fields required for continuation (`handle_id`, `status`,
/// `exit_code`, `timeout_secs`, `cwd_relative`, `output_artifacts`,
/// `execpolicy_family`, `completed`, `running`, `content_trust`).
fn strip_one_shell_async_optional_field(
    out: &mut serde_json::Map<String, serde_json::Value>,
    is_batch: bool,
) -> bool {
    const MAX_COMPACTED_ERROR_BYTES: usize = 64;
    if is_batch {
        // 1. Zero-information empty streams and empty progress tails first.
        if let Some(serde_json::Value::Array(completed)) = out.get_mut("completed") {
            for row in completed.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    if remove_empty_shell_async_string(map, "stdout")
                        || remove_empty_shell_async_string(map, "stderr")
                    {
                        return true;
                    }
                }
            }
        }
        if let Some(serde_json::Value::Array(running)) = out.get_mut("running") {
            for row in running.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    if remove_empty_shell_async_array(map, "progress_tail") {
                        return true;
                    }
                }
            }
        }
        // 2. Low-priority display metadata.
        if let Some(serde_json::Value::Array(completed)) = out.get_mut("completed") {
            for row in completed.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    for key in ["command_preview", "elapsed_ms"] {
                        if map.remove(key).is_some() {
                            return true;
                        }
                    }
                }
            }
        }
        if let Some(serde_json::Value::Array(running)) = out.get_mut("running") {
            for row in running.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    for key in ["command_preview", "elapsed_ms"] {
                        if map.remove(key).is_some() {
                            return true;
                        }
                    }
                }
            }
        }
        // 3. Cap verbose error strings before removing error/throttled altogether.
        if let Some(serde_json::Value::Array(completed)) = out.get_mut("completed") {
            for row in completed.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    if cap_shell_async_error(map, MAX_COMPACTED_ERROR_BYTES) {
                        return true;
                    }
                }
            }
        }
        if let Some(serde_json::Value::Array(running)) = out.get_mut("running") {
            for row in running.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    if cap_shell_async_error(map, MAX_COMPACTED_ERROR_BYTES) {
                        return true;
                    }
                }
            }
        }
        // 4. Last resort: drop throttled hints, then error fields.
        if let Some(serde_json::Value::Array(running)) = out.get_mut("running") {
            for row in running.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    if map.remove("throttled").is_some() {
                        return true;
                    }
                }
            }
        }
        if out.remove("throttled").is_some() {
            return true;
        }
        if let Some(serde_json::Value::Array(completed)) = out.get_mut("completed") {
            for row in completed.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    if map.remove("error").is_some() {
                        return true;
                    }
                }
            }
        }
        if let Some(serde_json::Value::Array(running)) = out.get_mut("running") {
            for row in running.iter_mut() {
                if let Some(map) = row.as_object_mut() {
                    if map.remove("error").is_some() {
                        return true;
                    }
                }
            }
        }
        false
    } else {
        // 1. Zero-information empty streams and empty progress tails first.
        for key in ["stdout", "stderr"] {
            if remove_empty_shell_async_string(out, key) {
                return true;
            }
        }
        if remove_empty_shell_async_array(out, "progress_tail") {
            return true;
        }
        // 2. Low-priority display metadata.
        for key in ["command_preview", "elapsed_ms", "wait_secs"] {
            if out.remove(key).is_some() {
                return true;
            }
        }
        // 3. Cap verbose error strings before removing error/throttled altogether.
        if cap_shell_async_error(out, MAX_COMPACTED_ERROR_BYTES) {
            return true;
        }
        // 4. Last resort: drop throttled hint, then error field.
        for key in ["throttled", "error"] {
            if out.remove(key).is_some() {
                return true;
            }
        }
        false
    }
}

fn cap_shell_async_error(
    map: &mut serde_json::Map<String, serde_json::Value>,
    max_bytes: usize,
) -> bool {
    let Some(current) = map.get("error").and_then(serde_json::Value::as_str) else {
        return false;
    };
    if current.len() <= max_bytes {
        return false;
    }
    let capped = truncate_utf8_bytes(current, max_bytes);
    if capped.len() >= current.len() {
        return false;
    }
    map.insert("error".to_owned(), serde_json::Value::String(capped));
    true
}

fn remove_empty_shell_async_string(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> bool {
    if map
        .get(key)
        .is_some_and(|value| value.as_str().is_some_and(str::is_empty))
    {
        return map.remove(key).is_some();
    }
    false
}

fn remove_empty_shell_async_array(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> bool {
    if map
        .get(key)
        .is_some_and(|value| value.as_array().is_some_and(|lines| lines.is_empty()))
    {
        return map.remove(key).is_some();
    }
    false
}

fn fixed_program_result_serialized_len(out: &serde_json::Map<String, serde_json::Value>) -> usize {
    serde_json::to_string(out).map_or(usize::MAX, |text| text.len())
}

/// Trims only `link.fields` when a `fixed_program_result/v1` projection exceeds
/// the configured budget. `run_id`, `intent_id`, `recovery_of`,
/// `write_in_flight`, and the `link` identity keys (`schemaVersion`, `intentId`,
/// `lastObservation`, `nextRead`) are retained.
fn trim_fixed_program_link_fields(
    out: &mut serde_json::Map<String, serde_json::Value>,
    budget: usize,
) -> bool {
    if fixed_program_result_serialized_len(out) <= budget {
        return false;
    }
    let mut trimmed = false;
    {
        let Some(serde_json::Value::Object(link)) = out.get_mut("link") else {
            return false;
        };
        let Some(serde_json::Value::Object(fields)) = link.get_mut("fields") else {
            return false;
        };
        if fields.is_empty() {
            return false;
        }
        let oversized: Vec<String> = fields
            .iter()
            .filter(|(_, value)| value.to_string().len() > FIXED_PROGRAM_LINK_FIELD_CAP_BYTES)
            .map(|(key, _)| key.clone())
            .collect();
        for key in oversized {
            fields.remove(&key);
            trimmed = true;
        }
    }
    if fixed_program_result_serialized_len(out) > budget {
        if let Some(serde_json::Value::Object(link)) = out.get_mut("link") {
            if let Some(serde_json::Value::Object(fields)) = link.get_mut("fields") {
                if !fields.is_empty() {
                    fields.clear();
                    trimmed = true;
                }
            }
        }
    }
    trimmed
}

fn mcp_tool_output_envelope(
    original_output_json: &str,
    parsed: &serde_json::Value,
    budget: usize,
) -> Option<(ToolOutputReductionTier, ToolOutputCompactionRule, String)> {
    if parsed.get("contract_kind").and_then(|v| v.as_str()) != Some("mcp_tool_output") {
        return None;
    }
    let mut out = parsed.as_object()?.clone();
    let mut changed = false;
    let fits = |out: &serde_json::Map<String, serde_json::Value>| {
        serde_json::to_string(out).map_or(usize::MAX, |text| text.len()) <= budget
    };
    if !fits(&out) {
        if let Some(serde_json::Value::String(text)) = out.get("output_json").cloned() {
            let cap = ENVELOPE_FIELD_CAP_BYTES.saturating_sub(16);
            if text.len() > cap {
                out.insert(
                    "output_json".to_owned(),
                    serde_json::Value::String(format!(
                        "{}... [truncated]",
                        truncate_utf8_bytes(&text, cap)
                    )),
                );
                changed = true;
            }
        }
        if let Some(serde_json::Value::Object(preview)) = out.get_mut("mcp_preview") {
            for key in ["summary_json", "rollback_hint"] {
                if let Some(serde_json::Value::String(text)) = preview.get(key) {
                    if text.len() > ENVELOPE_METADATA_CAP_BYTES {
                        preview.insert(
                            key.to_owned(),
                            serde_json::Value::String(truncate_utf8_bytes(
                                text,
                                ENVELOPE_METADATA_CAP_BYTES,
                            )),
                        );
                        changed = true;
                    }
                }
            }
        }
        let mut guard = 0usize;
        while !fits(&out) && guard < 8 {
            guard += 1;
            let Some(serde_json::Value::String(text)) = out.get("output_json").cloned() else {
                break;
            };
            if text.len() <= 64 {
                break;
            }
            let overflow = serde_json::to_string(&out)
                .map_or(0, |encoded| encoded.len())
                .saturating_sub(budget)
                .max(64);
            let keep = text.len().saturating_sub(overflow).max(32);
            let mut keep = keep.min(text.len());
            while keep > 0 && !text.is_char_boundary(keep) {
                keep -= 1;
            }
            if keep == 0 {
                break;
            }
            out.insert(
                "output_json".to_owned(),
                serde_json::Value::String(format!(
                    "{}... [truncated]",
                    truncate_utf8_bytes(
                        &text,
                        keep.min(ENVELOPE_FIELD_CAP_BYTES.saturating_sub(16))
                    )
                )),
            );
            changed = true;
        }
    }
    for protected in ["content_trust", "stop_directive"] {
        if let Some(value) = parsed.get(protected) {
            out.insert(protected.to_owned(), value.clone());
        }
    }
    if changed {
        Some((
            ToolOutputReductionTier::RuleCompaction,
            ToolOutputCompactionRule::JsonFieldPrune,
            serde_json::Value::Object(out).to_string(),
        ))
    } else {
        Some((
            ToolOutputReductionTier::InlineBudget,
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
        ))
    }
}

fn skill_reference_result_envelope(
    original_output_json: &str,
    parsed: &serde_json::Value,
) -> Option<(ToolOutputReductionTier, ToolOutputCompactionRule, String)> {
    const MAX_SKILL_REF_OUTPUT_BYTES: usize = 24 * 1024;
    let obj = parsed.as_object()?;
    if obj.get("contract_kind").and_then(|v| v.as_str()) != Some("skill_reference/v1") {
        return None;
    }
    if original_output_json.len() <= MAX_SKILL_REF_OUTPUT_BYTES {
        return Some((
            ToolOutputReductionTier::InlineBudget,
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
        ));
    }
    let Some(full_content) = obj.get("content").and_then(|v| v.as_str()) else {
        return None;
    };
    let mut out = obj.clone();
    let mut lo = 0usize;
    let mut hi = full_content.len();
    let mut best_json = None;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let candidate = truncate_utf8_bytes(full_content, mid);
        let candidate_len = candidate.len();
        out.insert("content".to_owned(), serde_json::Value::String(candidate));
        out.insert(
            "returned_bytes".to_owned(),
            serde_json::json!(candidate_len),
        );
        out.insert("truncated".to_owned(), serde_json::Value::Bool(true));
        let encoded = serde_json::Value::Object(out.clone()).to_string();
        if encoded.len() <= MAX_SKILL_REF_OUTPUT_BYTES {
            best_json = Some(encoded);
            if mid == full_content.len() {
                break;
            }
            lo = mid + 1;
        } else {
            if candidate_len == 0 {
                break;
            }
            hi = candidate_len.saturating_sub(1);
        }
    }
    best_json.map(|encoded| {
        (
            ToolOutputReductionTier::RuleCompaction,
            ToolOutputCompactionRule::JsonFieldPrune,
            encoded,
        )
    })
}

fn shell_has_preserved_fields(parsed: &serde_json::Value) -> bool {
    [
        "content_trust",
        "output_artifacts",
        "output_artifacts_unavailable",
        "cwd_relative",
        "execpolicy_family",
    ]
    .iter()
    .any(|key| parsed.get(*key).is_some())
}

fn attach_shell_preserved_fields_to_json(
    summary_json: String,
    parsed: &serde_json::Value,
) -> String {
    if !shell_has_preserved_fields(parsed) {
        return summary_json;
    }
    let Ok(mut summary) = serde_json::from_str::<serde_json::Value>(&summary_json) else {
        return summary_json;
    };
    let Some(map) = summary.as_object_mut() else {
        return summary_json;
    };
    for key in [
        "exit_code",
        "content_trust",
        "output_artifacts",
        "output_artifacts_unavailable",
        "cwd_relative",
        "execpolicy_family",
        "stdout_truncated",
        "stderr_truncated",
    ] {
        if let Some(value) = parsed.get(key) {
            map.entry(key.to_owned()).or_insert_with(|| value.clone());
        }
    }
    summary.to_string()
}

fn compact_shell_offload_result(parsed: &serde_json::Value, budget: usize) -> String {
    let mut kept = serde_json::Map::new();
    kept.insert("summary_kind".to_owned(), json!("shell_output_artifacts"));
    for key in [
        "exit_code",
        "content_trust",
        "output_artifacts",
        "output_artifacts_unavailable",
        "cwd_relative",
        "execpolicy_family",
        "stdout_truncated",
        "stderr_truncated",
        "timed_out",
    ] {
        if let Some(value) = parsed.get(key) {
            kept.insert(key.to_owned(), value.clone());
        }
    }
    let stdout = parsed
        .get("stdout")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let stderr = parsed
        .get("stderr")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let base_len = serde_json::Value::Object(kept.clone()).to_string().len();
    // Reserve the two stream-key wrappers so previews never push past budget.
    let remaining = budget.saturating_sub(base_len + 32);
    let total = stdout.len() + stderr.len();
    let mut stdout_cap = if total > 0 {
        remaining * stdout.len() / total
    } else {
        0
    };
    let mut stderr_cap = if total > 0 {
        remaining.saturating_sub(stdout_cap)
    } else {
        0
    };
    loop {
        let mut candidate = kept.clone();
        if stdout_cap > 0 && !stdout.is_empty() {
            candidate.insert(
                "stdout".to_owned(),
                serde_json::Value::String(compact_stream_preview(stdout, stdout_cap)),
            );
        }
        if stderr_cap > 0 && !stderr.is_empty() {
            candidate.insert(
                "stderr".to_owned(),
                serde_json::Value::String(compact_stream_preview(stderr, stderr_cap)),
            );
        }
        let serialized = serde_json::Value::Object(candidate).to_string();
        if serialized.len() <= budget || (stdout_cap == 0 && stderr_cap == 0) {
            return serialized;
        }
        // JSON escaping can expand quotes/control bytes; shrink the larger
        // preview until the serialized envelope fits the remaining budget.
        let excess = serialized.len() - budget;
        if stdout_cap >= stderr_cap && stdout_cap > 0 {
            let shrink = excess.max(1).max(stdout_cap / 4).min(stdout_cap);
            stdout_cap -= shrink;
        } else if stderr_cap > 0 {
            let shrink = excess.max(1).max(stderr_cap / 4).min(stderr_cap);
            stderr_cap -= shrink;
        } else {
            return serialized;
        }
    }
}

fn compact_stream_preview(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    const MARKER: &str = "...[truncated]...";
    if max_bytes <= MARKER.len() {
        let mut end = max_bytes;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        return text[..end].to_owned();
    }
    let content = max_bytes - MARKER.len();
    let mut head_end = content / 2;
    while head_end > 0 && !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = text.len() - (content - head_end);
    while tail_start < text.len() && !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    format!("{}{}{}", &text[..head_end], MARKER, &text[tail_start..])
}

fn compact_output(
    tool_name: &str,
    original_output_json: &str,
    budget: usize,
) -> Result<(ToolOutputCompactionRule, String)> {
    if matches!(tool_name, "skill.recommend" | "skill.preview") {
        return compact_skill_discovery_output(tool_name, original_output_json);
    }

    if matches!(
        tool_name,
        "native.fs.list" | "native.fs.glob" | "native.fs.grep"
    ) {
        return compact_filesystem_json_output(tool_name, original_output_json);
    }

    if matches!(tool_name, "native.fs.edit" | "native.fs.patch") {
        let parsed: serde_json::Value = serde_json::from_str(original_output_json)?;
        if parsed.get("contract_kind").and_then(|value| value.as_str())
            == Some("coder_mutation_outcome")
        {
            return Ok((
                ToolOutputCompactionRule::JsonFieldPrune,
                json!({
                    "contract_kind": "coder_mutation_outcome",
                    "summary_kind": "coder_mutation_summary",
                    "tool_name": parsed.get("tool_name").cloned().unwrap_or(serde_json::Value::Null),
                    "status": parsed.get("status").cloned().unwrap_or(serde_json::Value::Null),
                    "reason_code": parsed.get("reason_code").cloned().unwrap_or(serde_json::Value::Null),
                    "message": parsed.get("message").cloned().unwrap_or(serde_json::Value::Null),
                    "changed_files": parsed.get("changed_files").cloned().unwrap_or_else(|| serde_json::json!([])),
                    "approval_id": parsed.get("approval_id").cloned().unwrap_or(serde_json::Value::Null),
                    "rollback_hint": parsed.get("rollback_hint").cloned().unwrap_or(serde_json::Value::Null),
                })
                .to_string(),
            ));
        }
    }

    if matches!(
        tool_name,
        "native.git.status" | "native.git.log" | "native.git.diff" | "native.git.show"
    ) {
        let parsed: serde_json::Value = serde_json::from_str(original_output_json)?;
        if parsed.get("contract_kind").and_then(|value| value.as_str())
            == Some("readonly_git_output")
        {
            let stdout = parsed
                .get("stdout")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            return Ok((
                ToolOutputCompactionRule::JsonFieldPrune,
                json!({
                    "contract_kind": "readonly_git_output",
                    "summary_kind": "readonly_git_summary",
                    "tool_name": parsed.get("tool_name").cloned().unwrap_or(serde_json::Value::Null),
                    "query_kind": parsed.get("query_kind").cloned().unwrap_or(serde_json::Value::Null),
                    "state": parsed.get("state").cloned().unwrap_or(serde_json::Value::Null),
                    "repo_root": parsed.get("repo_root").cloned().unwrap_or(serde_json::Value::Null),
                    "ref_name": parsed.get("ref_name").cloned().unwrap_or(serde_json::Value::Null),
                    "pathspecs": parsed.get("pathspecs").cloned().unwrap_or_else(|| serde_json::json!([])),
                    "selected_lines": stdout.lines().take(12).collect::<Vec<_>>(),
                    "truncated": parsed.get("truncated").cloned().unwrap_or(serde_json::json!(false)),
                    "original_bytes": parsed.get("original_bytes").cloned().unwrap_or(serde_json::json!(0)),
                    "output_bytes": parsed.get("output_bytes").cloned().unwrap_or(serde_json::json!(0)),
                    "reason_code": parsed.get("reason_code").cloned().unwrap_or(serde_json::Value::Null),
                })
                .to_string(),
            ));
        }
    }

    if tool_name.starts_with("skill.") {
        let parsed: serde_json::Value = serde_json::from_str(original_output_json)?;
        if parsed.get("contract_kind").and_then(|value| value.as_str())
            == Some("local_executable_tool_output")
        {
            return Ok((
                ToolOutputCompactionRule::JsonFieldPrune,
                json!({
                    "contract_kind": "local_executable_tool_output",
                    "summary_kind": "local_executable_summary",
                    "source_kind": parsed.get("source_kind").cloned().unwrap_or(serde_json::Value::Null),
                    "source_id": parsed.get("source_id").cloned().unwrap_or(serde_json::Value::Null),
                    "source_version": parsed.get("source_version").cloned().unwrap_or(serde_json::Value::Null),
                    "tool_name": parsed.get("tool_name").cloned().unwrap_or(serde_json::Value::Null),
                    "exit_status": parsed.get("exit_status").cloned().unwrap_or(serde_json::json!(-1)),
                    "original_bytes": parsed.get("original_bytes").cloned().unwrap_or(serde_json::json!(0)),
                    "returned_bytes": parsed.get("returned_bytes").cloned().unwrap_or(serde_json::json!(0)),
                    "max_result_bytes": parsed.get("max_result_bytes").cloned().unwrap_or(serde_json::json!(0)),
                    "truncated": parsed.get("truncated").cloned().unwrap_or(serde_json::json!(false)),
                    "reason_code": parsed.get("reason_code").cloned().unwrap_or(serde_json::Value::Null),
                    "redaction_marker": parsed.get("redaction_marker").cloned().unwrap_or(serde_json::Value::Null),
                    "failure_chain": parsed.get("failure_chain").cloned().unwrap_or(serde_json::Value::Null),
                    "recovery_hint": parsed.get("recovery_hint").cloned().unwrap_or(serde_json::Value::Null),
                })
                .to_string(),
            ));
        }
    }

    if tool_name != "native.shell.run" {
        return Ok((
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
        ));
    }

    let parsed: serde_json::Value = serde_json::from_str(original_output_json)?;
    if parsed.get("output_artifacts").is_some()
        || parsed.get("output_artifacts_unavailable").is_some()
    {
        return Ok((
            ToolOutputCompactionRule::JsonFieldPrune,
            compact_shell_offload_result(&parsed, budget),
        ));
    }
    if let Some(envelope) = animation_cli_envelope(&parsed) {
        return Ok((
            ToolOutputCompactionRule::JsonFieldPrune,
            attach_shell_preserved_fields_to_json(envelope, &parsed),
        ));
    }
    if parsed.get("reason_code").and_then(|value| value.as_str())
        == Some("shell.duplicate_successful_command")
    {
        let previous = parsed.get("previous_result");
        if previous.is_some_and(|value| value.to_string().len() <= 16 * 1024) {
            return Ok((
                ToolOutputCompactionRule::JsonFieldPrune,
                json!({
                    "status": "not_executed",
                    "reason_code": "shell.duplicate_successful_command",
                    "previous_tool_call_id": parsed.get("previous_tool_call_id"),
                    "previous_result": previous,
                    "previous_output_complete": true,
                })
                .to_string(),
            ));
        }
        let previous_stdout = previous
            .and_then(|value| value.get("stdout"))
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        let previous_stderr = previous
            .and_then(|value| value.get("stderr"))
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        return Ok((
            ToolOutputCompactionRule::JsonFieldPrune,
            json!({
                "status": "not_executed",
                "reason_code": "shell.duplicate_successful_command",
                "previous_tool_call_id": parsed.get("previous_tool_call_id"),
                "previous_exit_code": previous.and_then(|value| value.get("exit_code")),
                "previous_output_complete": false,
                "previous_stdout_head": first_lines(previous_stdout, 12)
                    .into_iter()
                    .map(|line| truncate_utf8_bytes(&line, 512))
                    .collect::<Vec<_>>(),
                "previous_stdout_tail": last_lines(previous_stdout, 12)
                    .into_iter()
                    .map(|line| truncate_utf8_bytes(&line, 512))
                    .collect::<Vec<_>>(),
                "previous_stderr_tail": last_lines(previous_stderr, 8)
                    .into_iter()
                    .map(|line| truncate_utf8_bytes(&line, 256))
                    .collect::<Vec<_>>(),
                "next_step": "Answer from the previous result; use repeat_reason if a fresh run is needed."
            })
            .to_string(),
        ));
    }
    let stdout = parsed
        .get("stdout")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let stderr = parsed
        .get("stderr")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let exit_code = parsed
        .get("exit_code")
        .and_then(|value| value.as_i64())
        .unwrap_or(-1);
    let stdout_truncated = parsed
        .get("stdout_truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let stderr_truncated = parsed
        .get("stderr_truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

    if stdout.contains("git status") {
        return Ok((
            ToolOutputCompactionRule::GitStatusSummary,
            attach_shell_preserved_fields_to_json(
                json!({
                "exit_code": exit_code,
                "summary_kind": "git_status",
                "sandbox_working_directory": parsed.get("sandbox_working_directory"),
                "workspace_view": parsed.get("workspace_view"),
                "host_absolute_paths_available": parsed.get("host_absolute_paths_available"),
                "workspace_path_hint": parsed.get("workspace_path_hint"),
                "selected_lines": select_git_status_lines(stdout),
                "stderr": summarize_tail(stderr, 8),
                "stdout_truncated": stdout_truncated,
                "stderr_truncated": stderr_truncated,
                })
                .to_string(),
                &parsed,
            ),
        ));
    }

    if stdout.contains("cargo test") || stdout.contains("test result:") {
        let mut summary = json!({
            "exit_code": exit_code,
            "summary_kind": "cargo_test",
            "selected_lines": select_cargo_test_lines(stdout),
        });
        for key in [
            "sandbox_working_directory",
            "workspace_view",
            "host_absolute_paths_available",
            "workspace_path_hint",
        ] {
            if let Some(value) = parsed.get(key).filter(|value| !value.is_null()) {
                summary[key] = value.clone();
            }
        }
        return Ok((
            ToolOutputCompactionRule::CargoTestSummary,
            attach_shell_preserved_fields_to_json(summary.to_string(), &parsed),
        ));
    }

    let summary = attach_shell_preserved_fields_to_json(
        json!({
        "exit_code": exit_code,
        "summary_kind": "shell_head_tail",
        "sandbox_working_directory": parsed.get("sandbox_working_directory"),
        "workspace_view": parsed.get("workspace_view"),
        "host_absolute_paths_available": parsed.get("host_absolute_paths_available"),
        "workspace_path_hint": parsed.get("workspace_path_hint"),
        "stdout_head": first_lines(stdout, 12),
        "stdout_tail": last_lines(stdout, 12),
        "stderr_tail": last_lines(stderr, 8),
        "stdout_line_count": stdout.lines().count(),
        "stderr_line_count": stderr.lines().count(),
        "stdout_truncated": stdout_truncated,
        "stderr_truncated": stderr_truncated,
        })
        .to_string(),
        &parsed,
    );
    // A short stream appears in both head and tail. If the summary expands,
    // keep only the replay fields whose stream contents already fit in full.
    if summary.len() > original_output_json.len()
        && original_output_json.len() <= budget
        && stdout.lines().count() <= 24
        && stderr.lines().count() <= 8
        && parsed
            .get("stdout")
            .is_some_and(serde_json::Value::is_string)
        && parsed
            .get("stderr")
            .is_some_and(serde_json::Value::is_string)
    {
        let mut inline = parsed;
        if let Some(fields) = inline.as_object_mut() {
            fields.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "exit_code"
                        | "stdout"
                        | "stderr"
                        | "timed_out"
                        | "stdout_truncated"
                        | "stderr_truncated"
                        | "content_trust"
                        | "cwd_relative"
                        | "execpolicy_family"
                        | "sandbox_working_directory"
                        | "workspace_view"
                        | "host_absolute_paths_available"
                        | "workspace_path_hint"
                )
            });
            let inline = inline.to_string();
            let rule = if inline == original_output_json {
                ToolOutputCompactionRule::None
            } else {
                ToolOutputCompactionRule::JsonFieldPrune
            };
            return Ok((rule, inline));
        }
    }
    Ok((ToolOutputCompactionRule::ShellOutputHeadTail, summary))
}

fn compact_skill_discovery_output(
    tool_name: &str,
    original_output_json: &str,
) -> Result<(ToolOutputCompactionRule, String)> {
    let parsed: serde_json::Value = serde_json::from_str(original_output_json)?;
    let expected_contract = if tool_name == "skill.recommend" {
        "skill_recommendation"
    } else {
        "skill_preview"
    };
    if parsed.get("contract_kind").and_then(|value| value.as_str()) != Some(expected_contract) {
        return Ok((
            ToolOutputCompactionRule::JsonFieldPrune,
            json!({
                "contract_kind": expected_contract,
                "summary_kind": "skill_discovery_invalid_contract",
                "reason_code": "skill.discovery.invalid_contract",
            })
            .to_string(),
        ));
    }

    let fields = if tool_name == "skill.recommend" {
        [
            "contract_kind",
            "catalog_scope",
            "catalog_generated_at",
            "entries",
            "matched_count",
            "returned_count",
            "omitted_counts",
            "reason_codes",
            "human_summary",
            "next_action",
            "omitted_unknown_active_skill_count",
        ]
        .as_slice()
    } else {
        [
            "contract_kind",
            "content_identity",
            "metadata",
            "catalog_generated_at",
            "posture",
            "match_reason_codes",
            "diagnostics",
            "linked_files",
            "budget",
            "executable",
            "proposal",
            "reason_codes",
            "next_action",
            "omitted_counts",
            "human_summary",
        ]
        .as_slice()
    };
    let mut projection = serde_json::Map::new();
    for field in fields {
        if let Some(value) = parsed.get(*field) {
            let value = if matches!(*field, "entries" | "linked_files") {
                value
                    .as_array()
                    .map(|items| serde_json::Value::Array(items.iter().take(5).cloned().collect()))
                    .unwrap_or_else(|| value.clone())
            } else {
                value.clone()
            };
            projection.insert((*field).to_owned(), value);
        }
    }
    projection.insert(
        "summary_kind".to_owned(),
        serde_json::Value::String("skill_discovery_metadata_summary".to_owned()),
    );
    Ok((
        ToolOutputCompactionRule::JsonFieldPrune,
        serde_json::Value::Object(projection).to_string(),
    ))
}

// File pagination and scan state must survive every generic reduction stage.
fn filesystem_projection(original: &str, budget: usize) -> Result<Option<String>> {
    let mut parsed: serde_json::Value = match serde_json::from_str(original) {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    let is_read = parsed.get("file_version").is_some() && parsed.get("offset_bytes").is_some();
    let is_scan = parsed.get("scan_complete").is_some()
        && (parsed.get("entries").is_some() || parsed.get("matches").is_some());
    if !is_read && !is_scan {
        return Ok(None);
    }
    // Redaction changes byte positions. Reject that projection rather than inventing a cursor.
    if contains_secret_like_value(original) {
        return Err(anyhow::anyhow!("fs.projection_redacted"));
    }
    if is_read {
        let result =
            serde_json::from_value(parsed).map_err(|_| anyhow::anyhow!("fs.invalid_result"))?;
        return super::filesystem_result::finish_read_result(result, budget).map(Some);
    }
    if original.len() <= budget {
        return Ok(Some(original.to_owned()));
    }
    let field = if parsed.get("entries").is_some() {
        "entries"
    } else {
        "matches"
    };
    let sample = if field == "entries" {
        "sample_entries"
    } else {
        "sample_matches"
    };
    let mut items = parsed
        .as_object_mut()
        .unwrap()
        .remove(field)
        .unwrap_or(json!([]));
    items
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("fs.invalid_result"))?
        .truncate(5);
    parsed["summary_kind"] = parsed["summary_rule"].clone();
    parsed["sampled"] = json!(true);
    parsed[sample] = items;
    loop {
        let output = parsed.to_string();
        if output.len() <= budget {
            return Ok(Some(output));
        }
        if parsed[sample].as_array_mut().and_then(Vec::pop).is_none() {
            return Err(anyhow::anyhow!("fs.result_metadata_too_large"));
        }
    }
}

fn compact_filesystem_json_output(
    tool_name: &str,
    original_output_json: &str,
) -> Result<(ToolOutputCompactionRule, String)> {
    if let Some(output) = filesystem_projection(original_output_json, 8192)? {
        return Ok((ToolOutputCompactionRule::JsonFieldPrune, output));
    }
    let parsed: serde_json::Value = serde_json::from_str(original_output_json)?;
    let summary_kind = parsed
        .get("summary_rule")
        .and_then(|value| value.as_str())
        .unwrap_or(match tool_name {
            "native.fs.list" => "filesystem_listing_summary",
            "native.fs.glob" => "filesystem_glob_summary",
            "native.fs.grep" => "filesystem_grep_summary",
            _ => "filesystem_summary",
        });
    let sample_field = if tool_name == "native.fs.list" {
        "entries"
    } else {
        "matches"
    };
    let sample_name = if tool_name == "native.fs.list" {
        "sample_entries"
    } else {
        "sample_matches"
    };
    let sample = parsed
        .get(sample_field)
        .and_then(|value| value.as_array())
        .map(|items| items.iter().take(5).cloned().collect::<Vec<_>>())
        .unwrap_or_default();

    let mut summary = json!({
        "summary_kind": summary_kind,
        "path": parsed.get("path").cloned().unwrap_or(serde_json::Value::Null),
        "normalized_path": parsed.get("normalized_path").cloned().unwrap_or(serde_json::Value::Null),
        "pattern": parsed.get("pattern").cloned().unwrap_or(serde_json::Value::Null),
        "query": parsed.get("query").cloned().unwrap_or(serde_json::Value::Null),
        "include": parsed.get("include").cloned().unwrap_or(serde_json::Value::Null),
        "original_count": parsed.get("original_count").cloned().unwrap_or(serde_json::json!(0)),
        "returned_count": parsed.get("returned_count").cloned().unwrap_or(serde_json::json!(0)),
        "original_bytes": parsed.get("original_bytes").cloned().unwrap_or(serde_json::json!(0)),
        "returned_bytes": parsed.get("returned_bytes").cloned().unwrap_or(serde_json::json!(0)),
        "max_result_bytes": parsed.get("max_result_bytes").cloned().unwrap_or(serde_json::json!(0)),
        "truncated": parsed.get("truncated").cloned().unwrap_or(serde_json::json!(false)),
        "truncation_reason": parsed.get("truncation_reason").cloned().unwrap_or(serde_json::json!("none")),
        "ignored_directories": parsed.get("ignored_directories").cloned().unwrap_or(serde_json::json!([])),
    });
    if let Some(object) = summary.as_object_mut() {
        object.insert(sample_name.to_owned(), serde_json::json!(sample));
    }

    Ok((
        ToolOutputCompactionRule::JsonFieldPrune,
        summary.to_string(),
    ))
}

fn first_lines(text: &str, limit: usize) -> Vec<String> {
    text.lines()
        .take(limit)
        .map(|line| line.to_owned())
        .collect()
}

fn last_lines(text: &str, limit: usize) -> Vec<String> {
    let mut lines: Vec<String> = text.lines().map(|line| line.to_owned()).collect();
    if lines.len() > limit {
        lines.drain(0..lines.len() - limit);
    }
    lines
}

fn summarize_tail(text: &str, limit: usize) -> Vec<String> {
    last_lines(text, limit)
}

fn select_git_status_lines(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter(|line| {
            line.contains("On branch")
                || line.contains("Changes to be committed")
                || line.contains("Changes not staged")
                || line.contains("Untracked files")
                || line.contains("modified:")
                || line.contains("new file:")
                || line.contains("deleted:")
                || line.contains("both modified:")
        })
        .take(16)
        .map(|line| line.to_owned())
        .collect()
}

fn select_cargo_test_lines(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter(|line| {
            line.contains("cargo test")
                || line.contains("Compiling ")
                || line.contains("error[")
                || line.contains("test result:")
                || line.contains("failures:")
                || line.contains("FAILED")
                || line.contains("passed;")
        })
        .take(20)
        .map(|line| line.to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::reduce_tool_output_projection;
    use anyhow::Result;
    use zen_agent_domain::ContextReductionPolicy;

    struct ProjectionObservation {
        tier: String,
        projected_output_json: String,
        bytes_freed: usize,
    }

    fn project(
        tool_name: &str,
        original_output_json: &str,
        policy: ContextReductionPolicy,
    ) -> Result<ProjectionObservation> {
        let (tier, _, projected_output_json, _) =
            reduce_tool_output_projection(tool_name, original_output_json, &policy)?;
        let bytes_freed = original_output_json
            .len()
            .saturating_sub(projected_output_json.len());
        Ok(ProjectionObservation {
            tier: tier.canonical_name().to_owned(),
            projected_output_json,
            bytes_freed,
        })
    }

    #[test]
    fn tool_result_tiers_budget_rules_markdown_and_truncate_are_deterministic() -> Result<()> {
        let small = project(
            "native.echo",
            r#"{"text":"short"}"#,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 1024,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?;
        assert_eq!(small.tier, "inline_budget");
        assert_eq!(small.bytes_freed, 0);
        assert!(small.projected_output_json.contains("short"));

        let rule = project(
            "native.shell.run",
            &serde_json::json!({
                "exit_code": 0,
                "stdout": "cargo test\nrunning 1 test\ntest result: ok. 1 passed; 0 failed",
                "stderr": "",
                "stdout_truncated": false,
                "stderr_truncated": false
            })
            .to_string(),
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 16,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?;
        assert_eq!(rule.tier, "rule_compaction");
        assert!(rule.bytes_freed > 0);
        assert!(rule.projected_output_json.contains("cargo_test"));

        let markdown = project(
            "native.echo",
            r#"{"title":"Done","items":["alpha","beta"]}"#,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 16,
                prefer_markdown_tool_output: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?;
        assert_eq!(markdown.tier, "markdown_projection");
        assert!(markdown
            .projected_output_json
            .contains("markdown_projection"));
        assert!(markdown.projected_output_json.contains("Done"));

        let truncated = project(
            "native.echo",
            &serde_json::json!({ "text": "x".repeat(512) }).to_string(),
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 32,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?;
        assert_eq!(truncated.tier, "hard_truncate");
        assert!(truncated.bytes_freed > 0);
        assert!(truncated
            .projected_output_json
            .contains("tool_result_hard_truncated"));
        Ok(())
    }

    #[test]
    fn tool_result_hard_truncate_projection_redacts_secret_like_prefix() -> Result<()> {
        let outcome = project(
            "native.echo",
            &serde_json::json!({
                "text": "api_key=raw-m2-secret token=raw-m2-token ".repeat(20)
            })
            .to_string(),
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 64,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?;

        assert_eq!(outcome.tier, "hard_truncate");
        assert!(!outcome.projected_output_json.contains("raw-m2-secret"));
        assert!(!outcome.projected_output_json.contains("raw-m2-token"));
        assert!(!outcome.projected_output_json.contains("api_key="));
        assert!(!outcome.projected_output_json.contains("token="));
        assert!(outcome.projected_output_json.contains("[REDACTED]"));
        Ok(())
    }

    #[test]
    fn llm_tool_summarizer_is_not_executable_in_m2() -> Result<()> {
        let outcome = project(
            "native.echo",
            &serde_json::json!({ "text": "x".repeat(512) }).to_string(),
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 32,
                tool_llm_summarizer_enabled: true,
                tool_summarizer_model: Some("stub-llm".to_owned()),
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?;

        assert_ne!(outcome.tier, "llm_tool_summarizer");
        assert!(matches!(
            outcome.tier.as_str(),
            "hard_truncate" | "rule_compaction" | "markdown_projection" | "inline_budget"
        ));
        assert!(!outcome.projected_output_json.contains("stub-llm"));
        Ok(())
    }

    #[test]
    fn animation_cli_envelope_survives_shell_compaction() -> Result<()> {
        let scenes = (0..10)
            .map(|index| {
                serde_json::json!({
                    "sceneId": format!("scene_{index:02}"),
                    "state": "rendered",
                    "path": format!("scenes/scene_{index:02}.png"),
                })
            })
            .collect::<Vec<_>>();
        let envelope = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "succeeded",
            "context": {"completedThrough": "story"},
            "data": {"projectId": "project_7", "runId": null, "scenes": scenes},
            "firstBlocker": null,
            "error": null,
            "nextActions": [{"command": "anim", "args": ["pipeline", "status"]}]
        });
        let output = serde_json::json!({
            "exit_code": 0,
            "stdout": envelope.to_string(),
            "stderr": "",
            "stdout_truncated": false,
            "stderr_truncated": false
        })
        .to_string();
        let projected = project(
            "native.shell.run",
            &output,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 16,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?
        .projected_output_json;
        assert!(projected.len() <= output.len());
        let projected: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(
            projected["summary_kind"],
            serde_json::json!("animation_cli_envelope")
        );
        assert_eq!(projected["status"], serde_json::json!("succeeded"));
        assert_eq!(
            projected["context"]["completedThrough"],
            serde_json::json!("story")
        );
        assert_eq!(
            projected["data"]["projectId"],
            serde_json::json!("project_7")
        );
        assert_eq!(projected["first_blocker"], serde_json::Value::Null);
        assert_eq!(
            projected["next_actions"],
            serde_json::json!([{"command": "anim", "args": ["pipeline", "status"]}])
        );
        assert_eq!(projected["exit_code"], serde_json::json!(0));
        assert!(projected.get("schema_version").is_none());
        assert!(projected.get("data_truncated").is_none());
        assert!(projected.get("stdout_truncated").is_none());
        assert!(projected.get("stderr_truncated").is_none());
        assert!(projected.get("stderr").is_none());
        Ok(())
    }

    #[test]
    fn animation_cli_envelope_wins_for_small_payload_in_default_policy() -> Result<()> {
        // The plan's original ~300 B envelope on the shipped legacy path, where
        // every shell output is compacted and the projection must stay smaller
        // than the raw JSON or the caller keeps the head/tail summary instead.
        let envelope = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "succeeded",
            "context": {"completedThrough": "story"},
            "data": {"projectId": "project_7", "runId": null},
            "firstBlocker": null,
            "error": null,
            "nextActions": [{"command": "anim", "args": ["pipeline", "status"]}]
        });
        let output = serde_json::json!({
            "exit_code": 0,
            "stdout": envelope.to_string(),
            "stderr": "",
            "stdout_truncated": false,
            "stderr_truncated": false
        })
        .to_string();
        let projected = project(
            "native.shell.run",
            &output,
            zen_agent_domain::ContextReductionPolicy::default(),
        )?
        .projected_output_json;
        assert!(
            projected.len() <= output.len(),
            "projection {} bytes must not exceed original {} bytes",
            projected.len(),
            output.len()
        );
        assert!(!projected.contains("shell_head_tail"));
        assert!(!projected.contains("stdout_head"));
        let projected: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(
            projected["summary_kind"],
            serde_json::json!("animation_cli_envelope")
        );
        assert_eq!(
            projected["data"]["projectId"],
            serde_json::json!("project_7")
        );
        assert_eq!(
            projected["next_actions"],
            serde_json::json!([{"command": "anim", "args": ["pipeline", "status"]}])
        );
        Ok(())
    }

    #[test]
    fn animation_cli_envelope_survives_for_minimal_payload_under_tight_budget() -> Result<()> {
        let envelope = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "succeeded"
        });
        let output = serde_json::json!({
            "exit_code": 0,
            "stdout": envelope.to_string()
        })
        .to_string();
        let projected = project(
            "native.shell.run",
            &output,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 16,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?
        .projected_output_json;
        assert!(!projected.contains("shell_head_tail"));
        let projected: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(
            projected["summary_kind"],
            serde_json::json!("animation_cli_envelope")
        );
        assert_eq!(projected["status"], serde_json::json!("succeeded"));
        Ok(())
    }

    #[test]
    fn animation_cli_envelope_preserves_stdout_truncated_and_caps_metadata_fields() -> Result<()> {
        let large = "m".repeat(10_000);
        let envelope = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "blocked",
            "context": {"completedThrough": "story", "sourceRefs": [large.clone()]},
            "data": {"projectId": "project_7"},
            "firstBlocker": {"code": "blocked", "detail": large.clone()},
            "error": {"code": "err", "details": large.clone()},
            "nextActions": [{"command": "anim", "args": ["pipeline", "status", &large]}]
        });
        let output = serde_json::json!({
            "exit_code": 6,
            "stdout": envelope.to_string(),
            "stderr": "",
            "stdout_truncated": true,
            "stderr_truncated": false
        })
        .to_string();
        let projected = project(
            "native.shell.run",
            &output,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 16,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?
        .projected_output_json;
        let projected: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(
            projected["summary_kind"],
            serde_json::json!("animation_cli_envelope")
        );
        assert_eq!(projected["stdout_truncated"], serde_json::json!(true));
        assert_eq!(projected["metadata_truncated"], serde_json::json!(true));
        for key in ["context", "first_blocker", "error", "next_actions"] {
            assert!(
                projected[key].to_string().len() <= 4 * 1024 + 64,
                "{key} exceeded 4 KiB cap"
            );
        }
        Ok(())
    }

    #[test]
    fn animation_cli_envelope_caps_data_and_stderr() -> Result<()> {
        let envelope = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "failed",
            "context": {"completedThrough": "story"},
            "data": {"exported": "x".repeat(20_000)},
            "firstBlocker": {"code": "animation.render.failed"},
            "error": null,
            "nextActions": ["retry render"]
        });
        let output = serde_json::json!({
            "exit_code": 1,
            "stdout": envelope.to_string(),
            "stderr": "y".repeat(20_000),
            "stdout_truncated": false,
            "stderr_truncated": false
        })
        .to_string();
        let projected = project(
            "native.shell.run",
            &output,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 16,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?
        .projected_output_json;
        assert!(projected.len() <= output.len());
        let projected: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(projected["status"], serde_json::json!("failed"));
        assert_eq!(
            projected["context"]["completedThrough"],
            serde_json::json!("story")
        );
        assert_eq!(
            projected["first_blocker"],
            serde_json::json!({"code": "animation.render.failed"})
        );
        assert_eq!(
            projected["next_actions"],
            serde_json::json!(["retry render"])
        );
        assert_eq!(projected["exit_code"], serde_json::json!(1));
        assert_eq!(projected["data_truncated"], serde_json::json!(true));
        assert_eq!(projected["stderr_truncated"], serde_json::json!(true));
        assert!(projected["data"].as_str().unwrap().len() <= 8 * 1024);
        assert!(projected["stderr"].as_str().unwrap().len() <= 8 * 1024);
        Ok(())
    }

    #[test]
    fn non_animation_shell_output_keeps_head_and_tail_projection() -> Result<()> {
        let stdout = (0..60)
            .map(|line| format!("line {line:02}: animation-ish output"))
            .collect::<Vec<_>>()
            .join("\n");
        let output = serde_json::json!({
            "exit_code": 1,
            "stdout": stdout,
            "stderr": "warning\n",
            "stdout_truncated": false,
            "stderr_truncated": false
        })
        .to_string();
        let projected = project(
            "native.shell.run",
            &output,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 16,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?
        .projected_output_json;
        let projected: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(
            projected["summary_kind"],
            serde_json::json!("shell_head_tail")
        );
        assert_eq!(projected["exit_code"], serde_json::json!(1));
        assert_eq!(
            projected["stdout_head"][0],
            serde_json::json!("line 00: animation-ish output")
        );
        assert_eq!(
            projected["stdout_tail"][0],
            serde_json::json!("line 48: animation-ish output")
        );
        Ok(())
    }

    #[test]
    fn fixed_program_envelope_is_preserved_under_tight_budget() -> Result<()> {
        let output = serde_json::json!({
            "contract_kind": "fixed_program_result/v1",
            "program_id": "anim",
            "subcommand": "pipeline status",
            "classification": "read",
            "outcome": "succeeded",
            "reason_code": null,
            "exit_code": 0,
            "timed_out": false,
            "envelope": {
                "schemaVersion": "animation.cli.result/v1",
                "status": "succeeded",
                "data": {"projectId": "project_7"},
                "nextActions": [{"command": "anim", "args": ["pipeline", "status"]}]
            },
            "next_read": "pipeline status",
            "stdout_prefix": null,
            "stderr_tail": "",
            "stdout_bytes": 256,
            "stdout_truncated": false,
            "stderr_truncated": false,
            "redacted_secret_count": 0,
            "elapsed_ms": 120,
            "network_isolation": "none",
            "registry_digest": "sha256:abc"
        })
        .to_string();
        let res = project(
            "native.program.run",
            &output,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 32,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?;
        assert!(res
            .projected_output_json
            .contains("\"contract_kind\":\"fixed_program_result/v1\""));
        assert!(res
            .projected_output_json
            .contains("\"next_read\":\"pipeline status\""));
        let projected: serde_json::Value = serde_json::from_str(&res.projected_output_json)?;
        assert_eq!(projected["outcome"], serde_json::json!("succeeded"));
        assert_eq!(
            projected["envelope"]["data"]["projectId"],
            serde_json::json!("project_7")
        );
        Ok(())
    }

    #[test]
    fn fixed_program_envelope_caps_oversized_fields_utf8_safely() -> Result<()> {
        let stderr_body = format!("{}FINAL_ERROR_LINE", "警".repeat(1200));
        let output = serde_json::json!({
            "contract_kind": "fixed_program_result/v1",
            "program_id": "anim",
            "subcommand": "pipeline status",
            "classification": "read",
            "outcome": "blocked",
            "reason_code": "program.blocked",
            "exit_code": 6,
            "timed_out": false,
            "envelope": {
                "schemaVersion": "animation.cli.result/v1",
                "status": "blocked",
                "data": {"blob": "中".repeat(5000)},
                "customBlob": "z".repeat(10_000),
                "firstBlocker": {"code": "render.blocked"},
                "error": null,
                "nextActions": [{"command": "anim", "args": ["pipeline", "status"]}]
            },
            "next_read": "pipeline status",
            "stdout_prefix": "字".repeat(1200),
            "stderr_tail": stderr_body,
            "stdout_bytes": 16000,
            "stdout_truncated": true,
            "stderr_truncated": false,
            "redacted_secret_count": 1,
            "elapsed_ms": 420,
            "network_isolation": "none",
            "registry_digest": "sha256:abc"
        })
        .to_string();
        let res = project(
            "native.program.run:anim:read",
            &output,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 32,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?;
        let projected: serde_json::Value = serde_json::from_str(&res.projected_output_json)?;
        assert_eq!(
            projected["contract_kind"],
            serde_json::json!("fixed_program_result/v1")
        );
        assert_eq!(projected["next_read"], serde_json::json!("pipeline status"));
        assert_eq!(projected["redacted_secret_count"], serde_json::json!(1));
        assert!(projected["stdout_prefix"].as_str().unwrap().len() <= 2048);
        let stderr_projected = projected["stderr_tail"].as_str().unwrap();
        assert!(stderr_projected.len() <= 2048);
        assert!(
            stderr_projected.ends_with("FINAL_ERROR_LINE"),
            "expected stderr_tail to keep trailing error line, got: {stderr_projected}"
        );
        assert!(projected["envelope"]["data"].as_str().unwrap().len() <= 8 * 1024);
        assert!(projected["envelope"]["customBlob"].as_str().unwrap().len() <= 4 * 1024);
        Ok(())
    }

    #[test]
    fn skill_reference_envelope_is_preserved_and_trimmed_to_24k_under_new_reduction_stages(
    ) -> Result<()> {
        let policy = zen_agent_domain::ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 2048,
            deterministic_tool_rules_enabled: true,
            prefer_markdown_tool_output: true,
            ..zen_agent_domain::ContextReductionPolicy::default()
        };

        let body_18k = "a".repeat(18 * 1024);
        let under_24k = serde_json::json!({
            "contract_kind": "skill_reference/v1",
            "skill_name": "animation-cli",
            "relative_path": "references/common.md",
            "kind": "reference",
            "content_digest": "sha256:abc",
            "size_bytes": body_18k.len(),
            "returned_bytes": body_18k.len(),
            "truncated": false,
            "content": body_18k,
        })
        .to_string();
        assert!(under_24k.len() > 2048 && under_24k.len() <= 24 * 1024);
        let res = project("skill.read_reference", &under_24k, policy.clone())?;
        assert_eq!(res.projected_output_json, under_24k);

        let body_30k = "字".repeat(10 * 1024);
        let over_24k = serde_json::json!({
            "contract_kind": "skill_reference/v1",
            "skill_name": "animation-cli",
            "relative_path": "references/big.md",
            "kind": "reference",
            "content_digest": "sha256:def",
            "size_bytes": body_30k.len(),
            "returned_bytes": body_30k.len(),
            "truncated": false,
            "content": body_30k,
        })
        .to_string();
        assert!(over_24k.len() > 24 * 1024);
        let trimmed = project("skill.read_reference", &over_24k, policy)?;
        assert!(trimmed.projected_output_json.len() <= 24 * 1024);
        let projected: serde_json::Value = serde_json::from_str(&trimmed.projected_output_json)?;
        assert_eq!(projected["contract_kind"], "skill_reference/v1");
        assert_eq!(projected["truncated"], true);
        let content = projected["content"].as_str().unwrap();
        assert_eq!(
            projected["returned_bytes"].as_u64().unwrap() as usize,
            content.len()
        );
        assert!(content.chars().all(|c| c == '字'));
        Ok(())
    }

    #[test]
    fn fixed_program_squeeze_preserves_output_artifacts_and_handle_id() -> Result<()> {
        let mut link_fields = serde_json::Map::new();
        for index in 0..128 {
            link_fields.insert(
                format!("field_{index:03}"),
                serde_json::json!("x".repeat(1024)),
            );
        }
        let artifacts = serde_json::json!({
            "artifact_id": "run_offload_7",
            "stdout_path": "program-outputs/run_offload_7.stdout",
            "stderr_path": "program-outputs/run_offload_7.stderr",
            "stdout_bytes": 132_480u64,
            "stderr_bytes": 0u64,
            "redacted_secret_count": 1u64,
            "artifact_truncated": false,
        });
        let output = serde_json::json!({
            "contract_kind": "fixed_program_result/v1",
            "program_id": "anim",
            "subcommand": "pipeline status",
            "classification": "read",
            "outcome": "succeeded",
            "reason_code": null,
            "exit_code": 0,
            "timed_out": false,
            "envelope": {
                "schemaVersion": "animation.cli.result/v1",
                "status": "succeeded",
                "data": {"pipelineId": "pipe_7"}
            },
            "next_read": null,
            "stdout_prefix": null,
            "stderr_tail": "",
            "stdout_bytes": 132_480u64,
            "stdout_truncated": false,
            "stderr_truncated": false,
            "redacted_secret_count": 1u64,
            "elapsed_ms": 120,
            "network_isolation": "none",
            "registry_digest": "sha256:abc",
            "run_id": "run_offload_7",
            "intent_id": "intent_7",
            "recovery_of": null,
            "handle_id": "handle_007",
            "output_artifacts": artifacts.clone(),
            "link": {
                "schemaVersion": "animation.zen.link/v1",
                "intentId": "intent_7",
                "zenSessionId": "session_3",
                "workspaceRef": "workspace_q",
                "fields": link_fields,
                "lastObservation": "succeeded",
                "nextRead": null,
                "unresolvedFields": []
            },
            "write_in_flight": false
        })
        .to_string();
        assert!(output.len() > 128 * 1024);

        let res = project(
            "native.program.run:anim:read",
            &output,
            ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 4096,
                deterministic_tool_rules_enabled: true,
                ..ContextReductionPolicy::default()
            },
        )?;
        assert!(
            res.projected_output_json.len() < output.len(),
            "the over-budget squeeze must actually shrink the projection"
        );
        assert_eq!(res.tier, "rule_compaction");
        let projected: serde_json::Value = serde_json::from_str(&res.projected_output_json)?;
        assert_eq!(
            projected["output_artifacts"], artifacts,
            "the offload reference must survive the squeeze verbatim"
        );
        assert_eq!(
            projected["handle_id"],
            serde_json::json!("handle_007"),
            "the managed handle id must survive the squeeze verbatim"
        );
        assert_eq!(projected["run_id"], serde_json::json!("run_offload_7"));
        assert_eq!(projected["outcome"], serde_json::json!("succeeded"));
        Ok(())
    }

    #[test]
    fn program_output_slice_under_the_64k_cap_passes_through_unchanged() -> Result<()> {
        let mut content = String::new();
        for index in 0..320 {
            content.push_str(&format!("slice-line-{index:04}-{}\n", "z".repeat(80)));
        }
        let slice = serde_json::json!({
            "contract_kind": "program_output_slice/v1",
            "run_id": "run_offload_7",
            "stream": "stdout",
            "offset_bytes": 0,
            "next_offset_bytes": 32768,
            "total_bytes": 132_480u64,
            "truncated": true,
            "content": content,
        })
        .to_string();
        assert!(slice.len() > 2048 && slice.len() <= 64 * 1024);

        let res = project(
            "native.program.output_read",
            &slice,
            ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 2048,
                deterministic_tool_rules_enabled: true,
                prefer_markdown_tool_output: true,
                ..ContextReductionPolicy::default()
            },
        )?;
        assert_eq!(res.tier, "inline_budget");
        assert_eq!(
            res.projected_output_json, slice,
            "a bounded output_read slice must pass through byte-for-byte"
        );
        Ok(())
    }

    #[test]
    fn fixed_program_result_retains_run_link_and_outcome_fields_when_squeezed() -> Result<()> {
        let mut link_fields = serde_json::Map::new();
        for index in 0..128 {
            link_fields.insert(
                format!("field_{index:03}"),
                serde_json::json!("x".repeat(1024)),
            );
        }
        let output = serde_json::json!({
            "contract_kind": "fixed_program_result/v1",
            "program_id": "anim",
            "subcommand": "shot generate",
            "classification": "write",
            "outcome": "outcome_unknown",
            "reason_code": "program.timed_out",
            "exit_code": 124,
            "timed_out": true,
            "envelope": {"schemaVersion": "animation.cli.result/v1", "status": "ok"},
            "next_read": "pipeline reconcile",
            "stdout_prefix": null,
            "stderr_tail": "",
            "stdout_bytes": 0,
            "stdout_truncated": false,
            "stderr_truncated": false,
            "redacted_secret_count": 0,
            "elapsed_ms": 60_000,
            "network_isolation": "none",
            "registry_digest": "sha256:abc",
            "run_id": "run_9",
            "intent_id": "intent_9",
            "recovery_of": "run_8",
            "link": {
                "schemaVersion": "animation.zen.link/v1",
                "intentId": "intent_9",
                "zenSessionId": "session_3",
                "workspaceRef": "workspace_q",
                "fields": link_fields,
                "lastObservation": "outcome_unknown",
                "nextRead": "pipeline reconcile",
                "unresolvedFields": []
            },
            "write_in_flight": true
        })
        .to_string();
        assert!(output.len() > 128 * 1024);

        let res = project(
            "native.program.run:anim:write",
            &output,
            ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 4096,
                deterministic_tool_rules_enabled: true,
                ..ContextReductionPolicy::default()
            },
        )?;
        assert!(
            res.projected_output_json.len() < output.len(),
            "over-budget projection must actually shrink"
        );
        assert_eq!(res.tier, "rule_compaction");
        let projected: serde_json::Value = serde_json::from_str(&res.projected_output_json)?;
        assert_eq!(
            projected["contract_kind"],
            serde_json::json!("fixed_program_result/v1")
        );
        assert_eq!(projected["run_id"], serde_json::json!("run_9"));
        assert_eq!(projected["intent_id"], serde_json::json!("intent_9"));
        assert_eq!(projected["recovery_of"], serde_json::json!("run_8"));
        assert_eq!(projected["write_in_flight"], serde_json::json!(true));
        assert_eq!(projected["outcome"], serde_json::json!("outcome_unknown"));
        assert_eq!(
            projected["next_read"],
            serde_json::json!("pipeline reconcile")
        );
        assert_eq!(
            projected["link"]["schemaVersion"],
            serde_json::json!("animation.zen.link/v1")
        );
        assert_eq!(projected["link"]["intentId"], serde_json::json!("intent_9"));
        assert_eq!(
            projected["link"]["lastObservation"],
            serde_json::json!("outcome_unknown")
        );
        assert_eq!(
            projected["link"]["nextRead"],
            serde_json::json!("pipeline reconcile")
        );
        assert!(
            projected["link"]["fields"]
                .as_object()
                .expect("trimmed fields object")
                .is_empty(),
            "over-budget squeeze may trim link.fields but must keep the link identity"
        );
        Ok(())
    }

    #[test]
    fn fixed_program_poll_batch_preserves_envelope_and_content_trust_under_tight_budget(
    ) -> Result<()> {
        let mut progress = Vec::new();
        for index in 0..40 {
            progress.push(serde_json::json!(format!("progress-line-{index:02}")));
        }
        let batch = serde_json::json!({
            "contract_kind": "fixed_program_poll_batch/v1",
            "outcome": "wait_any",
            "completed": [{
                "handle_id": "handle_fast_001",
                "run_id": "run_fast_1",
                "result": {
                    "contract_kind": "fixed_program_result/v1",
                    "program_id": "anim",
                    "outcome": "succeeded",
                    "run_id": "run_fast_1",
                    "stdout_prefix": "x".repeat(20_000),
                    "stderr_tail": "y".repeat(20_000),
                }
            }],
            "running": [{
                "handle_id": "handle_slow_002",
                "run_id": "run_slow_2",
                "elapsed_ms": 1500u64,
                "throttled": false,
                "progress_tail": progress,
            }],
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        assert!(batch.len() > 8 * 1024);
        let res = project(
            "native.program.poll",
            &batch,
            ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 4096,
                deterministic_tool_rules_enabled: true,
                ..ContextReductionPolicy::default()
            },
        )?;
        let projected: serde_json::Value = serde_json::from_str(&res.projected_output_json)?;
        assert_eq!(
            projected["contract_kind"],
            serde_json::json!("fixed_program_poll_batch/v1")
        );
        assert_eq!(
            projected["content_trust"],
            serde_json::json!("untrusted_external_tool_output")
        );
        assert_eq!(
            projected["completed"][0]["handle_id"],
            serde_json::json!("handle_fast_001")
        );
        assert_eq!(
            projected["completed"][0]["result"]["outcome"],
            serde_json::json!("succeeded")
        );
        assert!(
            projected["completed"][0]["result"]["stdout_prefix"]
                .as_str()
                .is_some_and(|text| text.len() <= 2048),
            "batch completed stdout prefix must stay bounded"
        );
        assert_eq!(
            projected["running"][0]["handle_id"],
            serde_json::json!("handle_slow_002")
        );
        let tail = projected["running"][0]["progress_tail"]
            .as_array()
            .expect("batch running progress tail array");
        assert_eq!(
            tail.len(),
            20,
            "batch progress tails keep only the newest lines"
        );
        assert_eq!(tail[19], serde_json::json!("progress-line-39"));
        Ok(())
    }

    #[test]
    fn fixed_program_poll_and_async_handle_preserve_handle_id_under_tight_budget() -> Result<()> {
        let mut progress = Vec::new();
        for index in 0..40 {
            progress.push(serde_json::json!(format!("progress-line-{index:02}")));
        }
        let running = serde_json::json!({
            "contract_kind": "fixed_program_poll/v1",
            "outcome": "running",
            "handle_id": "handle_async_007",
            "run_id": "run_async_7",
            "elapsed_ms": 1500u64,
            "throttled": true,
            "progress_tail": progress,
            "result": null,
        })
        .to_string();
        let res = project(
            "native.program.poll",
            &running,
            ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 512,
                deterministic_tool_rules_enabled: true,
                ..ContextReductionPolicy::default()
            },
        )?;
        let projected: serde_json::Value = serde_json::from_str(&res.projected_output_json)?;
        assert_eq!(
            projected["contract_kind"],
            serde_json::json!("fixed_program_poll/v1")
        );
        assert_eq!(
            projected["handle_id"],
            serde_json::json!("handle_async_007"),
            "the poll handle_id is the only continuation token and must survive"
        );
        assert_eq!(projected["run_id"], serde_json::json!("run_async_7"));
        assert_eq!(projected["outcome"], serde_json::json!("running"));
        let tail = projected["progress_tail"]
            .as_array()
            .expect("progress tail array");
        assert_eq!(tail.len(), 20, "only the newest progress lines are kept");
        assert_eq!(tail[19], serde_json::json!("progress-line-39"));

        let mut link_fields = serde_json::Map::new();
        for index in 0..64 {
            link_fields.insert(
                format!("field_{index:02}"),
                serde_json::json!("x".repeat(512)),
            );
        }
        let finished = serde_json::json!({
            "contract_kind": "fixed_program_poll/v1",
            "outcome": "finished",
            "handle_id": "handle_async_007",
            "run_id": "run_async_7",
            "result": {
                "contract_kind": "fixed_program_result/v1",
                "program_id": "anim",
                "outcome": "succeeded",
                "run_id": "run_async_7",
                "intent_id": "intent_7",
                "handle_id": "handle_async_007",
                "stdout_prefix": "x".repeat(20_000),
                "stderr_tail": "y".repeat(20_000),
                "link": {
                    "schemaVersion": "animation.zen.link/v1",
                    "fields": link_fields,
                }
            }
        })
        .to_string();
        let observed = serde_json::from_str::<serde_json::Value>(&finished)?;
        assert!(finished.len() > 64 * 1024);
        let res = project(
            "native.program.poll",
            &finished,
            ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 4096,
                deterministic_tool_rules_enabled: true,
                ..ContextReductionPolicy::default()
            },
        )?;
        assert!(res.projected_output_json.len() < finished.len());
        let projected: serde_json::Value = serde_json::from_str(&res.projected_output_json)?;
        assert_eq!(
            projected["handle_id"], observed["handle_id"],
            "the poll handle_id must survive an over-budget terminal squeeze"
        );
        assert_eq!(projected["outcome"], serde_json::json!("finished"));
        assert_eq!(
            projected["result"]["contract_kind"],
            serde_json::json!("fixed_program_result/v1")
        );
        assert_eq!(
            projected["result"]["outcome"],
            serde_json::json!("succeeded")
        );
        assert_eq!(
            projected["result"]["run_id"],
            serde_json::json!("run_async_7")
        );
        assert!(
            projected["result"]["stdout_prefix"]
                .as_str()
                .is_some_and(|text| text.len() <= 2048),
            "the terminal stdout preview must stay bounded"
        );

        // The async promotion envelope from native.program.run also survives.
        let handle = serde_json::json!({
            "contract_kind": "fixed_program_async_handle/v1",
            "outcome": "running",
            "handle_id": "handle_async_007",
            "run_id": "run_async_7",
            "write_in_flight": true,
        })
        .to_string();
        let res = project(
            "native.program.run:anim:write",
            &handle,
            ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 512,
                deterministic_tool_rules_enabled: true,
                ..ContextReductionPolicy::default()
            },
        )?;
        assert_eq!(res.projected_output_json, handle);

        // A small cancel envelope passes through unchanged.
        let cancel = serde_json::json!({
            "contract_kind": "fixed_program_cancel/v1",
            "handle_id": "handle_async_007",
            "outcome": "interrupted",
        })
        .to_string();
        let res = project(
            "native.program.cancel",
            &cancel,
            ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 512,
                deterministic_tool_rules_enabled: true,
                ..ContextReductionPolicy::default()
            },
        )?;
        assert_eq!(res.projected_output_json, cancel);
        Ok(())
    }
}

#[cfg(test)]
mod v0303_tests {
    use super::reduce_tool_output_projection;
    use anyhow::Result;
    use serde_json::json;
    use zen_agent_domain::ContextReductionPolicy;

    #[test]
    fn fixed_program_result_retains_stop_directive_and_content_trust_under_tight_budget(
    ) -> Result<()> {
        let big = "x".repeat(150 * 1024);
        let original = json!({
            "contract_kind": "fixed_program_result/v1",
            "program_id": "demo",
            "outcome": "blocked",
            "next_read": null,
            "content_trust": "untrusted_external_tool_output",
            "stop_directive": {
                "must_stop": true,
                "category": "blocker_stop",
                "allowed_next_action": "report_and_wait_for_human",
                "prohibit_write_suggestions": true,
                "reason": "External program reported a configured stop blocker."
            },
            "stdout_prefix": big,
            "stderr_tail": big,
            "envelope": {
                "status": "blocked",
                "data": big,
                "firstBlocker": {"code": "budget_overrun_frozen"}
            },
            "link": {
                "schemaVersion": "animation.zen.link/v1",
                "intentId": "intent_1",
                "lastObservation": "blocked",
                "nextRead": null,
                "fields": {"pipelineId": "pipe_1", "huge": big}
            },
            "run_id": "run_1",
            "intent_id": "intent_1",
            "recovery_of": null,
            "write_in_flight": false
        });
        let original_text = original.to_string();
        let policy = ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 4096,
            ..ContextReductionPolicy::default()
        };
        let (_, _, compacted, _) =
            reduce_tool_output_projection("native.program.run", &original_text, &policy)?;
        let value: serde_json::Value = serde_json::from_str(&compacted)?;
        assert_eq!(value["stop_directive"]["must_stop"], true);
        assert_eq!(value["stop_directive"]["prohibit_write_suggestions"], true);
        assert_eq!(value["stop_directive"]["category"], "blocker_stop");
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert!(compacted.len() < original_text.len());
        Ok(())
    }
}

#[cfg(test)]
mod mcp_compactor_tests {
    use super::{contains_secret_like_value, reduce_tool_output_projection};
    use anyhow::Result;
    use serde_json::json;
    use zen_agent_domain::ContextReductionPolicy;

    #[test]
    fn mcp_tool_output_compaction_preserves_content_trust_and_stop_directive() -> Result<()> {
        let large = "y".repeat(120 * 1024);
        let original = json!({
            "contract_kind": "mcp_tool_output",
            "backend": "mcp",
            "transport": "http",
            "server_id": "demo",
            "normalized_tool_name": "mcp.demo.search",
            "raw_tool_name": "search",
            "content_trust": "untrusted_external_tool_output",
            "stop_directive": {
                "must_stop": true,
                "category": "blocker_stop",
                "prohibit_write_suggestions": true
            },
            "output_json": large,
            "truncated": false
        });
        let text = original.to_string();
        let policy = ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 4096,
            ..ContextReductionPolicy::default()
        };
        let (_, _, compacted, _) =
            reduce_tool_output_projection("mcp.demo.search", &text, &policy)?;
        let value: serde_json::Value = serde_json::from_str(&compacted)?;
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert_eq!(value["stop_directive"]["must_stop"], true);
        assert_eq!(value["stop_directive"]["category"], "blocker_stop");
        assert!(value["output_json"]
            .as_str()
            .is_some_and(|output| output.len() < large.len()));
        Ok(())
    }

    #[test]
    fn secret_like_preview_heuristic_detects_cloud_tokens_and_userinfo() {
        for value in [
            "sig=abc",
            "security-token=abc",
            "x-oss-credential=abc",
            "x-amz-credential=abc",
            "https://alice:hunter2@host/path",
        ] {
            assert!(contains_secret_like_value(value), "{value}");
        }
        assert!(!contains_secret_like_value("https://host/path?page=2&sp=1"));
    }
}

#[cfg(test)]
mod shell_offload_compaction_tests {
    use super::*;
    use zen_agent_domain::ContextReductionPolicy;

    #[tokio::test]
    async fn small_shell_result_keeps_success_without_expanding_the_replay() -> Result<()> {
        let result = json!({
            "stdout": "APPROVED_ONCE\n",
            "stderr": "",
            "exit_code": 0,
            "timed_out": false,
            "content_trust": "untrusted",
        });
        for with_extra in [false, true] {
            let mut source = result.clone();
            if with_extra {
                source["internal_metadata"] = json!("not for replay");
            }
            let original = source.to_string();
            let projected = BuiltinToolOutputCompactor
                .compact_tool_output(ToolOutputCompactionRequest {
                    workspace_id: "default".to_owned(),
                    session_id: "s".to_owned(),
                    task_id: "t".to_owned(),
                    tool_call_id: "approved".to_owned(),
                    tool_name: "native.shell.run".to_owned(),
                    original_output_json: original.clone(),
                    reduction_policy: ContextReductionPolicy {
                        new_reduction_stages_enabled: false,
                        ..Default::default()
                    },
                })
                .await?;
            assert!(projected.compacted_output_json.len() <= original.len());
            let value: serde_json::Value = serde_json::from_str(&projected.compacted_output_json)?;
            assert_eq!(value, result);
            assert_eq!(projected.evidence.degraded_reason, None);
        }
        Ok(())
    }

    #[test]
    fn shell_result_retains_output_artifacts_and_content_trust_under_tight_budget() -> Result<()> {
        let artifacts = serde_json::json!({
            "artifact_id": "shell_exec_1",
            "stdout_path": "program-outputs/shell_exec_1.stdout",
            "stderr_path": "program-outputs/shell_exec_1.stderr",
            "stdout_bytes": 132_480u64,
            "stderr_bytes": 0u64,
            "redacted_secret_count": 2u64,
            "artifact_truncated": false,
        });
        let output = serde_json::json!({
            "exit_code": 0,
            "summary_kind": "shell_head_tail",
            "stdout": "x".repeat(4096),
            "stderr": "y".repeat(4096),
            "stdout_truncated": false,
            "stderr_truncated": false,
            "content_trust": "untrusted_external_tool_output",
            "output_artifacts": artifacts.clone(),
            "cwd_relative": "pkg/sub",
            "execpolicy_family": "git_read",
        })
        .to_string();
        let policy = ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 512,
            deterministic_tool_rules_enabled: true,
            ..ContextReductionPolicy::default()
        };
        let (tier, rule, projected, degraded) =
            reduce_tool_output_projection("native.shell.run", &output, &policy)?;
        assert_eq!(tier, ToolOutputReductionTier::RuleCompaction);
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        assert!(degraded.is_none());
        assert!(
            projected.len() <= 512,
            "projection must stay within the tight budget, got {}: {projected}",
            projected.len()
        );
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["exit_code"], 0);
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert_eq!(value["output_artifacts"], artifacts);
        assert_eq!(value["cwd_relative"], "pkg/sub");
        assert_eq!(value["execpolicy_family"], "git_read");
        assert_eq!(value["stdout_truncated"], false);
        assert_eq!(value["stderr_truncated"], false);
        assert!(value["stdout"].as_str().unwrap_or("").len() < 4096);
        assert!(value["stderr"].as_str().unwrap_or("").len() < 4096);
        Ok(())
    }

    #[test]
    fn shell_output_read_slice_under_64k_passes_through_verbatim() -> Result<()> {
        let payload = serde_json::json!({
            "contract_kind": "program_output_slice/v1",
            "tool": "native.shell.output_read",
            "run_id": "shell_exec_1",
            "stream": "stdout",
            "offset_bytes": 0,
            "next_offset_bytes": 1024,
            "total_bytes": 2048,
            "truncated": true,
            "content": "a".repeat(1024),
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let policy = ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 128,
            deterministic_tool_rules_enabled: true,
            ..ContextReductionPolicy::default()
        };
        let (tier, rule, projected, degraded) =
            reduce_tool_output_projection("native.shell.output_read", &payload, &policy)?;
        assert_eq!(tier, ToolOutputReductionTier::InlineBudget);
        assert_eq!(rule, ToolOutputCompactionRule::None);
        assert!(degraded.is_none());
        assert_eq!(projected, payload);
        Ok(())
    }

    #[test]
    fn shell_offload_branch_survives_escaped_control_and_quote_heavy_streams() -> Result<()> {
        let artifacts = serde_json::json!({
            "artifact_id": "shell_exec_2",
            "stdout_path": "program-outputs/shell_exec_2.stdout",
            "stderr_path": "program-outputs/shell_exec_2.stderr",
            "stdout_bytes": 9000u64,
            "stderr_bytes": 0u64,
            "redacted_secret_count": 0u64,
            "artifact_truncated": true,
        });
        let output = serde_json::json!({
            "exit_code": 0,
            "stdout": "\u{1b}[31m\n\"\\".repeat(800),
            "stderr": "\n\u{1b}".repeat(800),
            "stdout_truncated": true,
            "stderr_truncated": true,
            "content_trust": "untrusted_external_tool_output",
            "output_artifacts": artifacts.clone(),
            "cwd_relative": "pkg",
            "execpolicy_family": "git_read",
        })
        .to_string();
        let policy = ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 512,
            deterministic_tool_rules_enabled: true,
            ..ContextReductionPolicy::default()
        };
        let (_, _, projected, _) =
            reduce_tool_output_projection("native.shell.run", &output, &policy)?;
        assert!(
            projected.len() <= 512,
            "escaped preview must still respect the budget, got {}: {projected}",
            projected.len()
        );
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["output_artifacts"], artifacts);
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert_eq!(value["stdout_truncated"], true);
        assert_eq!(value["stderr_truncated"], true);
        Ok(())
    }

    #[test]
    fn shell_animation_envelope_with_whitelist_fields_never_drops_them() -> Result<()> {
        let artifacts = serde_json::json!({
            "artifact_id": "shell_exec_3",
            "stdout_path": "program-outputs/shell_exec_3.stdout",
            "stderr_path": "program-outputs/shell_exec_3.stderr",
            "stdout_bytes": 4000u64,
            "stderr_bytes": 0u64,
            "redacted_secret_count": 0u64,
            "artifact_truncated": false,
        });
        let envelope = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "succeeded",
            "context": {"completedThrough": "story"},
            "data": {"projectId": "project_7", "runId": null},
            "firstBlocker": null,
            "error": null,
            "nextActions": [{"command": "anim", "args": ["pipeline", "status"]}]
        });
        let output = serde_json::json!({
            "exit_code": 0,
            "stdout": envelope.to_string(),
            "stderr": "warning\n".repeat(200),
            "stdout_truncated": false,
            "stderr_truncated": false,
            "content_trust": "untrusted_external_tool_output",
            "output_artifacts": artifacts.clone(),
            "cwd_relative": "pkg/sub",
            "execpolicy_family": "build_inspect",
            "timed_out": false,
        })
        .to_string();
        let policy = ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 512,
            deterministic_tool_rules_enabled: true,
            ..ContextReductionPolicy::default()
        };
        let (tier, rule, projected, _) =
            reduce_tool_output_projection("native.shell.run", &output, &policy)?;
        assert_eq!(tier, ToolOutputReductionTier::RuleCompaction);
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert_eq!(value["output_artifacts"], artifacts);
        assert_eq!(value["cwd_relative"], "pkg/sub");
        assert_eq!(value["execpolicy_family"], "build_inspect");
        assert_eq!(value["exit_code"], 0);
        Ok(())
    }

    #[test]
    fn shell_git_status_summary_keeps_content_trust_and_metadata() -> Result<()> {
        let output = serde_json::json!({
            "exit_code": 0,
            "stdout": format!("git status\n{}", "nothing to commit\n".repeat(60)),
            "stderr": "",
            "stdout_truncated": false,
            "stderr_truncated": false,
            "content_trust": "untrusted_external_tool_output",
            "cwd_relative": "pkg/sub",
            "execpolicy_family": "git_read",
            "timed_out": false,
        })
        .to_string();
        let policy = ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 512,
            deterministic_tool_rules_enabled: true,
            ..ContextReductionPolicy::default()
        };
        let (_, _, projected, _) =
            reduce_tool_output_projection("native.shell.run", &output, &policy)?;
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["summary_kind"], "git_status");
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert_eq!(value["cwd_relative"], "pkg/sub");
        assert_eq!(value["execpolicy_family"], "git_read");
        Ok(())
    }
}

#[cfg(test)]
mod shell_async_control_compaction_tests {
    use super::*;
    use zen_agent_domain::ContextReductionPolicy;

    fn tight_policy() -> ContextReductionPolicy {
        ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 512,
            deterministic_tool_rules_enabled: true,
            ..ContextReductionPolicy::default()
        }
    }

    #[test]
    fn shell_run_running_promotion_preserves_handle_id_timeout_and_valid_json_at_512_bytes(
    ) -> Result<()> {
        let progress_tail: Vec<serde_json::Value> = (0..20)
            .map(|index| {
                serde_json::json!({
                    "stream": if index % 2 == 0 { "stdout" } else { "stderr" },
                    "elapsed_ms": 100 + index * 50,
                    "line": format!("compiling crate_{index} {}", "x".repeat(60)),
                })
            })
            .collect();
        let output = serde_json::json!({
            "contract_kind": "shell_async_handle/v1",
            "status": "running",
            "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6d",
            "command_preview": "cargo test --workspace --all-features",
            "cwd_relative": "crates/zen-agent-adapters",
            "timeout_secs": 300,
            "wait_secs": 2,
            "elapsed_ms": 2048,
            "output_artifacts": { "artifact_id": "shell_exec_01hq7y3k9m2p4r6t8v0x2z4b6d" },
            "execpolicy_family": "git_read",
            "progress_tail": progress_tail,
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let (tier, rule, projected, degraded) =
            reduce_tool_output_projection("native.shell.run", &output, &tight_policy())?;
        assert_eq!(tier, ToolOutputReductionTier::RuleCompaction);
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        assert_ne!(rule, ToolOutputCompactionRule::ShellOutputHeadTail);
        assert!(degraded.is_none());
        assert!(
            projected.len() <= 512,
            "projection must fit 512 bytes, got {}: {projected}",
            projected.len()
        );
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["contract_kind"], "shell_async_handle/v1");
        assert_eq!(value["handle_id"], "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6d");
        assert_eq!(value["status"], "running");
        assert_eq!(value["timeout_secs"], 300);
        assert_eq!(value["cwd_relative"], "crates/zen-agent-adapters");
        assert_eq!(
            value["output_artifacts"],
            serde_json::json!({ "artifact_id": "shell_exec_01hq7y3k9m2p4r6t8v0x2z4b6d" })
        );
        assert_eq!(value["execpolicy_family"], "git_read");
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert!(
            value.get("exit_code").is_none(),
            "must never fabricate exit_code: {projected}"
        );
        assert!(value.get("summary_kind").is_none());
        let retained = value["progress_tail"]
            .as_array()
            .expect("progress_tail must stay an array");
        assert!(retained.len() < 20, "progress_tail must be trimmed");
        if let Some(newest) = retained.last() {
            assert_eq!(
                newest["elapsed_ms"], 1050,
                "only newest progress entries may be retained"
            );
        }
        Ok(())
    }

    #[test]
    fn shell_poll_flat_streams_and_batch_preserve_control_fields_and_artifacts_at_512_bytes(
    ) -> Result<()> {
        // 1. Single terminal poll with 32 KiB flat stdout/stderr.
        let poll_output = serde_json::json!({
            "contract_kind": "shell_poll/v1",
            "handle_id": "sh_exec_flat",
            "command_preview": "cargo test --workspace",
            "cwd_relative": "pkg/sub",
            "status": "completed",
            "exit_code": 0,
            "elapsed_ms": 1500,
            "stdout": "o".repeat(32 * 1024),
            "stderr": "e".repeat(32 * 1024),
            "output_artifacts": { "artifact_id": "shell_exec_flat" },
            "execpolicy_family": "git_read",
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let (tier, rule, projected, degraded) =
            reduce_tool_output_projection("native.shell.poll", &poll_output, &tight_policy())?;
        assert_eq!(tier, ToolOutputReductionTier::RuleCompaction);
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        assert!(degraded.is_none());
        assert!(
            projected.len() <= 512,
            "poll projection must fit 512 bytes, got {}: {projected}",
            projected.len()
        );
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["contract_kind"], "shell_poll/v1");
        assert_eq!(value["handle_id"], "sh_exec_flat");
        assert_eq!(value["status"], "completed");
        assert_eq!(value["exit_code"], 0);
        assert_eq!(value["cwd_relative"], "pkg/sub");
        assert_eq!(
            value["output_artifacts"],
            serde_json::json!({ "artifact_id": "shell_exec_flat" })
        );
        assert_eq!(value["execpolicy_family"], "git_read");
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert!(value.get("summary_kind").is_none());
        assert!(
            value["stdout"].is_string() && value["stdout"].as_str().unwrap().len() < 32 * 1024,
            "flat stdout must stay a trimmed string: {projected}"
        );
        assert!(
            value["stderr"].is_string() && value["stderr"].as_str().unwrap().len() < 32 * 1024,
            "flat stderr must stay a trimmed string: {projected}"
        );

        // 2. Four-handle (2 completed + 2 running) batch with realistic production
        // handle ids, 32 KiB completed streams, and long progress tails. Without
        // output artifacts the squeezed envelope fits 512 bytes once empty
        // stream/progress keys are omitted.
        let long_progress: Vec<serde_json::Value> = (0..8)
            .map(|index| {
                serde_json::json!({
                    "stream": "stdout",
                    "elapsed_ms": index * 100,
                    "line": "p".repeat(200),
                })
            })
            .collect();
        let batch_output = serde_json::json!({
            "contract_kind": "shell_poll_batch/v1",
            "throttled": true,
            "completed": [
                {
                    "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6d",
                    "command_preview": "cargo test --workspace",
                    "cwd_relative": "pkg",
                    "status": "completed",
                    "exit_code": 0,
                    "elapsed_ms": 900,
                    "stdout": "o".repeat(32 * 1024),
                    "stderr": "e".repeat(32 * 1024),
                },
                {
                    "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6e",
                    "command_preview": "git status",
                    "cwd_relative": "pkg",
                    "status": "failed",
                    "exit_code": 1,
                    "elapsed_ms": 30,
                    "stdout": "",
                    "stderr": "fatal: not a git repository\n",
                    "error": "shell.nonzero_exit",
                },
            ],
            "running": [
                {
                    "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6f",
                    "command_preview": "npm run dev",
                    "cwd_relative": "pkg",
                    "elapsed_ms": 4200,
                    "throttled": false,
                    "progress_tail": long_progress.clone(),
                },
                {
                    "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6g",
                    "command_preview": "sleep 30",
                    "cwd_relative": "pkg",
                    "elapsed_ms": 500,
                    "throttled": true,
                    "progress_tail": long_progress,
                },
            ],
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let (tier, rule, projected, degraded) =
            reduce_tool_output_projection("native.shell.poll", &batch_output, &tight_policy())?;
        assert_eq!(tier, ToolOutputReductionTier::RuleCompaction);
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        assert!(degraded.is_none());
        assert!(
            projected.len() <= 512,
            "batch projection must fit 512 bytes, got {}: {projected}",
            projected.len()
        );
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["contract_kind"], "shell_poll_batch/v1");
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert!(value.get("summary_kind").is_none());
        let completed = value["completed"]
            .as_array()
            .expect("completed rows must be preserved");
        assert_eq!(completed.len(), 2);
        let running = value["running"]
            .as_array()
            .expect("running rows must be preserved");
        assert_eq!(running.len(), 2);
        assert_eq!(
            completed[0]["handle_id"],
            "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6d"
        );
        assert_eq!(completed[0]["cwd_relative"], "pkg");
        assert_eq!(completed[0]["status"], "completed");
        assert_eq!(completed[0]["exit_code"], 0);
        for stream in ["stdout", "stderr"] {
            if let Some(text) = completed[0].get(stream) {
                assert!(
                    text.is_string() && text.as_str().unwrap().len() < 32 * 1024,
                    "completed streams that survive must be trimmed strings: {projected}"
                );
            }
        }
        assert_eq!(
            completed[1]["handle_id"],
            "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6e"
        );
        assert_eq!(completed[1]["cwd_relative"], "pkg");
        assert_eq!(completed[1]["status"], "failed");
        assert_eq!(completed[1]["exit_code"], 1);
        if let Some(stderr) = completed[1].get("stderr") {
            let stderr = stderr.as_str().expect("stderr must stay a string");
            assert!(
                !stderr.is_empty() && stderr.len() < 32 * 1024,
                "failed stderr that survives must be trimmed and non-empty: {projected}"
            );
        }
        assert_eq!(
            running[0]["handle_id"],
            "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6f"
        );
        assert_eq!(running[0]["cwd_relative"], "pkg");
        assert_eq!(
            running[1]["handle_id"],
            "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6g"
        );
        assert_eq!(running[1]["cwd_relative"], "pkg");
        if let Some(running_tail) = running[0].get("progress_tail").and_then(|v| v.as_array()) {
            assert!(
                running_tail.len() < 8,
                "running progress_tail must be trimmed"
            );
        }

        // 3. Cancel envelope with an oversized optional error field.
        let cancel_output = serde_json::json!({
            "contract_kind": "shell_cancel/v1",
            "handle_id": "sh_exec_cancel",
            "status": "interrupted",
            "elapsed_ms": 250,
            "exit_code": -1,
            "output_artifacts": { "artifact_id": "shell_exec_cancel" },
            "error": format!("interrupt detail {}", "d".repeat(2048)),
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let (tier, rule, projected, degraded) =
            reduce_tool_output_projection("native.shell.cancel", &cancel_output, &tight_policy())?;
        assert_eq!(tier, ToolOutputReductionTier::RuleCompaction);
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        assert!(degraded.is_none());
        assert!(
            projected.len() <= 512,
            "cancel projection must fit 512 bytes, got {}: {projected}",
            projected.len()
        );
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["contract_kind"], "shell_cancel/v1");
        assert_eq!(value["handle_id"], "sh_exec_cancel");
        assert_eq!(value["status"], "interrupted");
        assert_eq!(value["exit_code"], -1);
        assert_eq!(
            value["output_artifacts"],
            serde_json::json!({ "artifact_id": "shell_exec_cancel" })
        );
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert!(value.get("summary_kind").is_none());
        Ok(())
    }

    #[test]
    fn shell_poll_flat_running_large_progress_tail_preserves_control_fields_at_512_bytes(
    ) -> Result<()> {
        let progress_tail: Vec<serde_json::Value> = (0..50)
            .map(|index| {
                serde_json::json!({
                    "stream": if index % 2 == 0 { "stdout" } else { "stderr" },
                    "elapsed_ms": index * 100,
                    "line": format!("progress-{index:02} {}", "p".repeat(200)),
                })
            })
            .collect();
        let output = serde_json::json!({
            "contract_kind": "shell_poll/v1",
            "status": "running",
            "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6h",
            "command_preview": "cargo build --workspace",
            "cwd_relative": "pkg/sub",
            "elapsed_ms": 4200,
            "throttled": false,
            "progress_tail": progress_tail,
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let (tier, rule, projected, degraded) =
            reduce_tool_output_projection("native.shell.poll", &output, &tight_policy())?;
        assert_eq!(tier, ToolOutputReductionTier::RuleCompaction);
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        assert!(degraded.is_none());
        assert!(
            projected.len() <= 512,
            "flat running poll must fit 512 bytes, got {}: {projected}",
            projected.len()
        );
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["contract_kind"], "shell_poll/v1");
        assert_eq!(value["handle_id"], "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6h");
        assert_eq!(value["status"], "running");
        assert_eq!(value["cwd_relative"], "pkg/sub");
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert!(value.get("exit_code").is_none(), "{projected}");
        assert!(value.get("summary_kind").is_none());
        match value.get("progress_tail").and_then(|v| v.as_array()) {
            Some(lines) => {
                assert!(lines.len() < 20, "progress_tail must be capped/trimmed");
                if let Some(newest) = lines.last() {
                    assert_eq!(
                        newest["elapsed_ms"], 4900,
                        "only newest progress entries may be retained"
                    );
                }
            }
            None => assert!(
                projected.len() <= 512,
                "progress_tail may only be omitted when the envelope fits"
            ),
        }
        Ok(())
    }

    #[test]
    fn shell_poll_batch_four_completed_rows_keep_valid_json_and_control_fields_over_budget_fallback(
    ) -> Result<()> {
        // Four completed rows with realistic ids and artifact refs: the immutable
        // control fields alone exceed 512 bytes, so the envelope is allowed to
        // stay over budget while remaining valid JSON with every control field.
        let batch_output = serde_json::json!({
            "contract_kind": "shell_poll_batch/v1",
            "throttled": true,
            "completed": (0..4)
                .map(|index| {
                    let suffix = format!("01hq7y3k9m2p4r6t8v0x2z4b6{index}");
                    serde_json::json!({
                        "handle_id": format!("sh_exec_{suffix}"),
                        "command_preview": format!("cargo test --package crate-{index}"),
                        "cwd_relative": "pkg",
                        "status": if index == 2 { "failed" } else { "completed" },
                        "exit_code": if index == 2 { 1 } else { 0 },
                        "elapsed_ms": 900 + index * 10,
                        "stdout": "o".repeat(32 * 1024),
                        "stderr": "e".repeat(32 * 1024),
                        "output_artifacts": { "artifact_id": format!("shell_exec_{suffix}") },
                        "execpolicy_family": "git_read",
                    })
                })
                .collect::<Vec<_>>(),
            "running": [],
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let (tier, rule, projected, degraded) =
            reduce_tool_output_projection("native.shell.poll", &batch_output, &tight_policy())?;
        assert_eq!(tier, ToolOutputReductionTier::RuleCompaction);
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        assert!(degraded.is_none());
        let value: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(value["contract_kind"], "shell_poll_batch/v1");
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert!(value.get("summary_kind").is_none());
        let completed = value["completed"]
            .as_array()
            .expect("all four completed rows must be preserved");
        assert_eq!(completed.len(), 4);
        for (index, row) in completed.iter().enumerate() {
            let suffix = format!("01hq7y3k9m2p4r6t8v0x2z4b6{index}");
            assert_eq!(row["handle_id"], format!("sh_exec_{suffix}"));
            assert_eq!(row["cwd_relative"], "pkg");
            assert_eq!(
                row["status"],
                if index == 2 { "failed" } else { "completed" }
            );
            assert_eq!(row["exit_code"], if index == 2 { 1 } else { 0 });
            assert_eq!(
                row["output_artifacts"],
                serde_json::json!({ "artifact_id": format!("shell_exec_{suffix}") })
            );
            assert_eq!(row["execpolicy_family"], "git_read");
            for stream in ["stdout", "stderr"] {
                match row.get(stream) {
                    Some(text) => {
                        assert!(
                            text.is_string() && text.as_str().unwrap().len() < 32 * 1024,
                            "streams must be trimmed strings or omitted when empty: {projected}"
                        );
                    }
                    None => {}
                }
            }
        }
        // Documented fallback: with four realistic artifact-bearing rows the
        // control fields alone exceed 512 bytes, so over-budget is expected;
        // what matters is valid JSON and zero control-field loss.
        assert!(
            projected.len() > 512,
            "fixture should exercise the over-budget fallback: {}",
            projected.len()
        );
        Ok(())
    }

    #[test]
    fn shell_async_predicate_ignores_unrelated_contract_kind_and_tool_payloads_unchanged(
    ) -> Result<()> {
        // Unrelated contract_kind must fall through untouched for both shell poll
        // and shell run.
        for (tool_name, payload) in [
            (
                "native.shell.poll",
                serde_json::json!({
                    "contract_kind": "fixed_program_poll/v1",
                    "status": "running",
                    "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6d",
                })
                .to_string(),
            ),
            (
                "native.shell.run",
                serde_json::json!({
                    "contract_kind": "fixed_program_poll/v1",
                    "status": "running",
                    "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6d",
                })
                .to_string(),
            ),
            (
                "native.shell.cancel",
                serde_json::json!({
                    "contract_kind": "unrelated/v1",
                    "status": "running",
                    "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6d",
                })
                .to_string(),
            ),
        ] {
            let (tier, rule, projected, degraded) =
                reduce_tool_output_projection(tool_name, &payload, &tight_policy())?;
            assert_eq!(tier, ToolOutputReductionTier::InlineBudget, "{tool_name}");
            assert_eq!(rule, ToolOutputCompactionRule::None, "{tool_name}");
            assert_eq!(projected, payload, "{tool_name}: payload must be untouched");
            assert!(degraded.is_none(), "{tool_name}");
        }
        Ok(())
    }

    #[test]
    fn shell_async_strip_order_preserves_error_and_throttled_over_empty_fields_and_preview(
    ) -> Result<()> {
        // Non-batch failed shell_poll/v1: empty stdout/stderr & verbose
        // command_preview must be stripped BEFORE `error`.
        let failed = serde_json::json!({
            "contract_kind": "shell_poll/v1",
            "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4f2",
            "status": "failed",
            "exit_code": 1,
            "cwd_relative": "sub/project",
            "command_preview": "cargo test --workspace --all-targets -- --nocapture",
            "elapsed_ms": 1234,
            "stdout": "",
            "stderr": "",
            "error": "shell.offload_failed",
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let policy = ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 260,
            deterministic_tool_rules_enabled: true,
            ..ContextReductionPolicy::default()
        };
        let (_tier, rule, projected, _degraded) =
            reduce_tool_output_projection("native.shell.poll", &failed, &policy)?;
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        let parsed: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(
            parsed["error"], "shell.offload_failed",
            "error must survive before empty stdout/stderr and command_preview: {projected}"
        );
        assert!(parsed.get("stdout").is_none(), "{projected}");
        assert!(parsed.get("stderr").is_none(), "{projected}");

        // Batch shell_poll_batch/v1: empty progress_tail & command_preview must
        // be stripped BEFORE top-level `throttled`.
        let batch = serde_json::json!({
            "contract_kind": "shell_poll_batch/v1",
            "throttled": true,
            "completed": [],
            "running": [
                {
                    "handle_id": "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b1",
                    "command_preview": "cargo test --workspace --all-targets -- --nocapture",
                    "cwd_relative": "sub/project",
                    "elapsed_ms": 4321,
                    "throttled": true,
                    "progress_tail": [],
                }
            ],
            "content_trust": "untrusted_external_tool_output",
        })
        .to_string();
        let (_tier, rule, projected, _degraded) =
            reduce_tool_output_projection("native.shell.poll", &batch, &policy)?;
        assert_eq!(rule, ToolOutputCompactionRule::JsonFieldPrune);
        let parsed: serde_json::Value = serde_json::from_str(&projected)?;
        assert_eq!(
            parsed["throttled"], true,
            "top-level throttled must survive before empty fields and command_preview: {projected}"
        );
        assert!(
            parsed["running"][0].get("progress_tail").is_none(),
            "{projected}"
        );
        Ok(())
    }
}
