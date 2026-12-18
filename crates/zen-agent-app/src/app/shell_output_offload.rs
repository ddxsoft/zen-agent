//! Redacted large-output offload for `native.shell.run` (v0.31.0).

use anyhow::Result;
use zen_agent_ports::{ProgramOutputArtifactPort, StoreProgramOutputCommand};

pub(crate) const SHELL_INLINE_BUDGET_BYTES: usize = 32 * 1024;
pub(crate) const SHELL_OFFLOAD_MAX_BYTES: u64 =
    zen_agent_domain::SHELL_OFFLOAD_OUTPUT_MAX_BYTES;
pub(crate) const SHELL_ARTIFACT_PREFIX: &str = "shell_";

pub(crate) struct ShellOffloadContext<'a> {
    pub artifacts: Option<&'a dyn ProgramOutputArtifactPort>,
    pub workspace_id: &'a str,
    pub session_id: &'a str,
    pub execution_id: &'a str,
}

/// Rewrites one shell result JSON: always adds `content_trust`; when stdout or
/// stderr exceeds the inline budget (or the executor truncated), stores the
/// redacted streams and replaces them with bounded redacted previews.
pub(crate) async fn offload_shell_result(
    result_json: &str,
    ctx: ShellOffloadContext<'_>,
) -> Result<String> {
    let mut value: serde_json::Value = serde_json::from_str(result_json)?;
    let obj = value
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("shell.offload.result_invalid"))?;
    obj.insert(
        "content_trust".into(),
        "untrusted_external_tool_output".into(),
    );

    let stdout = obj
        .get("stdout")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_owned();
    let stderr = obj
        .get("stderr")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_owned();
    let stdout_truncated = obj
        .get("stdout_truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let stderr_truncated = obj
        .get("stderr_truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let truncated = stdout_truncated || stderr_truncated;
    let over = stdout.len() > SHELL_INLINE_BUDGET_BYTES
        || stderr.len() > SHELL_INLINE_BUDGET_BYTES
        || truncated;
    if !over {
        return Ok(value.to_string());
    }

    // Redact FIRST: both the stored bytes and the inline preview derive from it.
    let stdout_r = redact_shell_stream(&stdout, stdout_truncated);
    let stderr_r = redact_shell_stream(&stderr, stderr_truncated);
    let redacted_count =
        count_redactions(&stdout, &stdout_r) + count_redactions(&stderr, &stderr_r);

    let stored = match ctx.artifacts {
        Some(store) => match store
            .store_run_output(StoreProgramOutputCommand {
                workspace_id: ctx.workspace_id.to_owned(),
                session_id: ctx.session_id.to_owned(),
                run_id: format!("{SHELL_ARTIFACT_PREFIX}{}", ctx.execution_id),
                stdout: stdout_r.clone(),
                stderr: stderr_r.clone(),
                redacted_secret_count: redacted_count,
                executor_truncated: truncated,
                max_bytes: SHELL_OFFLOAD_MAX_BYTES,
            })
            .await
        {
            Ok(refs) => Some(refs),
            Err(error) => {
                tracing::warn!(%error, "shell output offload failed");
                None
            }
        },
        None => None,
    };
    let obj = value
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("shell.offload.result_invalid"))?;
    obj.insert("stdout".into(), bounded_preview(&stdout_r).into());
    obj.insert("stderr".into(), bounded_preview(&stderr_r).into());
    match stored {
        Some(refs) => {
            obj.insert("output_artifacts".into(), serde_json::to_value(&refs)?);
        }
        None => {
            obj.insert("output_artifacts_unavailable".into(), true.into());
        }
    }
    Ok(value.to_string())
}

fn redact_shell_stream(text: &str, truncated: bool) -> String {
    let redacted = zen_agent_domain::redact_credential_text(text);
    if truncated {
        redact_truncated_url_userinfo(&redacted)
    } else {
        redacted
    }
}

/// A truncated stream can end inside a URL authority before the `@` that marks
/// userinfo (`https://user:pass`), which the complete-URL rule cannot see.
/// Only the trailing URL segment reaching EOF is considered, and only when it
/// looks like `user:pass` (authority-only, contains `:`).
fn redact_truncated_url_userinfo(text: &str) -> String {
    let Some(marker) = text.rfind("://") else {
        return text.to_owned();
    };
    let tail = &text[marker + 3..];
    if tail.is_empty() || tail.chars().any(char::is_whitespace) {
        return text.to_owned();
    }
    if tail.contains(['/', '?', '#', '@']) {
        return text.to_owned();
    }
    let Some(colon) = tail.find(':') else {
        return text.to_owned();
    };
    if colon == 0 || colon + 1 >= tail.len() {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut start = marker;
    while start > 0
        && (bytes[start - 1].is_ascii_alphanumeric()
            || matches!(bytes[start - 1], b'+' | b'-' | b'.'))
    {
        start -= 1;
    }
    if start == marker {
        return text.to_owned();
    }
    format!("{}://[REDACTED]", &text[..marker])
}

fn count_redactions(before: &str, after: &str) -> u64 {
    after
        .matches("[REDACTED]")
        .count()
        .saturating_sub(before.matches("[REDACTED]").count()) as u64
}

/// Head + tail preview on UTF-8 boundaries, with the omitted byte count.
/// The final preview (including the omission marker) stays within the inline
/// budget so honest output sizes are never silently re-expanded.
fn bounded_preview(text: &str) -> String {
    if text.len() <= SHELL_INLINE_BUDGET_BYTES {
        return text.to_owned();
    }
    let marker = |omitted: usize| {
        format!("\n... [{omitted} bytes omitted; read via native.shell.output_read] ...\n")
    };
    let marker_upper = marker(text.len()).len();
    let content_budget = SHELL_INLINE_BUDGET_BYTES.saturating_sub(marker_upper);
    let mut head_end = content_budget / 2;
    while head_end > 0 && !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = text.len() - (content_budget - head_end);
    while tail_start < text.len() && !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    format!(
        "{}{}{}",
        &text[..head_end],
        marker(tail_start - head_end),
        &text[tail_start..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use zen_agent_domain::{ProgramOutputArtifacts, ProgramOutputSlice};
    use zen_agent_ports::ReadProgramOutputSliceQuery;

    #[derive(Default)]
    struct FakeArtifactStore {
        commands: Mutex<Vec<StoreProgramOutputCommand>>,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl ProgramOutputArtifactPort for FakeArtifactStore {
        async fn store_run_output(
            &self,
            command: StoreProgramOutputCommand,
        ) -> Result<ProgramOutputArtifacts> {
            self.commands.lock().expect("lock").push(command.clone());
            if self.fail {
                anyhow::bail!("disk full");
            }
            Ok(ProgramOutputArtifacts {
                artifact_id: command.run_id.clone(),
                stdout_path: format!("program-outputs/{}.stdout", command.run_id),
                stderr_path: format!("program-outputs/{}.stderr", command.run_id),
                stdout_bytes: command.stdout.len() as u64,
                stderr_bytes: command.stderr.len() as u64,
                redacted_secret_count: command.redacted_secret_count,
                artifact_truncated: command.executor_truncated,
            })
        }

        async fn read_slice(&self, _query: ReadProgramOutputSliceQuery) -> Result<ProgramOutputSlice> {
            anyhow::bail!("not used")
        }

        async fn cleanup_session(&self, _workspace_id: &str, _session_id: &str) -> Result<u64> {
            Ok(0)
        }
    }

    fn context<'a>(artifacts: Option<&'a FakeArtifactStore>) -> ShellOffloadContext<'a> {
        ShellOffloadContext {
            artifacts: artifacts.map(|store| store as &dyn ProgramOutputArtifactPort),
            workspace_id: "workspace-1",
            session_id: "session-1",
            execution_id: "exec-1",
        }
    }

    #[tokio::test]
    async fn small_output_passes_through_untouched_except_content_trust() {
        let store = FakeArtifactStore::default();
        let input = r#"{"exit_code":0,"stdout":"ok\n","stderr":"warn\n","stdout_truncated":false,"stderr_truncated":false,"timed_out":false}"#;
        let output = offload_shell_result(input, context(Some(&store)))
            .await
            .expect("offload");
        let value: serde_json::Value = serde_json::from_str(&output).expect("json");
        assert_eq!(value["exit_code"], 0);
        assert_eq!(value["stdout"], "ok\n");
        assert_eq!(value["stderr"], "warn\n");
        assert_eq!(value["timed_out"], false);
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert!(value.get("output_artifacts").is_none());
        assert!(value.get("output_artifacts_unavailable").is_none());
        assert!(store.commands.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn large_output_is_redacted_before_store_and_inline_is_bounded() {
        let store = FakeArtifactStore::default();
        let mut stdout = String::from(
            "start https://b.oss-cn-beijing.aliyuncs.com/x.mp4?OSSAccessKeyId=AK&Signature=S&Expires=1 token sk-live-secret-value\n",
        );
        stdout.push_str(&"x".repeat(200 * 1024));
        let input = serde_json::json!({
            "exit_code": 0,
            "stdout": stdout,
            "stderr": "",
            "stdout_truncated": false,
            "stderr_truncated": false,
        })
        .to_string();
        let output = offload_shell_result(&input, context(Some(&store)))
            .await
            .expect("offload");
        let commands = store.commands.lock().expect("lock");
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].run_id, "shell_exec-1");
        assert_eq!(commands[0].workspace_id, "workspace-1");
        assert_eq!(commands[0].session_id, "session-1");
        assert!(!commands[0].stdout.contains("Signature=S"));
        assert!(!commands[0].stdout.contains("OSSAccessKeyId=AK"));
        assert!(!commands[0].stdout.contains("sk-live-secret-value"));
        assert!(commands[0].stdout.contains("[REDACTED]"));
        drop(commands);

        let value: serde_json::Value = serde_json::from_str(&output).expect("json");
        let preview = value["stdout"].as_str().expect("stdout preview");
        assert!(
            preview.len() <= SHELL_INLINE_BUDGET_BYTES,
            "preview {} exceeds budget",
            preview.len()
        );
        assert!(preview.contains("bytes omitted"));
        assert!(preview.contains("native.shell.output_read"));
        assert!(!preview.contains("sk-live-secret-value"));
        assert!(!preview.contains("Signature=S"));
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert_eq!(value["output_artifacts"]["artifact_id"], "shell_exec-1");
        assert!(value["output_artifacts"]["stdout_bytes"].as_u64().unwrap() > 200_000);
        assert!(value["output_artifacts"]["redacted_secret_count"]
            .as_u64()
            .unwrap()
            > 0);
    }

    #[tokio::test]
    async fn store_failure_degrades_to_bounded_inline_preview_without_failing_the_call() {
        let store = FakeArtifactStore {
            fail: true,
            ..FakeArtifactStore::default()
        };
        let mut stdout = String::from("secret sk-live-secret-value\n");
        stdout.push_str(&"y".repeat(100 * 1024));
        let input = serde_json::json!({
            "exit_code": 0,
            "stdout": stdout,
            "stderr": "",
            "stdout_truncated": false,
        })
        .to_string();
        let output = offload_shell_result(&input, context(Some(&store)))
            .await
            .expect("offload must not fail");
        let value: serde_json::Value = serde_json::from_str(&output).expect("json");
        assert_eq!(value["output_artifacts_unavailable"], true);
        assert!(value.get("output_artifacts").is_none());
        let preview = value["stdout"].as_str().expect("preview");
        assert!(preview.len() <= SHELL_INLINE_BUDGET_BYTES);
        assert!(!preview.contains("sk-live-secret-value"));
        assert!(!preview.contains("sk-live"));
    }

    #[tokio::test]
    async fn no_store_configured_degrades_identically() {
        let mut stdout = String::from("secret sk-live-secret-value\n");
        stdout.push_str(&"z".repeat(100 * 1024));
        let input = serde_json::json!({
            "exit_code": 0,
            "stdout": stdout,
            "stderr": "",
            "stdout_truncated": false,
        })
        .to_string();
        let output = offload_shell_result(&input, context(None))
            .await
            .expect("offload");
        let value: serde_json::Value = serde_json::from_str(&output).expect("json");
        assert_eq!(value["output_artifacts_unavailable"], true);
        let preview = value["stdout"].as_str().expect("preview");
        assert!(preview.len() <= SHELL_INLINE_BUDGET_BYTES);
        assert!(!preview.contains("sk-live"));
    }

    #[tokio::test]
    async fn truncated_output_still_redacts_secret_at_the_boundary() {
        let store = FakeArtifactStore::default();
        let input = serde_json::json!({
            "exit_code": 0,
            "stdout": "prefix sk-live-secret-val",
            "stderr": "",
            "stdout_truncated": true,
            "stderr_truncated": true,
        })
        .to_string();
        let output = offload_shell_result(&input, context(Some(&store)))
            .await
            .expect("offload");
        let commands = store.commands.lock().expect("lock");
        assert_eq!(commands.len(), 1);
        assert!(!commands[0].stdout.contains("sk-live"));
        assert!(commands[0].redacted_secret_count > 0);
        drop(commands);
        let value: serde_json::Value = serde_json::from_str(&output).expect("json");
        assert!(!value["stdout"].as_str().unwrap().contains("sk-live"));
        assert_eq!(value["output_artifacts"]["artifact_id"], "shell_exec-1");
    }

    #[tokio::test]
    async fn truncated_output_redacts_partial_secret_forms_at_the_boundary() {
        for (stdout, leaked) in [
            ("prefix https://alice:hunter2", "hunter2"),
            (
                "prefix https://b.oss-cn-beijing.aliyuncs.com/x.mp4?OSSAccessKeyId=AKIA&Signature=SIGN",
                "SIGN",
            ),
            ("prefix api_key=raw-secret-value", "raw-secret-value"),
            ("prefix Bearer raw-bearer-token", "raw-bearer-token"),
            ("prefix sk-live-partial", "sk-live"),
        ] {
            let store = FakeArtifactStore::default();
            let input = serde_json::json!({
                "exit_code": 0,
                "stdout": stdout,
                "stderr": "",
                "stdout_truncated": true,
                "stderr_truncated": true,
            })
            .to_string();
            let output = offload_shell_result(&input, context(Some(&store)))
                .await
                .expect("offload");
            let commands = store.commands.lock().expect("lock");
            assert_eq!(commands.len(), 1, "{stdout}");
            assert!(commands[0].stdout.starts_with("prefix "), "{stdout}");
            assert!(
                !commands[0].stdout.contains(leaked),
                "{stdout}: stored {} leaked {leaked}",
                commands[0].stdout
            );
            assert!(
                commands[0].stdout.contains("[REDACTED]"),
                "{stdout}: stored {} must be redacted",
                commands[0].stdout
            );
            drop(commands);
            let value: serde_json::Value = serde_json::from_str(&output).expect("json");
            let preview = value["stdout"].as_str().expect("preview");
            assert!(!preview.contains(leaked), "{stdout}: preview {preview}");
            assert!(preview.starts_with("prefix "), "{stdout}: preview {preview}");
        }
    }
}
