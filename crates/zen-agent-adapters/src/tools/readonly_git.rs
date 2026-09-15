use std::path::Path;

use anyhow::{anyhow, Result};
use serde::Deserialize;
use zen_agent_domain::ReadonlyGitOutputSummary;

const BACKEND_UNAVAILABLE: &str = "sandbox.backend_unavailable";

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
    query_native_git_status_in_directory(workspace_root, workspace_root, input)
}

pub(crate) fn query_native_git_status_in_directory(
    _authorization_root: &Path,
    _working_directory: &Path,
    _input: NativeGitStatusInput,
) -> Result<ReadonlyGitQueryRecord> {
    Err(anyhow!(BACKEND_UNAVAILABLE))
}

pub fn query_native_git_log(
    workspace_root: &Path,
    input: NativeGitLogInput,
) -> Result<ReadonlyGitQueryRecord> {
    query_native_git_log_in_directory(workspace_root, workspace_root, input)
}

pub(crate) fn query_native_git_log_in_directory(
    _authorization_root: &Path,
    _working_directory: &Path,
    _input: NativeGitLogInput,
) -> Result<ReadonlyGitQueryRecord> {
    Err(anyhow!(BACKEND_UNAVAILABLE))
}

pub fn query_native_git_diff(
    workspace_root: &Path,
    input: NativeGitDiffInput,
) -> Result<ReadonlyGitQueryRecord> {
    query_native_git_diff_in_directory(workspace_root, workspace_root, input)
}

pub(crate) fn query_native_git_diff_in_directory(
    _authorization_root: &Path,
    _working_directory: &Path,
    _input: NativeGitDiffInput,
) -> Result<ReadonlyGitQueryRecord> {
    Err(anyhow!(BACKEND_UNAVAILABLE))
}

pub fn query_native_git_show(
    workspace_root: &Path,
    input: NativeGitShowInput,
) -> Result<ReadonlyGitQueryRecord> {
    query_native_git_show_in_directory(workspace_root, workspace_root, input)
}

pub(crate) fn query_native_git_show_in_directory(
    _authorization_root: &Path,
    _working_directory: &Path,
    _input: NativeGitShowInput,
) -> Result<ReadonlyGitQueryRecord> {
    Err(anyhow!(BACKEND_UNAVAILABLE))
}

fn bool_true() -> bool {
    true
}
