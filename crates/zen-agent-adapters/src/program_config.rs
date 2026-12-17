//! Declarative `programs.toml` parser and fail-closed validation matrix.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::net::Ipv6Addr;
use std::path::Path;
use std::str::FromStr;

use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ExecutionOrigin, PreConfirmLinkSpec, ProgramAsyncWakeupMode, ProgramContractSpec,
    ProgramEnvelopeMode, ProgramOutcome, ProgramRegistration, ProgramRegistryDiagnostic,
    ProgramRegistrySnapshot, ProgramSubcommandClass, ProgramTraceEnvSpec, ProgramWriteLockScope,
    SecurityDigest, DEFAULT_MAX_AUTO_RESUME_PER_SESSION, DEFAULT_MAX_CONCURRENT_WRITES,
    MAX_AUTO_RESUME_PER_SESSION, MAX_CONCURRENT_WRITES,
};
use zen_agent_ports::ProgramRegistryPort;

#[cfg(feature = "core-runtime")]
use crate::NativeLocalSandboxConfig;

const MAX_PROGRAMS_TOML_BYTES: u64 = 1024 * 1024;
const MIN_TIMEOUT_SECS: u64 = 1;
const MAX_TIMEOUT_SECS: u64 = 1800;
const MIN_OUTPUT_BYTES: u64 = 1024;
const MAX_OUTPUT_BYTES: u64 = 1_048_576;
const MIN_INLINE_OUTPUT_BUDGET_BYTES: u64 = 1024;
const MAX_INLINE_OUTPUT_BUDGET_BYTES: u64 = 1_048_576;
const MAX_OFFLOAD_OUTPUT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_STDIN_BYTES: u64 = 1_048_576;
const DEFAULT_FILE_SIZE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_FILE_SIZE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_PREPEND_ARGS: usize = 16;
const MAX_PREPEND_ARG_BYTES: usize = 256;
const MAX_ENV_VALUE_BYTES: usize = 4096;
const MAX_RECOVERY_SUBCOMMANDS: usize = 16;
const MAX_LINK_FIELDS: usize = 32;
const MAX_LINK_SCHEMA_VERSION_BYTES: usize = 128;
const MAX_LINK_FIELD_NAME_BYTES: usize = 64;
const MAX_LINK_FIELD_POINTER_BYTES: usize = 256;

const MANDATORY_DENIED_FLAGS: &[&str] = &[
    "--endpoint",
    "--actor",
    "--context",
    "--config-dir",
    "--token",
    "--allow-insecure",
    "--insecure",
    "--api-key",
    "--password",
];

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// Host runtime resource ceilings used to validate declarative `programs.toml` entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramRegistryLimits {
    pub max_timeout_secs: u64,
    pub max_output_bytes: u64,
    pub max_stdin_bytes: u64,
}

impl Default for ProgramRegistryLimits {
    fn default() -> Self {
        Self {
            max_timeout_secs: 120,
            max_output_bytes: MAX_OUTPUT_BYTES,
            max_stdin_bytes: MAX_STDIN_BYTES,
        }
    }
}

#[cfg(feature = "core-runtime")]
impl From<&NativeLocalSandboxConfig> for ProgramRegistryLimits {
    fn from(config: &NativeLocalSandboxConfig) -> Self {
        Self {
            max_timeout_secs: config.timeout.as_secs().max(1),
            max_output_bytes: config.max_output_bytes,
            max_stdin_bytes: config.max_input_bytes,
        }
    }
}

/// In-memory [`ProgramRegistryPort`] backed by an immutable [`ProgramRegistrySnapshot`].
#[derive(Debug, Clone)]
pub struct InMemoryProgramRegistry {
    snapshot: ProgramRegistrySnapshot,
}

impl InMemoryProgramRegistry {
    pub fn new(snapshot: ProgramRegistrySnapshot) -> Self {
        Self { snapshot }
    }

    pub fn empty() -> Self {
        Self {
            snapshot: empty_snapshot(Vec::new()),
        }
    }
}

#[async_trait]
impl ProgramRegistryPort for InMemoryProgramRegistry {
    async fn snapshot(&self) -> Result<ProgramRegistrySnapshot> {
        Ok(self.snapshot.clone())
    }

    async fn get_program(&self, program_id: &str) -> Result<Option<ProgramRegistration>> {
        Ok(self.snapshot.programs.get(program_id).cloned())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgramsTomlFile {
    #[serde(default)]
    programs: BTreeMap<String, RawProgramEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProgramEntry {
    #[serde(default)]
    display_name: Option<String>,
    executable: String,
    executable_sha256: String,
    #[serde(default = "default_cwd_relative")]
    cwd_relative: String,
    #[serde(default = "default_allowed_origins")]
    allowed_origins: Vec<String>,
    #[serde(default)]
    config_dir: Option<String>,
    #[serde(default = "default_timeout_secs")]
    timeout_secs: u64,
    #[serde(default = "default_max_output_bytes")]
    max_output_bytes: u64,
    #[serde(default = "default_max_stdin_bytes")]
    max_stdin_bytes: u64,
    #[serde(default = "default_file_size_bytes")]
    max_file_size_bytes: u64,
    #[serde(default)]
    prepend_args: Vec<String>,
    #[serde(default)]
    denied_flags: Vec<String>,
    #[serde(default)]
    pass_env_allowlist: Vec<String>,
    #[serde(default)]
    network: Vec<String>,
    #[serde(default = "default_read_session_grant_allowed")]
    read_session_grant_allowed: bool,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    secret_env: BTreeMap<String, String>,
    #[serde(default)]
    subcommands: BTreeMap<String, String>,
    #[serde(default)]
    contract: RawContractSpec,
    #[serde(default)]
    exit_codes: BTreeMap<String, String>,
    // v0.30.1 fields: validated below and bound into the registry digest
    #[serde(default)]
    reconcile_subcommand: Option<String>,
    #[serde(default)]
    recovery_subcommands: Option<Vec<String>>,
    #[serde(default)]
    supports_idempotency_key: Option<bool>,
    #[serde(default)]
    link_schema_version: Option<String>,
    #[serde(default)]
    link_fields: BTreeMap<String, String>,
    // v0.30.2 fields: validated below and bound into the registry digest
    #[serde(default)]
    async_allowed: Option<bool>,
    #[serde(default)]
    default_wait_secs: Option<u64>,
    #[serde(default)]
    offload_large_output: Option<bool>,
    #[serde(default)]
    output_inline_budget_bytes: Option<u64>,
    #[serde(default)]
    program_output_offload_max_bytes: Option<u64>,
    #[serde(default)]
    trusted_session_eligible: Option<bool>,
    // v0.30.4 fields: validated below and bound into the registry digest
    #[serde(default)]
    async_wakeup: Option<String>,
    #[serde(default)]
    max_auto_resume_per_session: Option<u32>,
    #[serde(default)]
    write_lock_scope: Option<String>,
    #[serde(default)]
    write_lock_arg_flags: Vec<String>,
    #[serde(default)]
    max_concurrent_writes: Option<u32>,
    // v0.30.4 declarative trace env and pre-confirm link configuration
    #[serde(default)]
    trace_env: BTreeMap<String, String>,
    #[serde(default)]
    pre_confirm_link: Option<RawPreConfirmLinkSpec>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPreConfirmLinkSpec {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    schema_version: Option<String>,
    #[serde(default)]
    run_selector_env: Option<String>,
    #[serde(default)]
    pending_dir: Option<String>,
    #[serde(default)]
    active_dir: Option<String>,
    #[serde(default)]
    action_id_domain: Option<String>,
    #[serde(default)]
    context_file: Option<String>,
    #[serde(default)]
    string_env_fields: BTreeMap<String, String>,
    #[serde(default)]
    u64_env_fields: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawContractSpec {
    #[serde(default = "default_envelope_mode")]
    envelope_mode: String,
    #[serde(default)]
    schema_version_pointer: Option<String>,
    #[serde(default)]
    expected_schema_prefix: Option<String>,
    #[serde(default)]
    expected_schema_version: Option<String>,
    #[serde(default)]
    status_pointer: Option<String>,
    #[serde(default)]
    data_pointer: Option<String>,
    #[serde(default)]
    blocker_pointer: Option<String>,
    #[serde(default)]
    error_pointer: Option<String>,
    #[serde(default)]
    next_actions_pointer: Option<String>,
    #[serde(default)]
    unresolved_count_pointer: Option<String>,
    #[serde(default)]
    blocker_code_pointer: Option<String>,
    #[serde(default)]
    stop_blocker_codes: Vec<String>,
}

fn default_cwd_relative() -> String {
    ".".to_owned()
}
fn default_allowed_origins() -> Vec<String> {
    vec!["local_interactive".to_owned(), "acp".to_owned()]
}
const fn default_timeout_secs() -> u64 {
    120
}
const fn default_max_output_bytes() -> u64 {
    262_144
}
const fn default_max_stdin_bytes() -> u64 {
    65_536
}
const fn default_file_size_bytes() -> u64 {
    DEFAULT_FILE_SIZE_BYTES
}
const fn default_read_session_grant_allowed() -> bool {
    true
}
fn default_envelope_mode() -> String {
    "raw".to_owned()
}

/// Loads `programs.toml` from disk, returning an empty registry if absent and
/// failing closed across the entire registry on any parse or validation error.
pub fn load_program_registry_from_toml(
    path: &Path,
    limits: ProgramRegistryLimits,
) -> Result<ProgramRegistrySnapshot> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok(empty_snapshot(Vec::new()));
        }
        Err(err) => {
            return Ok(empty_snapshot(vec![ProgramRegistryDiagnostic {
                program_id: None,
                reason_code: "program.config.parse_error".to_owned(),
                message: format!("failed to stat programs.toml: {err}"),
            }]));
        }
    };
    if is_symlink_or_reparse(&meta) || !meta.is_file() || meta.len() > MAX_PROGRAMS_TOML_BYTES {
        return Ok(empty_snapshot(vec![ProgramRegistryDiagnostic {
            program_id: None,
            reason_code: "program.config.parse_error".to_owned(),
            message: "programs.toml must be a regular non-symlink file within 1 MiB".to_owned(),
        }]));
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) => {
            return Ok(empty_snapshot(vec![ProgramRegistryDiagnostic {
                program_id: None,
                reason_code: "program.config.parse_error".to_owned(),
                message: format!("failed to open programs.toml: {err}"),
            }]));
        }
    };
    let Ok(opened_meta) = file.metadata() else {
        return Ok(empty_snapshot(vec![ProgramRegistryDiagnostic {
            program_id: None,
            reason_code: "program.config.parse_error".to_owned(),
            message: "failed to stat opened programs.toml".to_owned(),
        }]));
    };
    if is_symlink_or_reparse(&opened_meta) || !opened_meta.is_file() {
        return Ok(empty_snapshot(vec![ProgramRegistryDiagnostic {
            program_id: None,
            reason_code: "program.config.parse_error".to_owned(),
            message: "programs.toml must be a regular non-symlink file".to_owned(),
        }]));
    }
    let mut raw_bytes = Vec::new();
    if let Err(err) = file
        .take(MAX_PROGRAMS_TOML_BYTES + 1)
        .read_to_end(&mut raw_bytes)
    {
        return Ok(empty_snapshot(vec![ProgramRegistryDiagnostic {
            program_id: None,
            reason_code: "program.config.parse_error".to_owned(),
            message: format!("failed to read programs.toml: {err}"),
        }]));
    }
    if raw_bytes.len() as u64 > MAX_PROGRAMS_TOML_BYTES {
        return Ok(empty_snapshot(vec![ProgramRegistryDiagnostic {
            program_id: None,
            reason_code: "program.config.parse_error".to_owned(),
            message: "programs.toml exceeds 1 MiB size ceiling".to_owned(),
        }]));
    }
    let raw = match String::from_utf8(raw_bytes) {
        Ok(raw) => raw,
        Err(err) => {
            return Ok(empty_snapshot(vec![ProgramRegistryDiagnostic {
                program_id: None,
                reason_code: "program.config.parse_error".to_owned(),
                message: format!("programs.toml must be valid UTF-8: {err}"),
            }]));
        }
    };
    Ok(parse_program_registry_toml(&raw, limits))
}

/// Parses and validates `programs.toml` text against the fail-closed validation matrix.
pub fn parse_program_registry_toml(
    raw_toml: &str,
    limits: ProgramRegistryLimits,
) -> ProgramRegistrySnapshot {
    let parsed: ProgramsTomlFile = match toml::from_str(raw_toml) {
        Ok(parsed) => parsed,
        Err(err) => {
            return empty_snapshot(vec![ProgramRegistryDiagnostic {
                program_id: None,
                reason_code: "program.config.parse_error".to_owned(),
                message: format!("invalid programs.toml syntax or unknown field: {err}"),
            }]);
        }
    };

    let mut programs = BTreeMap::new();
    let mut diagnostics = Vec::new();
    for (id, entry) in parsed.programs {
        match validate_program_entry(&id, entry, limits) {
            Ok(registration) => {
                programs.insert(id, registration);
            }
            Err(diag) => {
                diagnostics.push(diag);
            }
        }
    }

    if !diagnostics.is_empty() {
        return empty_snapshot(diagnostics);
    }

    match compute_registry_digest(&programs) {
        Ok(registry_digest) => ProgramRegistrySnapshot {
            registry_digest,
            programs,
            diagnostics,
        },
        Err(err) => empty_snapshot(vec![ProgramRegistryDiagnostic {
            program_id: None,
            reason_code: "program.config.parse_error".to_owned(),
            message: format!("failed to compute registry digest: {err}"),
        }]),
    }
}

fn validate_program_entry(
    id: &str,
    entry: RawProgramEntry,
    limits: ProgramRegistryLimits,
) -> std::result::Result<ProgramRegistration, ProgramRegistryDiagnostic> {
    let fail = |code: &str, msg: &str| ProgramRegistryDiagnostic {
        program_id: Some(id.to_owned()),
        reason_code: code.to_owned(),
        message: msg.to_owned(),
    };

    if !is_valid_program_id(id) {
        return Err(fail(
            "program.config.id_invalid",
            "program id must match ^[a-z0-9_-]{1,64}$",
        ));
    }

    let display_name = match entry.display_name {
        Some(name) => {
            if name.is_empty()
                || name.len() > 128
                || name.trim() != name
                || name.chars().any(char::is_control)
            {
                return Err(fail(
                    "program.config.id_invalid",
                    "display_name must be trimmed, control-free, and 1..=128 bytes",
                ));
            }
            name
        }
        None => id.to_owned(),
    };

    let exec_path = Path::new(&entry.executable);
    if entry.executable.is_empty()
        || entry.executable.chars().any(char::is_control)
        || !exec_path.is_absolute()
    {
        return Err(fail(
            "program.config.executable_invalid",
            "executable must be a valid absolute path",
        ));
    }
    let exec_meta = std::fs::symlink_metadata(exec_path).map_err(|err| {
        fail(
            "program.config.executable_invalid",
            &format!("executable is unreadable: {err}"),
        )
    })?;
    if is_symlink_or_reparse(&exec_meta) || !exec_meta.is_file() {
        return Err(fail(
            "program.config.executable_invalid",
            "executable must be a regular non-symlink file",
        ));
    }
    let exec_canonical = std::fs::canonicalize(exec_path).map_err(|err| {
        fail(
            "program.config.executable_invalid",
            &format!("executable cannot be canonicalized: {err}"),
        )
    })?;
    let normalized_executable = canonical_program_path(&exec_canonical).ok_or_else(|| {
        fail(
            "program.config.executable_invalid",
            "executable canonical path cannot be represented as a fixed-program path",
        )
    })?;

    let declared_sha = SecurityDigest::parse(entry.executable_sha256.clone()).map_err(|_| {
        fail(
            "program.config.executable_digest_invalid",
            "executable_sha256 must use sha256:<64hex> format",
        )
    })?;
    let actual_sha = sha256_file_digest(&exec_canonical).map_err(|err| {
        fail(
            "program.config.executable_digest_invalid",
            &format!("failed to hash executable: {err}"),
        )
    })?;
    if actual_sha != declared_sha {
        return Err(fail(
            "program.config.executable_digest_invalid",
            "executable SHA-256 digest does not match file on disk",
        ));
    }

    if !is_valid_cwd_relative(&entry.cwd_relative) {
        return Err(fail(
            "program.config.cwd_invalid",
            "cwd_relative must be relative, forward-slash normalized, and contain no '..'",
        ));
    }

    if entry.allowed_origins.is_empty() {
        return Err(fail(
            "program.config.origin_invalid",
            "allowed_origins must include at least one allowed local origin",
        ));
    }
    let mut allowed_origins = Vec::new();
    for origin_raw in &entry.allowed_origins {
        let origin = match ExecutionOrigin::parse_canonical(origin_raw) {
            Ok(origin @ (ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp)) => origin,
            _ => {
                return Err(fail(
                    "program.config.origin_invalid",
                    "allowed_origins may only contain 'local_interactive' and 'acp'",
                ));
            }
        };
        if !allowed_origins.contains(&origin) {
            allowed_origins.push(origin);
        }
    }

    let validated_config_dir = match entry.config_dir {
        Some(dir) => {
            if dir.is_empty()
                || dir.trim() != dir
                || dir.chars().any(char::is_control)
                || !Path::new(&dir).is_absolute()
            {
                return Err(fail(
                    "program.config.config_dir_invalid",
                    "config_dir must be a trimmed absolute path",
                ));
            }
            let dir_meta = std::fs::symlink_metadata(&dir).map_err(|_| {
                fail(
                    "program.config.config_dir_invalid",
                    "config_dir does not exist",
                )
            })?;
            if is_symlink_or_reparse(&dir_meta) || !dir_meta.is_dir() {
                return Err(fail(
                    "program.config.config_dir_invalid",
                    "config_dir must be an existing non-symlink directory",
                ));
            }
            let dir_canon = std::fs::canonicalize(&dir).map_err(|_| {
                fail(
                    "program.config.config_dir_invalid",
                    "config_dir cannot be canonicalized",
                )
            })?;
            Some(canonical_program_path(&dir_canon).ok_or_else(|| {
                fail(
                    "program.config.config_dir_invalid",
                    "config_dir canonical path cannot be represented as a fixed-program path",
                )
            })?)
        }
        None => None,
    };

    if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&entry.timeout_secs)
        || entry.timeout_secs > limits.max_timeout_secs
    {
        return Err(fail(
            "program.config.timeout_invalid",
            "timeout_secs is zero or exceeds host ceiling",
        ));
    }
    if !(MIN_OUTPUT_BYTES..=MAX_OUTPUT_BYTES).contains(&entry.max_output_bytes)
        || entry.max_output_bytes > limits.max_output_bytes
    {
        return Err(fail(
            "program.config.output_limit_invalid",
            "max_output_bytes is outside 1024..=1MiB or host ceiling",
        ));
    }
    if entry.max_stdin_bytes > MAX_STDIN_BYTES || entry.max_stdin_bytes > limits.max_stdin_bytes {
        return Err(fail(
            "program.config.stdin_limit_invalid",
            "max_stdin_bytes exceeds 1MiB or host ceiling",
        ));
    }
    if entry.max_file_size_bytes < entry.max_output_bytes
        || entry.max_file_size_bytes > MAX_FILE_SIZE_BYTES
    {
        return Err(fail(
            "program.config.file_size_limit_invalid",
            "max_file_size_bytes must be within max_output_bytes..=2GiB",
        ));
    }

    // v0.30.2 async wait budget: only meaningful for async-enabled programs and
    // always bounded by the program's own wall-clock timeout.
    let async_allowed = entry.async_allowed.unwrap_or(false);
    let default_wait_secs = entry.default_wait_secs;
    if let Some(wait_secs) = default_wait_secs {
        if !async_allowed {
            return Err(fail(
                "program.config.async_wait_invalid",
                "default_wait_secs requires async_allowed = true",
            ));
        }
        if wait_secs == 0 || wait_secs > entry.timeout_secs {
            return Err(fail(
                "program.config.async_wait_invalid",
                "default_wait_secs must be within 1..=timeout_secs",
            ));
        }
    }

    for flag in &entry.denied_flags {
        if flag.is_empty()
            || flag.len() > 128
            || flag.trim() != flag
            || flag.chars().any(char::is_control)
            || flag.contains('=')
        {
            return Err(fail(
                "program.config.denied_flags_incomplete",
                "denied_flags entries must be trimmed, control-free flag names",
            ));
        }
    }
    for mandatory in MANDATORY_DENIED_FLAGS {
        if !entry.denied_flags.iter().any(|flag| flag == mandatory) {
            return Err(fail(
                "program.config.denied_flags_incomplete",
                &format!("denied_flags is missing mandatory flag {mandatory}"),
            ));
        }
    }

    // v0.30.4 async push wakeup mode and per-session auto-resume budget.
    let async_wakeup = match entry.async_wakeup.as_deref() {
        None | Some("notify_only") => ProgramAsyncWakeupMode::NotifyOnly,
        Some("auto_resume") => ProgramAsyncWakeupMode::AutoResume,
        Some(_) => {
            return Err(fail(
                "program.config.wakeup_invalid",
                "async_wakeup must be 'notify_only' or 'auto_resume'",
            ));
        }
    };
    let max_auto_resume_per_session = entry
        .max_auto_resume_per_session
        .unwrap_or(DEFAULT_MAX_AUTO_RESUME_PER_SESSION);
    if !(1..=MAX_AUTO_RESUME_PER_SESSION).contains(&max_auto_resume_per_session) {
        return Err(fail(
            "program.config.wakeup_invalid",
            "max_auto_resume_per_session must be within 1..=16",
        ));
    }
    if async_wakeup == ProgramAsyncWakeupMode::AutoResume && !async_allowed {
        return Err(fail(
            "program.config.wakeup_invalid",
            "async_wakeup = 'auto_resume' requires async_allowed = true",
        ));
    }

    // v0.30.4 declarative write-lock scope.
    let write_lock_scope = match entry.write_lock_scope.as_deref() {
        None | Some("program") => ProgramWriteLockScope::Program,
        Some("arg_key") => ProgramWriteLockScope::ArgKey,
        Some(_) => {
            return Err(fail(
                "program.config.write_lock_invalid",
                "write_lock_scope must be 'program' or 'arg_key'",
            ));
        }
    };
    let max_concurrent_writes = entry
        .max_concurrent_writes
        .unwrap_or(DEFAULT_MAX_CONCURRENT_WRITES);
    if !(1..=MAX_CONCURRENT_WRITES).contains(&max_concurrent_writes) {
        return Err(fail(
            "program.config.write_lock_invalid",
            "max_concurrent_writes must be within 1..=4",
        ));
    }
    if write_lock_scope == ProgramWriteLockScope::Program && max_concurrent_writes > 1 {
        return Err(fail(
            "program.config.write_lock_invalid",
            "max_concurrent_writes above 1 requires write_lock_scope = 'arg_key'",
        ));
    }
    let mut seen_write_lock_flags = BTreeSet::new();
    for flag in &entry.write_lock_arg_flags {
        if flag.is_empty()
            || flag.len() > 128
            || flag.trim() != flag
            || flag.chars().any(char::is_control)
            || flag.chars().any(char::is_whitespace)
            || flag.contains('=')
            || !flag.starts_with('-')
            || flag == "-"
            || flag == "--"
        {
            return Err(fail(
                "program.config.write_lock_invalid",
                "write_lock_arg_flags entries must be trimmed, control-free flag names starting with '-'",
            ));
        }
        if !seen_write_lock_flags.insert(flag.clone()) {
            return Err(fail(
                "program.config.write_lock_invalid",
                "write_lock_arg_flags contains a duplicate flag",
            ));
        }
        if entry
            .denied_flags
            .iter()
            .any(|denied| flag == denied || flag.starts_with(&format!("{denied}=")))
        {
            return Err(fail(
                "program.config.write_lock_invalid",
                "write_lock_arg_flags contains a denied flag",
            ));
        }
    }
    if write_lock_scope == ProgramWriteLockScope::ArgKey && entry.write_lock_arg_flags.is_empty() {
        return Err(fail(
            "program.config.write_lock_invalid",
            "write_lock_scope = 'arg_key' requires write_lock_arg_flags",
        ));
    }

    // v0.30.2 redacted output offload budgets.
    let output_inline_budget_bytes = entry
        .output_inline_budget_bytes
        .unwrap_or(zen_agent_domain::DEFAULT_PROGRAM_OUTPUT_INLINE_BUDGET_BYTES);
    let program_output_offload_max_bytes = entry
        .program_output_offload_max_bytes
        .unwrap_or(zen_agent_domain::DEFAULT_PROGRAM_OUTPUT_OFFLOAD_MAX_BYTES);
    if !(MIN_INLINE_OUTPUT_BUDGET_BYTES..=MAX_INLINE_OUTPUT_BUDGET_BYTES)
        .contains(&output_inline_budget_bytes)
    {
        return Err(fail(
            "program.config.output_offload_invalid",
            "output_inline_budget_bytes must be within 1KiB..=1MiB",
        ));
    }
    if !(entry.max_output_bytes..=MAX_OFFLOAD_OUTPUT_BYTES)
        .contains(&program_output_offload_max_bytes)
    {
        return Err(fail(
            "program.config.output_offload_invalid",
            "program_output_offload_max_bytes must be within max_output_bytes..=16MiB",
        ));
    }
    if output_inline_budget_bytes > program_output_offload_max_bytes {
        return Err(fail(
            "program.config.output_offload_invalid",
            "output_inline_budget_bytes must not exceed program_output_offload_max_bytes",
        ));
    }

    if entry.prepend_args.len() > MAX_PREPEND_ARGS {
        return Err(fail(
            "program.config.prepend_args_invalid",
            "prepend_args exceeds 16 items",
        ));
    }
    for arg in &entry.prepend_args {
        if arg.is_empty() || arg.len() > MAX_PREPEND_ARG_BYTES || arg.chars().any(char::is_control)
        {
            return Err(fail(
                "program.config.prepend_args_invalid",
                "prepend_args item must be control-free and 1..=256 bytes",
            ));
        }
        if entry
            .denied_flags
            .iter()
            .any(|denied| arg == denied || arg.starts_with(&format!("{denied}=")))
        {
            return Err(fail(
                "program.config.prepend_args_invalid",
                "prepend_args contains a denied flag",
            ));
        }
    }

    let mut env_seen = BTreeSet::new();
    for name in &entry.pass_env_allowlist {
        if !is_valid_env_name(name) || is_sensitive_env_name(name) {
            return Err(fail(
                "program.config.pass_env_invalid",
                "pass_env_allowlist contains an invalid or sensitive environment variable name",
            ));
        }
        if !env_seen.insert(name.clone()) {
            return Err(fail(
                "program.config.pass_env_invalid",
                "duplicate entry in pass_env_allowlist",
            ));
        }
    }

    let mut expanded_env = BTreeMap::new();
    for (name, raw_value) in entry.env {
        if !is_valid_env_name(&name) || is_sensitive_env_name(&name) {
            return Err(fail(
                "program.config.env_name_invalid",
                "env contains an invalid or sensitive environment variable name",
            ));
        }
        if !env_seen.insert(name.clone()) {
            return Err(fail(
                "program.config.env_conflict",
                "environment variable cannot appear in both env and pass_env_allowlist",
            ));
        }
        let value = if raw_value.contains("{config_dir}") {
            let Some(cfg) = validated_config_dir.as_deref() else {
                return Err(fail(
                    "program.config.config_dir_invalid",
                    "env uses {config_dir} placeholder without config_dir configured",
                ));
            };
            raw_value.replace("{config_dir}", cfg)
        } else {
            raw_value
        };
        if value.len() > MAX_ENV_VALUE_BYTES || value.chars().any(char::is_control) {
            return Err(fail(
                "program.config.env_value_invalid",
                "env value must be control-free and <= 4096 bytes",
            ));
        }
        expanded_env.insert(name, value);
    }

    for (name, secret_ref) in &entry.secret_env {
        if !is_valid_env_name(name) || !is_valid_secret_ref(secret_ref) {
            return Err(fail(
                "program.config.secret_ref_invalid",
                "secret_env requires a valid env var name and [a-z0-9._-]{1,128} secret_ref",
            ));
        }
        if !env_seen.insert(name.clone()) {
            return Err(fail(
                "program.config.env_conflict",
                "secret_env variable conflicts with env or pass_env_allowlist",
            ));
        }
    }

    let trace_env = {
        let mut spec = ProgramTraceEnvSpec::default();
        let mut target_seen = BTreeSet::new();
        for (source, target) in entry.trace_env {
            let slot = match source.as_str() {
                "intent_id" => &mut spec.intent_id,
                "action_id" => &mut spec.action_id,
                "run_id" => &mut spec.run_id,
                "session_id" => &mut spec.session_id,
                "recovery_of" => &mut spec.recovery_of,
                _ => {
                    return Err(fail(
                        "program.config.trace_env_invalid",
                        "trace_env source keys must be intent_id, action_id, run_id, session_id, or recovery_of",
                    ));
                }
            };
            if !is_valid_env_name(&target) {
                return Err(fail(
                    "program.config.trace_env_invalid",
                    "trace_env target must match ^[A-Z_][A-Z0-9_]{0,127}$",
                ));
            }
            if !target_seen.insert(target.clone()) {
                return Err(fail(
                    "program.config.trace_env_invalid",
                    "trace_env targets must be unique",
                ));
            }
            if env_seen.contains(&target) {
                return Err(fail(
                    "program.config.env_conflict",
                    "trace_env target conflicts with env, secret_env, or pass_env_allowlist",
                ));
            }
            if is_sensitive_env_name(&target) {
                return Err(fail(
                    "program.config.trace_env_invalid",
                    "trace_env target must not be a sensitive environment variable name",
                ));
            }
            env_seen.insert(target.clone());
            *slot = Some(target);
        }
        spec
    };

    if entry.subcommands.is_empty() {
        return Err(fail(
            "program.config.subcommand_invalid",
            "at least one subcommand must be declared",
        ));
    }
    let mut subcommands = BTreeMap::new();
    for (raw_sub, raw_class) in entry.subcommands {
        if raw_sub.chars().any(char::is_control) {
            return Err(fail(
                "program.config.subcommand_invalid",
                "subcommand key contains control characters",
            ));
        }
        let tokens: Vec<&str> = raw_sub.split_ascii_whitespace().collect();
        if tokens.is_empty() || tokens.iter().any(|tok| tok.starts_with('-')) {
            return Err(fail(
                "program.config.subcommand_invalid",
                "subcommand key must be non-empty non-flag tokens",
            ));
        }
        let normalized = tokens.join(" ");
        if subcommands.contains_key(&normalized) {
            return Err(fail(
                "program.config.subcommand_duplicate",
                "duplicate subcommand after whitespace normalization",
            ));
        }
        let class = match raw_class.as_str() {
            "read" => ProgramSubcommandClass::Read,
            "write" => ProgramSubcommandClass::Write,
            _ => {
                return Err(fail(
                    "program.config.subcommand_invalid",
                    "subcommand classification must be 'read' or 'write'",
                ));
            }
        };
        subcommands.insert(normalized, class);
    }

    let reconcile_subcommand = match entry.reconcile_subcommand.as_deref() {
        Some(raw) => {
            let Some(normalized) = normalize_subcommand_key(raw) else {
                return Err(fail(
                    "program.config.recovery_subcommand_invalid",
                    "reconcile_subcommand must be non-empty non-flag tokens",
                ));
            };
            match subcommands.get(&normalized) {
                Some(ProgramSubcommandClass::Read) => Some(normalized),
                Some(ProgramSubcommandClass::Write) => {
                    return Err(fail(
                        "program.config.recovery_subcommand_invalid",
                        "reconcile_subcommand must reference a 'read' subcommand",
                    ));
                }
                None => {
                    return Err(fail(
                        "program.config.recovery_subcommand_invalid",
                        "reconcile_subcommand must reference a registered subcommand",
                    ));
                }
            }
        }
        None => None,
    };

    let declared_recovery = entry.recovery_subcommands.unwrap_or_default();
    if declared_recovery.len() > MAX_RECOVERY_SUBCOMMANDS {
        return Err(fail(
            "program.config.recovery_subcommand_invalid",
            "recovery_subcommands must declare at most 16 entries",
        ));
    }
    let mut recovery_subcommands: Vec<String> = Vec::with_capacity(declared_recovery.len());
    for raw in declared_recovery {
        let Some(normalized) = normalize_subcommand_key(&raw) else {
            return Err(fail(
                "program.config.recovery_subcommand_invalid",
                "recovery_subcommands entries must be non-empty non-flag tokens",
            ));
        };
        if !subcommands.contains_key(&normalized) {
            return Err(fail(
                "program.config.recovery_subcommand_invalid",
                "recovery_subcommands entries must reference registered subcommands",
            ));
        }
        if !recovery_subcommands.contains(&normalized) {
            recovery_subcommands.push(normalized);
        }
    }

    let link_schema_version = match entry.link_schema_version {
        Some(version) => {
            if version.is_empty()
                || version.len() > MAX_LINK_SCHEMA_VERSION_BYTES
                || version.trim() != version
                || version.chars().any(char::is_control)
            {
                return Err(fail(
                    "program.config.link_fields_invalid",
                    "link_schema_version must be trimmed, non-empty, control-free, and <= 128 bytes",
                ));
            }
            Some(version)
        }
        None => None,
    };

    if !entry.link_fields.is_empty() {
        if link_schema_version.is_none() {
            return Err(fail(
                "program.config.link_fields_invalid",
                "link_fields requires link_schema_version",
            ));
        }
        if entry.link_fields.len() > MAX_LINK_FIELDS {
            return Err(fail(
                "program.config.link_fields_invalid",
                "link_fields must declare at most 32 entries",
            ));
        }
        for (name, pointer) in &entry.link_fields {
            if !is_valid_link_field_name(name) {
                return Err(fail(
                    "program.config.link_fields_invalid",
                    "link_fields keys must match ^[A-Za-z0-9_]{1,64}$",
                ));
            }
            if !is_valid_json_pointer(pointer) {
                return Err(fail(
                    "program.config.link_fields_invalid",
                    "link_fields values must be RFC 6901 JSON Pointers starting with '/' and <= 256 bytes",
                ));
            }
        }
    }

    let pre_confirm_link = match entry.pre_confirm_link {
        Some(raw) => Some(
            validate_pre_confirm_link(
                raw,
                validated_config_dir.is_some(),
                &entry.secret_env,
                &env_seen,
            )
            .map_err(|(code, message)| fail(code, message))?,
        ),
        None => None,
    };

    let contract = validate_contract(entry.contract)
        .map_err(|msg| fail("program.config.contract_invalid", msg))?;

    let mut exit_codes = BTreeMap::new();
    for (code_str, outcome_str) in entry.exit_codes {
        let code: i32 = code_str.parse().map_err(|_| {
            fail(
                "program.config.exit_codes_invalid",
                "exit code keys must be signed 32-bit integers",
            )
        })?;
        if code_str != code.to_string() {
            return Err(fail(
                "program.config.exit_codes_invalid",
                "exit code keys must use canonical integer formatting",
            ));
        }
        let outcome = ProgramOutcome::parse_canonical(&outcome_str).map_err(|_| {
            fail(
                "program.config.exit_codes_invalid",
                "exit code values must be valid ProgramOutcome canonical strings",
            )
        })?;
        exit_codes.insert(code, outcome);
    }

    for endpoint in &entry.network {
        if !is_valid_host_port(endpoint) {
            return Err(fail(
                "program.config.network_invalid",
                "network entries must match host:port with valid port 1..=65535",
            ));
        }
    }

    Ok({
        let mut registration = ProgramRegistration {
        id: id.to_owned(),
        display_name,
        executable: normalized_executable,
        executable_sha256: actual_sha,
        cwd_relative: entry.cwd_relative,
        allowed_origins,
        config_dir: validated_config_dir,
        timeout_secs: entry.timeout_secs,
        max_output_bytes: entry.max_output_bytes,
        max_stdin_bytes: entry.max_stdin_bytes,
        max_file_size_bytes: entry.max_file_size_bytes,
        prepend_args: entry.prepend_args,
        denied_flags: entry.denied_flags,
        pass_env_allowlist: entry.pass_env_allowlist,
        network: entry.network,
        read_session_grant_allowed: entry.read_session_grant_allowed,
        env: expanded_env,
        secret_env: entry.secret_env,
        subcommands,
        contract,
        exit_codes,
        reconcile_subcommand,
        recovery_subcommands,
        supports_idempotency_key: entry.supports_idempotency_key.unwrap_or(false),
        link_schema_version,
        link_fields: entry.link_fields,
        async_allowed,
        default_wait_secs,
        offload_large_output: entry.offload_large_output.unwrap_or(false),
        output_inline_budget_bytes,
        program_output_offload_max_bytes,
        trusted_session_eligible: entry.trusted_session_eligible.unwrap_or(false),
        async_wakeup,
        max_auto_resume_per_session,
        write_lock_scope,
        write_lock_arg_flags: entry.write_lock_arg_flags,
        max_concurrent_writes,
        trace_env,
        pre_confirm_link,
        };
        if registration.pre_confirm_link.is_none() {
            registration.pre_confirm_link = legacy_pre_confirm_link_preset(&registration);
        }
        registration
    })
}

fn validate_contract(
    raw: RawContractSpec,
) -> std::result::Result<ProgramContractSpec, &'static str> {
    let envelope_mode = match raw.envelope_mode.as_str() {
        "raw" => ProgramEnvelopeMode::Raw,
        "json_envelope" => ProgramEnvelopeMode::JsonEnvelope,
        _ => return Err("contract.envelope_mode must be 'raw' or 'json_envelope'"),
    };
    let pointers = [
        &raw.schema_version_pointer,
        &raw.status_pointer,
        &raw.data_pointer,
        &raw.blocker_pointer,
        &raw.error_pointer,
        &raw.next_actions_pointer,
        &raw.unresolved_count_pointer,
        &raw.blocker_code_pointer,
    ];
    for ptr_opt in pointers {
        if let Some(ptr) = ptr_opt {
            if !ptr.starts_with('/') || ptr.len() > 256 || ptr.chars().any(char::is_control) {
                return Err("contract JSON pointers must start with '/' and be control-free");
            }
        }
    }
    if raw.stop_blocker_codes.len() > 64 {
        return Err("contract.stop_blocker_codes must declare at most 64 entries");
    }
    for code in &raw.stop_blocker_codes {
        if code.is_empty() || code.len() > 128 || code.chars().any(char::is_control) {
            return Err(
                "contract.stop_blocker_codes entries must be non-empty control-free strings",
            );
        }
    }
    if raw.expected_schema_prefix.is_some() && raw.expected_schema_version.is_some() {
        return Err("configure only one of expected_schema_version and expected_schema_prefix");
    }
    if let Some(version) = raw
        .expected_schema_version
        .as_ref()
        .or(raw.expected_schema_prefix.as_ref())
    {
        if raw.schema_version_pointer.is_none() {
            return Err("an expected contract schema requires contract.schema_version_pointer");
        }
        if version.is_empty()
            || version.len() > 128
            || version.trim() != version
            || version.chars().any(char::is_control)
        {
            return Err("expected contract schema must be trimmed, non-empty, and control-free");
        }
    }
    Ok(ProgramContractSpec {
        envelope_mode,
        schema_version_pointer: raw.schema_version_pointer,
        expected_schema_prefix: raw.expected_schema_prefix,
        expected_schema_version: raw.expected_schema_version,
        status_pointer: raw.status_pointer,
        data_pointer: raw.data_pointer,
        blocker_pointer: raw.blocker_pointer,
        error_pointer: raw.error_pointer,
        next_actions_pointer: raw.next_actions_pointer,
        unresolved_count_pointer: raw.unresolved_count_pointer,
        blocker_code_pointer: raw.blocker_code_pointer,
        stop_blocker_codes: raw.stop_blocker_codes,
    })
}

fn canonical_program_path(path: &Path) -> Option<String> {
    path.to_str()?;
    let normalized = normalize_native_display_path(path);
    // Fixed-program bindings use forward-slash paths. On Unix a literal
    // backslash names a file component, so it cannot be translated safely.
    (!normalized.contains('\\')).then_some(normalized)
}

/// Preserves the canonical Unix path for binding and display.
#[cfg(not(windows))]
pub fn normalize_native_display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Normalizes a canonical Windows path into forward-slash uppercase-drive format.
#[cfg(windows)]
pub fn normalize_native_display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.into_owned()
    };
    let mut normalized = stripped.replace('\\', "/");
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_lowercase() && bytes[1] == b':' {
        let upper = bytes[0].to_ascii_uppercase() as char;
        normalized = format!("{upper}{}", &normalized[1..]);
    }
    if normalized.len() > 1 {
        while normalized.ends_with('/') {
            if normalized.len() == 3 && normalized.as_bytes()[1] == b':' {
                break;
            }
            normalized.pop();
        }
    }
    normalized
}

fn empty_snapshot(diagnostics: Vec<ProgramRegistryDiagnostic>) -> ProgramRegistrySnapshot {
    ProgramRegistrySnapshot {
        registry_digest: compute_registry_digest(&BTreeMap::new())
            .expect("empty program map always produces valid SHA-256 digest"),
        programs: BTreeMap::new(),
        diagnostics,
    }
}

fn compute_registry_digest(
    programs: &BTreeMap<String, ProgramRegistration>,
) -> Result<SecurityDigest> {
    let value = serde_json::to_value(programs)?;
    let canonical = canonicalize_json_value(value);
    let bytes = serde_json::to_vec(&canonical)?;
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/program-registry/v1\0");
    hasher.update(&bytes);
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

fn canonicalize_json_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(canonicalize_json_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> = map.into_iter().collect();
            entries.sort_by(|left, right| left.0.cmp(&right.0));
            let sorted = entries
                .into_iter()
                .map(|(k, v)| (k, canonicalize_json_value(v)))
                .collect();
            serde_json::Value::Object(sorted)
        }
        other => other,
    }
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn sha256_file_digest(path: &Path) -> Result<SecurityDigest> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

fn is_valid_program_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn is_valid_cwd_relative(value: &str) -> bool {
    let bytes = value.as_bytes();
    let has_drive_prefix = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if value.is_empty()
        || value.len() > 256
        || value.trim() != value
        || value.chars().any(char::is_control)
        || value.contains('\\')
        || value.starts_with('/')
        || has_drive_prefix
        || Path::new(value).is_absolute()
    {
        return false;
    }
    !value.split('/').any(|seg| seg.is_empty() || seg == "..")
}

fn normalize_subcommand_key(raw: &str) -> Option<String> {
    if raw.chars().any(char::is_control) {
        return None;
    }
    let tokens: Vec<&str> = raw.split_ascii_whitespace().collect();
    if tokens.is_empty() || tokens.iter().any(|token| token.starts_with('-')) {
        return None;
    }
    Some(tokens.join(" "))
}

fn is_valid_link_field_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LINK_FIELD_NAME_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_valid_json_pointer(value: &str) -> bool {
    if !value.starts_with('/')
        || value.len() > MAX_LINK_FIELD_POINTER_BYTES
        || value.chars().any(char::is_control)
    {
        return false;
    }
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'~' {
            match bytes.get(index + 1).copied() {
                Some(b'0' | b'1') => index += 2,
                _ => return false,
            }
        } else {
            index += 1;
        }
    }
    true
}

fn is_valid_env_name(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let mut bytes = value.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'_'))
        && bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn is_sensitive_env_name(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.contains("API_KEY")
        || upper.contains("CREDENTIAL")
        || upper.contains("PRIVATE")
        || upper.starts_with("AWS_")
        || upper.starts_with("OPENAI_")
        || upper.starts_with("ANTHROPIC_")
        || upper.starts_with("ZEN_AGENT_")
}

fn is_valid_secret_ref(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.contains("..")
        && value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

fn is_valid_link_schema_version(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LINK_SCHEMA_VERSION_BYTES
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn is_safe_config_relative_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    let has_drive_prefix = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if value.is_empty()
        || value.len() > 256
        || value.trim() != value
        || value.chars().any(char::is_control)
        || value.contains('\\')
        || value.starts_with('/')
        || has_drive_prefix
        || Path::new(value).is_absolute()
    {
        return false;
    }
    !value
        .split('/')
        .any(|segment| {
            segment.is_empty()
                || segment == "."
                || segment == ".."
                || segment.ends_with('.')
                || segment.ends_with(' ')
        })
}

fn is_valid_string_env_source(source: &str, secret_env: &BTreeMap<String, String>) -> bool {
    if source.is_empty() || source.len() > 512 {
        return false;
    }
    for segment in source.split('|') {
        if segment == "context_active" {
            continue;
        }
        if let Some(var_name) = segment.strip_prefix("env:") {
            if !is_valid_env_name(var_name)
                || is_sensitive_env_name(var_name)
                || secret_env.contains_key(var_name)
            {
                return false;
            }
        } else if let Some(field_key) = segment.strip_prefix("context_field:") {
            if !is_valid_link_field_name(field_key) {
                return false;
            }
        } else {
            return false;
        }
    }
    true
}

fn validate_pre_confirm_link(
    raw: RawPreConfirmLinkSpec,
    has_config_dir: bool,
    secret_env: &BTreeMap<String, String>,
    env_seen: &BTreeSet<String>,
) -> std::result::Result<PreConfirmLinkSpec, (&'static str, &'static str)> {
    const INVALID: (&str, &str) = (
        "program.config.pre_confirm_link_invalid",
        "pre_confirm_link configuration is invalid",
    );
    const CORE_FIELDS: &[&str] = &[
        "schemaVersion",
        "intentId",
        "actionId",
        "zenSessionId",
        "zenProgramRunId",
        "recoveryOf",
        "workspaceRef",
        "inputFingerprint",
        "authorizationRef",
        "revision",
        "linkFields",
        "lastObservation",
        "nextRead",
    ];
    let enabled = raw.enabled.unwrap_or(false);
    if enabled && !has_config_dir {
        return Err((
            "program.config.pre_confirm_link_invalid",
            "pre_confirm_link requires config_dir",
        ));
    }
    let schema_version = match raw.schema_version {
        Some(version) => {
            if !is_valid_link_schema_version(&version) {
                return Err(INVALID);
            }
            Some(version)
        }
        None => {
            if enabled {
                return Err((
                    "program.config.pre_confirm_link_invalid",
                    "enabled pre_confirm_link requires schema_version",
                ));
            }
            None
        }
    };
    let run_selector_env = match raw.run_selector_env {
        Some(name) => {
            if !is_valid_env_name(&name) || is_sensitive_env_name(&name) {
                return Err((
                    "program.config.pre_confirm_link_invalid",
                    "run_selector_env must be a valid non-sensitive env var name",
                ));
            }
            if env_seen.contains(&name) {
                return Err((
                    "program.config.env_conflict",
                    "pre_confirm_link run_selector_env conflicts with env, secret_env, or pass_env_allowlist",
                ));
            }
            Some(name)
        }
        None => {
            if enabled {
                return Err((
                    "program.config.pre_confirm_link_invalid",
                    "enabled pre_confirm_link requires run_selector_env",
                ));
            }
            None
        }
    };
    let defaults = PreConfirmLinkSpec::default();
    let pending_dir = raw.pending_dir.unwrap_or(defaults.pending_dir);
    let active_dir = raw.active_dir.unwrap_or(defaults.active_dir);
    let action_id_domain = raw.action_id_domain.unwrap_or(defaults.action_id_domain);
    if !is_safe_config_relative_path(&pending_dir) || !is_safe_config_relative_path(&active_dir) {
        return Err((
            "program.config.pre_confirm_link_invalid",
            "pending_dir and active_dir must be relative paths inside config_dir",
        ));
    }
    if let Some(context_file) = raw.context_file.as_deref() {
        if !is_safe_config_relative_path(context_file) {
            return Err((
                "program.config.pre_confirm_link_invalid",
                "context_file must be a relative path inside config_dir",
            ));
        }
    }
    if action_id_domain.is_empty()
        || action_id_domain.len() > 128
        || action_id_domain.trim() != action_id_domain
        || action_id_domain.chars().any(char::is_control)
    {
        return Err(INVALID);
    }
    if raw.string_env_fields.len() > MAX_LINK_FIELDS || raw.u64_env_fields.len() > MAX_LINK_FIELDS {
        return Err((
            "program.config.pre_confirm_link_invalid",
            "pre_confirm_link field maps exceed 32 entries",
        ));
    }
    let mut field_names = BTreeSet::new();
    for (field, source) in &raw.string_env_fields {
        if !is_valid_link_field_name(field)
            || CORE_FIELDS.contains(&field.as_str())
            || !field_names.insert(field.clone())
        {
            return Err((
                "program.config.pre_confirm_link_invalid",
                "string_env_fields keys must be unique non-core identifiers",
            ));
        }
        if !is_valid_string_env_source(source, secret_env) {
            return Err((
                "program.config.pre_confirm_link_invalid",
                "string_env_fields source must be context_active, env:<VAR>, context_field:<key>, or pipe-separated alternatives and never reference secret_env",
            ));
        }
    }
    for (field, env_name) in &raw.u64_env_fields {
        if !is_valid_link_field_name(field)
            || CORE_FIELDS.contains(&field.as_str())
            || !field_names.insert(field.clone())
        {
            return Err((
                "program.config.pre_confirm_link_invalid",
                "u64_env_fields keys must be unique non-core identifiers",
            ));
        }
        if !is_valid_env_name(env_name)
            || is_sensitive_env_name(env_name)
            || secret_env.contains_key(env_name)
        {
            return Err((
                "program.config.pre_confirm_link_invalid",
                "u64_env_fields values must be valid non-sensitive env var names never referencing secret_env",
            ));
        }
    }
    Ok(PreConfirmLinkSpec {
        enabled,
        schema_version,
        run_selector_env,
        pending_dir,
        active_dir,
        action_id_domain,
        context_file: raw.context_file,
        string_env_fields: raw.string_env_fields,
        u64_env_fields: raw.u64_env_fields,
    })
}

/// Thin legacy compatibility preset for pre-existing configurations that only
/// declare `config_dir` + the legacy link schema version. All legacy-specific
/// literals stay isolated inside this single transition function.
fn legacy_pre_confirm_link_preset(registration: &ProgramRegistration) -> Option<PreConfirmLinkSpec> {
    const LEGACY_SCHEMA_VERSION: &str = "animation.zen.link/v1";
    if registration.config_dir.is_none()
        || registration.link_schema_version.as_deref() != Some(LEGACY_SCHEMA_VERSION)
    {
        return None;
    }
    Some(PreConfirmLinkSpec {
        enabled: true,
        schema_version: Some(LEGACY_SCHEMA_VERSION.to_owned()),
        run_selector_env: Some("ANIMATION_CLI_ACTION_RUN_ID".to_owned()),
        pending_dir: "pending-action-links".to_owned(),
        active_dir: "action-links".to_owned(),
        action_id_domain: "zen-agent/animation-action/v1".to_owned(),
        context_file: Some("contexts.json".to_owned()),
        string_env_fields: BTreeMap::from([
            ("contextId".to_owned(), "context_active".to_owned()),
            (
                "actorRef".to_owned(),
                "env:ANIMATION_CLI_ACTOR_ID|context_field:actorRef".to_owned(),
            ),
            (
                "projectId".to_owned(),
                "env:ANIMATION_CLI_PROJECT".to_owned(),
            ),
        ]),
        u64_env_fields: BTreeMap::from([
            (
                "expectedVersion".to_owned(),
                "ANIMATION_ACTION_EXPECTED_VERSION".to_owned(),
            ),
            (
                "executionGeneration".to_owned(),
                "ANIMATION_ACTION_EXECUTION_GENERATION".to_owned(),
            ),
        ]),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramDigestRefreshReport {
    pub program_id: String,
    pub executable: String,
    pub old_sha256: String,
    pub new_sha256: String,
    pub changed: bool,
    pub toml_path: String,
    pub restart_notice: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramSchemaClassificationConflict {
    pub subcommand: String,
    pub configured: String,
    pub schema_expected: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramSchemaValidationReport {
    pub program_id: String,
    pub ok: bool,
    pub missing_in_schema: Vec<String>,
    pub extra_in_schema: Vec<String>,
    pub classification_conflicts: Vec<ProgramSchemaClassificationConflict>,
}

fn read_regular_non_symlink_text(path: &Path, label: &str, max_bytes: u64) -> Result<String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|err| anyhow::anyhow!("{label} unavailable: {err}"))?;
    anyhow::ensure!(
        !is_symlink_or_reparse(&meta) && meta.is_file(),
        "{label} must be a regular non-symlink file"
    );
    anyhow::ensure!(meta.len() <= max_bytes, "{label} exceeds maximum byte size");
    Ok(std::fs::read_to_string(path)?)
}

/// Recomputes the registered executable's SHA-256 and atomically rewrites its
/// `executable_sha256` field in `<profile>/programs.toml`, rejecting symlinks
/// and missing registrations.
pub fn refresh_program_digest_in_toml(
    toml_path: &Path,
    program_id: &str,
) -> Result<ProgramDigestRefreshReport> {
    anyhow::ensure!(
        is_valid_program_id(program_id),
        "program_id `{program_id}` is invalid"
    );
    let raw = read_regular_non_symlink_text(toml_path, "programs.toml", MAX_PROGRAMS_TOML_BYTES)?;
    let mut doc: toml::Table = raw.parse()?;
    let programs_table = doc
        .get_mut("programs")
        .and_then(toml::Value::as_table_mut)
        .ok_or_else(|| anyhow::anyhow!("programs table missing from programs.toml"))?;
    let entry_table = programs_table
        .get_mut(program_id)
        .and_then(toml::Value::as_table_mut)
        .ok_or_else(|| anyhow::anyhow!("program `{program_id}` is not registered"))?;
    let executable = entry_table
        .get("executable")
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("program `{program_id}` has no executable path"))?;
    let old_sha256 = entry_table
        .get("executable_sha256")
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let exe_path = Path::new(&executable);
    let exe_meta = std::fs::symlink_metadata(exe_path)
        .map_err(|err| anyhow::anyhow!("executable `{executable}` unavailable: {err}"))?;
    anyhow::ensure!(
        !is_symlink_or_reparse(&exe_meta) && exe_meta.is_file(),
        "executable `{executable}` must be a regular non-symlink file"
    );
    let new_sha256 = sha256_file_digest(exe_path)?.as_str().to_owned();
    let changed = old_sha256 != new_sha256;

    if changed {
        entry_table.insert(
            "executable_sha256".to_owned(),
            toml::Value::String(new_sha256.clone()),
        );
        let serialized = toml::to_string_pretty(&doc)?;
        let parent = toml_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = toml_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("programs.toml");
        let temp_path = parent.join(format!(
            ".{file_name}.{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        let write_result: Result<()> = (|| {
            use std::io::Write;
            let mut temp = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp_path)?;
            temp.write_all(serialized.as_bytes())?;
            temp.sync_all()?;
            drop(temp);
            std::fs::rename(&temp_path, toml_path)?;
            Ok(())
        })();
        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&temp_path);
            return Err(err);
        }
    }

    Ok(ProgramDigestRefreshReport {
        program_id: program_id.to_owned(),
        executable,
        old_sha256,
        new_sha256,
        changed,
        toml_path: toml_path.display().to_string(),
        restart_notice:
            "Restart zen-personal daemon for the updated executable digest to take effect."
                .to_owned(),
    })
}

fn parse_schema_subcommand_path(
    entry: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<String>> {
    let raw = match entry
        .get("path")
        .or_else(|| entry.get("name"))
        .or_else(|| entry.get("commandPath"))
    {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str().map(str::to_owned).ok_or_else(|| {
                    anyhow::anyhow!("schema command path array must contain strings")
                })
            })
            .collect::<Result<Vec<_>>>()?
            .join(" "),
        _ => anyhow::bail!(
            "schema command entry missing string/array `path`, `name`, or `commandPath`"
        ),
    };
    if raw
        .split_ascii_whitespace()
        .any(|token| token.starts_with('-'))
    {
        return Ok(None);
    }
    normalize_subcommand_key(&raw)
        .map(Some)
        .ok_or_else(|| anyhow::anyhow!("schema command `{raw}` is not a valid subcommand"))
}

fn parse_schema_side_effect_class(
    entry: &serde_json::Map<String, serde_json::Value>,
    command_name: &str,
) -> Result<&'static str> {
    if let Some(raw) = entry
        .get("classification")
        .and_then(serde_json::Value::as_str)
    {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "read" | "read_only" | "readonly" => Ok("read"),
            "write" | "mutating" => Ok("write"),
            other => anyhow::bail!(
                "schema command `{command_name}` has unrecognized classification `{other}`"
            ),
        };
    }
    if let Some(side_effects) = entry
        .get("sideEffects")
        .or_else(|| entry.get("side_effects"))
    {
        match side_effects {
            serde_json::Value::String(raw) => {
                return match raw.trim().to_ascii_lowercase().as_str() {
                    "none" | "read" | "read_only" | "readonly" => Ok("read"),
                    "write" | "mutating" | "external_write" | "state_changing" => Ok("write"),
                    other => anyhow::bail!(
                        "schema command `{command_name}` has unrecognized sideEffects `{other}`"
                    ),
                };
            }
            serde_json::Value::Bool(mutating) => {
                return Ok(if *mutating { "write" } else { "read" });
            }
            serde_json::Value::Array(items) => {
                let mut is_write = false;
                for item in items {
                    let text = item.as_str().ok_or_else(|| {
                        anyhow::anyhow!(
                            "schema command `{command_name}` sideEffects array must contain strings"
                        )
                    })?;
                    match text.trim().to_ascii_lowercase().as_str() {
                        "none" | "read" | "read_only" | "readonly" => {}
                        _ => is_write = true,
                    }
                }
                return Ok(if is_write { "write" } else { "read" });
            }
            _ => anyhow::bail!("schema command `{command_name}` has invalid sideEffects field"),
        }
    }
    if let Some(raw) = entry.get("sideEffect") {
        return match raw {
            serde_json::Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
                "none" | "read" | "read_only" | "readonly" | "preview" => Ok("read"),
                "write" | "mutating" | "external_write" | "state_changing" | "local_write"
                | "commit" | "approve" | "generate" | "delete" | "orchestrate" => Ok("write"),
                other => anyhow::bail!(
                    "schema command `{command_name}` has unrecognized sideEffect `{other}`"
                ),
            },
            serde_json::Value::Bool(mutating) => Ok(if *mutating { "write" } else { "read" }),
            _ => anyhow::bail!("schema command `{command_name}` has invalid sideEffect field"),
        };
    }
    if let Some(mutating) = entry.get("mutating").and_then(serde_json::Value::as_bool) {
        return Ok(if mutating { "write" } else { "read" });
    }
    if let Some(read_only) = entry
        .get("readOnly")
        .or_else(|| entry.get("read_only"))
        .and_then(serde_json::Value::as_bool)
    {
        return Ok(if read_only { "read" } else { "write" });
    }
    anyhow::bail!(
        "schema command `{command_name}` lacks classification/sideEffects/mutating/readOnly"
    )
}

/// Validates a declared `[programs.<program_id>].subcommands` map against a
/// target CLI's `command-schema.json`, flagging missing subcommands, extra schema
/// commands, and read/write side-effect conflicts.
pub fn validate_program_against_schema(
    toml_path: &Path,
    program_id: &str,
    schema_path: &Path,
) -> Result<ProgramSchemaValidationReport> {
    anyhow::ensure!(
        is_valid_program_id(program_id),
        "program_id `{program_id}` is invalid"
    );
    let toml_raw =
        read_regular_non_symlink_text(toml_path, "programs.toml", MAX_PROGRAMS_TOML_BYTES)?;
    let doc: toml::Table = toml_raw.parse()?;
    let entry = doc
        .get("programs")
        .and_then(toml::Value::as_table)
        .and_then(|programs| programs.get(program_id))
        .and_then(toml::Value::as_table)
        .ok_or_else(|| anyhow::anyhow!("program `{program_id}` is not registered"))?;
    let subcommands_table = entry
        .get("subcommands")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| anyhow::anyhow!("program `{program_id}` has no subcommands table"))?;
    let mut configured: BTreeMap<String, &'static str> = BTreeMap::new();
    for (raw_cmd, raw_val) in subcommands_table {
        let raw_class = raw_val
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("configured subcommand `{raw_cmd}` must be a string"))?;
        let cmd = normalize_subcommand_key(raw_cmd)
            .ok_or_else(|| anyhow::anyhow!("configured subcommand `{raw_cmd}` is invalid"))?;
        let class = match raw_class.trim().to_ascii_lowercase().as_str() {
            "read" => "read",
            "write" => "write",
            other => anyhow::bail!("configured subcommand `{cmd}` has invalid class `{other}`"),
        };
        if configured.insert(cmd.clone(), class).is_some() {
            anyhow::bail!("duplicate configured subcommand `{cmd}`");
        }
    }

    let schema_raw =
        read_regular_non_symlink_text(schema_path, "schema file", MAX_PROGRAMS_TOML_BYTES)?;
    let schema_json: serde_json::Value = serde_json::from_str(&schema_raw)?;
    let commands = schema_json
        .get("commands")
        .and_then(serde_json::Value::as_array)
        .or_else(|| schema_json.as_array())
        .ok_or_else(|| anyhow::anyhow!("schema JSON must contain a `commands` array"))?;
    anyhow::ensure!(
        !commands.is_empty(),
        "schema `commands` array must not be empty"
    );

    let mut schema_map: BTreeMap<String, &'static str> = BTreeMap::new();
    for item in commands {
        let obj = item
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("schema command entry must be a JSON object"))?;
        let Some(name) = parse_schema_subcommand_path(obj)? else {
            continue;
        };
        let expected = parse_schema_side_effect_class(obj, &name)?;
        if schema_map.insert(name.clone(), expected).is_some() {
            anyhow::bail!("duplicate schema subcommand `{name}`");
        }
    }

    let mut missing_in_schema = Vec::new();
    let mut classification_conflicts = Vec::new();
    for (cmd, configured_class) in &configured {
        match schema_map.get(cmd) {
            None => missing_in_schema.push(cmd.clone()),
            Some(schema_expected) if schema_expected != configured_class => {
                classification_conflicts.push(ProgramSchemaClassificationConflict {
                    subcommand: cmd.clone(),
                    configured: (*configured_class).to_owned(),
                    schema_expected: (*schema_expected).to_owned(),
                });
            }
            Some(_) => {}
        }
    }
    let extra_in_schema: Vec<String> = schema_map
        .keys()
        .filter(|cmd| !configured.contains_key(*cmd))
        .cloned()
        .collect();
    let ok = missing_in_schema.is_empty() && classification_conflicts.is_empty();

    Ok(ProgramSchemaValidationReport {
        program_id: program_id.to_owned(),
        ok,
        missing_in_schema,
        extra_in_schema,
        classification_conflicts,
    })
}

fn is_valid_host_port(value: &str) -> bool {
    let Some((host, port_str)) = value.rsplit_once(':') else {
        return false;
    };
    if host.is_empty()
        || host.len() > 255
        || port_str.is_empty()
        || !port_str.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    if port == 0 {
        return false;
    }
    if host.starts_with('[') || host.ends_with(']') || host.contains(':') {
        return host.starts_with('[')
            && host.ends_with(']')
            && Ipv6Addr::from_str(&host[1..host.len() - 1]).is_ok();
    }
    !host.contains("://")
        && !host.contains('/')
        && !host.contains('@')
        && !host.contains("..")
        && !host.chars().any(|c| c.is_whitespace() || c.is_control())
}
