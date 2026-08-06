use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use zen_agent_domain::{CoderMutationReasonCode, SandboxCapability};
use zen_agent_ports::{ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

use super::coder_edit::{
    apply_native_fs_edit_in_directory, failed_edit_outcome, NativeFsEditApplyContext,
    NativeFsEditInput,
};
use super::coder_patch::{
    apply_native_fs_patch_in_directory, failed_patch_outcome, NativeFsPatchApplyContext,
    NativeFsPatchInput,
};
use super::coder_paths::resolve_authorized_path;
use super::readonly_git::{
    query_native_git_diff_in_directory, query_native_git_log_in_directory,
    query_native_git_show_in_directory, query_native_git_status_in_directory, NativeGitDiffInput,
    NativeGitLogInput, NativeGitShowInput, NativeGitStatusInput,
};

#[derive(Debug, Default, Clone)]
pub struct NativeToolExecutor;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShellCommandClassification {
    pub classification: String,
    pub reason_code: String,
    pub hint: String,
}

/// Windows host for `native.shell.run`: always PowerShell 7+ (`pwsh`).
/// Windows PowerShell 5.1 (`powershell.exe`) is intentionally not used — it
/// lacks modern syntax (e.g. pipeline `&&`) expected by model-authored commands.
pub fn windows_native_shell_program() -> &'static str {
    "pwsh"
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PathSafetyClassification {
    pub state: String,
    pub reason_code: String,
    pub normalized_path_hint: String,
}

const MAX_FILE_READ_BYTES: usize = 65_536;
const MAX_FILE_WRITE_BYTES: usize = 65_536;
const MAX_SHELL_OUTPUT_BYTES: usize = 65_536;
const MAX_SHELL_EXECUTION_SECS: u64 = 8;
const MAX_FS_LIST_ENTRIES: usize = 200;
const MAX_FS_GLOB_MATCHES: usize = 200;
const MAX_FS_GREP_MATCHES: usize = 200;
const MAX_FS_GREP_CONTEXT_LINES: usize = 3;
const DEFAULT_FS_GREP_MAX_FILE_BYTES: usize = 65_536;
const MAX_FS_GREP_MAX_FILE_BYTES: usize = 262_144;
const MAX_FS_RESULT_BYTES: usize = 64 * 1024;
const MAX_FS_DEPTH: usize = 16;
const IGNORED_DIRECTORIES: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".venv",
    "dist",
    "build",
    ".cache",
];

impl NativeToolExecutor {
    pub fn for_p4_m3() -> Self {
        Self
    }
}

pub fn classify_shell_command(command: &str) -> ShellCommandClassification {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return shell_classification(
            "unknown",
            "readiness.shell.unknown",
            "Provide a non-empty shell command before execution.",
        );
    }

    let lower = trimmed.to_ascii_lowercase();
    if contains_any_token(
        &lower,
        &[
            "vim", "nano", "less", "more", "ssh", "python", "node", "irb", "ghci", "psql",
        ],
    ) {
        return shell_classification(
            "interactive_suspected",
            "readiness.shell.interactive_suspected",
            "Use a non-interactive command or pass explicit flags/input.",
        );
    }
    if lower.contains("tail -f")
        || starts_with_any_token(&lower, &["watch", "sleep", "start-sleep"])
    {
        return shell_classification(
            "long_running_suspected",
            "readiness.shell.long_running_suspected",
            "Use a bounded command or add an explicit timeout/limit.",
        );
    }
    if lower.contains("rm -rf")
        || lower.contains("remove-item -recurse")
        || lower.contains("del /s")
        || starts_with_any_token(&lower, &["format", "mkfs"])
    {
        return shell_classification(
            "destructive_suspected",
            "readiness.shell.destructive_suspected",
            "Review destructive filesystem effects before requesting approval.",
        );
    }
    if starts_with_any_token(&lower, &["curl", "wget", "invoke-webrequest", "scp"])
        || lower.contains("git clone")
        || lower.contains("npm install")
        || lower.contains("cargo install")
    {
        return shell_classification(
            "network_suspected",
            "readiness.shell.network_suspected",
            "Network commands may require policy or sandbox review.",
        );
    }

    shell_classification(
        "safe_non_interactive",
        "readiness.shell.safe_non_interactive",
        "Command appears non-interactive; normal approval and sandbox policy still apply.",
    )
}

fn shell_classification(
    classification: &str,
    reason_code: &str,
    hint: &str,
) -> ShellCommandClassification {
    ShellCommandClassification {
        classification: classification.to_owned(),
        reason_code: reason_code.to_owned(),
        hint: hint.to_owned(),
    }
}

pub fn classify_workspace_path(path: &str) -> PathSafetyClassification {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return path_classification("blocked", "readiness.path.empty", "");
    }

    let normalized = trimmed.replace('\\', "/");
    let path = Path::new(trimmed);
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
    {
        return path_classification("blocked", "readiness.path.workspace_boundary", &normalized);
    }

    if is_sensitive_workspace_path(&normalized) {
        return path_classification("blocked", "readiness.path.sensitive_path", &normalized);
    }

    path_classification("ready", "readiness.path.ready", &normalized)
}

pub fn classify_glob_pattern(pattern: &str) -> PathSafetyClassification {
    match validate_glob_pattern(pattern) {
        Ok(()) => path_classification("ready", "readiness.path.ready", &pattern.replace('\\', "/")),
        Err(_) => path_classification(
            "blocked",
            "readiness.path.invalid_glob",
            &pattern.replace('\\', "/"),
        ),
    }
}

fn ensure_safe_workspace_path(path: &str) -> Result<()> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("readiness.path.empty"));
    }
    if is_sensitive_workspace_path(&trimmed.replace('\\', "/")) {
        return Err(anyhow!(
            "sensitive path blocked (readiness.path.sensitive_path)"
        ));
    }
    Ok(())
}

fn ensure_safe_glob_pattern(pattern: &str) -> Result<()> {
    let classified = classify_glob_pattern(pattern);
    if classified.state == "blocked" {
        let message = match classified.reason_code.as_str() {
            "readiness.path.invalid_glob" => {
                format!("invalid glob pattern ({})", classified.reason_code)
            }
            _ => classified.reason_code,
        };
        return Err(anyhow!(message));
    }
    Ok(())
}

fn path_classification(
    state: &str,
    reason_code: &str,
    normalized_path_hint: &str,
) -> PathSafetyClassification {
    PathSafetyClassification {
        state: state.to_owned(),
        reason_code: reason_code.to_owned(),
        normalized_path_hint: normalized_path_hint.to_owned(),
    }
}

fn is_sensitive_workspace_path(normalized_path: &str) -> bool {
    let lower = normalized_path.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(lower.as_str());
    lower == ".env"
        || lower.starts_with(".env.")
        || lower.starts_with(".ssh/")
        || lower.contains("/.ssh/")
        || matches!(
            file_name,
            "id_rsa" | "id_ed25519" | "credentials" | "credentials.json" | "token"
        )
        || file_name.starts_with("secrets.")
}

fn contains_any_token(command: &str, tokens: &[&str]) -> bool {
    tokens
        .iter()
        .any(|token| starts_with_token(command, token) || command.contains(&format!(" {token} ")))
}

fn starts_with_any_token(command: &str, tokens: &[&str]) -> bool {
    tokens.iter().any(|token| starts_with_token(command, token))
}

fn starts_with_token(command: &str, token: &str) -> bool {
    command == token || command.starts_with(&format!("{token} "))
}

#[derive(Debug, Deserialize)]
struct EchoInput {
    text: String,
}

#[derive(Debug, Deserialize)]
struct FsReadInput {
    path: String,
}

#[derive(Debug, Deserialize)]
struct FsWriteInput {
    path: String,
    content: String,
    #[serde(default)]
    create_dirs: bool,
}

#[derive(Debug, Deserialize)]
struct ShellRunInput {
    command: String,
}

#[derive(Debug, Deserialize)]
struct FsListInput {
    path: String,
    max_depth: Option<usize>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct FsGlobInput {
    pattern: String,
    #[serde(default = "default_glob_path")]
    path: String,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct FsGrepInput {
    query: String,
    #[serde(default = "default_glob_path")]
    path: String,
    #[serde(default = "default_grep_include")]
    include: String,
    #[serde(default = "default_case_sensitive")]
    case_sensitive: bool,
    context_lines: Option<usize>,
    limit: Option<usize>,
    max_file_bytes: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
struct FsEntryJson {
    path: String,
    kind: String,
}

#[derive(Debug, Clone, Serialize)]
struct FsGrepMatchJson {
    path: String,
    line_number: usize,
    line: String,
    before: Vec<String>,
    after: Vec<String>,
}

#[derive(Debug, Default)]
struct FsGrepStats {
    searched_file_count: usize,
    skipped_binary_count: usize,
    skipped_large_file_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FsTruncationReason {
    None,
    Limit,
    MaxResultBytes,
    LimitAndMaxResultBytes,
}

impl FsTruncationReason {
    fn from_boundaries(limit_limited: bool, byte_limited: bool) -> Self {
        match (limit_limited, byte_limited) {
            (false, false) => Self::None,
            (true, false) => Self::Limit,
            (false, true) => Self::MaxResultBytes,
            (true, true) => Self::LimitAndMaxResultBytes,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Limit => "limit",
            Self::MaxResultBytes => "max_result_bytes",
            Self::LimitAndMaxResultBytes => "limit_and_max_result_bytes",
        }
    }
}

fn default_glob_path() -> String {
    ".".to_owned()
}

fn default_grep_include() -> String {
    "**/*".to_owned()
}

fn default_case_sensitive() -> bool {
    true
}

fn resolve_workspace_path(
    authorization_root: &Path,
    working_directory: &Path,
    input_path: &str,
    for_write: bool,
) -> Result<PathBuf> {
    let trimmed = input_path.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("path is required"));
    }
    resolve_authorized_path(
        authorization_root,
        working_directory,
        Path::new(trimmed),
        for_write,
    )
}

fn ensure_filesystem_read(request: &ToolExecutionRequest) -> Result<()> {
    if !request
        .context
        .sandbox_profile
        .allows(SandboxCapability::FilesystemRead)
    {
        return Err(anyhow!("sandbox missing FilesystemRead"));
    }
    Ok(())
}

fn workspace_root_canonical(root: &Path) -> Result<PathBuf> {
    root.canonicalize()
        .map_err(|error| anyhow!("workspace root unavailable: {error}"))
}

fn resolve_existing_workspace_path(
    authorization_root: &Path,
    working_directory: &Path,
    input_path: &str,
) -> Result<PathBuf> {
    let trimmed = input_path.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("path is required"));
    }

    resolve_authorized_path(
        authorization_root,
        working_directory,
        Path::new(trimmed),
        false,
    )
}

fn workspace_relative_path(root: &Path, path: &Path) -> Result<String> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| anyhow!("workspace boundary violation"))?;
    if relative.as_os_str().is_empty() {
        Ok(".".to_owned())
    } else {
        Ok(path_to_json_slashes(relative))
    }
}

fn path_to_json_slashes(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn is_ignored_dir_name(name: &str) -> bool {
    IGNORED_DIRECTORIES.contains(&name)
}

fn ignored_directories_json(ignored: BTreeSet<String>) -> Vec<String> {
    ignored.into_iter().collect()
}

fn clamp_limit(input: Option<usize>, default: usize) -> usize {
    input.unwrap_or(default).clamp(1, 1000)
}

fn clamp_depth(input: Option<usize>) -> usize {
    input.unwrap_or(1).min(MAX_FS_DEPTH)
}

fn validate_grep_query(query: &str) -> Result<()> {
    if query.trim().is_empty() {
        return Err(anyhow!("query is required"));
    }
    Ok(())
}

fn clamp_context_lines(input: Option<usize>) -> usize {
    input.unwrap_or(0).min(MAX_FS_GREP_CONTEXT_LINES)
}

fn clamp_max_file_bytes(input: Option<usize>) -> usize {
    input
        .unwrap_or(DEFAULT_FS_GREP_MAX_FILE_BYTES)
        .clamp(1024, MAX_FS_GREP_MAX_FILE_BYTES)
}

fn add_boundary_fields(
    value: &mut serde_json::Value,
    original_value: &serde_json::Value,
    max_result_bytes: usize,
    reason: FsTruncationReason,
    summary_rule: &str,
) -> Result<()> {
    let original_bytes = serde_json::to_string(original_value)?.len();
    let Some(object) = value.as_object_mut() else {
        return Ok(());
    };

    object.insert(
        "original_bytes".to_owned(),
        serde_json::json!(original_bytes),
    );
    object.insert(
        "max_result_bytes".to_owned(),
        serde_json::json!(max_result_bytes),
    );
    object.insert(
        "truncation_reason".to_owned(),
        serde_json::json!(reason.as_str()),
    );
    object.insert("summary_rule".to_owned(), serde_json::json!(summary_rule));
    object.insert("returned_bytes".to_owned(), serde_json::json!(0));

    loop {
        let returned_bytes = serde_json::to_string(value)?.len();
        let Some(object) = value.as_object_mut() else {
            return Ok(());
        };
        let previous = object
            .insert(
                "returned_bytes".to_owned(),
                serde_json::json!(returned_bytes),
            )
            .and_then(|value| value.as_u64())
            .unwrap_or_default() as usize;
        if previous == returned_bytes {
            break;
        }
    }

    Ok(())
}

fn bounded_filesystem_json(
    mut value: serde_json::Value,
    entries_field: &str,
    original_value: serde_json::Value,
    limit_limited: bool,
    summary_rule: &str,
) -> Result<serde_json::Value> {
    let mut byte_limited = false;
    loop {
        let returned_count = filesystem_items_len(&value, entries_field);
        let reason = FsTruncationReason::from_boundaries(limit_limited, byte_limited);
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "returned_count".to_owned(),
                serde_json::json!(returned_count),
            );
            object.insert(
                "truncated".to_owned(),
                serde_json::json!(reason != FsTruncationReason::None),
            );
        }
        add_boundary_fields(
            &mut value,
            &original_value,
            MAX_FS_RESULT_BYTES,
            reason,
            summary_rule,
        )?;

        if serde_json::to_string(&value)?.len() <= MAX_FS_RESULT_BYTES {
            return Ok(value);
        }

        let popped = value
            .get_mut(entries_field)
            .and_then(|items| items.as_array_mut())
            .and_then(|items| items.pop())
            .is_some();
        if !popped {
            return Ok(value);
        }
        byte_limited = true;
    }
}

fn filesystem_items_len(value: &serde_json::Value, entries_field: &str) -> usize {
    value
        .get(entries_field)
        .and_then(|items| items.as_array())
        .map(|items| items.len())
        .unwrap_or_default()
}

fn collect_list_entries(
    root: &Path,
    start: &Path,
    max_depth: usize,
    ignored: &mut BTreeSet<String>,
) -> Result<Vec<FsEntryJson>> {
    let metadata = fs::metadata(start)?;
    if metadata.is_file() {
        return Ok(vec![FsEntryJson {
            path: workspace_relative_path(root, start)?,
            kind: "file".to_owned(),
        }]);
    }
    if !metadata.is_dir() || max_depth == 0 {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    collect_list_entries_from_dir(root, start, 0, max_depth, ignored, &mut entries)?;
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

fn collect_list_entries_from_dir(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    ignored: &mut BTreeSet<String>,
    entries: &mut Vec<FsEntryJson>,
) -> Result<()> {
    if depth >= max_depth {
        return Ok(());
    }

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        let name = entry.file_name().to_string_lossy().to_string();
        if file_type.is_dir() && is_ignored_dir_name(&name) {
            ignored.insert(workspace_relative_path(root, &path)?);
            continue;
        }

        let kind = if file_type.is_dir() { "dir" } else { "file" };
        entries.push(FsEntryJson {
            path: workspace_relative_path(root, &path)?,
            kind: kind.to_owned(),
        });

        if file_type.is_dir() {
            collect_list_entries_from_dir(root, &path, depth + 1, max_depth, ignored, entries)?;
        }
    }
    Ok(())
}

fn validate_glob_pattern(pattern: &str) -> Result<()> {
    let trimmed = pattern.trim();
    let path = Path::new(trimmed);
    if trimmed.is_empty()
        || path.is_absolute()
        || trimmed.contains('\\')
        || path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(anyhow!("invalid glob pattern"));
    }
    Ok(())
}

fn collect_all_non_ignored_entries(
    root: &Path,
    start: &Path,
    ignored: &mut BTreeSet<String>,
) -> Result<Vec<FsEntryJson>> {
    let metadata = fs::metadata(start)?;
    if metadata.is_file() {
        return Ok(vec![FsEntryJson {
            path: workspace_relative_path(root, start)?,
            kind: "file".to_owned(),
        }]);
    }
    if !metadata.is_dir() {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    collect_all_non_ignored_entries_from_dir(root, start, ignored, &mut entries)?;
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

fn collect_all_non_ignored_entries_from_dir(
    root: &Path,
    dir: &Path,
    ignored: &mut BTreeSet<String>,
    entries: &mut Vec<FsEntryJson>,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        let name = entry.file_name().to_string_lossy().to_string();
        if file_type.is_dir() && is_ignored_dir_name(&name) {
            ignored.insert(workspace_relative_path(root, &path)?);
            continue;
        }

        let kind = if file_type.is_dir() { "dir" } else { "file" };
        entries.push(FsEntryJson {
            path: workspace_relative_path(root, &path)?,
            kind: kind.to_owned(),
        });

        if file_type.is_dir() {
            collect_all_non_ignored_entries_from_dir(root, &path, ignored, entries)?;
        }
    }
    Ok(())
}

fn glob_matches(pattern: &str, relative_path: &str) -> bool {
    let pattern_segments = pattern.split('/').collect::<Vec<_>>();
    let path_segments = relative_path.split('/').collect::<Vec<_>>();
    match_segments(&pattern_segments, &path_segments)
}

fn collect_grep_candidate_files(
    root: &Path,
    start: &Path,
    include: &str,
    ignored: &mut BTreeSet<String>,
) -> Result<Vec<FsEntryJson>> {
    Ok(collect_all_non_ignored_entries(root, start, ignored)?
        .into_iter()
        .filter(|entry| entry.kind == "file" && glob_matches(include, &entry.path))
        .collect())
}

fn grep_file(
    file_path: &Path,
    relative_path: &str,
    input: &FsGrepInput,
    context_lines: usize,
    max_file_bytes: usize,
    stats: &mut FsGrepStats,
) -> Result<Vec<FsGrepMatchJson>> {
    let metadata = fs::metadata(file_path)?;
    if metadata.len() as usize > max_file_bytes {
        stats.skipped_large_file_count += 1;
        return Ok(Vec::new());
    }

    let bytes = fs::read(file_path)?;
    let content = match String::from_utf8(bytes) {
        Ok(content) => content,
        Err(_) => {
            stats.skipped_binary_count += 1;
            return Ok(Vec::new());
        }
    };
    stats.searched_file_count += 1;

    let lines = content.lines().collect::<Vec<_>>();
    let matches = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            if !grep_matches_line(&input.query, line, input.case_sensitive) {
                return None;
            }

            let before_start = index.saturating_sub(context_lines);
            let after_end = (index + 1 + context_lines).min(lines.len());
            Some(FsGrepMatchJson {
                path: relative_path.to_owned(),
                line_number: index + 1,
                line: (*line).to_owned(),
                before: lines[before_start..index]
                    .iter()
                    .map(|line| (*line).to_owned())
                    .collect(),
                after: lines[index + 1..after_end]
                    .iter()
                    .map(|line| (*line).to_owned())
                    .collect(),
            })
        })
        .collect();
    Ok(matches)
}

fn grep_matches_line(query: &str, line: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        line.contains(query)
    } else {
        line.to_lowercase().contains(&query.to_lowercase())
    }
}

fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }
    if pattern[0] == "**" {
        return match_segments(&pattern[1..], path)
            || (!path.is_empty() && match_segments(pattern, &path[1..]));
    }
    !path.is_empty()
        && match_segment(pattern[0], path[0])
        && match_segments(&pattern[1..], &path[1..])
}

fn match_segment(pattern: &str, text: &str) -> bool {
    fn inner(pattern: &[char], text: &[char]) -> bool {
        if pattern.is_empty() {
            return text.is_empty();
        }
        match pattern[0] {
            '*' => inner(&pattern[1..], text) || (!text.is_empty() && inner(pattern, &text[1..])),
            '?' => !text.is_empty() && inner(&pattern[1..], &text[1..]),
            literal => !text.is_empty() && literal == text[0] && inner(&pattern[1..], &text[1..]),
        }
    }

    inner(
        &pattern.chars().collect::<Vec<_>>(),
        &text.chars().collect::<Vec<_>>(),
    )
}

fn truncate_output(bytes: &[u8]) -> (String, bool) {
    let truncated = bytes.len() > MAX_SHELL_OUTPUT_BYTES;
    let bounded = if truncated {
        &bytes[..MAX_SHELL_OUTPUT_BYTES]
    } else {
        bytes
    };
    (String::from_utf8_lossy(bounded).to_string(), truncated)
}

fn should_redact_env_var(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("API_KEY")
        || upper.contains("ACCESS_TOKEN")
        || upper.ends_with("_TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PRIVATE_KEY")
        || upper.contains("AUTHORIZATION")
        || upper.contains("BEARER")
}

fn coder_edit_reason_from_error(message: &str) -> CoderMutationReasonCode {
    for reason_code in [
        CoderMutationReasonCode::FsEditInvalidRequest,
        CoderMutationReasonCode::FsEditStaleContent,
        CoderMutationReasonCode::FsEditOldTextNotFound,
        CoderMutationReasonCode::FsEditOldTextAmbiguous,
        CoderMutationReasonCode::FsPathOutsideWorkspace,
        CoderMutationReasonCode::FsPathSensitive,
        CoderMutationReasonCode::FsPathSymlinkEscape,
    ] {
        if message.contains(reason_code.as_str()) {
            return reason_code;
        }
    }
    CoderMutationReasonCode::FsApplyFailed
}

fn coder_patch_reason_from_error(message: &str) -> CoderMutationReasonCode {
    for reason_code in [
        CoderMutationReasonCode::FsPatchInvalidDiff,
        CoderMutationReasonCode::FsPatchUnsupportedBinary,
        CoderMutationReasonCode::FsPatchContextMismatch,
        CoderMutationReasonCode::FsPathOutsideWorkspace,
        CoderMutationReasonCode::FsPathSensitive,
        CoderMutationReasonCode::FsPathSymlinkEscape,
    ] {
        if message.contains(reason_code.as_str()) {
            return reason_code;
        }
    }
    CoderMutationReasonCode::FsApplyFailed
}

#[async_trait]
impl ToolExecutorPort for NativeToolExecutor {
    fn cancellation_safety(
        &self,
        request: &ToolExecutionRequest,
    ) -> zen_agent_ports::ExecutionCancellationSafety {
        if request.tool_name == "native.shell.run" {
            zen_agent_ports::ExecutionCancellationSafety::Cooperative
        } else {
            zen_agent_ports::ExecutionCancellationSafety::BoundedOnly {
                max_wait: std::time::Duration::from_secs(30),
            }
        }
    }

    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        match request.tool_name.as_str() {
            "native.echo" => {
                let input: EchoInput = serde_json::from_str(&request.input_json)?;
                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "echoed_text": input.text,
                        "tool_mode": "native",
                        "workspace_id": request.context.workspace_id,
                        "sandbox_profile": request.context.sandbox_profile.name,
                    })
                    .to_string(),
                ))
            }
            "native.fs.read" => {
                if !request
                    .context
                    .sandbox_profile
                    .allows(SandboxCapability::FilesystemRead)
                {
                    return Err(anyhow!("sandbox missing FilesystemRead"));
                }
                let input: FsReadInput = serde_json::from_str(&request.input_json)?;
                ensure_safe_workspace_path(&input.path)?;
                let path = resolve_workspace_path(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    &input.path,
                    false,
                )?;
                let metadata = fs::metadata(&path)?;
                if metadata.is_dir() {
                    return Err(anyhow!("path is a directory"));
                }

                let bytes = fs::read(&path)?;
                let file_bytes = bytes.len();
                let truncated = file_bytes > MAX_FILE_READ_BYTES;
                let bounded = if truncated {
                    &bytes[..MAX_FILE_READ_BYTES]
                } else {
                    &bytes[..]
                };
                let content = String::from_utf8(bounded.to_vec())?;

                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "path": input.path,
                        "content": content,
                        "bytes": file_bytes,
                        "truncated": truncated,
                    })
                    .to_string(),
                ))
            }
            "native.fs.write" => {
                if !request
                    .context
                    .sandbox_profile
                    .allows(SandboxCapability::FilesystemWrite)
                {
                    return Err(anyhow!("sandbox missing FilesystemWrite"));
                }
                let input: FsWriteInput = serde_json::from_str(&request.input_json)?;
                ensure_safe_workspace_path(&input.path)?;
                if input.content.len() > MAX_FILE_WRITE_BYTES {
                    return Err(anyhow!("write exceeds byte limit"));
                }

                let path = resolve_workspace_path(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    &input.path,
                    true,
                )?;
                if path.exists() && fs::metadata(&path)?.is_dir() {
                    return Err(anyhow!("path is a directory"));
                }
                if let Some(parent) = path.parent() {
                    if !parent.exists() {
                        if input.create_dirs {
                            fs::create_dir_all(parent)?;
                        } else {
                            return Err(anyhow!("parent directory does not exist"));
                        }
                    }
                }
                fs::write(&path, input.content.as_bytes())?;

                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "path": input.path,
                        "bytes_written": input.content.len(),
                    })
                    .to_string(),
                ))
            }
            "native.fs.edit" => {
                if !request
                    .context
                    .sandbox_profile
                    .allows(SandboxCapability::FilesystemWrite)
                {
                    return Err(anyhow!("sandbox missing FilesystemWrite"));
                }
                let input: NativeFsEditInput = serde_json::from_str(&request.input_json)?;
                let outcome = match apply_native_fs_edit_in_directory(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    NativeFsEditApplyContext {
                        input,
                        approval_id: None,
                    },
                ) {
                    Ok(outcome) => outcome,
                    Err(error) => failed_edit_outcome(
                        coder_edit_reason_from_error(&error.to_string()),
                        error.to_string(),
                    ),
                };

                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "contract_kind": "coder_mutation_outcome",
                        "tool_name": outcome.tool_name,
                        "status": outcome.status.as_str(),
                        "changed_files": outcome.changed_files,
                        "approval_id": outcome.approval_id,
                        "rollback_hint": outcome.rollback_hint,
                        "reason_code": outcome.reason_code.map(|code| code.as_str()),
                        "message": outcome.message,
                    })
                    .to_string(),
                ))
            }
            "native.fs.patch" => {
                if !request
                    .context
                    .sandbox_profile
                    .allows(SandboxCapability::FilesystemWrite)
                {
                    return Err(anyhow!("sandbox missing FilesystemWrite"));
                }
                let input: NativeFsPatchInput = serde_json::from_str(&request.input_json)?;
                let outcome = match apply_native_fs_patch_in_directory(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    NativeFsPatchApplyContext {
                        input,
                        approval_id: None,
                    },
                ) {
                    Ok(outcome) => outcome,
                    Err(error) => failed_patch_outcome(
                        coder_patch_reason_from_error(&error.to_string()),
                        error.to_string(),
                    ),
                };

                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "contract_kind": "coder_mutation_outcome",
                        "tool_name": outcome.tool_name,
                        "status": outcome.status.as_str(),
                        "changed_files": outcome.changed_files,
                        "approval_id": outcome.approval_id,
                        "rollback_hint": outcome.rollback_hint,
                        "reason_code": outcome.reason_code.map(|code| code.as_str()),
                        "message": outcome.message,
                    })
                    .to_string(),
                ))
            }
            "native.git.status" => {
                ensure_filesystem_read(&request)?;
                let input: NativeGitStatusInput = serde_json::from_str(&request.input_json)?;
                let result = query_native_git_status_in_directory(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    input,
                )?;
                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "contract_kind": "readonly_git_output",
                        "tool_name": "native.git.status",
                        "query_kind": result.summary.query_kind.as_str(),
                        "state": result.summary.state.as_str(),
                        "repo_root": result.summary.repo_root,
                        "ref_name": result.summary.ref_name,
                        "pathspecs": result.summary.pathspecs,
                        "stdout": result.output_text,
                        "truncated": result.summary.truncated,
                        "original_bytes": result.summary.original_bytes,
                        "output_bytes": result.summary.output_bytes,
                        "reason_code": result.summary.reason_code.map(|code| code.as_str()),
                    })
                    .to_string(),
                ))
            }
            "native.git.log" => {
                ensure_filesystem_read(&request)?;
                let input: NativeGitLogInput = serde_json::from_str(&request.input_json)?;
                let result = query_native_git_log_in_directory(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    input,
                )?;
                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "contract_kind": "readonly_git_output",
                        "tool_name": "native.git.log",
                        "query_kind": result.summary.query_kind.as_str(),
                        "state": result.summary.state.as_str(),
                        "repo_root": result.summary.repo_root,
                        "ref_name": result.summary.ref_name,
                        "pathspecs": result.summary.pathspecs,
                        "stdout": result.output_text,
                        "truncated": result.summary.truncated,
                        "original_bytes": result.summary.original_bytes,
                        "output_bytes": result.summary.output_bytes,
                        "reason_code": result.summary.reason_code.map(|code| code.as_str()),
                    })
                    .to_string(),
                ))
            }
            "native.git.diff" => {
                ensure_filesystem_read(&request)?;
                let input: NativeGitDiffInput = serde_json::from_str(&request.input_json)?;
                let result = query_native_git_diff_in_directory(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    input,
                )?;
                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "contract_kind": "readonly_git_output",
                        "tool_name": "native.git.diff",
                        "query_kind": result.summary.query_kind.as_str(),
                        "state": result.summary.state.as_str(),
                        "repo_root": result.summary.repo_root,
                        "ref_name": result.summary.ref_name,
                        "pathspecs": result.summary.pathspecs,
                        "stdout": result.output_text,
                        "truncated": result.summary.truncated,
                        "original_bytes": result.summary.original_bytes,
                        "output_bytes": result.summary.output_bytes,
                        "reason_code": result.summary.reason_code.map(|code| code.as_str()),
                    })
                    .to_string(),
                ))
            }
            "native.git.show" => {
                ensure_filesystem_read(&request)?;
                let input: NativeGitShowInput = serde_json::from_str(&request.input_json)?;
                let result = query_native_git_show_in_directory(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    input,
                )?;
                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "contract_kind": "readonly_git_output",
                        "tool_name": "native.git.show",
                        "query_kind": result.summary.query_kind.as_str(),
                        "state": result.summary.state.as_str(),
                        "repo_root": result.summary.repo_root,
                        "ref_name": result.summary.ref_name,
                        "pathspecs": result.summary.pathspecs,
                        "stdout": result.output_text,
                        "truncated": result.summary.truncated,
                        "original_bytes": result.summary.original_bytes,
                        "output_bytes": result.summary.output_bytes,
                        "reason_code": result.summary.reason_code.map(|code| code.as_str()),
                    })
                    .to_string(),
                ))
            }
            "native.fs.list" => {
                ensure_filesystem_read(&request)?;
                let input: FsListInput = serde_json::from_str(&request.input_json)?;
                ensure_safe_workspace_path(&input.path)?;
                let root = workspace_root_canonical(&request.context.authorization_root)?;
                let path = resolve_existing_workspace_path(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    &input.path,
                )?;
                let max_depth = clamp_depth(input.max_depth);
                let limit = clamp_limit(input.limit, MAX_FS_LIST_ENTRIES);
                let mut ignored = BTreeSet::new();
                let entries = collect_list_entries(&root, &path, max_depth, &mut ignored)?;
                let original_count = entries.len();
                let normalized_path = workspace_relative_path(&root, &path)?;
                let ignored_directories = ignored_directories_json(ignored);
                let original_value = serde_json::json!({
                    "path": input.path.clone(),
                    "normalized_path": normalized_path.clone(),
                    "entries": entries.clone(),
                    "ignored_directories": ignored_directories.clone(),
                    "original_count": original_count,
                    "returned_count": original_count,
                    "truncated": false,
                    "max_depth": max_depth,
                    "limit": limit,
                });
                let returned_entries = entries.into_iter().take(limit).collect::<Vec<_>>();
                let returned_count = returned_entries.len();
                let value = serde_json::json!({
                    "path": input.path,
                    "normalized_path": normalized_path,
                    "entries": returned_entries,
                    "ignored_directories": ignored_directories,
                    "original_count": original_count,
                    "returned_count": returned_count,
                    "truncated": returned_count < original_count,
                    "max_depth": max_depth,
                    "limit": limit,
                });
                let output = bounded_filesystem_json(
                    value,
                    "entries",
                    original_value,
                    returned_count < original_count,
                    "filesystem_listing_summary",
                )?;

                Ok(ToolExecutionResult::succeeded(output.to_string()))
            }
            "native.fs.glob" => {
                ensure_filesystem_read(&request)?;
                let input: FsGlobInput = serde_json::from_str(&request.input_json)?;
                ensure_safe_workspace_path(&input.path)?;
                ensure_safe_glob_pattern(&input.pattern)?;
                let root = workspace_root_canonical(&request.context.authorization_root)?;
                let path = resolve_existing_workspace_path(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    &input.path,
                )?;
                let limit = clamp_limit(input.limit, MAX_FS_GLOB_MATCHES);
                let mut ignored = BTreeSet::new();
                let entries = collect_all_non_ignored_entries(&root, &path, &mut ignored)?;
                let matches = entries
                    .into_iter()
                    .filter(|entry| glob_matches(&input.pattern, &entry.path))
                    .collect::<Vec<_>>();
                let original_count = matches.len();
                let ignored_directories = ignored_directories_json(ignored);
                let original_value = serde_json::json!({
                    "path": input.path.clone(),
                    "normalized_path": workspace_relative_path(&root, &path)?,
                    "pattern": input.pattern.clone(),
                    "matches": matches.clone(),
                    "ignored_directories": ignored_directories.clone(),
                    "original_count": original_count,
                    "returned_count": original_count,
                    "truncated": false,
                    "limit": limit,
                });
                let returned_matches = matches.into_iter().take(limit).collect::<Vec<_>>();
                let returned_count = returned_matches.len();
                let value = serde_json::json!({
                    "path": input.path,
                    "normalized_path": workspace_relative_path(&root, &path)?,
                    "pattern": input.pattern,
                    "matches": returned_matches,
                    "ignored_directories": ignored_directories,
                    "original_count": original_count,
                    "returned_count": returned_count,
                    "truncated": returned_count < original_count,
                    "limit": limit,
                });
                let output = bounded_filesystem_json(
                    value,
                    "matches",
                    original_value,
                    returned_count < original_count,
                    "filesystem_glob_summary",
                )?;

                Ok(ToolExecutionResult::succeeded(output.to_string()))
            }
            "native.fs.grep" => {
                ensure_filesystem_read(&request)?;
                let input: FsGrepInput = serde_json::from_str(&request.input_json)?;
                validate_grep_query(&input.query)?;
                ensure_safe_workspace_path(&input.path)?;
                ensure_safe_glob_pattern(&input.include)?;
                let root = workspace_root_canonical(&request.context.authorization_root)?;
                let path = resolve_existing_workspace_path(
                    &request.context.authorization_root,
                    &request.context.working_directory,
                    &input.path,
                )?;
                let context_lines = clamp_context_lines(input.context_lines);
                let limit = clamp_limit(input.limit, MAX_FS_GREP_MATCHES);
                let max_file_bytes = clamp_max_file_bytes(input.max_file_bytes);
                let mut ignored = BTreeSet::new();
                let candidate_files =
                    collect_grep_candidate_files(&root, &path, &input.include, &mut ignored)?;
                let mut stats = FsGrepStats::default();
                let mut matches = Vec::new();
                for entry in candidate_files {
                    let file_path = root.join(&entry.path);
                    matches.extend(grep_file(
                        &file_path,
                        &entry.path,
                        &input,
                        context_lines,
                        max_file_bytes,
                        &mut stats,
                    )?);
                }
                let original_count = matches.len();
                let normalized_path = workspace_relative_path(&root, &path)?;
                let ignored_directories = ignored_directories_json(ignored);
                let original_value = serde_json::json!({
                    "path": input.path.clone(),
                    "normalized_path": normalized_path.clone(),
                    "query": input.query.clone(),
                    "include": input.include.clone(),
                    "case_sensitive": input.case_sensitive,
                    "context_lines": context_lines,
                    "matches": matches.clone(),
                    "ignored_directories": ignored_directories.clone(),
                    "searched_file_count": stats.searched_file_count,
                    "skipped_binary_count": stats.skipped_binary_count,
                    "skipped_large_file_count": stats.skipped_large_file_count,
                    "original_count": original_count,
                    "returned_count": original_count,
                    "truncated": false,
                    "limit": limit,
                    "max_file_bytes": max_file_bytes,
                });
                let returned_matches = matches.into_iter().take(limit).collect::<Vec<_>>();
                let returned_count = returned_matches.len();
                let value = serde_json::json!({
                    "path": input.path,
                    "normalized_path": normalized_path,
                    "query": input.query,
                    "include": input.include,
                    "case_sensitive": input.case_sensitive,
                    "context_lines": context_lines,
                    "matches": returned_matches,
                    "ignored_directories": ignored_directories,
                    "searched_file_count": stats.searched_file_count,
                    "skipped_binary_count": stats.skipped_binary_count,
                    "skipped_large_file_count": stats.skipped_large_file_count,
                    "original_count": original_count,
                    "returned_count": returned_count,
                    "truncated": returned_count < original_count,
                    "limit": limit,
                    "max_file_bytes": max_file_bytes,
                });
                let output = bounded_filesystem_json(
                    value,
                    "matches",
                    original_value,
                    returned_count < original_count,
                    "filesystem_grep_summary",
                )?;

                Ok(ToolExecutionResult::succeeded(output.to_string()))
            }
            "native.shell.run" => {
                if !request
                    .context
                    .sandbox_profile
                    .allows(SandboxCapability::Shell)
                {
                    return Err(anyhow!("sandbox missing Shell"));
                }
                let input: ShellRunInput = serde_json::from_str(&request.input_json)?;
                let command_text = input.command.trim();
                if command_text.is_empty() {
                    return Err(anyhow!("command is required"));
                }
                let shell_classification = classify_shell_command(command_text);

                let (mut command, shell_host) = if cfg!(windows) {
                    let shell_host = windows_native_shell_program();
                    let mut command = tokio::process::Command::new(shell_host);
                    command.args(["-NoProfile", "-NonInteractive", "-Command", command_text]);
                    (command, shell_host)
                } else {
                    let mut command = tokio::process::Command::new("/bin/sh");
                    command.args(["-c", command_text]);
                    (command, "sh")
                };
                command.current_dir(&request.context.working_directory);
                command.kill_on_drop(true);
                command.stdout(Stdio::piped());
                command.stderr(Stdio::piped());
                let mut redacted_env_count = 0_u32;
                for (name, _) in std::env::vars() {
                    if should_redact_env_var(&name) {
                        command.env_remove(name);
                        redacted_env_count += 1;
                    }
                }

                let started_at = std::time::Instant::now();
                let child = command.spawn().map_err(|error| {
                    if cfg!(windows) && error.kind() == std::io::ErrorKind::NotFound {
                        anyhow!(
                            "native.shell.run requires PowerShell 7+ (`pwsh` on PATH); \
                             Windows PowerShell 5.1 is not used. Install: \
                             https://aka.ms/powershell  (error: {error})"
                        )
                    } else {
                        anyhow!("failed to spawn shell host `{shell_host}`: {error}")
                    }
                })?;
                let output = match tokio::time::timeout(
                    std::time::Duration::from_secs(MAX_SHELL_EXECUTION_SECS),
                    child.wait_with_output(),
                )
                .await
                {
                    Ok(output) => output?,
                    Err(_) => {
                        return Ok(ToolExecutionResult::succeeded(
                            serde_json::json!({
                                "exit_code": -1,
                                "stdout": "",
                                "stderr": "",
                                "stdout_truncated": false,
                                "stderr_truncated": false,
                                "redacted_env_count": redacted_env_count,
                                "timed_out": true,
                                "timeout_secs": MAX_SHELL_EXECUTION_SECS,
                                "elapsed_ms": started_at.elapsed().as_millis() as u64,
                                "kill_status": "killed_after_timeout",
                                "shell_host": shell_host,
                                "shell_classification": shell_classification.classification,
                                "shell_reason_code": shell_classification.reason_code,
                            })
                            .to_string(),
                        ));
                    }
                };

                let (stdout, stdout_truncated) = truncate_output(&output.stdout);
                let (stderr, stderr_truncated) = truncate_output(&output.stderr);

                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "exit_code": output.status.code().unwrap_or(-1),
                        "stdout": stdout,
                        "stderr": stderr,
                        "stdout_truncated": stdout_truncated,
                        "stderr_truncated": stderr_truncated,
                        "redacted_env_count": redacted_env_count,
                        "timed_out": false,
                        "timeout_secs": MAX_SHELL_EXECUTION_SECS,
                        "elapsed_ms": started_at.elapsed().as_millis() as u64,
                        "kill_status": "not_needed",
                        "shell_host": shell_host,
                        "shell_classification": shell_classification.classification,
                        "shell_reason_code": shell_classification.reason_code,
                    })
                    .to_string(),
                ))
            }
            other => Err(anyhow!("unsupported native tool: {other}")),
        }
    }
}
