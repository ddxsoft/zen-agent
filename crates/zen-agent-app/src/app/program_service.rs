//! Declarative stdout envelope projection, exit code mapping, and `nextActions` extraction.

use std::path::Path;

use zen_agent_domain::{
    ProgramEnvelopeMode, ProgramOutcome, ProgramRegistration, ProgramSubcommandClass,
    SecurityDigest,
};

use crate::{
    app::fixed_program_admission::match_subcommand_read_only_for_program,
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
    let mut reason_code: Option<&'static str> = if input.timed_out {
        Some("program.timed_out")
    } else {
        None
    };

    let mut envelope = serde_json::Value::Null;
    let mut next_read: Option<String> = None;
    let mut stdout_prefix: Option<String> = None;

    match contract.envelope_mode {
        ProgramEnvelopeMode::Raw => {
            stdout_prefix = Some(utf8_head_prefix(input.stdout, STREAM_CAP_BYTES));
        }
        ProgramEnvelopeMode::JsonEnvelope => {
            match serde_json::from_slice::<serde_json::Value>(input.stdout) {
                Ok(parsed) if parsed.is_object() => {
                    let schema_ok = match contract.expected_schema_prefix.as_deref() {
                        Some(expected_prefix) => contract
                            .schema_version_pointer
                            .as_deref()
                            .and_then(|ptr| parsed.pointer(ptr))
                            .and_then(|v| v.as_str())
                            .is_some_and(|version| version.starts_with(expected_prefix)),
                        None => true,
                    };
                    if schema_ok {
                        envelope = extract_projected_envelope(&parsed, contract);
                        next_read = extract_next_read(reg, &parsed);
                    } else {
                        if !input.timed_out {
                            outcome = ProgramOutcome::Failed;
                            reason_code = Some("program.invalid_envelope");
                        }
                        stdout_prefix = Some(utf8_head_prefix(input.stdout, STREAM_CAP_BYTES));
                    }
                }
                _ => {
                    if !input.timed_out {
                        outcome = ProgramOutcome::Failed;
                        reason_code = Some("program.invalid_envelope");
                    }
                    stdout_prefix = Some(utf8_head_prefix(input.stdout, STREAM_CAP_BYTES));
                }
            }
        }
    }

    let stderr_tail = utf8_tail_suffix(input.stderr, STREAM_CAP_BYTES);

    serde_json::json!({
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
    })
}

fn extract_projected_envelope(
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
                map.insert(key, val.clone());
            }
        }
    }
    serde_json::Value::Object(map)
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
        let candidate_tokens = match item {
            serde_json::Value::Object(obj) => {
                if let Some(args_val) = obj.get("args") {
                    let Some(args) = args_val.as_array() else {
                        continue;
                    };
                    let Some(tokens) = args
                        .iter()
                        .map(|v| v.as_str().map(ToOwned::to_owned))
                        .collect::<Option<Vec<String>>>()
                    else {
                        continue;
                    };
                    if tokens.is_empty() {
                        continue;
                    }
                    tokens
                } else if let Some(cmd) = obj.get("command").and_then(|v| v.as_str()) {
                    tokenize_action_string(reg, cmd)
                } else {
                    Vec::new()
                }
            }
            serde_json::Value::String(text) => tokenize_action_string(reg, text),
            _ => Vec::new(),
        };
        if candidate_tokens.is_empty() {
            continue;
        }
        if let Some(matched) = match_subcommand_read_only_for_program(reg, &candidate_tokens) {
            return Some(matched);
        }
    }
    None
}

fn tokenize_action_string(reg: &ProgramRegistration, raw: &str) -> Vec<String> {
    let mut tokens: Vec<String> = raw.split_ascii_whitespace().map(ToOwned::to_owned).collect();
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
                status_pointer: Some("/status".to_owned()),
                data_pointer: Some("/data".to_owned()),
                blocker_pointer: Some("/firstBlocker".to_owned()),
                error_pointer: Some("/error".to_owned()),
                next_actions_pointer: Some("/nextActions".to_owned()),
            },
            exit_codes,
            reconcile_subcommand: None,
            recovery_subcommands: Vec::new(),
            supports_idempotency_key: false,
            link_schema_version: None,
            link_fields: BTreeMap::new(),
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
        });
        assert_eq!(mismatch["outcome"], "failed");
        assert_eq!(mismatch["reason_code"], "program.invalid_envelope");
        assert!(mismatch["envelope"].is_null());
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
        });
        assert_eq!(projected["next_read"], "doctor");
    }
}
