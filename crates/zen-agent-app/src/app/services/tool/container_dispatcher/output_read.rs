//! Session-scoped artifact reads for shell and managed programs.
use anyhow::{anyhow, Result};
use serde::Deserialize;
use zen_agent_ports::ToolExecutionResult;

use super::ToolService;

impl ToolService {
    /// Serves `native.program.output_read`: one bounded slice of an
    /// already-redacted managed program output artifact.
    ///
    /// The workspace/session binding always comes from the authenticated
    /// session record; a model-supplied workspace or session id is rejected by
    /// the input schema and never trusted here. The port enforces the
    /// session-scoped artifact location and the 32 KiB read ceiling.
    pub(crate) async fn execute_program_output_read(
        &self,
        session: &zen_agent_domain::SessionRecord,
        input_json: &str,
    ) -> Result<ToolExecutionResult> {
        self.ensure_fixed_program_control_allowed(session).await?;
        let input: FixedProgramOutputReadInput = serde_json::from_str(input_json)
            .map_err(|_| anyhow!("program.output_invalid_request"))?;
        anyhow::ensure!(
            !input.run_id.to_ascii_lowercase().starts_with("shell_"),
            "program.output_invalid_request"
        );
        let stream = zen_agent_domain::ProgramOutputStream::parse_canonical(&input.stream)
            .map_err(|_| anyhow!("program.output_invalid_request"))?;
        let artifacts = self
            .deps
            .program_output_artifacts
            .as_deref()
            .ok_or_else(|| anyhow!("program.output_unavailable"))?;
        let payload = read_output_json(
            artifacts,
            zen_agent_ports::ReadProgramOutputSliceQuery {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                run_id: input.run_id,
                stream,
                offset_bytes: input.offset_bytes.unwrap_or(0),
                limit_bytes: input
                    .limit_bytes
                    .unwrap_or(zen_agent_adapters::MAX_PROGRAM_OUTPUT_READ_BYTES),
                grep_pattern: input.grep_pattern,
            },
            None,
        )
        .await?;
        Ok(ToolExecutionResult::succeeded(payload))
    }

    /// Serves `native.shell.output_read`: one bounded slice of an
    /// already-redacted `native.shell.run` output artifact. The `shell_*`
    /// namespace stays disjoint from managed program `run_*` artifacts.
    pub(crate) async fn execute_shell_output_read(
        &self,
        session: &zen_agent_domain::SessionRecord,
        input_json: &str,
    ) -> Result<ToolExecutionResult> {
        self.ensure_fixed_program_control_allowed(session).await?;
        let input: ShellOutputReadInput = serde_json::from_str(input_json)
            .map_err(|_| anyhow!("program.output_invalid_request"))?;
        validate_shell_artifact_id(&input.artifact_id)?;
        let stream = zen_agent_domain::ProgramOutputStream::parse_canonical(&input.stream)
            .map_err(|_| anyhow!("program.output_invalid_request"))?;
        let limit_bytes = match input.limit_bytes {
            Some(0) => anyhow::bail!("program.output_invalid_request"),
            Some(limit) => limit.min(zen_agent_adapters::MAX_PROGRAM_OUTPUT_READ_BYTES),
            None => DEFAULT_SHELL_OUTPUT_READ_LIMIT_BYTES,
        };
        let artifacts = self
            .deps
            .program_output_artifacts
            .as_deref()
            .ok_or_else(|| anyhow!("program.output_unavailable"))?;
        let payload = read_output_json(
            artifacts,
            zen_agent_ports::ReadProgramOutputSliceQuery {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                run_id: input.artifact_id,
                stream,
                offset_bytes: input.offset_bytes.unwrap_or(0),
                limit_bytes,
                grep_pattern: input.grep_pattern,
            },
            Some("native.shell.output_read"),
        )
        .await?;
        Ok(ToolExecutionResult::succeeded(payload))
    }
}

/// Default slice size for `native.shell.output_read` when omitted.
pub(crate) const DEFAULT_SHELL_OUTPUT_READ_LIMIT_BYTES: u64 = 16 * 1024;

fn validate_shell_artifact_id(value: &str) -> Result<()> {
    let Some(rest) = value.strip_prefix("shell_") else {
        anyhow::bail!("program.output_invalid_request");
    };
    anyhow::ensure!(
        !rest.is_empty()
            && rest.len() <= 96
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
        "program.output_invalid_request"
    );
    Ok(())
}

/// Maximum serialized size of one `program_output_slice/v1` tool result.
pub(crate) const MAX_PROGRAM_OUTPUT_SLICE_RESULT_BYTES: usize = 64 * 1024;

async fn read_output_json(
    artifacts: &dyn zen_agent_ports::ProgramOutputArtifactPort,
    mut query: zen_agent_ports::ReadProgramOutputSliceQuery,
    tool: Option<&str>,
) -> Result<String> {
    loop {
        let slice = artifacts.read_slice(query.clone()).await?;
        let len = slice.content.len();
        if let Some(payload) = output_slice_json(slice, query.grep_pattern.is_some(), tool)? {
            return Ok(payload);
        }
        // Only the store knows which source bytes correspond to grep matches.
        // Repeat from the same offset so the cursor accounts for skipped lines.
        anyhow::ensure!(
            len > 1 && len as u64 <= query.limit_bytes,
            "program.output_unavailable"
        );
        query.limit_bytes = (len / 2) as u64;
    }
}

/// Serializes one output slice, shrinking `content` until the JSON envelope fits
/// the tool-result ceiling.
///
/// A 32 KiB slice of quote/backslash/control-heavy text (the exact shape of an
/// offloaded JSON document) can expand past 64 KiB once JSON-escaped. Returning
/// that would make the generic compactor hard-truncate a JSON document in the
/// middle, so the cursor and the payload would both be lost. Shrinking here
/// keeps every response valid JSON with a usable `next_offset_bytes`.
fn output_slice_json(
    slice: zen_agent_domain::ProgramOutputSlice,
    is_grep: bool,
    tool: Option<&str>,
) -> Result<Option<String>> {
    let offset_bytes = slice.offset_bytes;

    let mut content = slice.content;
    let mut next_offset_bytes = slice.next_offset_bytes;
    let mut truncated = slice.truncated;
    loop {
        let mut payload = serde_json::json!({
            "contract_kind": "program_output_slice/v1",
            "run_id": slice.artifact_id,
            "stream": slice.stream.as_str(),
            "offset_bytes": offset_bytes,
            "next_offset_bytes": next_offset_bytes,
            "total_bytes": slice.total_bytes,
            "eof": next_offset_bytes >= slice.total_bytes,
            "truncated": truncated,
            "content": content,
            "content_trust": "untrusted_external_tool_output",
        });
        if let Some(tool) = tool {
            payload["tool"] = serde_json::Value::String(tool.to_owned());
        }
        let text = payload.to_string();
        if text.len() <= MAX_PROGRAM_OUTPUT_SLICE_RESULT_BYTES {
            return Ok(Some(text));
        }
        if is_grep {
            return Ok(None);
        }
        let mut new_len = content.len() / 2;
        while new_len > 0 && !content.is_char_boundary(new_len) {
            new_len -= 1;
        }
        anyhow::ensure!(new_len > 0, "program.output_unavailable");
        content.truncate(new_len);
        truncated = true;
        next_offset_bytes = offset_bytes + content.len() as u64;
    }
}

/// Model-facing input for `native.program.output_read`.
#[derive(Debug, Clone, Deserialize)]
struct FixedProgramOutputReadInput {
    run_id: String,
    stream: String,
    offset_bytes: Option<u64>,
    limit_bytes: Option<u64>,
    grep_pattern: Option<String>,
}

/// Model-facing input for `native.shell.output_read`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShellOutputReadInput {
    artifact_id: String,
    stream: String,
    offset_bytes: Option<u64>,
    limit_bytes: Option<u64>,
    grep_pattern: Option<String>,
}

#[cfg(test)]
mod slice_json_tests {
    use super::*;
    use zen_agent_domain::{ProgramOutputSlice, ProgramOutputStream};

    fn slice(content: &str, next_offset_bytes: u64, truncated: bool) -> ProgramOutputSlice {
        ProgramOutputSlice {
            artifact_id: "run_01".to_owned(),
            stream: ProgramOutputStream::Stdout,
            offset_bytes: 0,
            next_offset_bytes,
            total_bytes: 200_000,
            truncated,
            content: content.to_owned(),
        }
    }

    #[test]
    fn small_slice_passes_through_with_its_cursor() {
        let text = output_slice_json(slice("hello\n", 6, true), false, None)
            .unwrap()
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["contract_kind"], "program_output_slice/v1");
        assert_eq!(value["content"], "hello\n");
        assert_eq!(value["next_offset_bytes"], 6);
        assert_eq!(value["truncated"], true);
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
    }

    #[test]
    fn quote_heavy_slice_is_shrunk_to_valid_json_within_the_result_ceiling() {
        // A slice of an offloaded JSON document: every quote re-escapes on the way
        // back into the tool result, doubling its wire size.
        let content = "\"".repeat(40_000);
        let text = output_slice_json(slice(&content, 40_000, false), false, None)
            .unwrap()
            .unwrap();
        assert!(
            text.len() <= MAX_PROGRAM_OUTPUT_SLICE_RESULT_BYTES,
            "serialized slice must stay within 64 KiB, got {}",
            text.len()
        );
        let value: serde_json::Value =
            serde_json::from_str(&text).expect("shrunk slice must stay valid JSON");
        assert_eq!(value["truncated"], true);
        let content_len = value["content"].as_str().unwrap().len();
        assert!(content_len > 0 && content_len < 40_000);
        assert_eq!(
            value["next_offset_bytes"].as_u64().unwrap(),
            content_len as u64,
            "the cursor must follow the shrunk content so paging stays usable"
        );
    }

    #[test]
    fn small_eof_non_grep_slice_still_updates_cursor_when_shrunk_for_json_escaping() {
        let content = "\"".repeat(40_000);
        let eof_slice = ProgramOutputSlice {
            artifact_id: "run_02".to_owned(),
            stream: ProgramOutputStream::Stdout,
            offset_bytes: 0,
            next_offset_bytes: 40_000,
            total_bytes: 40_000,
            truncated: false,
            content,
        };
        let text = output_slice_json(eof_slice, false, None).unwrap().unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let content_len = value["content"].as_str().unwrap().len();
        assert_eq!(value["truncated"], true);
        assert_eq!(
            value["next_offset_bytes"].as_u64().unwrap(),
            content_len as u64
        );
    }
}
