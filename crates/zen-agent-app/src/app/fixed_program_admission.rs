//! Fixed managed program admission, subcommand longest-matching, flag checks, and Session grants.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{inspect_native_resource_identity, normalize_native_display_path};
use zen_agent_domain::{
    canonical_argv_digest, validate_idempotency_key, validate_intent_id, ApprovalMode, ApprovalScope,
    ApprovalTtlPolicy, BackendKind, EnvironmentPolicy, ExecutionIdentity, ExecutionMode,
    ExecutionOrigin, GrantCoverageRequest, GrantScope, GrantScopeInput, MountAccess, MountRule,
    NetworkMode, ProcessOperationKind, ProcessPolicy, ProgramRegistration, ProgramSubcommandClass,
    ProgramWriteLockScope, ResourceBinding, ResourceLimits, RiskAssessment, RiskClass,
    SandboxAttestation, SandboxExecRequest, SandboxExecutionPlan, SandboxExecutionPlanInput,
    SandboxRequestIdentity, SecurityDigest, MAX_REPEAT_REASON_BYTES,
};

use crate::app::program_run_recovery::GLOBAL_WRITE_LOCK_KEY;

pub(crate) const FIXED_PROGRAM_TOOL_NAME: &str = "native.program.run";
pub(crate) const FIXED_PROGRAM_POLICY_REVISION: &str = "v0.30.0-fixed-program-readonly-v1";
/// Distinct policy revision for `write` plans. A write plan discloses a writable
/// `/workspace` mount, so it must never be byte-identical to a read plan.
pub(crate) const FIXED_PROGRAM_WRITE_POLICY_REVISION: &str = "v0.30.1-fixed-program-write-v1";
const MAX_MODEL_ARGV_COUNT: usize = 64;
const MAX_SINGLE_ARG_BYTES: usize = 1024;
const MAX_TOTAL_MODEL_ARGV_BYTES: usize = 8192;
const MAX_FINAL_ARGV_COUNT: usize = 128;
const MAX_DISPLAY_COMMAND_BYTES: usize = 256;
const IDEMPOTENCY_KEY_FLAG: &str = "--idempotency-key";
const IDEMPOTENCY_KEY_PREFIX_CHARS: usize = 6;
/// Remaining characters a redacted prefix would hide. Below this, the prefix
/// would disclose most of the key, so the whole key is masked instead.
const IDEMPOTENCY_KEY_MIN_HIDDEN_CHARS: usize = 6;
const REDACTED_IDEMPOTENCY_KEY: &str = "[REDACTED]";
/// File ceiling disclosed on the writable `/workspace` mount of a write plan.
const FIXED_PROGRAM_WRITE_MOUNT_MAX_FILES: u32 = 10_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FixedProgramInput {
    pub program_id: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Foreground wait budget before this run may be promoted to a background
    /// handle. Only consulted when the registration sets `async_allowed`.
    #[serde(default)]
    pub wait_secs: Option<u64>,
    #[serde(default)]
    pub stdin: Option<String>,
    /// Caller intent identifier for the run ledger; auto-generated when omitted.
    #[serde(default)]
    pub intent_id: Option<String>,
    /// Why an identical write command is being repeated. Validated by Task 8.
    #[serde(default)]
    pub repeat_reason: Option<String>,
    /// Explicit idempotency key, accepted only when the registration opts in.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct FixedProgramBuildContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub authorization_root: PathBuf,
    pub origin: ExecutionOrigin,
    pub attestation: SandboxAttestation,
    pub ttl_policy: ApprovalTtlPolicy,
    pub now: OffsetDateTime,
    pub read_session_grant_allowed: bool,
    /// Server-bound `intent_id` override (e.g., from `RecoveryGuardOutcome::Recovery`).
    pub intent_id_override: Option<String>,
    /// Server-bound prior run id when this invocation is a recovery run.
    pub recovery_of: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedFixedProgram {
    pub plan: Arc<SandboxExecutionPlan>,
    pub exec: SandboxExecRequest,
    pub subcommand: String,
    pub classification: ProgramSubcommandClass,
    pub reusable_candidate: Option<GrantScope>,
    pub reusable_coverage: Option<GrantCoverageRequest>,
    pub intent_id: String,
    /// Approval binding digest over the **post-injection** argv.
    pub argv_digest: SecurityDigest,
    /// Digest of the **model-supplied argv only**, before any server injection
    /// (prepend args and `--idempotency-key`). Task 10 must persist THIS digest in
    /// `program_runs_v1.argv_digest` so `has_succeeded_write_for_argv` cannot be
    /// bypassed by changing a server-injected idempotency key, while approval
    /// binding keeps using [`Self::argv_digest`].
    pub model_argv_digest: SecurityDigest,
    /// Persisted continuation input with the server-resolved `intent_id` written
    /// in, so recovery reads the generated intent id instead of re-deriving it.
    pub normalized_input_json: String,
    pub idempotency_key_prefix: Option<String>,
    pub repeat_reason: Option<String>,
}

/// Approval-bound continuation facts. Task 10 recomputes these at dispatch time
/// and calls [`verify_fixed_program_continuation_binding`]; any drift between the
/// approval and the dispatched command is `program.approval_stale`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FixedProgramContinuationBinding {
    pub intent_id: String,
    pub argv_digest: SecurityDigest,
    pub classification: ProgramSubcommandClass,
    pub timeout_secs: u64,
}

impl FixedProgramContinuationBinding {
    pub(crate) fn from_prepared(prepared: &PreparedFixedProgram) -> Self {
        Self {
            intent_id: prepared.intent_id.clone(),
            argv_digest: prepared.argv_digest.clone(),
            classification: prepared.classification,
            timeout_secs: prepared.plan.resources().wall_clock_ms() / 1000,
        }
    }

    /// Task 10 dispatch-time entry point: rebuild the binding from an approved
    /// continuation (plan + exec request + intent id) to compare with the fresh one.
    pub(crate) fn from_plan_exec(
        plan: &SandboxExecutionPlan,
        exec: &SandboxExecRequest,
        intent_id: &str,
    ) -> Result<Self> {
        validate_intent_id(intent_id).map_err(|_| anyhow::anyhow!("program.intent_id_invalid"))?;
        Ok(Self {
            intent_id: intent_id.to_owned(),
            argv_digest: canonical_argv_digest(exec.argv()),
            classification: plan
                .tool_name()
                .strip_prefix(FIXED_PROGRAM_TOOL_NAME)
                .filter(|suffix| suffix.starts_with(':'))
                .and_then(|suffix| {
                    if suffix.ends_with(":read") {
                        Some(ProgramSubcommandClass::Read)
                    } else if suffix.ends_with(":write") {
                        Some(ProgramSubcommandClass::Write)
                    } else {
                        None
                    }
                })
                .ok_or_else(|| anyhow::anyhow!("program.classification_invalid"))?,
            timeout_secs: plan.resources().wall_clock_ms() / 1000,
        })
    }
}

/// Task 10 dispatch guard: the continuation being dispatched must carry exactly
/// the facts the approver saw. Returns `program.approval_stale` on any drift.
pub(crate) fn verify_fixed_program_continuation_binding(
    approved: &FixedProgramContinuationBinding,
    continuation: &FixedProgramContinuationBinding,
) -> Result<()> {
    ensure!(approved == continuation, "program.approval_stale");
    Ok(())
}

/// Rebuilds the approval-bound continuation facts from the persisted normalized
/// input plus the *current* registry, without repeating filesystem preparation.
///
/// The result is compared against [`FixedProgramContinuationBinding::from_plan_exec`]
/// with [`verify_fixed_program_continuation_binding`]. Recomputing the
/// post-injection argv digest here (rather than reusing the continuation's own
/// digest) makes any drift in the model argv, prepend args, server-injected
/// idempotency key, subcommand classification, or effective timeout observable as
/// `program.approval_stale`.
pub(crate) fn fixed_program_continuation_binding_from_input(
    program: &ProgramRegistration,
    plan: &SandboxExecutionPlan,
    input: &FixedProgramInput,
    intent_id: &str,
) -> Result<FixedProgramContinuationBinding> {
    validate_intent_id(intent_id).map_err(|_| anyhow::anyhow!("program.intent_id_invalid"))?;
    let (_, classification) = match_subcommand_for_program(program, &input.argv)?;
    scan_denied_flags(&program.denied_flags, &input.argv)?;
    let timeout_secs = match input.timeout_secs {
        Some(secs) => {
            ensure!(
                (1..=program.timeout_secs).contains(&secs),
                "program.timeout_invalid"
            );
            secs
        }
        None => program.timeout_secs,
    };
    let mut final_argv = build_final_argv(
        plan.executable().display_path(),
        &program.prepend_args,
        &input.argv,
    )?;
    if let Some(key) = input.idempotency_key.as_deref() {
        ensure!(program.supports_idempotency_key, "program.idempotency_unsupported");
        validate_idempotency_key(key).map_err(|_| anyhow::anyhow!("program.idempotency_key_invalid"))?;
        final_argv.push(IDEMPOTENCY_KEY_FLAG.to_owned());
        final_argv.push(key.to_owned());
        ensure!(final_argv.len() <= MAX_FINAL_ARGV_COUNT, "program.argv_invalid");
        ensure_total_argv_bytes(
            input
                .argv
                .iter()
                .map(String::as_str)
                .chain([IDEMPOTENCY_KEY_FLAG, key]),
        )?;
    }
    if classification == ProgramSubcommandClass::Write {
        reject_model_supplied_idempotency_flag(&input.argv)?;
    }
    Ok(FixedProgramContinuationBinding {
        intent_id: intent_id.to_owned(),
        argv_digest: canonical_argv_digest(&final_argv),
        classification,
        timeout_secs,
    })
}

pub(crate) fn fixed_program_scoped_tool_name(
    program_id: &str,
    classification: ProgramSubcommandClass,
) -> String {
    format!("native.program.run:{program_id}:{}", classification.as_str())
}

pub(crate) fn fixed_program_normalized_action_digest(
    program_id: &str,
    subcommand: &str,
    intent_id: &str,
    final_argv: &[String],
) -> Result<SecurityDigest> {
    digest_join(&[
        "zen-agent/fixed-program-action/v1",
        program_id,
        subcommand,
        intent_id,
        &serde_json::to_string(final_argv)?,
    ])
}
pub(crate) fn fixed_program_tool_descriptor_digest(
    program: &ProgramRegistration,
    registry_digest: &SecurityDigest,
) -> Result<SecurityDigest> {
    digest_join(&[
        "zen-agent/fixed-program-tool/v1",
        &program.id,
        registry_digest.as_str(),
        program.executable_sha256.as_str(),
    ])
}

pub(crate) fn fixed_program_display_command(input_json: &str) -> Option<String> {
    let input: FixedProgramInput = serde_json::from_str(input_json).ok()?;
    let raw = if input.argv.is_empty() {
        input.program_id
    } else {
        format!("{} {}", input.program_id, input.argv.join(" "))
    };
    Some(truncate_utf8_prefix(&raw, MAX_DISPLAY_COMMAND_BYTES))
}

pub(crate) fn extract_prepend_pure_switches(prepend_args: &[String]) -> Vec<String> {
    let mut pure_switches = Vec::new();
    for idx in 0..prepend_args.len() {
        let token = &prepend_args[idx];
        if !token.starts_with('-') || token == "-" || token == "--" || token.contains('=') {
            continue;
        }
        let takes_value = prepend_args
            .get(idx + 1)
            .is_some_and(|next| !next.starts_with('-') || next == "-");
        if !takes_value {
            pure_switches.push(token.clone());
        }
    }
    pure_switches
}

pub(crate) fn match_subcommand_for_program(
    program: &ProgramRegistration,
    argv: &[String],
) -> Result<(String, ProgramSubcommandClass)> {
    let pure_switches = extract_prepend_pure_switches(&program.prepend_args);
    match_subcommand_with_switches(&program.subcommands, &pure_switches, argv)
}

pub(crate) fn match_subcommand(
    subcommands: &BTreeMap<String, ProgramSubcommandClass>,
    argv: &[String],
) -> Result<(String, ProgramSubcommandClass)> {
    match_subcommand_with_switches(subcommands, &[], argv)
}

fn match_subcommand_with_switches(
    subcommands: &BTreeMap<String, ProgramSubcommandClass>,
    known_pure_switches: &[String],
    argv: &[String],
) -> Result<(String, ProgramSubcommandClass)> {
    let stop = argv
        .iter()
        .position(|token| token == "--")
        .unwrap_or(argv.len());
    let scan = &argv[..stop];
    if scan.is_empty() {
        bail!("program.subcommand_unknown");
    }

    let is_flag_token = |token: &str| token.starts_with('-') && token != "-";
    let mut reachable = vec![false; scan.len() + 1];
    reachable[0] = true;
    let mut terminal_starts: Vec<usize> = Vec::new();
    for i in 0..scan.len() {
        if !reachable[i] {
            continue;
        }
        let token = &scan[i];
        if is_flag_token(token) {
            reachable[i + 1] = true;
            let is_known_switch = known_pure_switches.iter().any(|s| s == token);
            if !token.contains('=')
                && !is_known_switch
                && i + 1 < scan.len()
                && !is_flag_token(&scan[i + 1])
            {
                reachable[i + 2] = true;
            }
        } else {
            terminal_starts.push(i);
        }
    }

    if terminal_starts.is_empty() {
        bail!("program.subcommand_unknown");
    }

    let parsed_entries: Vec<(&str, ProgramSubcommandClass, Vec<&str>)> = subcommands
        .iter()
        .map(|(key, class)| {
            let tokens: Vec<&str> = key.split_ascii_whitespace().collect();
            (key.as_str(), *class, tokens)
        })
        .collect();

    let matches_at = |start: usize| -> Vec<(&str, ProgramSubcommandClass, usize)> {
        let mut out = Vec::new();
        for (key, class, key_tokens) in &parsed_entries {
            if key_tokens.is_empty() || start + key_tokens.len() > scan.len() {
                continue;
            }
            let slice = &scan[start..start + key_tokens.len()];
            if slice.iter().all(|t| !is_flag_token(t))
                && slice
                    .iter()
                    .zip(key_tokens.iter())
                    .all(|(arg, expected)| arg.as_str() == *expected)
            {
                out.push((*key, *class, key_tokens.len()));
            }
        }
        out
    };

    if terminal_starts.len() > 1 {
        let any_match = terminal_starts
            .iter()
            .any(|start| !matches_at(*start).is_empty());
        if any_match {
            bail!("program.subcommand_ambiguous");
        }
        bail!("program.subcommand_unknown");
    }

    let start = terminal_starts[0];
    let matches = matches_at(start);
    let Some(max_len) = matches.iter().map(|m| m.2).max() else {
        bail!("program.subcommand_unknown");
    };

    let mut distinct_keys: BTreeSet<&str> = BTreeSet::new();
    let mut selected_class = ProgramSubcommandClass::Write;
    for (key, class, len) in &matches {
        if *len == max_len {
            distinct_keys.insert(*key);
            selected_class = *class;
        }
    }
    if distinct_keys.len() > 1 {
        bail!("program.subcommand_ambiguous");
    }
    let matched_key = distinct_keys
        .into_iter()
        .next()
        .expect("non-empty longest subcommand match");
    Ok((matched_key.to_owned(), selected_class))
}

pub(crate) fn match_subcommand_read_only_for_program(
    program: &ProgramRegistration,
    argv: &[String],
) -> Option<String> {
    match match_subcommand_for_program(program, argv) {
        Ok((key, ProgramSubcommandClass::Read)) => Some(key),
        _ => None,
    }
}

#[allow(dead_code)]
pub(crate) fn match_subcommand_read_only(
    subcommands: &BTreeMap<String, ProgramSubcommandClass>,
    argv: &[String],
) -> Option<String> {
    match match_subcommand(subcommands, argv) {
        Ok((key, ProgramSubcommandClass::Read)) => Some(key),
        _ => None,
    }
}

/// Resolves the foreground wait budget of one managed call.
///
/// * a caller-supplied `wait_secs` above the effective wall-clock timeout is
///   rejected as `program.timeout_invalid` at admission time;
/// * a program that did not opt into async promotion always blocks for the full
///   timeout, so a smaller `wait_secs` can never silently promote it;
/// * an omitted budget falls back to `default_wait_secs`, then to the full
///   timeout, and is clamped to the effective timeout.
pub(crate) fn resolve_effective_wait_secs(
    requested: Option<u64>,
    program: &ProgramRegistration,
    effective_timeout_secs: u64,
) -> Result<u64> {
    if let Some(secs) = requested {
        ensure!(secs <= effective_timeout_secs, "program.timeout_invalid");
    }
    if !program.async_allowed {
        return Ok(effective_timeout_secs);
    }
    Ok(requested
        .or(program.default_wait_secs)
        .unwrap_or(effective_timeout_secs)
        .min(effective_timeout_secs))
}

/// Resolves the declarative write-lock resource key from the model argv.
///
/// Only `write_lock_scope = "arg_key"` scopes writes by resource; every other
/// registration uses the global exclusive `"*"` key. Extraction scans argv
/// before a standalone `--` for the first declared `write_lock_arg_flags`
/// occurrence (`--flag value` or `--flag=value`). Any missing, ambiguous,
/// duplicate, or unsafe value fails closed to `"*"` so a partial write can never
/// escape the global exclusive lock.
pub(crate) fn resolve_write_lock_key(
    registration: &ProgramRegistration,
    model_argv: &[String],
) -> String {
    if registration.write_lock_scope != ProgramWriteLockScope::ArgKey
        || registration.write_lock_arg_flags.is_empty()
    {
        return GLOBAL_WRITE_LOCK_KEY.to_owned();
    }
    let mut extracted: Option<String> = None;
    let mut index = 0;
    while index < model_argv.len() {
        let token = &model_argv[index];
        if token == "--" {
            break;
        }
        for flag in &registration.write_lock_arg_flags {
            if token == flag {
                let Some(value) = model_argv.get(index + 1) else {
                    return GLOBAL_WRITE_LOCK_KEY.to_owned();
                };
                if value == "--" || value.starts_with('-') {
                    return GLOBAL_WRITE_LOCK_KEY.to_owned();
                }
                if extracted.replace(value.clone()).is_some() {
                    return GLOBAL_WRITE_LOCK_KEY.to_owned();
                }
                index += 1;
                break;
            }
            if let Some(value) = token.strip_prefix(&format!("{flag}=")) {
                if extracted.replace(value.to_owned()).is_some() {
                    return GLOBAL_WRITE_LOCK_KEY.to_owned();
                }
                break;
            }
        }
        index += 1;
    }
    match extracted {
        Some(value) if is_safe_write_lock_resource_key(&value) => value,
        _ => GLOBAL_WRITE_LOCK_KEY.to_owned(),
    }
}

fn is_safe_write_lock_resource_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('-')
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':')
        })
}

pub(crate) fn prepare_fixed_program(
    program: &ProgramRegistration,
    registry_digest: &SecurityDigest,
    input_json: &str,
    context: FixedProgramBuildContext,
) -> Result<PreparedFixedProgram> {
    ensure!(
        matches!(
            context.origin,
            ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
        ) && program.allowed_origins.contains(&context.origin),
        "program.origin_denied"
    );
    let backend = context.attestation.backend();
    ensure!(
        matches!(backend, BackendKind::LinuxNative | BackendKind::WindowsNative),
        "program.backend_unsupported"
    );

    let input: FixedProgramInput =
        serde_json::from_str(input_json).context("program.input_invalid")?;
    ensure!(input.program_id == program.id, "program.not_found");
    validate_model_argv(&input.argv)?;

    let stdin_bytes = input.stdin.as_deref().unwrap_or("").as_bytes();
    ensure!(
        stdin_bytes.len() as u64 <= program.max_stdin_bytes,
        "program.stdin_too_large"
    );

    let effective_timeout_secs = match input.timeout_secs {
        Some(secs) => {
            ensure!(
                (1..=program.timeout_secs).contains(&secs),
                "program.timeout_invalid"
            );
            secs
        }
        None => program.timeout_secs,
    };
    let _effective_wait_secs = resolve_effective_wait_secs(
        input.wait_secs,
        program,
        effective_timeout_secs,
    )?;

    let (exec_canonical, exec_identity) = verify_executable_live(program, backend)?;
    let auth_canonical = std::fs::canonicalize(&context.authorization_root)
        .context("program.workspace_not_directory")?;
    ensure!(auth_canonical.is_dir(), "program.workspace_not_directory");

    let cwd_canonical = resolve_cwd_under_root(&auth_canonical, &program.cwd_relative)?;
    if let Some(config_dir) = program.config_dir.as_deref() {
        ensure_config_dir_outside_workspace(config_dir, &auth_canonical)?;
    }

    scan_denied_flags(&program.denied_flags, &input.argv)?;
    let (subcommand, classification) = match_subcommand_for_program(program, &input.argv)?;

    let intent_id = resolve_intent_id(
        context
            .intent_id_override
            .as_deref()
            .or(input.intent_id.as_deref()),
    )?;
    let normalized_input_json = normalize_fixed_program_input_json(input_json, &intent_id)?;
    let repeat_reason = input.repeat_reason.clone();
    if classification == ProgramSubcommandClass::Write {
        // `--idempotency-key` is a server-side binding, never a model argument.
        reject_model_supplied_idempotency_flag(&input.argv)?;
        if let Some(reason) = repeat_reason.as_deref() {
            ensure!(
                reason.len() <= MAX_REPEAT_REASON_BYTES,
                "program.repeat_reason_invalid"
            );
        }
    }
    let idempotency_key = match input.idempotency_key.as_deref() {
        Some(key) => {
            ensure!(
                program.supports_idempotency_key,
                "program.idempotency_unsupported"
            );
            validate_idempotency_key(key)
                .map_err(|_| anyhow::anyhow!("program.idempotency_key_invalid"))?;
            Some(key.to_owned())
        }
        None => None,
    };
    let idempotency_key_prefix = idempotency_key.as_deref().map(redacted_idempotency_key_prefix);

    let exec_display = normalize_native_display_path(&exec_canonical);
    let mut final_argv = build_final_argv(&exec_display, &program.prepend_args, &input.argv)?;
    if let Some(key) = idempotency_key.as_deref() {
        // Appended after the model denied-flag/subcommand checks: the validated key is
        // supplied by the server only, and the digest below covers the injected argv.
        final_argv.push(IDEMPOTENCY_KEY_FLAG.to_owned());
        final_argv.push(key.to_owned());
        ensure!(
            final_argv.len() <= MAX_FINAL_ARGV_COUNT,
            "program.argv_invalid"
        );
        // Re-run the model-argv byte cap over the caller argv plus the injected
        // pair so a large (still valid) key cannot push the child argv past the
        // same budget that bounded the caller argv.
        ensure_total_argv_bytes(
            input
                .argv
                .iter()
                .map(String::as_str)
                .chain([IDEMPOTENCY_KEY_FLAG, key]),
        )?;
    }
    // Two distinct digests: the approval binds the post-injection argv, while
    // duplicate-write detection uses the model argv so a changed server-injected
    // idempotency key cannot hide a repeated write.
    let model_argv_digest = canonical_argv_digest(&input.argv);
    let argv_digest = canonical_argv_digest(&final_argv);
    let execution_id = ExecutionIdentity::new();
    let normalized_action_digest = fixed_program_normalized_action_digest(
        &program.id,
        &subcommand,
        &intent_id,
        &final_argv,
    )?;
    let pre_confirm_link = program.effective_pre_confirm_link();
    let action_link_write =
        pre_confirm_link.is_some() && classification == ProgramSubcommandClass::Write;
    let needs_run_id = action_link_write || program.trace_env.run_id.is_some();
    let run_id = needs_run_id.then(|| format!("run_{}", execution_id.to_string().replace('-', "")));
    let mut injected_env: BTreeMap<String, String> = BTreeMap::new();
    if action_link_write {
        if let Some(spec) = pre_confirm_link {
            let selector = spec
                .run_selector_env
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("program.action_link_invalid"))?;
            let run_id = run_id
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("program.action_link_invalid"))?;
            insert_injected_env(&mut injected_env, selector, run_id)?;
        }
    }
    if let Some(target) = program.trace_env.intent_id.as_deref() {
        insert_injected_env(&mut injected_env, target, &intent_id)?;
    }
    if let Some(target) = program.trace_env.session_id.as_deref() {
        insert_injected_env(&mut injected_env, target, &context.session_id)?;
    }
    if let Some(target) = program.trace_env.recovery_of.as_deref() {
        if let Some(recovery_of) = context.recovery_of.as_deref() {
            insert_injected_env(&mut injected_env, target, recovery_of)?;
        }
    }
    if let Some(target) = program.trace_env.run_id.as_deref() {
        if let Some(run_id) = run_id.as_deref() {
            insert_injected_env(&mut injected_env, target, run_id)?;
        }
    }
    if let Some(target) = program.trace_env.action_id.as_deref() {
        let action_id_domain = pre_confirm_link
            .map(|spec| spec.action_id_domain.as_str())
            .unwrap_or(zen_agent_domain::DEFAULT_ACTION_ID_DOMAIN);
        let action_id = crate::app::action_link::derive_action_id(
            action_id_domain,
            &intent_id,
            normalized_action_digest.as_str(),
        );
        insert_injected_env(&mut injected_env, target, &action_id)?;
    }
    let (environment, environment_values) = build_environment(program, &injected_env)?;

    let ceiling_resources = build_resource_limits(program, program.timeout_secs)?;
    let plan_resources = build_resource_limits(program, effective_timeout_secs)?;

    let workspace_binding = ResourceBinding::new(
        normalize_native_display_path(&auth_canonical),
        inspect_native_resource_identity(&auth_canonical, backend)?,
    )?;
    let working_dir_binding = ResourceBinding::new(
        normalize_native_display_path(&cwd_canonical),
        inspect_native_resource_identity(&cwd_canonical, backend)?,
    )?;
    let executable_binding = ResourceBinding::new(exec_display, exec_identity)?;
    // Read plans stay byte-identical to v0.30.0: a read-only `/workspace` with no
    // write quotas. Write plans run host-native with real workspace write
    // capability, so the disclosed mount must be writable and bounded; otherwise
    // the operator-facing approval card would understate the risk.
    let (mounts, policy_revision) = match classification {
        ProgramSubcommandClass::Read => (
            vec![MountRule::new(
                workspace_binding.clone(),
                "/workspace",
                MountAccess::ReadOnly,
                None,
                None,
            )?],
            FIXED_PROGRAM_POLICY_REVISION,
        ),
        ProgramSubcommandClass::Write => (
            vec![MountRule::new(
                workspace_binding.clone(),
                "/workspace",
                MountAccess::ReadWrite,
                Some(plan_resources.scratch_bytes()),
                Some(FIXED_PROGRAM_WRITE_MOUNT_MAX_FILES),
            )?],
            FIXED_PROGRAM_WRITE_POLICY_REVISION,
        ),
    };

    let exec = SandboxExecRequest::new(
        final_argv.clone(),
        stdin_bytes.to_vec(),
        plan_resources.max_output_bytes(),
    )?;
    let request_identity = SandboxRequestIdentity::from_normalized(
        &final_argv,
        digest_bytes(stdin_bytes)?,
        stdin_bytes.len() as u64,
    )?;

    let scoped_tool_name = fixed_program_scoped_tool_name(&program.id, classification);
    let tool_descriptor_digest = fixed_program_tool_descriptor_digest(program, registry_digest)?;
    let (risk_classes, risk_reason_code) = match classification {
        ProgramSubcommandClass::Read => (
            BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            "sandbox.fixed_program.read",
        ),
        ProgramSubcommandClass::Write => (
            BTreeSet::from([RiskClass::ProcessExecute, RiskClass::WorkspaceWrite]),
            "sandbox.fixed_program.write",
        ),
    };

    let read_session_grant_allowed = classification == ProgramSubcommandClass::Read
        && program.read_session_grant_allowed
        && context.read_session_grant_allowed
        && context.origin == ExecutionOrigin::LocalInteractive;
    let approval_mode = if read_session_grant_allowed {
        ApprovalMode::Approve
    } else {
        ApprovalMode::ApproveOnce
    };
    let legal_approval_scopes = if read_session_grant_allowed {
        BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session])
    } else {
        BTreeSet::from([ApprovalScope::Once])
    };

    let plan = Arc::new(SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id,
        schema_revision: 1,
        policy_revision: policy_revision.to_owned(),
        workspace_id: context.workspace_id.clone(),
        session_id: context.session_id.clone(),
        task_id: context.task_id,
        origin: context.origin,
        tool_name: scoped_tool_name.clone(),
        tool_descriptor_digest: tool_descriptor_digest.clone(),
        backend,
        backend_version: context.attestation.backend_version().to_owned(),
        backend_attestation_digest: context.attestation.attestation_digest().clone(),
        authorization_root: workspace_binding.clone(),
        working_directory: working_dir_binding,
        executable: executable_binding.clone(),
        inputs: Vec::new(),
        request_identity,
        mounts: mounts.clone(),
        network: NetworkMode::None,
        environment: environment.clone(),
        environment_values,
        resources: plan_resources.clone(),
        process: ProcessPolicy {
            operation: ProcessOperationKind::FixedProgram,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest,
        risk: RiskAssessment::new(risk_classes.clone(), [risk_reason_code])?,
        approval_mode,
        legal_approval_scopes,
        required_controls: context.attestation.supported_controls().clone(),
    })?);
    context.attestation.verify_plan(&plan)?;

    let (reusable_candidate, reusable_coverage) = if read_session_grant_allowed {
        let ttl_seconds = context
            .ttl_policy
            .max_grant_ttl_seconds(ApprovalScope::Session)
            .context("session TTL missing")?;
        let expires_at = context.now + Duration::seconds(ttl_seconds as i64);
        let backend_trust_revision = context.attestation.attestation_digest().as_str().to_owned();
        let candidate = GrantScope::new(
            GrantScopeInput {
                schema_revision: 1,
                policy_revision: policy_revision.to_owned(),
                scope: ApprovalScope::Session,
                session_id: Some(context.session_id.clone()),
                workspace_id: context.workspace_id.clone(),
                allowed_tool_family: scoped_tool_name.clone(),
                allowed_tool_family_digest: tool_descriptor_digest.clone(),
                process_operation: Some(ProcessOperationKind::FixedProgram),
                process_executable: Some(executable_binding.clone()),
                process_contract_digest: Some(registry_digest.clone()),
                allowed_risk_classes: risk_classes.clone(),
                approval_ceiling: ApprovalMode::Approve,
                backend,
                backend_trust_revision: backend_trust_revision.clone(),
                authorization_root: workspace_binding.clone(),
                mount_ceiling: mounts.clone(),
                network_ceiling: NetworkMode::None,
                environment_ceiling: environment.clone(),
                resource_ceiling: ceiling_resources,
                brokered_writeback: false,
                normalized_action_digest: None,
                expires_at,
            },
            context.now,
            &context.ttl_policy,
        )?;
        let coverage = GrantCoverageRequest {
            presented_grant_scope_digest: candidate.grant_scope_digest().clone(),
            schema_revision: 1,
            policy_revision: policy_revision.to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some(context.session_id),
            workspace_id: context.workspace_id,
            allowed_tool_family: scoped_tool_name,
            allowed_tool_family_digest: tool_descriptor_digest,
            process_operation: Some(ProcessOperationKind::FixedProgram),
            process_executable: Some(executable_binding),
            process_contract_digest: Some(registry_digest.clone()),
            risk_classes,
            resolved_decision: ApprovalMode::Approve,
            backend,
            backend_trust_revision,
            authorization_root: workspace_binding,
            requested_mounts: mounts,
            network: NetworkMode::None,
            environment,
            resources: plan_resources,
            brokered_writeback: false,
            normalized_action_digest: None,
        };
        (Some(candidate), Some(coverage))
    } else {
        (None, None)
    };

    Ok(PreparedFixedProgram {
        plan,
        exec,
        subcommand,
        classification,
        reusable_candidate,
        reusable_coverage,
        intent_id,
        argv_digest,
        model_argv_digest,
        normalized_input_json,
        idempotency_key_prefix,
        repeat_reason,
    })
}

/// Resolves the caller intent id, generating a server-side `intent_<uuid>` when
/// the model omitted it. Invalid supplied ids never echo their value.
fn resolve_intent_id(supplied: Option<&str>) -> Result<String> {
    match supplied {
        Some(value) => {
            validate_intent_id(value).map_err(|_| anyhow::anyhow!("program.intent_id_invalid"))?;
            Ok(value.to_owned())
        }
        None => Ok(format!("intent_{}", Uuid::new_v4().simple())),
    }
}

/// Rejects any model-supplied `--idempotency-key` form: the server is the only
/// injector, after the model argv was scanned and the subcommand classified.
fn reject_model_supplied_idempotency_flag(argv: &[String]) -> Result<()> {
    for token in argv {
        if token == IDEMPOTENCY_KEY_FLAG
            || token
                .split_once('=')
                .is_some_and(|(flag, _)| flag == IDEMPOTENCY_KEY_FLAG)
        {
            bail!("program.flag_denied");
        }
    }
    Ok(())
}

/// Rewrites the input persisted for the pending continuation so the
/// server-resolved `intent_id` (auto-generated when the model omitted it)
/// survives into the durable approval/continuation data that Task 10 reads.
fn normalize_fixed_program_input_json(input_json: &str, intent_id: &str) -> Result<String> {
    let mut value: serde_json::Value =
        serde_json::from_str(input_json).context("program.input_invalid")?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("program.input_invalid"))?;
    object.insert(
        "intent_id".to_owned(),
        serde_json::Value::String(intent_id.to_owned()),
    );
    serde_json::to_string(&value).context("program.input_invalid")
}

/// Redacted approval-safe prefix. Keys too short to keep a meaningful number of
/// characters hidden are fully masked, so the complete key is never disclosed
/// (a 7-character key would otherwise reveal 6 of its characters).
fn redacted_idempotency_key_prefix(key: &str) -> String {
    let total_chars = key.chars().count();
    if total_chars < IDEMPOTENCY_KEY_PREFIX_CHARS + IDEMPOTENCY_KEY_MIN_HIDDEN_CHARS {
        return REDACTED_IDEMPOTENCY_KEY.to_owned();
    }
    let prefix: String = key.chars().take(IDEMPOTENCY_KEY_PREFIX_CHARS).collect();
    format!("{prefix}...")
}

fn is_sensitive_argv_flag(flag: &str) -> bool {
    let Some(name) = flag.strip_prefix("--") else {
        return false;
    };
    if name.is_empty() {
        return false;
    }
    let normalized = name.to_ascii_lowercase().replace('-', "_");
    matches!(
        normalized.as_str(),
        "token"
            | "api_key"
            | "apikey"
            | "secret"
            | "password"
            | "passwd"
            | "access_token"
            | "refresh_token"
            | "client_secret"
            | "app_secret"
            | "authorization"
            | "auth_token"
    )
}

fn is_url_scheme_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-')
}

fn scrub_url_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(sep) = rest.find("://") {
        let prefix = &rest[..sep];
        let has_valid_scheme = prefix
            .bytes()
            .rev()
            .take_while(|b| is_url_scheme_char(*b))
            .last()
            .is_some_and(|first| first.is_ascii_alphabetic());
        let after_scheme = &rest[sep + 3..];
        let authority_end = after_scheme
            .find(['/', '?', '#', ' ', '\t', '\r', '\n'])
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..authority_end];
        if has_valid_scheme {
            if let Some(at_pos) = authority.rfind('@') {
                out.push_str(&rest[..sep + 3]);
                out.push_str(REDACTED_IDEMPOTENCY_KEY);
                out.push('@');
                out.push_str(&authority[at_pos + 1..]);
                rest = &after_scheme[authority_end..];
                continue;
            }
        }
        out.push_str(&rest[..sep + 3]);
        rest = after_scheme;
    }
    out.push_str(rest);
    out
}

fn scrub_bearer_tokens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    let bytes = input.as_bytes();
    while pos < input.len() {
        let at_word_start = pos == 0
            || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_');
        if at_word_start
            && input
                .get(pos..pos + 6)
                .is_some_and(|s| s.eq_ignore_ascii_case("bearer"))
        {
            let ws_start = pos + 6;
            let mut ws_end = ws_start;
            while ws_end < input.len() && bytes[ws_end].is_ascii_whitespace() {
                ws_end += 1;
            }
            if ws_end > ws_start && ws_end < input.len() {
                let mut val_end = ws_end;
                while val_end < input.len()
                    && !bytes[val_end].is_ascii_whitespace()
                    && !matches!(bytes[val_end], b',' | b';' | b'"' | b'\'' | b'<' | b'>')
                {
                    val_end += 1;
                }
                if val_end > ws_end {
                    out.push_str(&input[pos..ws_end]);
                    out.push_str(REDACTED_IDEMPOTENCY_KEY);
                    pos = val_end;
                    continue;
                }
            }
        }
        let ch = input[pos..].chars().next().expect("valid utf8 boundary");
        out.push(ch);
        pos += ch.len_utf8();
    }
    out
}

fn scrub_bare_api_tokens(input: &str) -> String {
    const PREFIXES: &[&str] = &[
        "sk-", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-",
    ];
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    let bytes = input.as_bytes();
    while pos < input.len() {
        let at_word_start = pos == 0
            || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_');
        if at_word_start {
            if let Some(matched) = PREFIXES.iter().find(|p| input[pos..].starts_with(**p)) {
                let tail_start = pos + matched.len();
                let mut end = tail_start;
                while end < input.len()
                    && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'-'))
                {
                    end += 1;
                }
                if end.saturating_sub(tail_start) >= 8 {
                    out.push_str(REDACTED_IDEMPOTENCY_KEY);
                    pos = end;
                    continue;
                }
            }
        }
        let ch = input[pos..].chars().next().expect("valid utf8 boundary");
        out.push(ch);
        pos += ch.len_utf8();
    }
    out
}

fn redact_argv_token_secrets(token: &str) -> String {
    let step1 = zen_agent_domain::redact_credential_text(token);
    let step2 = scrub_url_userinfo(&step1);
    let step3 = scrub_bearer_tokens(&step2);
    scrub_bare_api_tokens(&step3)
}

/// Replaces server-injected idempotency keys (retaining an approval-safe prefix
/// when supplied) and scrubs general credentials/tokens/URL userinfo so ledger
/// rows and approval presentations never store raw argv secrets.
pub(crate) fn redact_fixed_program_argv_for_display(
    argv: &[String],
    idempotency_key_prefix: Option<&str>,
) -> Vec<String> {
    let redacted_idem = idempotency_key_prefix.unwrap_or(REDACTED_IDEMPOTENCY_KEY);
    let mut out = Vec::with_capacity(argv.len());
    let mut redact_next_idempotency = false;
    let mut redact_next_secret = false;
    for token in argv {
        if redact_next_idempotency {
            out.push(redacted_idem.to_owned());
            redact_next_idempotency = false;
            continue;
        }
        if redact_next_secret {
            out.push(REDACTED_IDEMPOTENCY_KEY.to_owned());
            redact_next_secret = false;
            continue;
        }
        if token == IDEMPOTENCY_KEY_FLAG {
            out.push(token.clone());
            redact_next_idempotency = true;
            continue;
        }
        if token
            .split_once('=')
            .is_some_and(|(flag, _)| flag == IDEMPOTENCY_KEY_FLAG)
        {
            out.push(format!("{IDEMPOTENCY_KEY_FLAG}={redacted_idem}"));
            continue;
        }
        if is_sensitive_argv_flag(token) {
            out.push(token.clone());
            redact_next_secret = true;
            continue;
        }
        if let Some((flag, _)) = token.split_once('=') {
            if is_sensitive_argv_flag(flag) {
                out.push(format!("{flag}={REDACTED_IDEMPOTENCY_KEY}"));
                continue;
            }
        }
        out.push(redact_argv_token_secrets(token));
    }
    out
}

pub(crate) fn validate_model_argv(argv: &[String]) -> Result<()> {
    ensure!(
        !argv.is_empty() && argv.len() <= MAX_MODEL_ARGV_COUNT,
        "program.argv_invalid"
    );
    for arg in argv {
        ensure!(
            !arg.is_empty()
                && arg.len() <= MAX_SINGLE_ARG_BYTES
                && !arg.chars().any(char::is_control),
            "program.argv_invalid"
        );
    }
    ensure_total_argv_bytes(argv.iter().map(String::as_str))
}

/// Enforces the total model-argv byte budget. Reused after server-side argument
/// injection so injection cannot push the child argv past the same ceiling.
fn ensure_total_argv_bytes<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let mut total_bytes = 0usize;
    for arg in args {
        total_bytes = total_bytes
            .checked_add(arg.len())
            .context("program.argv_invalid")?;
        ensure!(
            total_bytes <= MAX_TOTAL_MODEL_ARGV_BYTES,
            "program.argv_invalid"
        );
    }
    Ok(())
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn verify_executable_live(
    program: &ProgramRegistration,
    backend: BackendKind,
) -> Result<(PathBuf, zen_agent_domain::ResourceIdentity)> {
    let exe_path = Path::new(&program.executable);
    let meta = std::fs::symlink_metadata(exe_path).map_err(|_| anyhow::anyhow!("program.executable_changed"))?;
    ensure!(
        !is_symlink_or_reparse(&meta) && meta.is_file(),
        "program.executable_changed"
    );
    let exec_canonical =
        std::fs::canonicalize(exe_path).map_err(|_| anyhow::anyhow!("program.executable_changed"))?;
    let exec_identity = inspect_native_resource_identity(&exec_canonical, backend)
        .map_err(|_| anyhow::anyhow!("program.executable_changed"))?;
    ensure!(
        exec_identity.content_digest() == Some(&program.executable_sha256),
        "program.executable_changed"
    );
    Ok((exec_canonical, exec_identity))
}

fn resolve_cwd_under_root(auth_canonical: &Path, cwd_relative: &str) -> Result<PathBuf> {
    ensure!(!cwd_relative.is_empty(), "program.cwd_escape");
    let rel = Path::new(cwd_relative);
    ensure!(!rel.is_absolute(), "program.cwd_escape");
    let mut current = auth_canonical.to_path_buf();
    for component in rel.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                current.push(part);
                let meta = std::fs::symlink_metadata(&current)
                    .map_err(|_| anyhow::anyhow!("program.cwd_escape"))?;
                ensure!(
                    !is_symlink_or_reparse(&meta) && meta.is_dir(),
                    "program.cwd_escape"
                );
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("program.cwd_escape");
            }
        }
    }
    let cwd_canonical =
        std::fs::canonicalize(&current).map_err(|_| anyhow::anyhow!("program.cwd_escape"))?;
    ensure!(
        cwd_canonical.is_dir() && cwd_canonical.starts_with(auth_canonical),
        "program.cwd_escape"
    );
    Ok(cwd_canonical)
}

fn ensure_config_dir_outside_workspace(config_dir: &str, auth_canonical: &Path) -> Result<()> {
    let resolved = resolve_existing_or_lexical_path(Path::new(config_dir))?;
    if path_is_inside(&resolved, auth_canonical) {
        bail!("program.config_dir_in_workspace");
    }
    Ok(())
}

fn resolve_existing_or_lexical_path(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return Ok(std::fs::canonicalize(path)?);
    }
    enum Seg {
        Cur,
        Parent,
        Normal(std::ffi::OsString),
        Raw(std::ffi::OsString),
    }
    let mut existing = path.to_path_buf();
    let mut tail: Vec<Seg> = Vec::new();
    while !existing.exists() {
        let Some(comp) = existing.components().next_back() else {
            break;
        };
        let seg = match comp {
            Component::CurDir => Seg::Cur,
            Component::ParentDir => Seg::Parent,
            Component::Normal(s) => Seg::Normal(s.to_os_string()),
            Component::RootDir | Component::Prefix(_) => Seg::Raw(comp.as_os_str().to_os_string()),
        };
        tail.push(seg);
        if !existing.pop() {
            break;
        }
    }
    let mut base = if existing.as_os_str().is_empty() {
        PathBuf::new()
    } else if existing.exists() {
        std::fs::canonicalize(&existing)?
    } else {
        existing
    };
    for seg in tail.into_iter().rev() {
        match seg {
            Seg::Cur => {}
            Seg::Parent => {
                base.pop();
            }
            Seg::Normal(s) | Seg::Raw(s) => base.push(s),
        }
    }
    Ok(base)
}

fn path_is_inside(candidate: &Path, root: &Path) -> bool {
    if candidate.starts_with(root) {
        return true;
    }
    let cand_norm = normalize_native_display_path(candidate);
    let root_norm = normalize_native_display_path(root);
    #[cfg(windows)]
    {
        let cand_lower = cand_norm.to_ascii_lowercase();
        let root_lower = root_norm.to_ascii_lowercase();
        if root_lower.ends_with('/') {
            return cand_lower.starts_with(&root_lower);
        }
        return cand_lower == root_lower
            || cand_lower
                .strip_prefix(&root_lower)
                .is_some_and(|rest| rest.starts_with('/'));
    }
    #[cfg(not(windows))]
    {
        if root_norm.ends_with('/') {
            return cand_norm.starts_with(&root_norm);
        }
        cand_norm == root_norm
            || cand_norm
                .strip_prefix(&root_norm)
                .is_some_and(|rest| rest.starts_with('/'))
    }
}

pub(crate) fn scan_denied_flags(denied_flags: &[String], argv: &[String]) -> Result<()> {
    for token in argv {
        for denied in denied_flags {
            if token == denied
                || token
                    .strip_prefix(denied.as_str())
                    .is_some_and(|rest| rest.starts_with('='))
            {
                bail!("program.flag_denied");
            }
        }
    }
    Ok(())
}

fn build_final_argv(
    exec_display: &str,
    prepend_args: &[String],
    model_argv: &[String],
) -> Result<Vec<String>> {
    let mut pure_switches = BTreeSet::new();
    let mut all_prepend_flag_names = BTreeSet::new();
    for idx in 0..prepend_args.len() {
        let token = &prepend_args[idx];
        if !token.starts_with('-') || token == "-" || token == "--" {
            continue;
        }
        if let Some((flag, _)) = token.split_once('=') {
            all_prepend_flag_names.insert(flag.to_owned());
        } else {
            all_prepend_flag_names.insert(token.clone());
            let takes_value = prepend_args
                .get(idx + 1)
                .is_some_and(|next| !next.starts_with('-') || next == "-");
            if !takes_value {
                pure_switches.insert(token.as_str());
            }
        }
    }

    let has_flag_conflict = |flag_name: &str| -> bool {
        if all_prepend_flag_names.contains(flag_name) {
            return true;
        }
        if let Some(stem) = flag_name.strip_prefix("--no-") {
            let positive = format!("--{stem}");
            if all_prepend_flag_names.contains(&positive) {
                return true;
            }
        } else if let Some(stem) = flag_name.strip_prefix("--") {
            let negated = format!("--no-{stem}");
            if all_prepend_flag_names.contains(&negated) {
                return true;
            }
        }
        false
    };

    let mut final_argv = Vec::with_capacity(1 + prepend_args.len() + model_argv.len());
    final_argv.push(exec_display.to_owned());
    final_argv.extend(prepend_args.iter().cloned());

    let mut after_double_dash = false;
    for token in model_argv {
        if !after_double_dash {
            if token == "--" {
                after_double_dash = true;
                final_argv.push(token.clone());
                continue;
            }
            if pure_switches.contains(token.as_str()) {
                continue;
            }
            if let Some((flag, _)) = token.split_once('=') {
                ensure!(!has_flag_conflict(flag), "program.flag_conflict");
            } else if token.starts_with('-') && token != "-" {
                ensure!(!has_flag_conflict(token), "program.flag_conflict");
            }
        }
        final_argv.push(token.clone());
    }

    ensure!(final_argv.len() <= MAX_FINAL_ARGV_COUNT, "program.argv_invalid");
    Ok(final_argv)
}

fn insert_injected_env(
    injected_env: &mut BTreeMap<String, String>,
    name: &str,
    value: &str,
) -> Result<()> {
    ensure!(
        !injected_env.contains_key(name),
        "program.env_invalid"
    );
    injected_env.insert(name.to_owned(), value.to_owned());
    Ok(())
}

fn build_environment(
    program: &ProgramRegistration,
    injected_env: &BTreeMap<String, String>,
) -> Result<(EnvironmentPolicy, BTreeMap<String, String>)> {
    let mut non_secret_names: Vec<String> = program.env.keys().cloned().collect();
    non_secret_names.extend(program.pass_env_allowlist.iter().cloned());
    let secret_names: Vec<String> = program.secret_env.keys().cloned().collect();
    for name in injected_env.keys() {
        ensure!(
            !program
                .env
                .keys()
                .chain(program.secret_env.keys())
                .chain(program.pass_env_allowlist.iter())
                .any(|existing| existing.eq_ignore_ascii_case(name)),
            "program.env_invalid"
        );
        non_secret_names.push(name.clone());
    }
    let environment = EnvironmentPolicy::new(non_secret_names, secret_names)?;

    let mut values = BTreeMap::new();
    for (name, raw_val) in &program.env {
        let expanded = if raw_val.contains("{config_dir}") {
            let cfg = program
                .config_dir
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("program.config_dir_missing"))?;
            raw_val.replace("{config_dir}", cfg)
        } else {
            raw_val.clone()
        };
        values.insert(name.clone(), expanded);
    }
    for name in &program.pass_env_allowlist {
        if values.contains_key(name) {
            continue;
        }
        if let Ok(val) = std::env::var(name) {
            ensure!(
                val.len() <= 4096 && !val.chars().any(char::is_control),
                "program.env_invalid"
            );
            values.insert(name.clone(), val);
        }
    }
    for (name, value) in injected_env {
        values.insert(name.clone(), value.clone());
    }
    Ok((environment, values))
}

fn build_resource_limits(
    program: &ProgramRegistration,
    timeout_secs: u64,
) -> Result<ResourceLimits> {
    let defaults = ResourceLimits::bounded_defaults();
    let wall_clock_ms = timeout_secs
        .checked_mul(1000)
        .context("program.timeout_invalid")?;
    // An offload-enabled program may capture up to its per-stream artifact
    // ceiling so the redacted bytes can be persisted in full; the domain still
    // clamps the value to its own 16 MiB hard cap.
    let effective_max_output_bytes = if program.offload_large_output {
        program.program_output_offload_max_bytes
    } else {
        program.max_output_bytes
    };
    let limits = ResourceLimits::new(
        defaults.cpu_millis(),
        defaults.memory_bytes(),
        defaults.pids(),
        defaults.tmpfs_bytes(),
        defaults.writable_layer_bytes(),
        defaults.scratch_bytes(),
        defaults.output_root_bytes(),
        wall_clock_ms,
        program.max_stdin_bytes.max(1),
        effective_max_output_bytes,
    )?;
    limits.with_max_file_size_bytes(program.max_file_size_bytes)
}

fn digest_bytes(bytes: &[u8]) -> Result<SecurityDigest> {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes)))
}

fn digest_join(parts: &[&str]) -> Result<SecurityDigest> {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

fn truncate_utf8_prefix(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_adapters::{
        current_host_native_backend, inspect_native_resource_identity, native_local_supported_controls,
        normalize_native_display_path,
    };
    use zen_agent_domain::{BackendGeneration, GrantCoverage, ProgramContractSpec};

    fn test_attestation() -> SandboxAttestation {
        let backend = current_host_native_backend();
        SandboxAttestation::new(
            backend,
            "native-local-v1/test".to_owned(),
            native_local_supported_controls(backend),
            None,
            BackendGeneration::new(1).expect("gen"),
            Vec::new(),
        )
        .expect("attestation")
    }

    fn write_dummy_exec(dir: &Path) -> (PathBuf, SecurityDigest) {
        let exe = dir.join(if cfg!(windows) { "anim.exe" } else { "anim" });
        std::fs::write(&exe, b"MZ-test-fixed-program-binary").expect("write exec");
        let id = inspect_native_resource_identity(&exe, current_host_native_backend())
            .expect("inspect exec");
        let sha = id.content_digest().expect("sha").clone();
        (exe, sha)
    }

    fn test_registration(
        exe: &Path,
        sha: SecurityDigest,
        config_dir: Option<PathBuf>,
    ) -> ProgramRegistration {
        let mut subcommands = BTreeMap::new();
        subcommands.insert("doctor".to_owned(), ProgramSubcommandClass::Read);
        subcommands.insert("pipeline status".to_owned(), ProgramSubcommandClass::Read);
        subcommands.insert("project show".to_owned(), ProgramSubcommandClass::Read);
        subcommands.insert("shot generate".to_owned(), ProgramSubcommandClass::Write);
        ProgramRegistration {
            id: "anim".to_owned(),
            display_name: "Animation CLI".to_owned(),
            executable: normalize_native_display_path(exe),
            executable_sha256: sha,
            cwd_relative: ".".to_owned(),
            allowed_origins: vec![ExecutionOrigin::LocalInteractive, ExecutionOrigin::Acp],
            config_dir: config_dir.map(|p| normalize_native_display_path(&p)),
            timeout_secs: 60,
            max_output_bytes: 65_536,
            max_stdin_bytes: 4_096,
            max_file_size_bytes: 64 * 1024 * 1024,
            prepend_args: vec!["--json".to_owned(), "--non-interactive".to_owned()],
            denied_flags: vec!["--token".to_owned(), "--api-key".to_owned()],
            pass_env_allowlist: Vec::new(),
            network: Vec::new(),
            read_session_grant_allowed: true,
            env: BTreeMap::from([(
                "ANIM_CONFIG_DIR".to_owned(),
                "{config_dir}".to_owned(),
            )]),
            secret_env: BTreeMap::from([(
                "ANIMATION_CLI_TOKEN".to_owned(),
                "animation.token".to_owned(),
            )]),
            subcommands,
            contract: ProgramContractSpec::default(),
            exit_codes: BTreeMap::new(),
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

    fn build_context(workspace: &Path) -> FixedProgramBuildContext {
        FixedProgramBuildContext {
            workspace_id: "ws-1".to_owned(),
            session_id: "11111111-1111-4111-8111-111111111111".to_owned(),
            task_id: "22222222-2222-4222-8222-222222222222".to_owned(),
            authorization_root: workspace.to_path_buf(),
            origin: ExecutionOrigin::LocalInteractive,
            attestation: test_attestation(),
            ttl_policy: ApprovalTtlPolicy::new(600, 3600, 3600).expect("ttl"),
            now: OffsetDateTime::now_utc(),
            read_session_grant_allowed: true,
            intent_id_override: None,
            recovery_of: None,
        }
    }

    fn registry_digest() -> SecurityDigest {
        SecurityDigest::parse(
            "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        )
        .expect("digest")
    }

    fn write_admission_fixture() -> (tempfile::TempDir, PathBuf, ProgramRegistration) {
        let dir = tempfile::tempdir().expect("dir");
        let workspace = dir.path().join("ws");
        let bin_dir = dir.path().join("bin");
        let cfg_dir = dir.path().join("cfg");
        std::fs::create_dir_all(&workspace).expect("ws");
        std::fs::create_dir_all(&bin_dir).expect("bin");
        std::fs::create_dir_all(&cfg_dir).expect("cfg");
        let (exe, sha) = write_dummy_exec(&bin_dir);
        let reg = test_registration(&exe, sha, Some(cfg_dir));
        (dir, workspace, reg)
    }

    #[test]
    fn subcommand_matching_handles_global_flags_and_blocks_spoofing_and_ambiguity() {
        let mut subcommands = BTreeMap::new();
        subcommands.insert("doctor".to_owned(), ProgramSubcommandClass::Read);
        subcommands.insert("pipeline status".to_owned(), ProgramSubcommandClass::Read);
        subcommands.insert("shot generate".to_owned(), ProgramSubcommandClass::Write);
        subcommands.insert("deploy".to_owned(), ProgramSubcommandClass::Write);

        let eq_flag_before = vec![
            "--project=p1".to_owned(),
            "pipeline".to_owned(),
            "status".to_owned(),
            "pipe_12".to_owned(),
        ];
        let after = vec![
            "pipeline".to_owned(),
            "status".to_owned(),
            "--pipeline-id".to_owned(),
            "p1".to_owned(),
        ];
        assert_eq!(
            match_subcommand(&subcommands, &eq_flag_before).expect("eq flag before"),
            ("pipeline status".to_owned(), ProgramSubcommandClass::Read)
        );
        assert_eq!(
            match_subcommand(&subcommands, &after).expect("after"),
            ("pipeline status".to_owned(), ProgramSubcommandClass::Read)
        );
        assert_eq!(
            match_subcommand(&subcommands, &["--json".to_owned(), "doctor".to_owned()])
                .expect("single switch before single-token subcommand"),
            ("doctor".to_owned(), ProgramSubcommandClass::Read)
        );

        // Exploit A: Write subcommand followed by flags and a longer Read subcommand name as argument.
        let exploit_a = vec![
            "deploy".to_owned(),
            "--name".to_owned(),
            "pipeline".to_owned(),
            "status".to_owned(),
        ];
        assert_eq!(
            match_subcommand(&subcommands, &exploit_a).expect("must match anchored deploy"),
            ("deploy".to_owned(), ProgramSubcommandClass::Write)
        );

        // Exploit A2: Unregistered subcommand smuggling a Read subcommand as flag value.
        let exploit_a2 = vec![
            "unregistered".to_owned(),
            "--name".to_owned(),
            "pipeline".to_owned(),
            "status".to_owned(),
        ];
        let err_a2 = match_subcommand(&subcommands, &exploit_a2)
            .err()
            .expect("unregistered must fail")
            .to_string();
        assert!(err_a2.contains("program.subcommand_unknown"), "got: {err_a2}");

        // Exploit B: Bare flag consuming Read subcommand token while real subcommand is unregistered.
        let exploit_b = vec![
            "--project".to_owned(),
            "doctor".to_owned(),
            "unregistered-cmd".to_owned(),
        ];
        let err_b = match_subcommand(&subcommands, &exploit_b)
            .err()
            .expect("exploit B must be ambiguous")
            .to_string();
        assert!(err_b.contains("program.subcommand_ambiguous"), "got: {err_b}");

        // Exploit B2: Bare flag before Read token and Write subcommand.
        let exploit_b2 = vec![
            "--project".to_owned(),
            "doctor".to_owned(),
            "shot".to_owned(),
            "generate".to_owned(),
        ];
        let err_b2 = match_subcommand(&subcommands, &exploit_b2)
            .err()
            .expect("exploit B2 must be ambiguous")
            .to_string();
        assert!(err_b2.contains("program.subcommand_ambiguous"), "got: {err_b2}");

        // Exploit B3: Bare flag before 2-token Read subcommand where second token could be executed.
        let exploit_b3 = vec![
            "--project".to_owned(),
            "pipeline".to_owned(),
            "status".to_owned(),
            "pipe_12".to_owned(),
        ];
        let err_b3 = match_subcommand(&subcommands, &exploit_b3)
            .err()
            .expect("exploit B3 must be ambiguous")
            .to_string();
        assert!(err_b3.contains("program.subcommand_ambiguous"), "got: {err_b3}");

        // Attack C: Known pure switch (--json) followed by unregistered command smuggling Read subcommand.
        let attack_c = vec![
            "--json".to_owned(),
            "nuke".to_owned(),
            "pipeline".to_owned(),
            "status".to_owned(),
        ];
        let err_c = match_subcommand(&subcommands, &attack_c)
            .err()
            .expect("attack C must fail")
            .to_string();
        assert!(
            err_c.contains("program.subcommand_unknown")
                || err_c.contains("program.subcommand_ambiguous"),
            "got: {err_c}"
        );

        // Two equal-length subcommands after bare flag.
        subcommands.insert("status".to_owned(), ProgramSubcommandClass::Read);
        let two_equal_len = vec!["--flag".to_owned(), "doctor".to_owned(), "status".to_owned()];
        let err = match_subcommand(&subcommands, &two_equal_len)
            .err()
            .expect("ambiguous")
            .to_string();
        assert!(err.contains("program.subcommand_ambiguous"), "got: {err}");
    }

    #[test]
    fn build_final_argv_treats_dash_value_as_valued_and_rejects_negation_conflicts() {
        let valued_dash = vec!["--output".to_owned(), "-".to_owned()];
        let conflict_val = build_final_argv(
            "anim",
            &valued_dash,
            &["--output".to_owned(), "other".to_owned(), "doctor".to_owned()],
        )
        .err()
        .expect("--output with '-' value must not be deduplicated as pure switch")
        .to_string();
        assert!(
            conflict_val.contains("program.flag_conflict"),
            "got: {conflict_val}"
        );

        let switches = vec!["--json".to_owned(), "--no-color".to_owned()];
        let neg_err = build_final_argv(
            "anim",
            &switches,
            &["--no-json".to_owned(), "doctor".to_owned()],
        )
        .err()
        .expect("--no-json must conflict with --json")
        .to_string();
        assert!(neg_err.contains("program.flag_conflict"), "got: {neg_err}");

        let pos_err = build_final_argv(
            "anim",
            &switches,
            &["--color".to_owned(), "doctor".to_owned()],
        )
        .err()
        .expect("--color must conflict with --no-color")
        .to_string();
        assert!(pos_err.contains("program.flag_conflict"), "got: {pos_err}");
    }

    #[test]
    fn path_is_inside_handles_root_directories() {
        #[cfg(windows)]
        {
            assert!(path_is_inside(Path::new(r"C:\sub\dir"), Path::new(r"C:\")));
            assert!(!path_is_inside(Path::new(r"D:\sub\dir"), Path::new(r"C:\")));
        }
        #[cfg(not(windows))]
        {
            assert!(path_is_inside(Path::new("/a/b"), Path::new("/")));
        }
    }

    #[test]
    fn denied_flags_after_double_dash_are_rejected() {
        let dir = tempfile::tempdir().expect("dir");
        let workspace = dir.path().join("ws");
        let bin_dir = dir.path().join("bin");
        let cfg_dir = dir.path().join("cfg");
        std::fs::create_dir_all(&workspace).expect("ws");
        std::fs::create_dir_all(&bin_dir).expect("bin");
        std::fs::create_dir_all(&cfg_dir).expect("cfg");
        let (exe, sha) = write_dummy_exec(&bin_dir);
        let reg = test_registration(&exe, sha, Some(cfg_dir));

        let input = serde_json::json!({
            "program_id": "anim",
            "argv": ["pipeline", "status", "--", "--token=leak"]
        })
        .to_string();
        let err = prepare_fixed_program(&reg, &registry_digest(), &input, build_context(&workspace))
            .err()
            .expect("denied flag")
            .to_string();
        assert!(err.contains("program.flag_denied"), "got: {err}");
    }

    #[test]
    fn write_subcommand_requires_once_approval_and_never_builds_session_grant() {
        let (_dir, workspace, reg) = write_admission_fixture();
        let prepared = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &serde_json::json!({
                "program_id": "anim",
                "argv": ["shot", "generate", "--shot-id", "s1"]
            })
            .to_string(),
            build_context(&workspace),
        )
        .expect("write admission must be enabled");

        assert_eq!(prepared.classification, ProgramSubcommandClass::Write);
        assert_eq!(prepared.plan.approval_mode(), ApprovalMode::ApproveOnce);
        assert_eq!(
            prepared.plan.risk().classes(),
            &BTreeSet::from([RiskClass::ProcessExecute, RiskClass::WorkspaceWrite])
        );
        assert_eq!(
            prepared.plan.risk().reason_codes(),
            ["sandbox.fixed_program.write".to_owned()]
        );
        assert_eq!(prepared.plan.tool_name(), "native.program.run:anim:write");
        assert_eq!(
            prepared.plan.legal_approval_scopes(),
            &BTreeSet::from([ApprovalScope::Once])
        );
        assert!(
            prepared.reusable_candidate.is_none(),
            "write admission must never build a reusable grant candidate"
        );
        assert!(
            prepared.reusable_coverage.is_none(),
            "write admission must never build reusable grant coverage"
        );

        // Defence in depth: even a hand-built Session grant for this write plan is
        // rejected by the authoritative approval-authority validator.
        let now = OffsetDateTime::now_utc();
        let ttl_policy = ApprovalTtlPolicy::new(600, 3600, 3600).expect("ttl");
        let session_grant = GrantScopeInput {
            schema_revision: 1,
            policy_revision: FIXED_PROGRAM_WRITE_POLICY_REVISION.to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some("11111111-1111-4111-8111-111111111111".to_owned()),
            workspace_id: "ws-1".to_owned(),
            allowed_tool_family: prepared.plan.tool_name().to_owned(),
            allowed_tool_family_digest: prepared.plan.tool_descriptor_digest().clone(),
            process_operation: Some(ProcessOperationKind::FixedProgram),
            process_executable: Some(prepared.plan.executable().clone()),
            process_contract_digest: Some(registry_digest()),
            allowed_risk_classes: prepared.plan.risk().classes().clone(),
            approval_ceiling: ApprovalMode::Approve,
            backend: prepared.plan.backend(),
            backend_trust_revision: prepared.plan.backend_attestation_digest().as_str().to_owned(),
            authorization_root: prepared.plan.authorization_root().clone(),
            mount_ceiling: prepared.plan.mounts().to_vec(),
            network_ceiling: NetworkMode::None,
            environment_ceiling: prepared.plan.environment().clone(),
            resource_ceiling: prepared.plan.resources().clone(),
            brokered_writeback: false,
            normalized_action_digest: None,
            expires_at: now + Duration::seconds(60),
        };
        assert!(
            GrantScope::new(session_grant, now, &ttl_policy).is_err(),
            "WorkspaceWrite must never be expressible as a Session-scoped grant"
        );
    }

    #[test]
    fn fixed_program_schema_never_exposes_recovery_of() {
        let schema = zen_agent_adapters::fixed_program_input_schema(&["anim".to_owned()])
            .expect("fixed program schema");
        let raw = schema.raw_json_schema.as_ref().expect("raw json schema");
        assert_eq!(raw["type"], "object");
        assert_eq!(raw["additionalProperties"], serde_json::json!(false));

        let required: BTreeSet<&str> = schema
            .required_fields
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        assert_eq!(required, BTreeSet::from(["program_id", "argv"]));

        let properties = raw["properties"].as_object().expect("properties");
        for (name, max_length) in [
            ("intent_id", 128),
            ("repeat_reason", 256),
            ("idempotency_key", 128),
        ] {
            let property = properties
                .get(name)
                .unwrap_or_else(|| panic!("schema must expose `{name}`"));
            assert_eq!(property["type"], "string", "`{name}` must be a string");
            assert_eq!(property["minLength"], 1, "`{name}` must be non-empty");
            assert_eq!(property["maxLength"], max_length, "`{name}` byte bound");
            assert!(
                schema.optional_fields.iter().any(|field| field.name == name),
                "`{name}` must stay optional"
            );
            assert!(
                !schema.required_fields.iter().any(|field| field.name == name),
                "`{name}` must not become required"
            );
        }

        for name in ["recovery_of", "recoveryOf"] {
            assert!(
                !properties.contains_key(name),
                "schema must not expose `{name}`"
            );
        }
        let encoded = serde_json::to_string(raw).expect("encode schema");
        let lowered = encoded.to_ascii_lowercase();
        assert!(
            !lowered.contains("recovery_of"),
            "schema must never mention recovery_of: {encoded}"
        );
        assert!(
            !lowered.contains("recoveryof"),
            "schema must never mention recoveryOf: {encoded}"
        );
    }

    fn write_input(extra: serde_json::Value) -> String {
        let mut value = serde_json::json!({
            "program_id": "anim",
            "argv": ["shot", "generate", "--shot-id", "s1"]
        });
        if let Some(extra) = extra.as_object() {
            for (key, field) in extra {
                value[key.as_str()] = field.clone();
            }
        }
        value.to_string()
    }

    #[test]
    fn idempotency_key_rejected_when_unsupported_and_appended_when_supported() {
        let (_dir, workspace, reg) = write_admission_fixture();
        const KEY: &str = "idem-key-0123456789";
        let with_key = |key: &str| {
            serde_json::json!({
                "program_id": "anim",
                "argv": ["shot", "generate", "--shot-id", "s1"],
                "idempotency_key": key
            })
            .to_string()
        };

        // 1. Opt-in is mandatory: supplying a key to a program that did not declare
        //    `supports_idempotency_key` is rejected without echoing the key.
        let err = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &with_key(KEY),
            build_context(&workspace),
        )
        .err()
        .expect("idempotency_key must be rejected when unsupported")
        .to_string();
        assert!(err.contains("program.idempotency_unsupported"), "got: {err}");
        assert!(
            !err.contains(KEY),
            "rejection must not echo the key: {err}"
        );

        // 2. Opted-in program: exactly one server-side injection appended after the
        //    model argv. `--idempotency-key` is deliberately listed as a denied flag
        //    to prove the append happens after the model argv denied-flag scan.
        let mut opted_in = reg.clone();
        opted_in.supports_idempotency_key = true;
        opted_in
            .denied_flags
            .push("--idempotency-key".to_owned());
        let prepared = prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &with_key(KEY),
            build_context(&workspace),
        )
        .expect("supported idempotency key must be injected server-side");
        let argv = prepared.exec.argv();
        assert_eq!(
            &argv[argv.len() - 2..],
            &["--idempotency-key", KEY],
            "the validated key pair must be appended after the model argv"
        );
        assert_eq!(
            argv.iter()
                .filter(|arg| *arg == "--idempotency-key")
                .count(),
            1,
            "the server must be the only injector of --idempotency-key"
        );
        assert_eq!(
            prepared.argv_digest,
            canonical_argv_digest(argv),
            "the continuation argv digest must cover the post-injection argv"
        );
        assert_eq!(
            prepared.idempotency_key_prefix.as_deref(),
            Some("idem-k..."),
            "approval presentation must only see the redacted prefix"
        );

        // The approval display paths never receive the raw key.
        let display = fixed_program_display_command(&with_key(KEY)).expect("display command");
        assert!(
            !display.contains(KEY),
            "display command leaked the key: {display}"
        );
        let preview = redact_fixed_program_argv_for_display(
            argv,
            prepared.idempotency_key_prefix.as_deref(),
        );
        assert!(
            preview.iter().any(|arg| arg == "idem-k..."),
            "preview must show the redacted prefix: {preview:?}"
        );
        assert!(
            !preview.iter().any(|arg| arg.contains(KEY)),
            "preview leaked the key: {preview:?}"
        );

        // 3. Keys too short to keep `IDEMPOTENCY_KEY_MIN_HIDDEN_CHARS` characters
        //    hidden are masked entirely: a 7-character key must not disclose 6 of them.
        let short = prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &with_key("abc"),
            build_context(&workspace),
        )
        .expect("short supported key");
        assert_eq!(short.idempotency_key_prefix.as_deref(), Some("[REDACTED]"));
        assert!(
            !redact_fixed_program_argv_for_display(
                short.exec.argv(),
                short.idempotency_key_prefix.as_deref()
            )
            .iter()
            .any(|arg| arg == "abc"),
            "short keys must not be disclosed at all"
        );

        let seven = prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &with_key("abcdefg"),
            build_context(&workspace),
        )
        .expect("seven-character supported key");
        assert_eq!(
            seven.idempotency_key_prefix.as_deref(),
            Some("[REDACTED]"),
            "a 7-character key would disclose 6 of its characters and must be fully masked"
        );
        let seven_preview = redact_fixed_program_argv_for_display(
            seven.exec.argv(),
            seven.idempotency_key_prefix.as_deref(),
        );
        assert!(
            !seven_preview.iter().any(|arg| arg.contains("abcdef")),
            "7-character key leaked a prefix: {seven_preview:?}"
        );

        let twelve = prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &with_key("abcdefghijkl"),
            build_context(&workspace),
        )
        .expect("twelve-character supported key");
        assert_eq!(
            twelve.idempotency_key_prefix.as_deref(),
            Some("abcdef..."),
            "keys with at least six hidden characters keep the short prefix"
        );

        // 4. A key starting with `-` could be parsed as a flag by the child CLI and
        //    is rejected at admission without echoing its value.
        let err = prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &with_key("--token=leak"),
            build_context(&workspace),
        )
        .err()
        .expect("a flag-looking idempotency key must be rejected")
        .to_string();
        assert!(err.contains("program.idempotency_key_invalid"), "got: {err}");
        assert!(
            !err.contains("--token=leak"),
            "rejection must not echo the key: {err}"
        );

        // 5. The model cannot smuggle the flag through raw argv: only the server injects it.
        let smuggled = serde_json::json!({
            "program_id": "anim",
            "argv": ["shot", "generate", "--idempotency-key", "model-key"],
            "idempotency_key": KEY
        })
        .to_string();
        let err = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &smuggled,
            build_context(&workspace),
        )
        .err()
        .expect("raw --idempotency-key in model argv must be rejected")
        .to_string();
        assert!(err.contains("program.flag_denied"), "got: {err}");
    }

    #[test]
    fn intent_id_auto_generated_when_omitted_and_validated_when_supplied() {
        let (_dir, workspace, reg) = write_admission_fixture();

        let generated = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({})),
            build_context(&workspace),
        )
        .expect("omitted intent_id is auto-generated");
        let suffix = generated
            .intent_id
            .strip_prefix("intent_")
            .expect("generated intent ids use the intent_ prefix")
            .to_owned();
        assert_eq!(suffix.len(), 32, "generated intent ids embed a simple UUID");
        assert!(
            suffix.chars().all(|ch| ch.is_ascii_hexdigit()),
            "generated intent id suffix is not a UUID: {suffix}"
        );

        let second = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({})),
            build_context(&workspace),
        )
        .expect("second omitted intent_id");
        assert_ne!(
            second.intent_id, generated.intent_id,
            "auto-generated intent ids must be unique per admission"
        );

        let supplied = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({"intent_id": "intent_31:shot-3.v1"})),
            build_context(&workspace),
        )
        .expect("supplied valid intent_id");
        assert_eq!(supplied.intent_id, "intent_31:shot-3.v1");

        let err = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({"intent_id": "bad space"})),
            build_context(&workspace),
        )
        .err()
        .expect("invalid supplied intent_id")
        .to_string();
        assert!(err.contains("program.intent_id_invalid"), "got: {err}");
        assert!(
            !err.contains("bad space"),
            "rejection must not echo the intent id: {err}"
        );

        // `recovery_of` is server-side only and can never be expressed through tool input.
        let err = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({"recovery_of": "run_1"})),
            build_context(&workspace),
        )
        .err()
        .expect("recovery_of must not be expressible through tool input")
        .to_string();
        assert!(err.contains("program.input_invalid"), "got: {err}");
        assert!(
            !err.contains("run_1"),
            "rejection must not echo the value: {err}"
        );

        // repeat_reason is carried through for Task 8 enforcement, not enforced here.
        let repeated = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(
                serde_json::json!({"repeat_reason": "explicit retry after local timeout"}),
            ),
            build_context(&workspace),
        )
        .expect("repeat_reason is not enforced by Task 7");
        assert_eq!(
            repeated.repeat_reason.as_deref(),
            Some("explicit retry after local timeout")
        );
    }

    #[test]
    fn write_plans_disclose_read_write_workspace_mount_and_distinct_policy_revision() {
        let (_dir, workspace, reg) = write_admission_fixture();
        let context = build_context(&workspace);

        let write = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &serde_json::json!({
                "program_id": "anim",
                "argv": ["shot", "generate", "--shot-id", "s1"]
            })
            .to_string(),
            context.clone(),
        )
        .expect("write admission");
        assert_eq!(write.plan.policy_revision(), FIXED_PROGRAM_WRITE_POLICY_REVISION);
        assert_ne!(
            FIXED_PROGRAM_WRITE_POLICY_REVISION, FIXED_PROGRAM_POLICY_REVISION,
            "write plans must never share the read-only policy revision"
        );
        let write_mount = write
            .plan
            .mounts()
            .iter()
            .find(|mount| mount.target() == "/workspace")
            .expect("write workspace mount");
        assert_eq!(write_mount.access(), MountAccess::ReadWrite);
        assert!(
            write_mount.max_bytes().is_some_and(|bytes| bytes > 0),
            "writable mounts require a nonzero byte quota"
        );
        assert!(
            write_mount.max_files().is_some_and(|files| files > 0),
            "writable mounts require a nonzero file quota"
        );

        let read = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
            context,
        )
        .expect("read admission");
        assert_eq!(
            read.plan.policy_revision(),
            "v0.30.0-fixed-program-readonly-v1",
            "read grants must keep the existing policy revision"
        );
        let read_mount = read
            .plan
            .mounts()
            .iter()
            .find(|mount| mount.target() == "/workspace")
            .expect("read workspace mount");
        assert_eq!(read_mount.access(), MountAccess::ReadOnly);
        assert!(read_mount.max_bytes().is_none());
        assert!(read_mount.max_files().is_none());
    }

    #[test]
    fn model_argv_digest_ignores_server_injected_idempotency_key() {
        let (_dir, workspace, reg) = write_admission_fixture();
        let mut opted_in = reg.clone();
        opted_in.supports_idempotency_key = true;
        let with_key = |key: &str| {
            serde_json::json!({
                "program_id": "anim",
                "argv": ["shot", "generate", "--shot-id", "s1"],
                "idempotency_key": key
            })
            .to_string()
        };
        let context = build_context(&workspace);
        let first = prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &with_key("idem-aaaaaaaaaaaa"),
            context.clone(),
        )
        .expect("first write");
        let second = prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &with_key("idem-bbbbbbbbbbbb"),
            context,
        )
        .expect("second write");

        assert_eq!(
            first.model_argv_digest, second.model_argv_digest,
            "changing only the server-injected idempotency key must not change the model digest"
        );
        assert_ne!(
            first.argv_digest, second.argv_digest,
            "the approval binding digest must keep covering the injected idempotency key"
        );
        assert_eq!(
            first.model_argv_digest,
            canonical_argv_digest(&[
                "shot".to_owned(),
                "generate".to_owned(),
                "--shot-id".to_owned(),
                "s1".to_owned()
            ]),
            "the model digest covers the model argv only"
        );
        assert_ne!(
            first.model_argv_digest, first.argv_digest,
            "model digest and approval binding digest are distinct facts"
        );
    }

    #[test]
    fn normalized_continuation_input_carries_the_server_resolved_intent_id() {
        let (_dir, workspace, reg) = write_admission_fixture();
        let generated = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({})),
            build_context(&workspace),
        )
        .expect("generated intent id");
        let persisted: FixedProgramInput =
            serde_json::from_str(&generated.normalized_input_json).expect("persisted input json");
        assert_eq!(
            persisted.intent_id.as_deref(),
            Some(generated.intent_id.as_str()),
            "the persisted continuation input must carry the auto-generated intent id"
        );
        assert_eq!(persisted.program_id, "anim");
        assert_eq!(persisted.argv, ["shot", "generate", "--shot-id", "s1"]);

        let supplied = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({"intent_id": "intent_31:shot-3.v1"})),
            build_context(&workspace),
        )
        .expect("supplied intent id");
        let persisted: FixedProgramInput =
            serde_json::from_str(&supplied.normalized_input_json).expect("persisted input json");
        assert_eq!(
            persisted.intent_id.as_deref(),
            Some("intent_31:shot-3.v1"),
            "a supplied intent id must be preserved verbatim"
        );
    }

    #[test]
    fn repeat_reason_is_bounded_in_bytes_and_rejects_oversized_injection() {
        let (_dir, workspace, reg) = write_admission_fixture();
        let too_long = "x".repeat(257);
        let err = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({"repeat_reason": too_long})),
            build_context(&workspace),
        )
        .err()
        .expect("257-byte repeat_reason must be rejected")
        .to_string();
        assert!(err.contains("program.repeat_reason_invalid"), "got: {err}");

        // 128 multi-byte chars are 256 bytes: accepted. 129 are 258 bytes: rejected.
        let boundary_ok = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({"repeat_reason": "é".repeat(128)})),
            build_context(&workspace),
        )
        .expect("256-byte repeat_reason is within the schema bound");
        assert_eq!(boundary_ok.repeat_reason.as_deref().map(str::len), Some(256));
        let boundary_err = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({"repeat_reason": "é".repeat(129)})),
            build_context(&workspace),
        )
        .err()
        .expect("258-byte repeat_reason must be rejected")
        .to_string();
        assert!(
            boundary_err.contains("program.repeat_reason_invalid"),
            "got: {boundary_err}"
        );
    }

    #[test]
    fn idempotency_key_injection_reevaluates_the_model_argv_byte_cap() {
        let (_dir, workspace, reg) = write_admission_fixture();
        let mut opted_in = reg.clone();
        opted_in.supports_idempotency_key = true;
        // Exactly MAX_TOTAL_MODEL_ARGV_BYTES (8192) bytes of model argv.
        let mut argv: Vec<String> = vec!["shot".to_owned(), "generate".to_owned()];
        for _ in 0..7 {
            argv.push("p".repeat(1024));
        }
        argv.push("p".repeat(1012));
        assert_eq!(argv.iter().map(String::len).sum::<usize>(), 8192);

        let without_key = serde_json::json!({"program_id": "anim", "argv": argv}).to_string();
        prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &without_key,
            build_context(&workspace),
        )
        .expect("the cap itself stays inclusive");

        let with_key = serde_json::json!({
            "program_id": "anim",
            "argv": argv,
            "idempotency_key": "idem-key-0123456789"
        })
        .to_string();
        let err = prepare_fixed_program(
            &opted_in,
            &registry_digest(),
            &with_key,
            build_context(&workspace),
        )
        .err()
        .expect("server injection must not push the model argv past the byte cap")
        .to_string();
        assert!(err.contains("program.argv_invalid"), "got: {err}");
        assert!(
            !err.contains("idem-key-0123456789"),
            "rejection must not echo the key: {err}"
        );
    }

    #[test]
    fn approval_binding_drift_reports_approval_stale() {
        let (_dir, workspace, reg) = write_admission_fixture();
        let prepared = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &write_input(serde_json::json!({"intent_id": "intent_77"})),
            build_context(&workspace),
        )
        .expect("prepared write");

        let approved = FixedProgramContinuationBinding::from_prepared(&prepared);
        assert_eq!(approved.intent_id, "intent_77");
        assert_eq!(approved.classification, ProgramSubcommandClass::Write);
        assert_eq!(
            approved.timeout_secs,
            prepared.plan.resources().wall_clock_ms() / 1000
        );
        assert_eq!(approved.argv_digest, canonical_argv_digest(prepared.exec.argv()));

        let recomputed =
            FixedProgramContinuationBinding::from_plan_exec(&prepared.plan, &prepared.exec, "intent_77")
                .expect("recompute binding from plan and exec");
        assert_eq!(approved, recomputed);
        verify_fixed_program_continuation_binding(&approved, &recomputed)
            .expect("identical continuation facts must stay bound");

        for drift in [
            FixedProgramContinuationBinding {
                intent_id: "intent_78".to_owned(),
                ..approved.clone()
            },
            FixedProgramContinuationBinding {
                argv_digest: canonical_argv_digest(&["shot".to_owned(), "generate".to_owned()]),
                ..approved.clone()
            },
            FixedProgramContinuationBinding {
                classification: ProgramSubcommandClass::Read,
                ..approved.clone()
            },
            FixedProgramContinuationBinding {
                timeout_secs: approved.timeout_secs + 1,
                ..approved.clone()
            },
        ] {
            let err = verify_fixed_program_continuation_binding(&approved, &drift)
                .expect_err("binding drift must be rejected")
                .to_string();
            assert!(err.contains("program.approval_stale"), "got: {err}");
        }
    }

    #[test]
    fn prepend_args_prepends_and_deduplicates_switch_flags() {
        let dir = tempfile::tempdir().expect("dir");
        let workspace = dir.path().join("ws");
        let bin_dir = dir.path().join("bin");
        let cfg_dir = dir.path().join("cfg");
        std::fs::create_dir_all(&workspace).expect("ws");
        std::fs::create_dir_all(&bin_dir).expect("bin");
        std::fs::create_dir_all(&cfg_dir).expect("cfg");
        let (exe, sha) = write_dummy_exec(&bin_dir);
        let reg = test_registration(&exe, sha, Some(cfg_dir.clone()));

        let input = serde_json::json!({
            "program_id": "anim",
            "argv": ["--json", "pipeline", "status", "--pipeline-id", "pipe_12"]
        })
        .to_string();
        let prepared =
            prepare_fixed_program(&reg, &registry_digest(), &input, build_context(&workspace))
                .expect("prepared");
        let argv = prepared.exec.argv();
        assert_eq!(
            &argv[1..],
            &[
                "--json",
                "--non-interactive",
                "pipeline",
                "status",
                "--pipeline-id",
                "pipe_12"
            ]
        );
        assert_eq!(
            prepared.plan.environment_values().get("ANIM_CONFIG_DIR"),
            Some(&normalize_native_display_path(&cfg_dir))
        );
    }

    #[test]
    fn config_dir_inside_workspace_and_executable_tamper_are_rejected() {
        let dir = tempfile::tempdir().expect("dir");
        let workspace = dir.path().join("ws");
        let bin_dir = dir.path().join("bin");
        let inside_cfg = workspace.join(".anim-cfg");
        std::fs::create_dir_all(&inside_cfg).expect("inside cfg");
        std::fs::create_dir_all(&bin_dir).expect("bin");
        let (exe, sha) = write_dummy_exec(&bin_dir);
        let reg_inside = test_registration(&exe, sha.clone(), Some(inside_cfg));

        let input = serde_json::json!({
            "program_id": "anim",
            "argv": ["doctor"]
        })
        .to_string();
        let err_cfg = prepare_fixed_program(
            &reg_inside,
            &registry_digest(),
            &input,
            build_context(&workspace),
        )
        .err()
        .expect("config inside workspace")
        .to_string();
        assert!(
            err_cfg.contains("program.config_dir_in_workspace"),
            "got: {err_cfg}"
        );

        let outside_cfg = dir.path().join("cfg");
        std::fs::create_dir_all(&outside_cfg).expect("outside cfg");
        let reg_ok = test_registration(&exe, sha, Some(outside_cfg));
        std::fs::write(&exe, b"tampered-binary").expect("tamper");
        let err_sha =
            prepare_fixed_program(&reg_ok, &registry_digest(), &input, build_context(&workspace))
                .err()
                .expect("tampered executable")
                .to_string();
        assert!(
            err_sha.contains("program.executable_changed"),
            "got: {err_sha}"
        );
    }

    #[test]
    fn read_session_grant_allows_only_read_and_process_execute_and_covers_second_read_subcommand() {
        let dir = tempfile::tempdir().expect("dir");
        let workspace = dir.path().join("ws");
        let bin_dir = dir.path().join("bin");
        let cfg_dir = dir.path().join("cfg");
        std::fs::create_dir_all(&workspace).expect("ws");
        std::fs::create_dir_all(&bin_dir).expect("bin");
        std::fs::create_dir_all(&cfg_dir).expect("cfg");
        let (exe, sha) = write_dummy_exec(&bin_dir);
        let reg = test_registration(&exe, sha, Some(cfg_dir));
        let now = OffsetDateTime::now_utc();
        let mut ctx = build_context(&workspace);
        ctx.now = now;

        let first = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &serde_json::json!({"program_id": "anim", "argv": ["doctor"], "timeout_secs": 15})
                .to_string(),
            ctx.clone(),
        )
        .expect("first prepared");
        let candidate = first.reusable_candidate.expect("candidate");
        assert_eq!(candidate.scope(), ApprovalScope::Session);
        let req = candidate.coverage_request();
        assert_eq!(req.allowed_tool_family, "native.program.run:anim:read");
        assert_eq!(
            req.risk_classes,
            BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute])
        );
        assert!(!req.brokered_writeback);

        let second = prepare_fixed_program(
            &reg,
            &registry_digest(),
            &serde_json::json!({"program_id": "anim", "argv": ["project", "show", "--id", "p1"]})
                .to_string(),
            ctx,
        )
        .expect("second prepared");
        let coverage = second.reusable_coverage.expect("coverage");
        assert_eq!(
            candidate.covers(&coverage, now, false),
            GrantCoverage::Covered
        );
    }

    #[test]
    fn redact_fixed_program_argv_scrubs_flag_values_bearer_url_and_sk_tokens() {
        let argv = vec![
            "--json".to_owned(),
            "shot".to_owned(),
            "generate".to_owned(),
            "--project".to_owned(),
            "qinxin-ep01".to_owned(),
            "--idempotency-key".to_owned(),
            "idem_0123456789abcdef".to_owned(),
            "--token".to_owned(),
            "tok_secret_value_1234".to_owned(),
            "--api-key=plain_api_secret_xyz".to_owned(),
            "--note=Authorization: Bearer bearer_secret_5678".to_owned(),
            "https://alice:topsecret_pass@api.example.com/v1/render".to_owned(),
            "sk-live-secret-9876543210".to_owned(),
            "ghp_0123456789abcdef0123".to_owned(),
            "xoxb-1234567890-abcdef".to_owned(),
        ];

        let redacted = redact_fixed_program_argv_for_display(&argv, Some("idem_0..."));
        let joined = redacted.join(" ");

        assert_eq!(redacted[3], "--project");
        assert_eq!(redacted[4], "qinxin-ep01");
        assert_eq!(redacted[5], "--idempotency-key");
        assert_eq!(redacted[6], "idem_0...");
        assert_eq!(redacted[7], "--token");
        assert_eq!(redacted[8], "[REDACTED]");
        assert_eq!(redacted[9], "--api-key=[REDACTED]");
        assert!(!joined.contains("tok_secret_value_1234"), "got: {joined}");
        assert!(!joined.contains("plain_api_secret_xyz"), "got: {joined}");
        assert!(!joined.contains("bearer_secret_5678"), "got: {joined}");
        assert!(!joined.contains("topsecret_pass"), "got: {joined}");
        assert!(!joined.contains("sk-live-secret-9876543210"), "got: {joined}");
        assert!(!joined.contains("ghp_0123456789abcdef0123"), "got: {joined}");
        assert!(!joined.contains("xoxb-1234567890-abcdef"), "got: {joined}");
        assert!(joined.contains("https://[REDACTED]@api.example.com/v1/render"), "got: {joined}");
    }

    #[test]
    fn resolve_write_lock_key_extracts_unique_safe_key_and_falls_back_to_global() {
        let mut registration: ProgramRegistration = serde_json::from_value(serde_json::json!({
            "id": "cli",
            "display_name": "CLI",
            "executable": "/bin/cli",
            "executable_sha256": format!("sha256:{}", "a".repeat(64)),
            "cwd_relative": ".",
            "allowed_origins": ["local_interactive"],
            "timeout_secs": 30,
            "max_output_bytes": 4096,
            "max_stdin_bytes": 0,
            "max_file_size_bytes": 4096,
            "subcommands": { "run": "write" },
            "write_lock_scope": "arg_key",
            "write_lock_arg_flags": ["--item-id"]
        }))
        .expect("registration");
        let argv = |items: &[&str]| {
            items
                .iter()
                .map(|item| (*item).to_owned())
                .collect::<Vec<String>>()
        };
        assert_eq!(
            resolve_write_lock_key(
                &registration,
                &argv(&["run", "--item-id", "item_1"])
            ),
            "item_1"
        );
        assert_eq!(
            resolve_write_lock_key(&registration, &argv(&["run", "--item-id=item_2"])),
            "item_2"
        );
        assert_eq!(
            resolve_write_lock_key(&registration, &argv(&["run"])),
            "*",
            "a missing resource flag must fail closed to the global lock"
        );
        assert_eq!(
            resolve_write_lock_key(&registration, &argv(&["run", "--item-id"])),
            "*",
            "a missing flag value must fail closed"
        );
        assert_eq!(
            resolve_write_lock_key(
                &registration,
                &argv(&["run", "--item-id", "item_1", "--item-id", "item_2"])
            ),
            "*",
            "repeated resource flags are ambiguous and must fail closed"
        );
        assert_eq!(
            resolve_write_lock_key(
                &registration,
                &argv(&["run", "--item-id", "bad key"])
            ),
            "*",
            "unsafe resource keys must fail closed"
        );
        assert_eq!(
            resolve_write_lock_key(
                &registration,
                &argv(&["run", "--", "--item-id", "item_3"])
            ),
            "*",
            "flags after '--' are positional and must not unlock scoped writes"
        );
        registration.write_lock_scope = ProgramWriteLockScope::Program;
        assert_eq!(
            resolve_write_lock_key(
                &registration,
                &argv(&["run", "--item-id", "item_1"])
            ),
            "*",
            "program scope always uses the global exclusive lock"
        );
    }

    #[test]
    fn trace_env_injects_intent_action_run_session_recovery_without_leaking_secrets() {
        let (_dir, workspace, mut registration) = write_admission_fixture();
        registration.trace_env = zen_agent_domain::ProgramTraceEnvSpec {
            intent_id: Some("ZEN_INTENT_ID".to_owned()),
            action_id: Some("ZEN_ACTION_ID".to_owned()),
            run_id: Some("ZEN_RUN_ID".to_owned()),
            session_id: Some("ZEN_SESSION_ID".to_owned()),
            recovery_of: Some("ZEN_RECOVERY_OF".to_owned()),
        };
        let mut context = build_context(&workspace);
        context.intent_id_override = Some("intent_resolved".to_owned());
        context.recovery_of = Some("run_prior_123".to_owned());
        let prepared = prepare_fixed_program(
            &registration,
            &registry_digest(),
            &serde_json::json!({
                "program_id": "anim",
                "argv": ["shot", "generate"]
            })
            .to_string(),
            context,
        )
        .expect("prepare trace env");
        let env = prepared.plan.environment_values();
        assert_eq!(
            env.get("ZEN_INTENT_ID").map(String::as_str),
            Some("intent_resolved")
        );
        let run_id = env.get("ZEN_RUN_ID").expect("injected run id");
        assert!(run_id.starts_with("run_"), "run id must use the run_ prefix: {run_id}");
        assert_eq!(
            env.get("ZEN_SESSION_ID").map(String::as_str),
            Some("11111111-1111-4111-8111-111111111111")
        );
        assert_eq!(
            env.get("ZEN_RECOVERY_OF").map(String::as_str),
            Some("run_prior_123")
        );
        let expected_action_id = crate::app::action_link::derive_action_id(
            zen_agent_domain::DEFAULT_ACTION_ID_DOMAIN,
            "intent_resolved",
            prepared.plan.normalized_action_digest().as_str(),
        );
        assert_eq!(
            env.get("ZEN_ACTION_ID"),
            Some(&expected_action_id),
            "trace action id must derive from the generic action-link domain + intent + fingerprint"
        );
        assert!(
            !env.contains_key("ANIMATION_CLI_TOKEN"),
            "secret_env variable names must never be injected into environment_values"
        );
        assert!(
            !env.values().any(|value| value.contains("animation.token")),
            "secret_env references must never leak into environment_values"
        );
    }

    #[test]
    fn programmatic_trace_env_target_collision_fails_closed() {
        let (_dir, workspace, mut registration) = write_admission_fixture();
        registration.trace_env = zen_agent_domain::ProgramTraceEnvSpec {
            intent_id: Some("ZEN_DUPLICATE".to_owned()),
            action_id: Some("ZEN_DUPLICATE".to_owned()),
            run_id: None,
            session_id: None,
            recovery_of: None,
        };
        let error = prepare_fixed_program(
            &registration,
            &registry_digest(),
            &serde_json::json!({
                "program_id": "anim",
                "argv": ["shot", "generate"]
            })
            .to_string(),
            build_context(&workspace),
        )
        .expect_err("duplicate injected env names must fail closed");
        assert!(
            error.to_string().contains("program.env_invalid"),
            "unexpected error: {error}"
        );
    }
}
