use std::{collections::BTreeMap, path::Path, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use zen_agent_domain::{SandboxCapability, ToolBackend};
use zen_agent_ports::{
    ExecutionCancellationSafety, McpClientPort, McpInvokeToolRequest, ToolExecutionRequest,
    ToolExecutionResult, ToolExecutorPort,
};

use super::coder_paths::resolve_authorized_path;

const DEFAULT_MCP_TOOL_MAX_RESULT_BYTES: usize = 64 * 1024;
const DEFAULT_MCP_TOOL_EXECUTION_TIMEOUT_SECS: u64 = 30;
const MCP_PREVIEW_FIELD: &str = "mcp_preview";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpMutationPreview {
    pub input_digest: String,
    pub summary_json: String,
    pub rollback_hint: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct McpToolMetadataMaps {
    pub transports_by_server_id: BTreeMap<String, String>,
    pub max_result_bytes_by_server_id: BTreeMap<String, usize>,
    pub tool_execution_timeout_secs_by_server_id: BTreeMap<String, u64>,
}

#[derive(Debug, Default, Clone)]
pub struct ReloadableMcpToolMetadata {
    inner: Arc<std::sync::RwLock<McpToolMetadataMaps>>,
}

impl ReloadableMcpToolMetadata {
    pub fn new(initial: McpToolMetadataMaps) -> Self {
        Self {
            inner: Arc::new(std::sync::RwLock::new(initial)),
        }
    }

    pub fn snapshot(&self) -> McpToolMetadataMaps {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn replace(&self, next: McpToolMetadataMaps) {
        *self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
    }
}

#[derive(Clone)]
pub struct McpToolExecutor {
    mcp_client: Arc<dyn McpClientPort>,
    metadata: ReloadableMcpToolMetadata,
}

impl McpToolExecutor {
    pub fn new(mcp_client: Arc<dyn McpClientPort>) -> Self {
        Self::new_with_reloadable_metadata(mcp_client, ReloadableMcpToolMetadata::default())
    }

    pub fn new_with_transport_map(
        mcp_client: Arc<dyn McpClientPort>,
        transports_by_server_id: BTreeMap<String, String>,
    ) -> Self {
        Self::new_with_transport_result_bound_and_timeout_maps(
            mcp_client,
            transports_by_server_id,
            BTreeMap::new(),
            BTreeMap::new(),
        )
    }

    pub fn new_with_transport_and_result_bound_maps(
        mcp_client: Arc<dyn McpClientPort>,
        transports_by_server_id: BTreeMap<String, String>,
        max_result_bytes_by_server_id: BTreeMap<String, usize>,
    ) -> Self {
        Self::new_with_transport_result_bound_and_timeout_maps(
            mcp_client,
            transports_by_server_id,
            max_result_bytes_by_server_id,
            BTreeMap::new(),
        )
    }

    pub fn new_with_transport_result_bound_and_timeout_maps(
        mcp_client: Arc<dyn McpClientPort>,
        transports_by_server_id: BTreeMap<String, String>,
        max_result_bytes_by_server_id: BTreeMap<String, usize>,
        tool_execution_timeout_secs_by_server_id: BTreeMap<String, u64>,
    ) -> Self {
        Self::new_with_reloadable_metadata(
            mcp_client,
            ReloadableMcpToolMetadata::new(McpToolMetadataMaps {
                transports_by_server_id,
                max_result_bytes_by_server_id,
                tool_execution_timeout_secs_by_server_id,
            }),
        )
    }

    pub fn new_with_reloadable_metadata(
        mcp_client: Arc<dyn McpClientPort>,
        metadata: ReloadableMcpToolMetadata,
    ) -> Self {
        Self {
            mcp_client,
            metadata,
        }
    }

    fn tool_execution_timeout_for(&self, server_id: &str) -> std::time::Duration {
        let secs = self
            .metadata
            .snapshot()
            .tool_execution_timeout_secs_by_server_id
            .get(server_id)
            .copied()
            .unwrap_or(DEFAULT_MCP_TOOL_EXECUTION_TIMEOUT_SECS)
            .max(1);
        std::time::Duration::from_secs(secs)
    }
}

impl std::fmt::Debug for McpToolExecutor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpToolExecutor")
            .finish_non_exhaustive()
    }
}

fn parse_normalized_mcp_tool_name(tool_name: &str) -> Result<(String, String)> {
    let without_prefix = tool_name
        .strip_prefix("mcp.")
        .ok_or_else(|| anyhow!("malformed MCP tool name: {tool_name}"))?;
    let (server_id, raw_tool_name) = without_prefix
        .split_once('.')
        .ok_or_else(|| anyhow!("malformed MCP tool name: {tool_name}"))?;
    if server_id.is_empty() || raw_tool_name.is_empty() {
        return Err(anyhow!("malformed MCP tool name: {tool_name}"));
    }
    Ok((server_id.to_owned(), raw_tool_name.to_owned()))
}

pub fn build_mcp_mutation_preview(input_json: &str) -> Result<McpMutationPreview> {
    let input = mutation_input_without_preview(input_json)?;
    let canonical_input = canonical_json(&input)?;
    let input_digest = format!("sha256:{:x}", Sha256::digest(canonical_input.as_bytes()));
    let redacted = redact_secret_like_fields(&input);
    let summary_json = canonical_json(&redacted)?;
    let rollback_hint = input
        .get("rollback_hint")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    Ok(McpMutationPreview {
        input_digest,
        summary_json,
        rollback_hint,
    })
}

fn validate_mcp_mutation_preview(input_json: &str) -> Result<(McpMutationPreview, String)> {
    let mut input = parse_json_object(input_json)?;
    let provided = input
        .remove(MCP_PREVIEW_FIELD)
        .ok_or_else(|| anyhow!("mcp.tool.preview_insufficient"))?;
    let provided_digest = provided
        .get("input_digest")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow!("mcp.tool.preview_insufficient"))?;
    let cleaned_input = serde_json::Value::Object(input);
    let cleaned_input_json = canonical_json(&cleaned_input)?;
    let preview = build_mcp_mutation_preview(&cleaned_input_json)?;
    if provided_digest != preview.input_digest {
        return Err(anyhow!("mcp.tool.preview_insufficient"));
    }
    Ok((preview, cleaned_input_json))
}

fn enforce_mcp_mutation_transport(backend: Option<ToolBackend>, transport: &str) -> Result<()> {
    if !matches!(backend, Some(ToolBackend::McpStdio)) || transport != "stdio" {
        return Err(anyhow!("mcp.tool.http_write_denied"));
    }
    Ok(())
}

fn enforce_mcp_mutation_workspace_scope(
    input_json: &str,
    authorization_root: &Path,
    working_directory: &Path,
) -> Result<()> {
    let input: serde_json::Value =
        serde_json::from_str(input_json).map_err(|_| anyhow!("mcp.tool.path_out_of_scope"))?;
    enforce_workspace_scope_in_value(&input, authorization_root, working_directory)
}

fn enforce_workspace_scope_in_value(
    value: &serde_json::Value,
    authorization_root: &Path,
    working_directory: &Path,
) -> Result<()> {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                if is_workspace_path_key(key) {
                    enforce_workspace_path_value(value, authorization_root, working_directory)?;
                }
                enforce_workspace_scope_in_value(value, authorization_root, working_directory)?;
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                enforce_workspace_scope_in_value(value, authorization_root, working_directory)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn enforce_workspace_path_value(
    value: &serde_json::Value,
    authorization_root: &Path,
    working_directory: &Path,
) -> Result<()> {
    match value {
        serde_json::Value::String(path) => {
            enforce_workspace_path(path, authorization_root, working_directory)
        }
        serde_json::Value::Array(values) => {
            for value in values {
                enforce_workspace_path_value(value, authorization_root, working_directory)?;
            }
            Ok(())
        }
        serde_json::Value::Object(map) => {
            for value in map.values() {
                enforce_workspace_path_value(value, authorization_root, working_directory)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn enforce_workspace_path(
    path: &str,
    authorization_root: &Path,
    working_directory: &Path,
) -> Result<()> {
    resolve_authorized_path(authorization_root, working_directory, Path::new(path), true)
        .map(|_| ())
        .map_err(|_| anyhow!("mcp.tool.path_out_of_scope"))
}

fn is_workspace_path_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key == "path" || key == "paths" || key.ends_with("_path") || key.ends_with("_paths")
}

fn mutation_input_without_preview(input_json: &str) -> Result<serde_json::Value> {
    let mut input = parse_json_object(input_json)?;
    input.remove(MCP_PREVIEW_FIELD);
    Ok(serde_json::Value::Object(input))
}

fn parse_json_object(input_json: &str) -> Result<serde_json::Map<String, serde_json::Value>> {
    let value: serde_json::Value =
        serde_json::from_str(input_json).map_err(|_| anyhow!("mcp.tool.preview_insufficient"))?;
    match value {
        serde_json::Value::Object(input) => Ok(input),
        _ => Err(anyhow!("mcp.tool.preview_insufficient")),
    }
}

fn canonical_json(value: &serde_json::Value) -> Result<String> {
    Ok(serde_json::to_string(&canonicalize_value(value))?)
}

fn canonicalize_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut sorted = serde_json::Map::new();
            let mut keys = map.keys().collect::<Vec<_>>();
            keys.sort();
            for key in keys {
                sorted.insert(key.clone(), canonicalize_value(&map[key]));
            }
            serde_json::Value::Object(sorted)
        }
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.iter().map(canonicalize_value).collect::<Vec<_>>())
        }
        other => other.clone(),
    }
}

fn redact_secret_like_fields(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut redacted = serde_json::Map::new();
            for (key, value) in map {
                if is_secret_like_key(key) {
                    redacted.insert(
                        key.clone(),
                        serde_json::Value::String("[redacted]".to_owned()),
                    );
                } else {
                    redacted.insert(key.clone(), redact_secret_like_fields(value));
                }
            }
            serde_json::Value::Object(redacted)
        }
        serde_json::Value::Array(values) => serde_json::Value::Array(
            values
                .iter()
                .map(redact_secret_like_fields)
                .collect::<Vec<_>>(),
        ),
        other => other.clone(),
    }
}

fn is_secret_like_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["token", "secret", "password", "authorization", "raw_body"]
        .iter()
        .any(|needle| key.contains(needle))
}

#[async_trait]
impl ToolExecutorPort for McpToolExecutor {
    fn cancellation_safety(&self, request: &ToolExecutionRequest) -> ExecutionCancellationSafety {
        let max_wait = parse_normalized_mcp_tool_name(&request.tool_name)
            .map(|(server_id, _)| self.tool_execution_timeout_for(&server_id))
            .unwrap_or_else(|_| {
                std::time::Duration::from_secs(DEFAULT_MCP_TOOL_EXECUTION_TIMEOUT_SECS)
            });
        ExecutionCancellationSafety::BoundedOnly { max_wait }
    }

    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        if !matches!(
            request.backend,
            Some(ToolBackend::Mcp) | Some(ToolBackend::McpStdio)
        ) {
            return Err(anyhow!("McpToolExecutor only supports mcp backend"));
        }
        let normalized_tool_name = request.tool_name.clone();
        let (server_id, raw_tool_name) = parse_normalized_mcp_tool_name(&normalized_tool_name)?;
        let metadata = self.metadata.snapshot();
        let transport = metadata
            .transports_by_server_id
            .get(&server_id)
            .cloned()
            .unwrap_or_else(|| "stdio".to_owned());
        let input_bytes = request.input_json.len();
        let is_remote_mutation = request.context.sandbox_profile.name == "EXTERNAL_MUTATION";
        let is_stdio_mutation = request
            .context
            .sandbox_profile
            .allows(SandboxCapability::FilesystemWrite);
        let (preview, input_json) = if is_remote_mutation {
            if !matches!(transport.as_str(), "http" | "sse")
                || request.backend != Some(ToolBackend::Mcp)
            {
                return Err(anyhow!("mcp.tool.remote_mutation_requires_http_or_sse"));
            }
            let input_obj = parse_json_object(&request.input_json)?;
            if input_obj.contains_key(MCP_PREVIEW_FIELD) {
                return Err(anyhow!("mcp.tool.preview_insufficient"));
            }
            let preview = build_mcp_mutation_preview(&request.input_json)?;
            (Some(preview), request.input_json)
        } else if is_stdio_mutation {
            enforce_mcp_mutation_transport(request.backend, &transport)?;
            let (preview, input_json) = validate_mcp_mutation_preview(&request.input_json)?;
            enforce_mcp_mutation_workspace_scope(
                &input_json,
                &request.context.authorization_root,
                &request.context.working_directory,
            )?;
            (Some(preview), input_json)
        } else {
            (None, request.input_json)
        };
        let server_cap = metadata
            .max_result_bytes_by_server_id
            .get(&server_id)
            .copied()
            .unwrap_or(DEFAULT_MCP_TOOL_MAX_RESULT_BYTES);
        let max_result_bytes = server_cap
            .min(request.max_result_bytes.unwrap_or(usize::MAX))
            .max(1);
        let execution_timeout = self.tool_execution_timeout_for(&server_id);
        let result = tokio::time::timeout(
            execution_timeout,
            self.mcp_client.invoke_tool(McpInvokeToolRequest {
                server_id: server_id.clone(),
                raw_tool_name: raw_tool_name.clone(),
                input_json,
                max_result_bytes,
            }),
        )
        .await
        .map_err(|_| anyhow!("mcp.tool.execution_timeout"))??;
        let redacted_result_output = zen_agent_domain::redact_credential_text(&result.output_json);
        let output_json = serde_json::json!({
            "contract_kind": "mcp_tool_output",
            "backend": "mcp",
            "transport": transport,
            "server_id": server_id,
            "normalized_tool_name": normalized_tool_name,
            "raw_tool_name": raw_tool_name,
            "content_trust": "untrusted_external_tool_output",
            "input_bytes": input_bytes,
            "original_bytes": result.original_bytes,
            "returned_bytes": result.returned_bytes,
            "truncated": result.truncated,
            "mcp_preview": preview.as_ref().map(|preview| serde_json::json!({
                "input_digest": preview.input_digest,
                "summary_json": preview.summary_json,
                "rollback_hint": preview.rollback_hint,
            })),
            "output_json": redacted_result_output
        })
        .to_string();

        let (output_json, _, _, _) =
            crate::mcp_protocol::bound_mcp_json_output(output_json, max_result_bytes)?;

        if result.is_error {
            Ok(ToolExecutionResult::failed_with_evidence(
                "mcp.tool.remote_error",
                output_json,
            ))
        } else {
            Ok(ToolExecutionResult::succeeded(output_json))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_normalized_mcp_tool_name;

    #[test]
    fn parse_normalized_mcp_tool_name_splits_server_and_raw_name() {
        let (server_id, raw_tool_name) =
            parse_normalized_mcp_tool_name("mcp.docs.search.docs").expect("valid mcp name");

        assert_eq!(server_id, "docs");
        assert_eq!(raw_tool_name, "search.docs");
    }
}
