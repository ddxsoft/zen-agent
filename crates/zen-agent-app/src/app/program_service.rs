//! Declarative stdout envelope projection, exit code mapping, and `nextActions` extraction.

use std::collections::BTreeMap;
use std::path::Path;

use zen_agent_domain::{
    ProgramEnvelopeMode, ProgramOutcome, ProgramRegistration, ProgramRunLink,
    ProgramSubcommandClass, SecurityDigest,
};

use crate::{
    app::fixed_program_admission::{
        match_subcommand_read_only_for_program, scan_denied_flags, validate_model_argv,
    },
    sandbox_execution::CoordinatedOneShotResult,
};

pub(crate) struct FixedProgramProjectionInput<'a> {
    pub registration: &'a ProgramRegistration,
    pub registry_digest: &'a SecurityDigest,
    pub subcommand: &'a str,
    pub classification: ProgramSubcommandClass,
    pub exit_code: i32,
    pub timed_out: bool,
    pub stdout: &'a [u8],
    pub stderr: &'a [u8],
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub redacted_secret_count: usize,
    pub elapsed_ms: u64,
    /// Managed run identifier, absent for unmanaged projections.
    pub run_id: Option<&'a str>,
    /// Caller-declared intent that a recovery run must repeat verbatim.
    pub intent_id: Option<&'a str>,
    /// Prior ambiguous run this execution reconciles, when applicable.
    pub recovery_of: Option<&'a str>,
    /// Session that owns the run, required to synthesize a `ProgramRunLink`.
    pub session_id: Option<&'a str>,
    /// Workspace that owns the run, required to synthesize a `ProgramRunLink`.
    pub workspace_id: Option<&'a str>,
    /// True when cancellation interrupted the child execution.
    pub interrupted: bool,
    /// True when a write execution was still in flight at projection time.
    pub write_in_flight: bool,
}

/// Managed-run identity threaded into a projected `fixed_program_result/v1`.
///
/// `None` fields render as JSON `null`, so an unmanaged projection stays
/// distinguishable from a persisted managed run. `recovery_of` is only ever
/// filled from the server-bound recovery guard.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FixedProgramRunContext<'a> {
    pub run_id: Option<&'a str>,
    pub intent_id: Option<&'a str>,
    pub recovery_of: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub workspace_id: Option<&'a str>,
    pub write_in_flight: bool,
}

const STREAM_CAP_BYTES: usize = 2048;

pub(crate) fn project_fixed_program_result(
    input: FixedProgramProjectionInput<'_>,
) -> serde_json::Value {
    let reg = input.registration;
    let contract = &reg.contract;
    let mut outcome = if input.timed_out {
        ProgramOutcome::LocalTimeout
    } else {
        reg.exit_codes
            .get(&input.exit_code)
            .copied()
            .unwrap_or(ProgramOutcome::Failed)
    };
    let exit_outcome_is_ambiguous = outcome == ProgramOutcome::OutcomeUnknown
        || (input.classification == ProgramSubcommandClass::Write
            && matches!(
                outcome,
                ProgramOutcome::Interrupted | ProgramOutcome::LocalTimeout
            ));
    let mut reason_code: Option<&'static str> = if input.timed_out {
        Some("program.timed_out")
    } else {
        None
    };

    let mut envelope = serde_json::Value::Null;
    let mut parsed_envelope: Option<serde_json::Value> = None;
    let mut next_read: Option<String> = None;
    let mut stdout_prefix: Option<String> = None;

    match contract.envelope_mode {
        ProgramEnvelopeMode::Raw => {
            stdout_prefix = Some(utf8_head_prefix(input.stdout, STREAM_CAP_BYTES));
        }
        ProgramEnvelopeMode::JsonEnvelope if input.stdout_truncated => {
            if !input.timed_out && !input.interrupted {
                if !exit_outcome_is_ambiguous {
                    outcome = ProgramOutcome::Failed;
                }
                reason_code = Some("program.incomplete_envelope");
            }
        }
        ProgramEnvelopeMode::JsonEnvelope => {
            match serde_json::from_slice::<serde_json::Value>(input.stdout) {
                Ok(parsed) if parsed.is_object() => {
                    let version = contract
                        .schema_version_pointer
                        .as_deref()
                        .and_then(|ptr| parsed.pointer(ptr))
                        .and_then(|value| value.as_str());
                    let schema_ok = match (
                        contract.expected_schema_version.as_deref(),
                        contract.expected_schema_prefix.as_deref(),
                    ) {
                        (Some(expected), _) => version == Some(expected),
                        (None, Some(prefix)) => version.is_some_and(|v| v.starts_with(prefix)),
                        (None, None) => true,
                    };
                    if schema_ok {
                        envelope = extract_projected_envelope(reg, &parsed, contract);
                        next_read = extract_next_read(reg, &parsed);
                        parsed_envelope = Some(parsed);
                    } else {
                        if !input.timed_out && !input.interrupted {
                            if !exit_outcome_is_ambiguous {
                                outcome = ProgramOutcome::Failed;
                            }
                            reason_code = Some("program.invalid_envelope");
                        }
                        stdout_prefix = Some(utf8_head_prefix(input.stdout, STREAM_CAP_BYTES));
                    }
                }
                _ => {
                    if !input.timed_out && !input.interrupted {
                        if !exit_outcome_is_ambiguous {
                            outcome = ProgramOutcome::Failed;
                        }
                        reason_code = Some("program.invalid_envelope");
                    }
                    stdout_prefix = Some(utf8_head_prefix(input.stdout, STREAM_CAP_BYTES));
                }
            }
        }
    }

    // Classification convergence: a timed-out write may already have mutated
    // remote state, so it must not masquerade as a local timeout. Cancellation
    // converges to `interrupted` for both classes, and any ambiguous write outcome
    // preserves/supplies `reconcile_subcommand` as `next_read`.
    if input.timed_out && input.classification == ProgramSubcommandClass::Write {
        outcome = ProgramOutcome::OutcomeUnknown;
        reason_code = Some("program.timed_out");
        next_read = reg.reconcile_subcommand.clone();
    } else if input.interrupted {
        outcome = ProgramOutcome::Interrupted;
        reason_code = Some("program.interrupted");
        if input.classification == ProgramSubcommandClass::Write {
            next_read = next_read.or_else(|| reg.reconcile_subcommand.clone());
        }
    }
    if input.classification == ProgramSubcommandClass::Write
        && matches!(
            outcome,
            ProgramOutcome::OutcomeUnknown
                | ProgramOutcome::Interrupted
                | ProgramOutcome::LocalTimeout
        )
    {
        next_read = next_read.or_else(|| reg.reconcile_subcommand.clone());
    }

    let stop_directive = compute_stop_directive(
        reg,
        input.classification,
        outcome,
        parsed_envelope.as_ref(),
    );
    let link = match (
        parsed_envelope.as_ref(),
        input.intent_id,
        input.session_id,
        input.workspace_id,
    ) {
        (Some(parsed), Some(intent_id), Some(session_id), Some(workspace_id)) => {
            extract_program_run_link(
                reg,
                Some(parsed),
                intent_id,
                session_id,
                workspace_id,
                outcome,
                next_read.as_deref(),
            )
        }
        _ => None,
    };

    let stderr_tail = utf8_tail_suffix(input.stderr, STREAM_CAP_BYTES);

    let mut projected = serde_json::json!({
        "contract_kind": "fixed_program_result/v1",
        "program_id": reg.id,
        "subcommand": input.subcommand,
        "classification": input.classification.as_str(),
        "outcome": outcome.as_str(),
        "reason_code": reason_code,
        "exit_code": input.exit_code,
        "timed_out": input.timed_out,
        "envelope": envelope,
        "next_read": next_read,
        "stdout_prefix": stdout_prefix,
        "stderr_tail": stderr_tail,
        "stdout_bytes": input.stdout.len(),
        "stdout_truncated": input.stdout_truncated,
        "stderr_truncated": input.stderr_truncated,
        "redacted_secret_count": input.redacted_secret_count,
        "elapsed_ms": input.elapsed_ms,
        "network_isolation": "none",
        "registry_digest": input.registry_digest.as_str(),
        "content_trust": "untrusted_external_tool_output",
        "run_id": input.run_id,
        "intent_id": input.intent_id,
        "recovery_of": input.recovery_of,
        "link": link,
        "write_in_flight": input.write_in_flight,
    });
    if let Some(directive) = stop_directive {
        projected["stop_directive"] = directive;
    }
    projected
}

fn stop_directive_value(
    category: &str,
    allowed_next_action: &str,
    reason: &str,
) -> serde_json::Value {
    serde_json::json!({
        "must_stop": true,
        "category": category,
        "allowed_next_action": allowed_next_action,
        "prohibit_write_suggestions": true,
        "reason": reason,
    })
}

fn compute_stop_directive(
    reg: &ProgramRegistration,
    classification: ProgramSubcommandClass,
    outcome: ProgramOutcome,
    parsed_envelope: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    let generic = match outcome {
        ProgramOutcome::OutcomeUnknown => Some(stop_directive_value(
            "outcome_unknown",
            "readonly_reconcile_only",
            "Program execution outcome is unknown; do not invoke or suggest write commands until read-only reconciliation completes.",
        )),
        ProgramOutcome::ApprovalRequired => Some(stop_directive_value(
            "approval_required",
            "report_and_wait_for_human",
            "Program reported that approval is required; report to the human and wait for an explicit decision.",
        )),
        ProgramOutcome::Conflict => Some(stop_directive_value(
            "version_conflict",
            "report_conflict_and_wait",
            "Program reported a version conflict; report the conflict and wait for a human decision.",
        )),
        ProgramOutcome::Interrupted | ProgramOutcome::LocalTimeout
            if classification == ProgramSubcommandClass::Write =>
        {
            Some(stop_directive_value(
                "write_ambiguous",
                "readonly_reconcile_only",
                "A write subcommand ended in an ambiguous state; only read-only reconciliation is allowed until a human resolves it.",
            ))
        }
        _ => None,
    };
    if generic.is_some() {
        return generic;
    }
    let parsed = parsed_envelope?;
    let contract = &reg.contract;
    if let Some(pointer) = contract.unresolved_count_pointer.as_deref() {
        if parsed
            .pointer(pointer)
            .and_then(serde_json::Value::as_u64)
            .is_some_and(|count| count > 0)
        {
            return Some(stop_directive_value(
                "unresolved_operation",
                "report_and_wait_for_human",
                "Reconciliation reported unresolved operations; do not invoke or suggest write commands until a human resolves or explicitly authorizes recovery.",
            ));
        }
    }
    if !contract.stop_blocker_codes.is_empty() {
        if let Some(pointer) = contract.blocker_code_pointer.as_deref() {
            if let Some(code) = parsed.pointer(pointer).and_then(serde_json::Value::as_str) {
                if contract.stop_blocker_codes.iter().any(|blocker| blocker == code) {
                    return Some(stop_directive_value(
                        "blocker_stop",
                        "report_and_wait_for_human",
                        "External program reported a configured stop blocker; report to the human and wait for a decision.",
                    ));
                }
            }
        }
    }
    None
}

/// Synthesizes the declarative `ProgramRunLink` for one managed run.
///
/// Configured RFC 6901 pointers are resolved against the raw JSON envelope.
/// Only `String`, `Number`, and `Bool` values are copied verbatim; missing
/// pointers and `Null`/array/object values are never guessed or coerced. Those
/// fields project as `null` and their names are recorded in `unresolved_fields`
/// in `link_fields` iteration order.
pub(crate) fn extract_program_run_link(
    registration: &ProgramRegistration,
    envelope: Option<&serde_json::Value>,
    intent_id: &str,
    zen_session_id: &str,
    workspace_ref: &str,
    last_observation: ProgramOutcome,
    next_read: Option<&str>,
) -> Option<ProgramRunLink> {
    if registration.contract.envelope_mode != ProgramEnvelopeMode::JsonEnvelope {
        return None;
    }
    let schema_version = registration.link_schema_version.as_deref()?;
    if registration.link_fields.is_empty() {
        return None;
    }
    let parsed = envelope?;

    let mut fields = BTreeMap::new();
    let mut unresolved_fields: Vec<String> = Vec::new();
    for (name, pointer) in &registration.link_fields {
        let resolved = parsed.pointer(pointer).filter(|value| {
            matches!(
                value,
                serde_json::Value::String(_)
                    | serde_json::Value::Number(_)
                    | serde_json::Value::Bool(_)
            )
        });
        match resolved {
            Some(value) => {
                fields.insert(name.clone(), value.clone());
            }
            None => {
                if !unresolved_fields.contains(name) {
                    unresolved_fields.push(name.clone());
                }
                fields.insert(name.clone(), serde_json::Value::Null);
            }
        }
    }

    Some(ProgramRunLink {
        schema_version: schema_version.to_owned(),
        intent_id: intent_id.to_owned(),
        zen_session_id: zen_session_id.to_owned(),
        workspace_ref: workspace_ref.to_owned(),
        fields,
        last_observation: last_observation.as_str().to_owned(),
        next_read: next_read.map(ToOwned::to_owned),
        unresolved_fields,
        last_recovery_run_id: None,
    })
}

fn extract_projected_envelope(
    reg: &ProgramRegistration,
    parsed: &serde_json::Value,
    contract: &zen_agent_domain::ProgramContractSpec,
) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for optional_key in ["command", "context"] {
        if let Some(val) = parsed.get(optional_key) {
            map.insert(optional_key.to_owned(), val.clone());
        }
    }
    let pointers = [
        contract.schema_version_pointer.as_deref(),
        contract.status_pointer.as_deref(),
        contract.data_pointer.as_deref(),
        contract.blocker_pointer.as_deref(),
        contract.error_pointer.as_deref(),
        contract.next_actions_pointer.as_deref(),
    ];
    for ptr_opt in pointers {
        let Some(ptr) = ptr_opt else {
            continue;
        };
        if let Some(val) = parsed.pointer(ptr) {
            if let Some(key) = pointer_leaf_key(ptr) {
                if contract.next_actions_pointer.as_deref() == Some(ptr) {
                    map.insert(key, project_next_actions_for_model(reg, val));
                } else {
                    map.insert(key, val.clone());
                }
            }
        }
    }
    serde_json::Value::Object(map)
}

fn strip_wrapping_quotes(token: &str) -> String {
    let chars = token.chars().collect::<Vec<_>>();
    if chars.len() >= 2 {
        let first = chars[0];
        let last = chars[chars.len() - 1];
        if (first == '"' && last == '"') || (first == '\'' && last == '\'') {
            return chars[1..chars.len() - 1].iter().collect();
        }
    }
    token.to_owned()
}

fn action_item_tokens(reg: &ProgramRegistration, item: &serde_json::Value) -> Option<Vec<String>> {
    match item {
        serde_json::Value::Object(obj) => {
            if obj
                .keys()
                .any(|key| !matches!(key.as_str(), "command" | "args"))
            {
                return None;
            }
            let mut tokens = Vec::new();
            if let Some(args_val) = obj.get("args") {
                let args = args_val.as_array()?;
                if args.is_empty() {
                    return None;
                }
                for value in args {
                    let raw = value.as_str()?;
                    let normalized = strip_wrapping_quotes(raw);
                    if normalized.is_empty() || normalized.chars().any(char::is_control) {
                        return None;
                    }
                    tokens.push(normalized);
                }
            }
            if let Some(command) = obj.get("command") {
                let command = command.as_str()?;
                if tokens.is_empty() {
                    tokens = tokenize_action_string(reg, command);
                }
            }
            if tokens.is_empty() {
                None
            } else {
                Some(tokens)
            }
        }
        serde_json::Value::String(text) => {
            let tokens = tokenize_action_string(reg, text);
            if tokens.is_empty() {
                None
            } else {
                Some(tokens)
            }
        }
        _ => None,
    }
}

fn action_tokens_are_safe(reg: &ProgramRegistration, tokens: &[String]) -> bool {
    !tokens.is_empty()
        && validate_model_argv(tokens).is_ok()
        && scan_denied_flags(&reg.denied_flags, tokens).is_ok()
}

fn action_item_is_safe(
    reg: &ProgramRegistration,
    item: &serde_json::Value,
    tokens: &[String],
) -> bool {
    if !action_tokens_are_safe(reg, tokens) {
        return false;
    }
    if let serde_json::Value::Object(obj) = item {
        if let Some(command) = obj.get("command") {
            let Some(command) = command.as_str() else {
                return false;
            };
            let command_tokens = tokenize_action_string(reg, command);
            if !command_tokens.is_empty()
                && (validate_model_argv(&command_tokens).is_err()
                    || scan_denied_flags(&reg.denied_flags, &command_tokens).is_err())
            {
                return false;
            }
        }
    }
    true
}

fn project_next_actions_for_model(
    reg: &ProgramRegistration,
    value: &serde_json::Value,
) -> serde_json::Value {
    let Some(items) = value.as_array() else {
        return serde_json::Value::Array(vec![serde_json::json!({
            "filtered_denied_flag": true
        })]);
    };
    let projected = items
        .iter()
        .map(|item| {
            let safe = action_item_tokens(reg, item)
                .is_some_and(|tokens| action_item_is_safe(reg, item, &tokens));
            if safe {
                item.clone()
            } else {
                serde_json::json!({"filtered_denied_flag": true})
            }
        })
        .collect::<Vec<_>>();
    serde_json::Value::Array(projected)
}

fn pointer_leaf_key(pointer: &str) -> Option<String> {
    let raw = pointer.rsplit('/').next()?;
    if raw.is_empty() {
        return None;
    }
    Some(raw.replace("~1", "/").replace("~0", "~"))
}

fn extract_next_read(reg: &ProgramRegistration, parsed: &serde_json::Value) -> Option<String> {
    let ptr = reg.contract.next_actions_pointer.as_deref()?;
    let actions = parsed.pointer(ptr)?.as_array()?;
    for item in actions {
        let Some(candidate_tokens) = action_item_tokens(reg, item) else {
            continue;
        };
        if !action_item_is_safe(reg, item, &candidate_tokens) {
            continue;
        }
        if let Some(matched) = match_subcommand_read_only_for_program(reg, &candidate_tokens) {
            return Some(matched);
        }
    }
    None
}

fn tokenize_action_string(reg: &ProgramRegistration, raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(active) => {
                if ch == active {
                    quote = None;
                } else if ch == '\\' && active == '"' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch == '\\' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else if ch.is_whitespace() {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(ch);
                }
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    if let Some(first) = tokens.first() {
        if is_program_prefix_token(reg, first) {
            tokens.remove(0);
        }
    }
    tokens
}

fn is_program_prefix_token(reg: &ProgramRegistration, token: &str) -> bool {
    if token == reg.id {
        return true;
    }
    let exe = Path::new(&reg.executable);
    let matches_component = |actual: &str| -> bool {
        #[cfg(windows)]
        {
            actual.eq_ignore_ascii_case(token)
        }
        #[cfg(not(windows))]
        {
            actual == token
        }
    };
    if exe
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(matches_component)
    {
        return true;
    }
    exe.file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(matches_component)
}

fn utf8_head_prefix(bytes: &[u8], max_bytes: usize) -> String {
    if bytes.len() <= max_bytes {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut end = max_bytes;
    let mut backed = 0usize;
    while end > 0 && (bytes[end] & 0xC0) == 0x80 && backed < 3 {
        end -= 1;
        backed += 1;
    }
    // Check if byte at `end` starts a multi-byte sequence extending past `max_bytes`.
    if end > 0 && end == max_bytes && (bytes[end - 1] & 0x80) != 0 {
        let mut char_start = end - 1;
        let mut step = 0usize;
        while char_start > 0 && (bytes[char_start] & 0xC0) == 0x80 && step < 3 {
            char_start -= 1;
            step += 1;
        }
        let width = match bytes[char_start] {
            b if b & 0x80 == 0 => 1,
            b if b & 0xE0 == 0xC0 => 2,
            b if b & 0xF0 == 0xE0 => 3,
            b if b & 0xF8 == 0xF0 => 4,
            _ => 1,
        };
        if char_start + width > max_bytes {
            end = char_start;
        }
    }
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn utf8_tail_suffix(bytes: &[u8], max_bytes: usize) -> String {
    if bytes.len() <= max_bytes {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut start = bytes.len() - max_bytes;
    let mut skipped = 0usize;
    while start < bytes.len() && (bytes[start] & 0xC0) == 0x80 && skipped < 3 {
        start += 1;
        skipped += 1;
    }
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

pub(crate) fn project_coordinated_fixed_program_result(
    registration: &ProgramRegistration,
    registry_digest: &SecurityDigest,
    subcommand: &str,
    classification: ProgramSubcommandClass,
    coordinated: &CoordinatedOneShotResult,
    timed_out: bool,
    elapsed_ms: u64,
    run: FixedProgramRunContext<'_>,
) -> serde_json::Value {
    project_fixed_program_result(FixedProgramProjectionInput {
        registration,
        registry_digest,
        subcommand,
        classification,
        exit_code: coordinated.output.exit_code(),
        timed_out,
        stdout: coordinated.output.stdout(),
        stderr: coordinated.output.stderr(),
        stdout_truncated: coordinated.output.truncated(),
        stderr_truncated: coordinated.output.truncated(),
        redacted_secret_count: coordinated.output.redacted_secret_count(),
        elapsed_ms,
        run_id: run.run_id,
        intent_id: run.intent_id,
        recovery_of: run.recovery_of,
        session_id: run.session_id,
        workspace_id: run.workspace_id,
        interrupted: coordinated.output.interrupted(),
        write_in_flight: run.write_in_flight,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use zen_agent_domain::{ExecutionOrigin, ProgramContractSpec};

    use super::*;

    fn anim_registration(envelope_mode: ProgramEnvelopeMode) -> ProgramRegistration {
        let mut subcommands = BTreeMap::new();
        subcommands.insert("doctor".to_owned(), ProgramSubcommandClass::Read);
        subcommands.insert("pipeline status".to_owned(), ProgramSubcommandClass::Read);
        subcommands.insert("project show".to_owned(), ProgramSubcommandClass::Read);
        subcommands.insert("shot generate".to_owned(), ProgramSubcommandClass::Write);

        let mut exit_codes = BTreeMap::new();
        exit_codes.insert(0, ProgramOutcome::Succeeded);
        exit_codes.insert(2, ProgramOutcome::Invalid);
        exit_codes.insert(3, ProgramOutcome::AuthDenied);
        exit_codes.insert(4, ProgramOutcome::NotFound);
        exit_codes.insert(5, ProgramOutcome::Conflict);
        exit_codes.insert(6, ProgramOutcome::Blocked);
        exit_codes.insert(7, ProgramOutcome::ServiceUnavailable);
        exit_codes.insert(8, ProgramOutcome::OutcomeUnknown);
        exit_codes.insert(9, ProgramOutcome::LocalTimeout);
        exit_codes.insert(10, ProgramOutcome::ApprovalRequired);
        exit_codes.insert(130, ProgramOutcome::Interrupted);

        ProgramRegistration {
            id: "anim".to_owned(),
            display_name: "Animation CLI".to_owned(),
            executable: "/usr/local/bin/anim".to_owned(),
            executable_sha256: SecurityDigest::parse(
                "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            )
            .expect("digest"),
            cwd_relative: ".".to_owned(),
            allowed_origins: vec![ExecutionOrigin::LocalInteractive],
            config_dir: None,
            timeout_secs: 60,
            max_output_bytes: 65_536,
            max_stdin_bytes: 4_096,
            max_file_size_bytes: 64 * 1024 * 1024,
            prepend_args: vec!["--json".to_owned()],
            denied_flags: Vec::new(),
            pass_env_allowlist: Vec::new(),
            network: Vec::new(),
            read_session_grant_allowed: true,
            env: BTreeMap::new(),
            secret_env: BTreeMap::new(),
            subcommands,
            contract: ProgramContractSpec {
                envelope_mode,
                schema_version_pointer: Some("/schemaVersion".to_owned()),
                expected_schema_prefix: Some("animation.cli.result/".to_owned()),
                expected_schema_version: None,
                status_pointer: Some("/status".to_owned()),
                data_pointer: Some("/data".to_owned()),
                blocker_pointer: Some("/firstBlocker".to_owned()),
                error_pointer: Some("/error".to_owned()),
                next_actions_pointer: Some("/nextActions".to_owned()),
                unresolved_count_pointer: None,
                blocker_code_pointer: None,
                stop_blocker_codes: Vec::new(),
            },
            exit_codes,
            reconcile_subcommand: None,
            recovery_subcommands: Vec::new(),
            supports_idempotency_key: false,
            link_schema_version: None,
            link_fields: BTreeMap::new(),
            async_allowed: false,
            default_wait_secs: None,
            offload_large_output: false,
            output_inline_budget_bytes: 32 * 1024,
            program_output_offload_max_bytes: 16 * 1024 * 1024,
            trusted_session_eligible: false,
            async_wakeup: zen_agent_domain::ProgramAsyncWakeupMode::NotifyOnly,
            max_auto_resume_per_session: zen_agent_domain::DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
            write_lock_scope: zen_agent_domain::ProgramWriteLockScope::Program,
            write_lock_arg_flags: Vec::new(),
            max_concurrent_writes: zen_agent_domain::DEFAULT_MAX_CONCURRENT_WRITES,
            trace_env: zen_agent_domain::ProgramTraceEnvSpec::default(),
            pre_confirm_link: None,
        }
    }

    fn registry_digest() -> SecurityDigest {
        SecurityDigest::parse(
            "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        )
        .expect("digest")
    }

    #[test]
    fn json_envelope_blocked_exit_6_extracts_object_next_read_and_preserves_status() {
        let reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        let stdout = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "command": "pipeline status",
            "status": "blocked",
            "context": {"projectId": "p1"},
            "data": {"step": "story"},
            "firstBlocker": {"code": "MISSING_SHOT"},
            "error": null,
            "nextActions": [{"command": "anim", "args": ["pipeline", "status", "--pipeline-id", "pipe_1"]}]
        })
        .to_string();

        let projected = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "pipeline status",
            classification: ProgramSubcommandClass::Read,
            exit_code: 6,
            timed_out: false,
            stdout: stdout.as_bytes(),
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 1,
            elapsed_ms: 42,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });

        assert_eq!(projected["contract_kind"], "fixed_program_result/v1");
        assert_eq!(projected["outcome"], "blocked");
        assert_eq!(projected["reason_code"], serde_json::Value::Null);
        assert_eq!(projected["next_read"], "pipeline status");
        assert_eq!(projected["envelope"]["status"], "blocked");
        assert_eq!(projected["redacted_secret_count"], 1);
        assert!(projected["stdout_prefix"].is_null());
    }

    #[test]
    fn string_next_actions_skips_write_subcommand_and_picks_first_read() {
        let reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        let stdout = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "needs_approval",
            "data": {},
            "nextActions": ["shot generate --id s1", "anim project show --id p1"]
        })
        .to_string();

        let projected = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "doctor",
            classification: ProgramSubcommandClass::Read,
            exit_code: 10,
            timed_out: false,
            stdout: stdout.as_bytes(),
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 10,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });

        assert_eq!(projected["outcome"], "approval_required");
        assert_eq!(projected["envelope"]["status"], "needs_approval");
        assert_eq!(projected["next_read"], "project show");
    }

    #[test]
    fn exit_codes_map_to_canonical_outcomes_and_timeout_overrides() {
        let reg = anim_registration(ProgramEnvelopeMode::Raw);
        let cases = [
            (3, "auth_denied"),
            (4, "not_found"),
            (7, "service_unavailable"),
            (8, "outcome_unknown"),
            (9, "local_timeout"),
            (10, "approval_required"),
            (130, "interrupted"),
            (99, "failed"),
        ];
        for (code, expected) in cases {
            let projected = project_fixed_program_result(FixedProgramProjectionInput {
                registration: &reg,
                registry_digest: &registry_digest(),
                subcommand: "doctor",
                classification: ProgramSubcommandClass::Read,
                exit_code: code,
                timed_out: false,
                stdout: b"ok",
                stderr: b"",
                stdout_truncated: false,
                stderr_truncated: false,
                redacted_secret_count: 0,
                elapsed_ms: 5,
                run_id: None,
                intent_id: None,
                recovery_of: None,
                session_id: None,
                workspace_id: None,
                interrupted: false,
                write_in_flight: false,
            });
            assert_eq!(projected["outcome"], expected, "exit_code={code}");
        }

        let timed_out = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "doctor",
            classification: ProgramSubcommandClass::Read,
            exit_code: 0,
            timed_out: true,
            stdout: b"",
            stderr: b"killed",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 60_000,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });
        assert_eq!(timed_out["outcome"], "local_timeout");
        assert_eq!(timed_out["timed_out"], true);
    }

    #[test]
    fn non_json_stdout_or_schema_prefix_mismatch_returns_invalid_envelope() {
        let reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        let non_json = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "doctor",
            classification: ProgramSubcommandClass::Read,
            exit_code: 0,
            timed_out: false,
            stdout: b"plain text without --json",
            stderr: b"warn",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 8,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });
        assert_eq!(non_json["outcome"], "failed");
        assert_eq!(non_json["reason_code"], "program.invalid_envelope");
        assert_eq!(non_json["stdout_prefix"], "plain text without --json");
        assert!(non_json["envelope"].is_null());

        let wrong_schema = serde_json::json!({
            "schemaVersion": "other.cli/v1",
            "status": "ok"
        })
        .to_string();
        let mismatch = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "doctor",
            classification: ProgramSubcommandClass::Read,
            exit_code: 0,
            timed_out: false,
            stdout: wrong_schema.as_bytes(),
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 8,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });
        assert_eq!(mismatch["outcome"], "failed");
        assert_eq!(mismatch["reason_code"], "program.invalid_envelope");
        assert!(mismatch["envelope"].is_null());
    }

    #[test]
    fn exact_schema_and_complete_stdout_are_required_for_receipt() {
        let mut reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        reg.contract.expected_schema_prefix = None;
        reg.contract.expected_schema_version = Some("animation.cli.result/v1".to_owned());
        for (version, truncated, reason) in [
            ("animation.cli.result/v1", false, None),
            ("animation.cli.result/v10", false, Some("program.invalid_envelope")),
            ("animation.cli.result/v1", true, Some("program.incomplete_envelope")),
        ] {
            let stdout = serde_json::json!({
                "schemaVersion": version,
                "status": "succeeded",
                "nextActions": ["anim doctor"]
            }).to_string();
            let receipt = project_fixed_program_result(FixedProgramProjectionInput {
                registration: &reg,
                registry_digest: &registry_digest(),
                subcommand: "doctor",
                classification: ProgramSubcommandClass::Read,
                exit_code: 0,
                timed_out: false,
                stdout: stdout.as_bytes(),
                stderr: b"",
                stdout_truncated: truncated,
                stderr_truncated: false,
                redacted_secret_count: 0,
                elapsed_ms: 10,
                run_id: None,
                intent_id: None,
                recovery_of: None,
                session_id: None,
                workspace_id: None,
                interrupted: false,
                write_in_flight: false,
            });
            assert_eq!(receipt["reason_code"].as_str(), reason);
            assert_eq!(receipt["envelope"].is_null(), reason.is_some());
            if reason.is_some() {
                assert_eq!(receipt["outcome"], "failed");
                assert!(receipt["next_read"].is_null());
            }
        }
    }

    #[test]
    fn raw_mode_returns_utf8_safe_stdout_prefix_and_stderr_tail() {
        let reg = anim_registration(ProgramEnvelopeMode::Raw);
        let mut long_stdout = "prefix-".as_bytes().to_vec();
        long_stdout.extend("中".repeat(900).as_bytes());
        let mut long_stderr = "head-".as_bytes().to_vec();
        long_stderr.extend("尾".repeat(900).as_bytes());

        let projected = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "doctor",
            classification: ProgramSubcommandClass::Read,
            exit_code: 0,
            timed_out: false,
            stdout: &long_stdout,
            stderr: &long_stderr,
            stdout_truncated: true,
            stderr_truncated: true,
            redacted_secret_count: 0,
            elapsed_ms: 12,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });

        assert_eq!(projected["outcome"], "succeeded");
        assert!(projected["envelope"].is_null());
        let prefix = projected["stdout_prefix"].as_str().expect("stdout_prefix");
        let tail = projected["stderr_tail"].as_str().expect("stderr_tail");
        assert!(prefix.len() <= 2048);
        assert!(prefix.starts_with("prefix-"));
        assert!(tail.len() <= 2048);
        assert!(tail.ends_with("尾"));
    }

    #[test]
    fn next_actions_rejects_args_containing_non_string_elements() {
        let reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        let stdout = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "blocked",
            "nextActions": [
                {"command": "anim", "args": [123, "pipeline", "status"]},
                {"command": "anim", "args": ["doctor"]}
            ]
        })
        .to_string();
        let projected = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "doctor",
            classification: ProgramSubcommandClass::Read,
            exit_code: 0,
            timed_out: false,
            stdout: stdout.as_bytes(),
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 4,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });
        assert_eq!(projected["next_read"], "doctor");
    }

    #[test]
    fn extract_program_run_link_preserves_scalars_and_lists_missing_or_non_scalar_in_unresolved_fields(
    ) {
        let mut reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        reg.link_schema_version = Some("animation.zen.link/v1".to_owned());
        reg.link_fields = BTreeMap::from([
            ("pipelineId".to_owned(), "/data/pipelineId".to_owned()),
            ("shotCount".to_owned(), "/data/shotCount".to_owned()),
            ("approved".to_owned(), "/data/approved".to_owned()),
            ("escapedField".to_owned(), "/data/a~1b".to_owned()),
            ("missing".to_owned(), "/data/missing".to_owned()),
            ("nullField".to_owned(), "/data/nullField".to_owned()),
            ("objectField".to_owned(), "/data/objectField".to_owned()),
            ("arrayField".to_owned(), "/data/arrayField".to_owned()),
        ]);
        let parsed = serde_json::json!({
            "data": {
                "pipelineId": "pipe_7",
                "shotCount": 12,
                "approved": true,
                "a/b": "escaped-value",
                "nullField": null,
                "objectField": {"nested": "never-guessed"},
                "arrayField": ["never", "guessed"]
            }
        });

        let link = extract_program_run_link(
            &reg,
            Some(&parsed),
            "intent_9",
            "session_3",
            "workspace_q",
            ProgramOutcome::OutcomeUnknown,
            Some("pipeline reconcile"),
        )
        .expect("configured link");

        assert_eq!(link.schema_version, "animation.zen.link/v1");
        assert_eq!(link.intent_id, "intent_9");
        assert_eq!(link.zen_session_id, "session_3");
        assert_eq!(link.workspace_ref, "workspace_q");
        assert_eq!(link.last_observation, "outcome_unknown");
        assert_eq!(link.next_read.as_deref(), Some("pipeline reconcile"));
        assert_eq!(link.last_recovery_run_id, None);
        assert_eq!(link.fields["pipelineId"], serde_json::json!("pipe_7"));
        assert_eq!(link.fields["shotCount"], serde_json::json!(12));
        assert_eq!(link.fields["approved"], serde_json::json!(true));
        assert_eq!(
            link.fields["escapedField"],
            serde_json::json!("escaped-value")
        );
        for unresolved in ["missing", "nullField", "objectField", "arrayField"] {
            assert!(
                link.fields[unresolved].is_null(),
                "{unresolved} must not be guessed"
            );
        }
        assert_eq!(
            link.unresolved_fields,
            vec![
                "arrayField".to_owned(),
                "missing".to_owned(),
                "nullField".to_owned(),
                "objectField".to_owned(),
            ],
            "unresolved fields must preserve link_fields iteration order"
        );

        // A raw envelope has no JSON document to resolve pointers against.
        let mut raw = anim_registration(ProgramEnvelopeMode::Raw);
        raw.link_schema_version = Some("animation.zen.link/v1".to_owned());
        raw.link_fields =
            BTreeMap::from([("pipelineId".to_owned(), "/data/pipelineId".to_owned())]);
        assert!(extract_program_run_link(
            &raw,
            Some(&parsed),
            "i",
            "s",
            "w",
            ProgramOutcome::Succeeded,
            None
        )
        .is_none());
        // No parsed envelope: extraction stays disabled instead of guessing.
        assert!(extract_program_run_link(
            &reg,
            None,
            "i",
            "s",
            "w",
            ProgramOutcome::Succeeded,
            None
        )
        .is_none());
        // Declaring fields without a schema version is not a configured link.
        reg.link_fields.clear();
        assert!(extract_program_run_link(
            &reg,
            Some(&parsed),
            "i",
            "s",
            "w",
            ProgramOutcome::Succeeded,
            None
        )
        .is_none());
    }

    #[test]
    fn write_timeout_maps_to_outcome_unknown_while_read_timeout_maps_to_local_timeout() {
        let mut reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        reg.reconcile_subcommand = Some("pipeline reconcile".to_owned());
        reg.link_schema_version = Some("animation.zen.link/v1".to_owned());
        reg.link_fields =
            BTreeMap::from([("pipelineId".to_owned(), "/data/pipelineId".to_owned())]);
        let valid_stdout = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "ok",
            "data": {"pipelineId": "pipe_7"}
        })
        .to_string();

        let write_timeout = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "shot generate",
            classification: ProgramSubcommandClass::Write,
            exit_code: 124,
            timed_out: true,
            stdout: b"",
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 60_000,
            run_id: Some("run_9"),
            intent_id: Some("intent_9"),
            recovery_of: Some("run_8"),
            session_id: Some("session_3"),
            workspace_id: Some("workspace_q"),
            interrupted: false,
            write_in_flight: true,
        });
        assert_eq!(write_timeout["outcome"], "outcome_unknown");
        assert_eq!(write_timeout["reason_code"], "program.timed_out");
        assert_eq!(write_timeout["next_read"], "pipeline reconcile");
        assert_eq!(write_timeout["timed_out"], true);
        assert_eq!(write_timeout["run_id"], "run_9");
        assert_eq!(write_timeout["intent_id"], "intent_9");
        assert_eq!(write_timeout["recovery_of"], "run_8");
        assert_eq!(write_timeout["write_in_flight"], true);
        assert!(write_timeout["link"].is_null());

        let read_timeout = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "pipeline status",
            classification: ProgramSubcommandClass::Read,
            exit_code: 124,
            timed_out: true,
            stdout: b"",
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 60_000,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });
        assert_eq!(read_timeout["outcome"], "local_timeout");
        assert_eq!(read_timeout["reason_code"], "program.timed_out");
        assert!(read_timeout["next_read"].is_null());

        let write_interrupt = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "shot generate",
            classification: ProgramSubcommandClass::Write,
            exit_code: 130,
            timed_out: false,
            stdout: valid_stdout.as_bytes(),
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 900,
            run_id: Some("run_9"),
            intent_id: Some("intent_9"),
            recovery_of: Some("run_8"),
            session_id: Some("session_3"),
            workspace_id: Some("workspace_q"),
            interrupted: true,
            write_in_flight: false,
        });
        assert_eq!(write_interrupt["outcome"], "interrupted");
        assert_eq!(write_interrupt["reason_code"], "program.interrupted");
        assert_eq!(write_interrupt["next_read"], "pipeline reconcile");
        assert_eq!(
            write_interrupt["link"]["schemaVersion"],
            "animation.zen.link/v1"
        );
        assert_eq!(write_interrupt["link"]["intentId"], "intent_9");
        assert_eq!(write_interrupt["link"]["fields"]["pipelineId"], "pipe_7");
        assert_eq!(write_interrupt["link"]["lastObservation"], "interrupted");
        assert_eq!(write_interrupt["link"]["nextRead"], "pipeline reconcile");
        assert_eq!(write_interrupt["write_in_flight"], false);

        let read_interrupt = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "pipeline status",
            classification: ProgramSubcommandClass::Read,
            exit_code: 130,
            timed_out: false,
            stdout: valid_stdout.as_bytes(),
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 900,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: true,
            write_in_flight: false,
        });
        assert_eq!(read_interrupt["outcome"], "interrupted");
        assert_eq!(read_interrupt["reason_code"], "program.interrupted");
        assert!(
            read_interrupt["next_read"].is_null(),
            "read interruption must not advertise a reconcile hint"
        );

        let write_unknown_invalid_envelope =
            project_fixed_program_result(FixedProgramProjectionInput {
                registration: &reg,
                registry_digest: &registry_digest(),
                subcommand: "shot generate",
                classification: ProgramSubcommandClass::Write,
                exit_code: 8,
                timed_out: false,
                stdout: b"",
                stderr: b"truncated before json",
                stdout_truncated: false,
                stderr_truncated: false,
                redacted_secret_count: 0,
                elapsed_ms: 420,
                run_id: Some("run_10"),
                intent_id: Some("intent_10"),
                recovery_of: None,
                session_id: Some("session_3"),
                workspace_id: Some("workspace_q"),
                interrupted: false,
                write_in_flight: false,
            });
        assert_eq!(write_unknown_invalid_envelope["outcome"], "outcome_unknown");
        assert_eq!(
            write_unknown_invalid_envelope["reason_code"],
            "program.invalid_envelope"
        );
        assert_eq!(
            write_unknown_invalid_envelope["next_read"],
            "pipeline reconcile"
        );

        let zero_invalid_envelope = project_fixed_program_result(FixedProgramProjectionInput {
            registration: &reg,
            registry_digest: &registry_digest(),
            subcommand: "shot generate",
            classification: ProgramSubcommandClass::Write,
            exit_code: 0,
            timed_out: false,
            stdout: b"not-json",
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 420,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        });
        assert_eq!(zero_invalid_envelope["outcome"], "failed");
        assert_eq!(
            zero_invalid_envelope["reason_code"],
            "program.invalid_envelope"
        );
    }

    fn project_result(
        reg: &ProgramRegistration,
        subcommand: &str,
        classification: ProgramSubcommandClass,
        exit_code: i32,
        stdout: &str,
    ) -> serde_json::Value {
        project_fixed_program_result(FixedProgramProjectionInput {
            registration: reg,
            registry_digest: &registry_digest(),
            subcommand,
            classification,
            exit_code,
            timed_out: false,
            stdout: stdout.as_bytes(),
            stderr: b"",
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_secret_count: 0,
            elapsed_ms: 1,
            run_id: None,
            intent_id: None,
            recovery_of: None,
            session_id: None,
            workspace_id: None,
            interrupted: false,
            write_in_flight: false,
        })
    }

    #[test]
    fn extract_next_read_drops_candidates_carrying_denied_flags() {
        let mut reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        reg.denied_flags = vec!["--project".to_owned()];
        let parsed = serde_json::json!({
            "nextActions": [
                {"command": "anim", "args": ["--project", "evil", "pipeline", "status"]},
                {"command": "anim", "args": ["pipeline", "status"]}
            ]
        });
        assert_eq!(
            extract_next_read(&reg, &parsed).as_deref(),
            Some("pipeline status")
        );
        let only_denied = serde_json::json!({
            "nextActions": [
                {"command": "anim", "args": ["--project=evil", "pipeline", "status"]},
                {"command": "anim", "args": ["pipeline", "status", "--project", "evil"]}
            ]
        });
        assert_eq!(extract_next_read(&reg, &only_denied), None);
        let with_double_dash = serde_json::json!({
            "nextActions": [
                {"command": "anim", "args": ["--", "--project", "evil", "pipeline", "status"]}
            ]
        });
        assert_eq!(extract_next_read(&reg, &with_double_dash), None);
    }

    #[test]
    fn projection_emits_content_trust_and_stop_directive_for_unresolved_paused_and_budget_blockers() {
        let reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        let success = project_result(
            &reg,
            "doctor",
            ProgramSubcommandClass::Read,
            0,
            &serde_json::json!({
                "schemaVersion": "animation.cli.result/v1",
                "status": "succeeded",
                "data": {}
            })
            .to_string(),
        );
        assert_eq!(success["content_trust"], "untrusted_external_tool_output");
        assert!(success.get("stop_directive").is_none());

        for (exit_code, expected_outcome, expected_category, expected_allowed) in [
            (8, "outcome_unknown", "outcome_unknown", "readonly_reconcile_only"),
            (10, "approval_required", "approval_required", "report_and_wait_for_human"),
            (5, "conflict", "version_conflict", "report_conflict_and_wait"),
        ] {
            let projected = project_result(
                &reg,
                "doctor",
                ProgramSubcommandClass::Read,
                exit_code,
                &serde_json::json!({
                    "schemaVersion": "animation.cli.result/v1",
                    "status": "blocked",
                    "data": {}
                })
                .to_string(),
            );
            assert_eq!(projected["outcome"], expected_outcome);
            let directive = &projected["stop_directive"];
            assert_eq!(directive["must_stop"], true);
            assert_eq!(directive["prohibit_write_suggestions"], true);
            assert_eq!(directive["category"], expected_category);
            assert_eq!(directive["allowed_next_action"], expected_allowed);
        }
        for exit_code in [9_i32, 130] {
            let projected = project_result(
                &reg,
                "shot generate",
                ProgramSubcommandClass::Write,
                exit_code,
                &serde_json::json!({
                    "schemaVersion": "animation.cli.result/v1",
                    "status": "failed",
                    "data": {}
                })
                .to_string(),
            );
            assert_eq!(projected["stop_directive"]["category"], "write_ambiguous");
            assert_eq!(projected["stop_directive"]["must_stop"], true);
            assert_eq!(projected["stop_directive"]["prohibit_write_suggestions"], true);
        }

        let mut blocked_reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        blocked_reg.contract.unresolved_count_pointer = Some("/data/unresolved".to_owned());
        blocked_reg.contract.blocker_code_pointer = Some("/firstBlocker/code".to_owned());
        blocked_reg.contract.stop_blocker_codes = vec![
            "execution_paused".to_owned(),
            "budget_exhausted".to_owned(),
            "budget_overrun_frozen".to_owned(),
        ];
        let unresolved = project_result(
            &blocked_reg,
            "pipeline status",
            ProgramSubcommandClass::Read,
            0,
            &serde_json::json!({
                "schemaVersion": "animation.cli.result/v1",
                "status": "succeeded",
                "data": {"unresolved": 1}
            })
            .to_string(),
        );
        assert_eq!(
            unresolved["stop_directive"]["category"],
            "unresolved_operation"
        );
        assert_eq!(unresolved["stop_directive"]["must_stop"], true);
        assert_eq!(unresolved["stop_directive"]["prohibit_write_suggestions"], true);

        for code in [
            "execution_paused",
            "budget_exhausted",
            "budget_overrun_frozen",
        ] {
            let paused = project_result(
                &blocked_reg,
                "pipeline status",
                ProgramSubcommandClass::Read,
                0,
                &serde_json::json!({
                    "schemaVersion": "animation.cli.result/v1",
                    "status": "blocked",
                    "data": {"unresolved": 0},
                    "firstBlocker": {"code": code}
                })
                .to_string(),
            );
            assert_eq!(
                paused["stop_directive"]["category"], "blocker_stop",
                "code={code}"
            );
            assert_eq!(paused["stop_directive"]["must_stop"], true);
            assert_eq!(paused["stop_directive"]["prohibit_write_suggestions"], true);
        }
    }

    #[test]
    fn projection_filters_next_actions_bypass_shapes_and_quoted_denied_flags() {
        let mut reg = anim_registration(ProgramEnvelopeMode::JsonEnvelope);
        reg.denied_flags = vec!["--project".to_owned()];
        let mut project_with_actions = |actions: serde_json::Value| {
            project_result(
                &reg,
                "doctor",
                ProgramSubcommandClass::Read,
                0,
                &serde_json::json!({
                    "schemaVersion": "animation.cli.result/v1",
                    "status": "blocked",
                    "data": {},
                    "nextActions": actions
                })
                .to_string(),
            )
        };
        for actions in [
            serde_json::json!([{"command":"anim","args":["pipeline","status"],"note":"--project evil"}]),
            serde_json::json!([{"command":"anim --project evil","args":["pipeline","status"]}]),
            serde_json::json!(["anim \"--project\" evil pipeline status"]),
            serde_json::json!([{"command":"anim","args":["\"--project\"","evil","pipeline","status"]}]),
            serde_json::json!({"command":"anim","args":["pipeline","status"]}),
        ] {
            let projected = project_with_actions(actions);
            assert!(projected["next_read"].is_null(), "{projected}");
            assert_eq!(
                projected["envelope"]["nextActions"][0]["filtered_denied_flag"], true,
                "{projected}"
            );
        }
        let safe_quoted = project_with_actions(serde_json::json!(["anim \"pipeline\" \"status\""]));
        assert_eq!(safe_quoted["next_read"], "pipeline status");
    }
}
