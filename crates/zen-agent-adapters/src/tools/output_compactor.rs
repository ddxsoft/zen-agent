use anyhow::Result;
use async_trait::async_trait;
use serde_json::json;
use zen_agent_domain::{ToolOutputCompactionEvidence, ToolOutputCompactionRule};
use zen_agent_ports::{
    ToolOutputCompactionRequest, ToolOutputCompactionResult, ToolOutputCompactorPort,
};

#[derive(Debug, Default, Clone)]
pub struct BuiltinToolOutputCompactor;

#[async_trait]
impl ToolOutputCompactorPort for BuiltinToolOutputCompactor {
    async fn compact_tool_output(
        &self,
        request: ToolOutputCompactionRequest,
    ) -> Result<ToolOutputCompactionResult> {
        let original_byte_count = request.original_output_json.len();
        let (rule, compacted_output_json) =
            compact_output(&request.tool_name, &request.original_output_json)?;
        let compacted_byte_count = compacted_output_json.len();
        let evidence = ToolOutputCompactionEvidence::new(
            request.tool_call_id,
            request.tool_name,
            rule,
            original_byte_count,
            compacted_byte_count,
            None,
        )?;

        Ok(ToolOutputCompactionResult {
            compacted_output_json,
            evidence,
        })
    }
}

fn compact_output(
    tool_name: &str,
    original_output_json: &str,
) -> Result<(ToolOutputCompactionRule, String)> {
    if tool_name != "native.shell.run" {
        return Ok((
            ToolOutputCompactionRule::None,
            original_output_json.to_owned(),
        ));
    }

    let parsed: serde_json::Value = serde_json::from_str(original_output_json)?;
    let stdout = parsed
        .get("stdout")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let stderr = parsed
        .get("stderr")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let exit_code = parsed
        .get("exit_code")
        .and_then(|value| value.as_i64())
        .unwrap_or(-1);
    let stdout_truncated = parsed
        .get("stdout_truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let stderr_truncated = parsed
        .get("stderr_truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

    if stdout.contains("git status") {
        return Ok((
            ToolOutputCompactionRule::GitStatusSummary,
            json!({
                "exit_code": exit_code,
                "summary_kind": "git_status",
                "selected_lines": select_git_status_lines(stdout),
                "stderr": summarize_tail(stderr, 8),
                "stdout_truncated": stdout_truncated,
                "stderr_truncated": stderr_truncated,
            })
            .to_string(),
        ));
    }

    if stdout.contains("cargo test") || stdout.contains("test result:") {
        return Ok((
            ToolOutputCompactionRule::CargoTestSummary,
            json!({
                "exit_code": exit_code,
                "summary_kind": "cargo_test",
                "selected_lines": select_cargo_test_lines(stdout),
                "stderr": summarize_tail(stderr, 12),
                "stdout_truncated": stdout_truncated,
                "stderr_truncated": stderr_truncated,
            })
            .to_string(),
        ));
    }

    Ok((
        ToolOutputCompactionRule::ShellOutputHeadTail,
        json!({
            "exit_code": exit_code,
            "summary_kind": "shell_head_tail",
            "stdout_head": first_lines(stdout, 12),
            "stdout_tail": last_lines(stdout, 12),
            "stderr_tail": last_lines(stderr, 8),
            "stdout_line_count": stdout.lines().count(),
            "stderr_line_count": stderr.lines().count(),
            "stdout_truncated": stdout_truncated,
            "stderr_truncated": stderr_truncated,
        })
        .to_string(),
    ))
}

fn first_lines(text: &str, limit: usize) -> Vec<String> {
    text.lines()
        .take(limit)
        .map(|line| line.to_owned())
        .collect()
}

fn last_lines(text: &str, limit: usize) -> Vec<String> {
    let mut lines: Vec<String> = text.lines().map(|line| line.to_owned()).collect();
    if lines.len() > limit {
        lines.drain(0..lines.len() - limit);
    }
    lines
}

fn summarize_tail(text: &str, limit: usize) -> Vec<String> {
    last_lines(text, limit)
}

fn select_git_status_lines(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter(|line| {
            line.contains("On branch")
                || line.contains("Changes to be committed")
                || line.contains("Changes not staged")
                || line.contains("Untracked files")
                || line.contains("modified:")
                || line.contains("new file:")
                || line.contains("deleted:")
                || line.contains("both modified:")
        })
        .take(16)
        .map(|line| line.to_owned())
        .collect()
}

fn select_cargo_test_lines(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter(|line| {
            line.contains("cargo test")
                || line.contains("Compiling ")
                || line.contains("error[")
                || line.contains("test result:")
                || line.contains("failures:")
                || line.contains("FAILED")
                || line.contains("passed;")
        })
        .take(20)
        .map(|line| line.to_owned())
        .collect()
}
