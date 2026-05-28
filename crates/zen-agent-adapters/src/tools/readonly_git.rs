use std::path::Path;
use std::process::Command;

use anyhow::{anyhow, Result};
use serde::Deserialize;
use zen_agent_domain::{
    CoderMutationReasonCode, ReadonlyGitOutputState, ReadonlyGitOutputSummary,
    ReadonlyGitQueryKind, WorkspacePathSafetyState,
};

use super::coder_paths::{canonical_workspace_root, classify_workspace_mutation_path};

const DEFAULT_MAX_OUTPUT_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NativeGitStatusInput {
    #[serde(default = "bool_true")]
    pub include_branch: bool,
    pub max_output_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NativeGitLogInput {
    pub max_count: Option<u32>,
    pub ref_name: Option<String>,
    pub max_output_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NativeGitDiffInput {
    pub scope: Option<String>,
    #[serde(default)]
    pub pathspecs: Vec<String>,
    pub max_output_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NativeGitShowInput {
    pub ref_name: String,
    pub path: Option<String>,
    pub max_output_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadonlyGitQueryRecord {
    pub summary: ReadonlyGitOutputSummary,
    pub output_text: String,
}

pub fn query_native_git_status(
    workspace_root: &Path,
    input: NativeGitStatusInput,
) -> Result<ReadonlyGitQueryRecord> {
    let root = canonical_workspace_root(workspace_root)?;
    if !root.join(".git").exists() {
        return Ok(repo_missing_summary(root, ReadonlyGitQueryKind::Status));
    }
    let mut args = vec!["status".to_owned(), "--porcelain=v1".to_owned()];
    if input.include_branch {
        args.push("--branch".to_owned());
    }
    run_git_query(
        &root,
        ReadonlyGitQueryKind::Status,
        None,
        Vec::new(),
        args,
        max_output_bytes(input.max_output_bytes),
    )
}

pub fn query_native_git_log(
    workspace_root: &Path,
    input: NativeGitLogInput,
) -> Result<ReadonlyGitQueryRecord> {
    let root = canonical_workspace_root(workspace_root)?;
    if !root.join(".git").exists() {
        return Ok(repo_missing_summary(root, ReadonlyGitQueryKind::Log));
    }
    let ref_name = input.ref_name.unwrap_or_else(|| "HEAD".to_owned());
    validate_ref_name(&ref_name)?;
    let max_count = input.max_count.unwrap_or(10).clamp(1, 100);
    run_git_query(
        &root,
        ReadonlyGitQueryKind::Log,
        Some(ref_name.clone()),
        Vec::new(),
        vec![
            "log".to_owned(),
            format!("--max-count={max_count}"),
            "--format=%h %s".to_owned(),
            ref_name,
        ],
        max_output_bytes(input.max_output_bytes),
    )
}

pub fn query_native_git_diff(
    workspace_root: &Path,
    input: NativeGitDiffInput,
) -> Result<ReadonlyGitQueryRecord> {
    let root = canonical_workspace_root(workspace_root)?;
    if !root.join(".git").exists() {
        return Ok(repo_missing_summary(root, ReadonlyGitQueryKind::Diff));
    }
    let scope = input.scope.unwrap_or_else(|| "working_tree".to_owned());
    let validated_pathspecs = validate_pathspecs(&root, &input.pathspecs)?;
    let mut args = match scope.as_str() {
        "working_tree" => vec!["diff".to_owned(), "--no-ext-diff".to_owned()],
        "staged" => vec![
            "diff".to_owned(),
            "--cached".to_owned(),
            "--no-ext-diff".to_owned(),
        ],
        "head" => vec![
            "diff".to_owned(),
            "--no-ext-diff".to_owned(),
            "HEAD".to_owned(),
        ],
        _ => return Err(anyhow!(CoderMutationReasonCode::GitCommandFailed.as_str())),
    };
    if !validated_pathspecs.is_empty() {
        args.push("--".to_owned());
        args.extend(validated_pathspecs.iter().cloned());
    }
    run_git_query(
        &root,
        ReadonlyGitQueryKind::Diff,
        if scope == "head" {
            Some("HEAD".to_owned())
        } else {
            None
        },
        validated_pathspecs,
        args,
        max_output_bytes(input.max_output_bytes),
    )
}

pub fn query_native_git_show(
    workspace_root: &Path,
    input: NativeGitShowInput,
) -> Result<ReadonlyGitQueryRecord> {
    let root = canonical_workspace_root(workspace_root)?;
    if !root.join(".git").exists() {
        return Ok(repo_missing_summary(root, ReadonlyGitQueryKind::Show));
    }
    validate_ref_name(&input.ref_name)?;
    let pathspecs = if let Some(path) = input.path.as_deref() {
        vec![validate_single_pathspec(&root, path)?]
    } else {
        Vec::new()
    };
    let target = if let Some(path) = pathspecs.first() {
        format!("{}:{}", input.ref_name, path)
    } else {
        input.ref_name.clone()
    };
    run_git_query(
        &root,
        ReadonlyGitQueryKind::Show,
        Some(input.ref_name),
        pathspecs,
        vec!["show".to_owned(), "--no-ext-diff".to_owned(), target],
        max_output_bytes(input.max_output_bytes),
    )
}

fn run_git_query(
    workspace_root: &Path,
    query_kind: ReadonlyGitQueryKind,
    ref_name: Option<String>,
    pathspecs: Vec<String>,
    args: Vec<String>,
    max_output_bytes: u64,
) -> Result<ReadonlyGitQueryRecord> {
    let output = Command::new("git")
        .args(&args)
        .current_dir(workspace_root)
        .output()?;
    if !output.status.success() {
        return Err(anyhow!(CoderMutationReasonCode::GitCommandFailed.as_str()));
    }
    let stdout = String::from_utf8(output.stdout)?;
    let original_bytes = stdout.len() as u64;
    let truncated = original_bytes > max_output_bytes;
    let output_text = if truncated {
        stdout
            .chars()
            .take(max_output_bytes as usize)
            .collect::<String>()
    } else {
        stdout
    };
    let state = if truncated {
        ReadonlyGitOutputState::Truncated
    } else {
        ReadonlyGitOutputState::Ready
    };
    let reason_code = if truncated {
        Some(CoderMutationReasonCode::GitOutputTruncated)
    } else {
        Some(CoderMutationReasonCode::GitReadonly)
    };

    Ok(ReadonlyGitQueryRecord {
        summary: ReadonlyGitOutputSummary {
            query_kind,
            workspace_root: workspace_root.to_string_lossy().to_string(),
            state,
            repo_root: Some(workspace_root.to_string_lossy().to_string()),
            ref_name,
            pathspecs,
            truncated,
            original_bytes,
            output_bytes: output_text.len() as u64,
            reason_code,
        },
        output_text,
    })
}

fn repo_missing_summary(
    workspace_root: std::path::PathBuf,
    query_kind: ReadonlyGitQueryKind,
) -> ReadonlyGitQueryRecord {
    ReadonlyGitQueryRecord {
        summary: ReadonlyGitOutputSummary {
            query_kind,
            workspace_root: workspace_root.to_string_lossy().to_string(),
            state: ReadonlyGitOutputState::RepoMissing,
            repo_root: None,
            ref_name: None,
            pathspecs: Vec::new(),
            truncated: false,
            original_bytes: 0,
            output_bytes: 0,
            reason_code: Some(CoderMutationReasonCode::GitRepoMissing),
        },
        output_text: String::new(),
    }
}

fn validate_ref_name(ref_name: &str) -> Result<()> {
    let valid = !ref_name.trim().is_empty()
        && !ref_name.starts_with('-')
        && ref_name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '_' | '-' | '.'));
    if valid {
        Ok(())
    } else {
        Err(anyhow!(CoderMutationReasonCode::GitRefInvalid.as_str()))
    }
}

fn validate_pathspecs(workspace_root: &Path, pathspecs: &[String]) -> Result<Vec<String>> {
    pathspecs
        .iter()
        .map(|path| validate_single_pathspec(workspace_root, path))
        .collect()
}

fn validate_single_pathspec(workspace_root: &Path, path: &str) -> Result<String> {
    let safety = classify_workspace_mutation_path(workspace_root, path);
    if safety.state != WorkspacePathSafetyState::InsideWorkspace {
        return Err(anyhow!(CoderMutationReasonCode::GitPathspecInvalid.as_str()));
    }
    Ok(path.replace('\\', "/"))
}

fn max_output_bytes(value: Option<u64>) -> u64 {
    value
        .unwrap_or(DEFAULT_MAX_OUTPUT_BYTES)
        .clamp(1, DEFAULT_MAX_OUTPUT_BYTES)
}

fn bool_true() -> bool {
    true
}
