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
use zen_agent_adapters::{inspect_native_resource_identity, normalize_native_display_path};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendKind, EnvironmentPolicy,
    ExecutionIdentity, ExecutionMode, ExecutionOrigin, GrantCoverageRequest, GrantScope,
    GrantScopeInput, MountAccess, MountRule, NetworkMode, ProcessOperationKind, ProcessPolicy,
    ProgramRegistration, ProgramSubcommandClass, ResourceBinding, ResourceLimits, RiskAssessment,
    RiskClass, SandboxAttestation, SandboxExecRequest, SandboxExecutionPlan,
    SandboxExecutionPlanInput, SandboxRequestIdentity, SecurityDigest,
};

pub(crate) const FIXED_PROGRAM_TOOL_NAME: &str = "native.program.run";
pub(crate) const FIXED_PROGRAM_POLICY_REVISION: &str = "v0.30.0-fixed-program-readonly-v1";
const MAX_MODEL_ARGV_COUNT: usize = 64;
const MAX_SINGLE_ARG_BYTES: usize = 1024;
const MAX_TOTAL_MODEL_ARGV_BYTES: usize = 8192;
const MAX_DISPLAY_COMMAND_BYTES: usize = 256;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FixedProgramInput {
    pub program_id: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub stdin: Option<String>,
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
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedFixedProgram {
    pub plan: Arc<SandboxExecutionPlan>,
    pub exec: SandboxExecRequest,
    pub subcommand: String,
    pub classification: ProgramSubcommandClass,
    pub reusable_candidate: Option<GrantScope>,
    pub reusable_coverage: Option<GrantCoverageRequest>,
}

pub(crate) fn fixed_program_scoped_tool_name(
    program_id: &str,
    classification: ProgramSubcommandClass,
) -> String {
    format!("native.program.run:{program_id}:{}", classification.as_str())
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
    if classification == ProgramSubcommandClass::Write {
        bail!("program.write_disabled");
    }

    let exec_display = normalize_native_display_path(&exec_canonical);
    let final_argv = build_final_argv(&exec_display, &program.prepend_args, &input.argv)?;
    let (environment, environment_values) = build_environment(program)?;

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
    let mounts = vec![MountRule::new(
        workspace_binding.clone(),
        "/workspace",
        MountAccess::ReadOnly,
        None,
        None,
    )?];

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
    let normalized_action_digest = digest_join(&[
        "zen-agent/fixed-program-action/v1",
        &program.id,
        &subcommand,
        &serde_json::to_string(&final_argv)?,
    ])?;
    let risk_classes = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);

    let read_session_grant_allowed =
        program.read_session_grant_allowed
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
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: FIXED_PROGRAM_POLICY_REVISION.to_owned(),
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
        risk: RiskAssessment::new(risk_classes.clone(), ["sandbox.fixed_program.read"])?,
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
                policy_revision: FIXED_PROGRAM_POLICY_REVISION.to_owned(),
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
            policy_revision: FIXED_PROGRAM_POLICY_REVISION.to_owned(),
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
    })
}

fn validate_model_argv(argv: &[String]) -> Result<()> {
    ensure!(
        !argv.is_empty() && argv.len() <= MAX_MODEL_ARGV_COUNT,
        "program.argv_invalid"
    );
    let mut total_bytes = 0usize;
    for arg in argv {
        ensure!(
            !arg.is_empty()
                && arg.len() <= MAX_SINGLE_ARG_BYTES
                && !arg.chars().any(char::is_control),
            "program.argv_invalid"
        );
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

fn scan_denied_flags(denied_flags: &[String], argv: &[String]) -> Result<()> {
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

    ensure!(final_argv.len() <= 128, "program.argv_invalid");
    Ok(final_argv)
}

fn build_environment(
    program: &ProgramRegistration,
) -> Result<(EnvironmentPolicy, BTreeMap<String, String>)> {
    let mut non_secret_names: Vec<String> = program.env.keys().cloned().collect();
    non_secret_names.extend(program.pass_env_allowlist.iter().cloned());
    let secret_names: Vec<String> = program.secret_env.keys().cloned().collect();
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
        program.max_output_bytes,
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
        }
    }

    fn registry_digest() -> SecurityDigest {
        SecurityDigest::parse(
            "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        )
        .expect("digest")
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
    fn write_subcommand_is_disabled_in_v0300() {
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
            "argv": ["shot", "generate", "--shot-id", "s1"]
        })
        .to_string();
        let err = prepare_fixed_program(&reg, &registry_digest(), &input, build_context(&workspace))
            .err()
            .expect("write disabled")
            .to_string();
        assert!(err.contains("program.write_disabled"), "got: {err}");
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
}
