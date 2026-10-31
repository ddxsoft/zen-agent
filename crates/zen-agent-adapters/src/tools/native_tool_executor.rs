use crate::filesystem_access::bounded_io::utf8_prefix;
use crate::filesystem_access::handles::PinnedWorkspace;
use crate::filesystem_access::path_policy::{is_sensitive_path, validate_path_syntax};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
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
use super::filesystem_contract::{decode_native_input, FsReadInput, FsReadResult, FsWriteInput};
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PathSafetyClassification {
    pub state: String,
    pub reason_code: String,
    pub normalized_path_hint: String,
}

const MAX_FILE_READ_BYTES: usize = 65_536;
const MAX_FILE_WRITE_BYTES: usize = 65_536;
const MAX_FS_RESULT_BYTES: usize = 64 * 1024;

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

    if is_sensitive_path(Path::new(&normalized)) || validate_path_syntax(path).is_err() {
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
    if is_sensitive_path(Path::new(trimmed)) || validate_path_syntax(Path::new(trimmed)).is_err() {
        return Err(anyhow!(
            "sensitive path blocked (readiness.path.sensitive_path)"
        ));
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

fn validate_glob_pattern(pattern: &str) -> Result<()> {
    let trimmed = pattern.trim();
    let path = Path::new(trimmed);
    if trimmed.is_empty()
        || pattern.len() > 1024
        || pattern.split('/').count() > 64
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
            "native.web.search" | "native.web.fetch" | "knowledge.search" | "knowledge.fetch" | "knowledge.feedback" | "knowledge.usage_report" | "native.history.search" | "native.history.read" => {
                Ok(ToolExecutionResult::failed_with_evidence(
                    "retrieval.runtime_required".to_owned(),
                    serde_json::json!({"state":"failed","reason_code":"retrieval.runtime_required","dispatched":false}).to_string(),
                ))
            }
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
                let input: FsReadInput = decode_native_input(&request.input_json)?;
                ensure_safe_workspace_path(&input.path)?;
                if !(4..=MAX_FILE_READ_BYTES).contains(&input.max_bytes) {
                    return Err(anyhow!("fs.invalid_limit"));
                }
                let workspace = PinnedWorkspace::open(&request.context.authorization_root)?;
                let mut opened = workspace
                    .open_regular(&request.context.working_directory, Path::new(&input.path))?;
                let file_size = opened.observation().size;
                let file_version = opened.observation().version_token();
                if input
                    .expected_version
                    .as_ref()
                    .is_some_and(|version| version != &file_version)
                {
                    return Err(anyhow!("fs.resource_changed"));
                }
                if input.offset_bytes > file_size {
                    return Err(anyhow!("fs.invalid_offset"));
                }
                opened
                    .file_mut()
                    .seek(SeekFrom::Start(input.offset_bytes))?;
                let mut buffer = Vec::new();
                opened
                    .file_mut()
                    .take(input.max_bytes as u64 + 1)
                    .read_to_end(&mut buffer)?;
                opened.verify_unchanged()?;
                if buffer
                    .first()
                    .is_some_and(|byte| (0x80..=0xbf).contains(byte))
                {
                    return Err(anyhow!("fs.invalid_offset"));
                }
                let at_eof = buffer.len() <= input.max_bytes;
                let content =
                    utf8_prefix(&buffer[..buffer.len().min(input.max_bytes)], at_eof)?.to_owned();
                let returned_bytes = content.len();
                let next = input
                    .offset_bytes
                    .checked_add(returned_bytes as u64)
                    .ok_or_else(|| anyhow!("fs.offset_overflow"))?;
                let result = FsReadResult {
                    path: input.path,
                    content,
                    bytes: file_size,
                    truncated: next < file_size,
                    offset_bytes: input.offset_bytes,
                    returned_bytes,
                    next_offset_bytes: (next < file_size).then_some(next),
                    file_version,
                };
                Ok(ToolExecutionResult::succeeded(
                    super::filesystem_result::finish_read_result(result, MAX_FS_RESULT_BYTES)?,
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
                let input: FsWriteInput = decode_native_input(&request.input_json)?;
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
                let workspace = PinnedWorkspace::open(&request.context.authorization_root)?;
                let parent = workspace.pin_parent(
                    &request.context.working_directory,
                    Path::new(&input.path),
                    input.create_dirs,
                )?;
                let mut opened = if path.exists() {
                    parent.open_existing(true)?
                } else {
                    parent.create_regular(input.create_dirs)?
                };
                opened.replace_content(input.content.as_bytes())?;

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
                let input: NativeFsEditInput = decode_native_input(&request.input_json)?;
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
                let input: NativeFsPatchInput = decode_native_input(&request.input_json)?;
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
            "native.fs.list" | "native.fs.glob" | "native.fs.grep" => {
                ensure_filesystem_read(&request)?;
                Ok(ToolExecutionResult::succeeded(
                    super::filesystem_walk::run_scan(&request)?,
                ))
            }
            "native.shell.run" => Err(anyhow!("sandbox.backend_unavailable")),
            other => Err(anyhow!("unsupported native tool: {other}")),
        }
    }
}
