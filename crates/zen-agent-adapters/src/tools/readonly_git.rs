use std::path::Path;

use anyhow::{anyhow, Result};
use serde::Deserialize;
use zen_agent_domain::ReadonlyGitOutputSummary;
use zen_agent_domain::{
    ReadonlyGitDiffScope, ReadonlyGitQueryKind, ReadonlyGitQueryWire, READONLY_GIT_QUERY_REVISION,
};

const BACKEND_UNAVAILABLE: &str = "sandbox.backend_unavailable";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeGitStatusInput {
    #[serde(default = "bool_true")]
    pub include_branch: bool,
    pub max_output_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeGitLogInput {
    pub max_count: Option<u32>,
    pub ref_name: Option<String>,
    pub max_output_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeGitDiffInput {
    pub scope: Option<String>,
    #[serde(default)]
    pub pathspecs: Vec<String>,
    pub max_output_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeGitShowInput {
    #[serde(alias = "ref")]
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

pub fn parse_native_git_input(tool_name: &str, input_json: &str) -> Result<ReadonlyGitQueryWire> {
    anyhow::ensure!(
        input_json.len() <= zen_agent_domain::READONLY_GIT_WIRE_LIMIT,
        "git.input_budget"
    );
    let value: serde_json::Value = serde_json::from_str(input_json)?;
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("git.input_invalid"))?;
    anyhow::ensure!(
        object.values().all(|value| !value.is_null()),
        "git.input_invalid"
    );
    let mut query = ReadonlyGitQueryWire {
        schema_revision: READONLY_GIT_QUERY_REVISION.into(),
        query_kind: ReadonlyGitQueryKind::Status,
        ref_name: None,
        pathspecs: vec![],
        include_branch: true,
        max_count: 20,
        scope: ReadonlyGitDiffScope::WorkingTree,
        max_output_bytes: 65_536,
    };
    match tool_name {
        "native.git.status" => {
            let input: NativeGitStatusInput = serde_json::from_str(input_json)?;
            query.include_branch = input.include_branch;
            query.max_output_bytes = input.max_output_bytes.unwrap_or(65_536);
        }
        "native.git.log" => {
            let input: NativeGitLogInput = serde_json::from_str(input_json)?;
            query.query_kind = ReadonlyGitQueryKind::Log;
            query.ref_name = Some(input.ref_name.unwrap_or_else(|| "HEAD".into()));
            query.max_count = input.max_count.unwrap_or(20);
            query.max_output_bytes = input.max_output_bytes.unwrap_or(65_536);
        }
        "native.git.diff" => {
            let input: NativeGitDiffInput = serde_json::from_str(input_json)?;
            query.query_kind = ReadonlyGitQueryKind::Diff;
            query.scope = match input.scope.as_deref().unwrap_or("working_tree") {
                "working_tree" => ReadonlyGitDiffScope::WorkingTree,
                "staged" => ReadonlyGitDiffScope::Staged,
                _ => return Err(anyhow!("git.scope_invalid")),
            };
            query.pathspecs = input.pathspecs;
            query.max_output_bytes = input.max_output_bytes.unwrap_or(65_536);
        }
        "native.git.show" => {
            let input: NativeGitShowInput = serde_json::from_str(input_json)?;
            query.query_kind = ReadonlyGitQueryKind::Show;
            query.ref_name = Some(input.ref_name);
            query.pathspecs = input.path.into_iter().collect();
            query.max_output_bytes = input.max_output_bytes.unwrap_or(65_536);
        }
        _ => return Err(anyhow!("git.tool_unsupported")),
    }
    query.validate()?;
    Ok(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readonly_git_parser_rejects_duplicate_keys_without_value_roundtrip() {
        assert!(
            parse_native_git_input("native.git.log", r#"{"max_count":1,"max_count":2}"#).is_err()
        );
        assert!(parse_native_git_input(
            "native.git.show",
            r#"{"ref_name":"HEAD","ref_name":"main"}"#
        )
        .is_err());
    }
    #[test]
    fn readonly_git_parser_enforces_utf8_byte_and_path_count_budgets() {
        let render = |path: String| serde_json::json!({"ref_name":"HEAD","path":path}).to_string();
        assert!(parse_native_git_input("native.git.show", &render("汉".repeat(1024))).is_ok());
        assert!(parse_native_git_input("native.git.show", &render("汉".repeat(2000))).is_err());
        let paths = serde_json::json!({"pathspecs": vec!["notes.txt"; 129]}).to_string();
        assert!(parse_native_git_input("native.git.diff", &paths).is_err());
        assert!(parse_native_git_input("native.git.status", &" ".repeat(65_537)).is_err());
    }
}
