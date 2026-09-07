use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::json;
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, LocalExecutableToolManifestSnapshot,
    RuntimeResolutionState, SandboxCapability,
};
use zen_agent_ports::{ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

#[derive(Debug, Clone, Default)]
pub struct LocalSkillExecutableToolExecutor {
    manifests: BTreeMap<String, LocalExecutableToolManifestSnapshot>,
}

impl LocalSkillExecutableToolExecutor {
    pub fn new(sources: Vec<zen_agent_domain::LocalExecutableSourceSnapshot>) -> Self {
        let manifests = sources
            .into_iter()
            .filter(|source| source.source_kind == ExecutableSourceKind::SkillPackageLocal)
            .flat_map(|source| source.tools.into_iter())
            .filter(|manifest| manifest.source_kind == ExecutableSourceKind::SkillPackageLocal)
            .map(|manifest| (manifest.normalized_tool_name.clone(), manifest))
            .collect();
        Self { manifests }
    }

    pub fn is_configured(&self) -> bool {
        !self.manifests.is_empty()
    }
}

fn resolve_command_path(root: &Path, command: &str) -> Result<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() {
        return Err(anyhow!("local executable command must be relative"));
    }
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(anyhow!("unsafe local executable command path"));
        }
    }

    let root = root.canonicalize()?;
    let candidate = root.join(path);
    let canonical = candidate.canonicalize()?;
    if !canonical.starts_with(&root) {
        return Err(anyhow!("local executable command escapes workspace root"));
    }
    if !canonical.is_file() {
        return Err(anyhow!("local executable command is not a file"));
    }
    Ok(canonical)
}

fn resolve_script_entrypoint_path(root: &Path, script_entrypoint: &str) -> Result<PathBuf> {
    resolve_command_path(root, script_entrypoint)
}

fn resolve_runtime_executable_path(
    manifest: &LocalExecutableToolManifestSnapshot,
) -> Result<PathBuf> {
    let executable = manifest
        .entrypoint
        .resolved_runtime_executable_path
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            anyhow!("runtime-declared local executable is missing resolved runtime path")
        })?;
    let path = Path::new(executable);
    if path.is_absolute() {
        if !path.is_file() {
            return Err(anyhow!("resolved runtime executable path is not a file"));
        }
        return Ok(path.to_path_buf());
    }
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(anyhow!("unsafe resolved runtime executable path"));
        }
    }
    Ok(path.to_path_buf())
}

fn command_plan(
    root: &Path,
    manifest: &LocalExecutableToolManifestSnapshot,
) -> Result<(PathBuf, Vec<String>)> {
    if manifest.entrypoint.runtime_kind.is_none() {
        return Ok((
            resolve_command_path(root, &manifest.entrypoint.command)?,
            manifest.entrypoint.args.clone(),
        ));
    }

    let runtime_resolution = manifest
        .runtime_resolution
        .as_ref()
        .ok_or_else(|| anyhow!("runtime-declared local executable is missing runtime evidence"))?;
    if runtime_resolution.state != RuntimeResolutionState::Ready {
        return Err(anyhow!(
            "runtime-declared local executable runtime is not ready"
        ));
    }
    let script_entrypoint = manifest
        .entrypoint
        .script_entrypoint
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("runtime-declared local executable is missing script entrypoint"))?;
    let script_path = resolve_script_entrypoint_path(root, script_entrypoint)?;
    let mut args = Vec::with_capacity(1 + manifest.entrypoint.args.len());
    args.push(script_path.to_string_lossy().to_string());
    args.extend(manifest.entrypoint.args.clone());
    Ok((resolve_runtime_executable_path(manifest)?, args))
}

fn sensitive_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("API_KEY")
        || upper.contains("ACCESS_TOKEN")
        || upper.ends_with("_TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PRIVATE_KEY")
        || upper.contains("AUTHORIZATION")
        || upper.contains("BEARER")
}

#[allow(clippy::too_many_arguments)] // Serializes the fixed executable evidence envelope.
fn local_executable_output_json(
    manifest: &LocalExecutableToolManifestSnapshot,
    exit_status: i32,
    stdout: String,
    stderr: String,
    original_bytes: usize,
    max_result_bytes: usize,
    truncated: bool,
    reason_code: ExecutableSourceReasonCode,
    failure_chain: &str,
    recovery_hint: &str,
) -> String {
    let mut output = json!({
        "contract_kind": "local_executable_tool_output",
        "source_kind": manifest.source_kind.as_str(),
        "source_id": manifest.source_id,
        "source_version": manifest.source_version,
        "tool_name": manifest.normalized_tool_name,
        "exit_status": exit_status,
        "stdout": stdout,
        "stderr": stderr,
        "original_bytes": original_bytes,
        "returned_bytes": stdout.len() + stderr.len(),
        "max_result_bytes": max_result_bytes,
        "truncated": truncated,
        "reason_code": reason_code.as_str(),
        "redaction_marker": manifest.redaction_marker,
        "failure_chain": failure_chain,
        "recovery_hint": recovery_hint,
        "default_compaction_rule": manifest.default_compaction_rule,
        "required_env_names": manifest.required_env_names,
        "required_config_keys": manifest.required_config_keys,
    });
    if let Some(runtime_resolution) = &manifest.runtime_resolution {
        output["runtime_kind"] = json!(runtime_resolution.runtime_kind.as_str());
        output["runtime_source"] = json!(runtime_resolution.source.as_str());
        output["runtime_state"] = json!(runtime_resolution.state.as_str());
        output["runtime_version"] = json!(runtime_resolution.resolved_version);
        output["runtime_path_label"] = json!(runtime_resolution.path_label);
    }
    output.to_string()
}

fn bounded_streams(
    stdout: &[u8],
    stderr: &[u8],
    max_result_bytes: usize,
) -> (String, String, bool) {
    let original_bytes = stdout.len() + stderr.len();
    let stdout_limit = stdout.len().min(max_result_bytes);
    let stderr_budget = max_result_bytes.saturating_sub(stdout_limit);
    let stderr_limit = stderr.len().min(stderr_budget);
    (
        String::from_utf8_lossy(&stdout[..stdout_limit]).to_string(),
        String::from_utf8_lossy(&stderr[..stderr_limit]).to_string(),
        original_bytes > max_result_bytes,
    )
}

#[async_trait]
impl ToolExecutorPort for LocalSkillExecutableToolExecutor {
    fn cancellation_safety(
        &self,
        _: &ToolExecutionRequest,
    ) -> zen_agent_ports::ExecutionCancellationSafety {
        zen_agent_ports::ExecutionCancellationSafety::Cooperative
    }

    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        let manifest = self.manifests.get(&request.tool_name).ok_or_else(|| {
            anyhow!(
                "unsupported local skill executable tool: {}",
                request.tool_name
            )
        })?;
        if !request
            .context
            .sandbox_profile
            .allows(SandboxCapability::LocalProcess)
        {
            let max_result_bytes = manifest.max_result_bytes.unwrap_or(8192);
            let output_json = local_executable_output_json(
                manifest,
                -1,
                String::new(),
                String::new(),
                0,
                max_result_bytes,
                false,
                ExecutableSourceReasonCode::SandboxMissingCapability,
                "sandbox missing LocalProcess",
                "Select a sandbox profile with local process capability.",
            );
            return Ok(ToolExecutionResult::failed_with_evidence(
                "sandbox missing LocalProcess",
                output_json,
            ));
        }

        let (command_path, args) = command_plan(&request.context.authorization_root, manifest)?;
        let max_result_bytes = manifest.max_result_bytes.unwrap_or(8192);
        let timeout = std::time::Duration::from_millis(manifest.timeout_ms);
        let mut command = tokio::process::Command::new(command_path);
        command.args(&args);
        command.current_dir(&request.context.working_directory);
        command.kill_on_drop(true);
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        for (name, _) in std::env::vars() {
            if sensitive_env_name(&name) {
                command.env_remove(name);
            }
        }

        let child = command.spawn()?;
        let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Ok(output) => output?,
            Err(_) => {
                let output_json = local_executable_output_json(
                    manifest,
                    -1,
                    String::new(),
                    String::new(),
                    0,
                    max_result_bytes,
                    false,
                    ExecutableSourceReasonCode::ExecutionFailed,
                    "local executable timed out",
                    "Increase timeout_ms or make the executable bounded.",
                );
                return Ok(ToolExecutionResult::failed_with_evidence(
                    "local executable timed out",
                    output_json,
                ));
            }
        };

        let original_bytes = output.stdout.len() + output.stderr.len();
        let (stdout, stderr, truncated) =
            bounded_streams(&output.stdout, &output.stderr, max_result_bytes);
        let exit_status = output.status.code().unwrap_or(-1);
        let reason_code = if exit_status == 0 {
            if truncated {
                ExecutableSourceReasonCode::OutputTruncated
            } else {
                ExecutableSourceReasonCode::ExecutionSucceeded
            }
        } else {
            ExecutableSourceReasonCode::ExecutionFailed
        };
        let output_json = local_executable_output_json(
            manifest,
            exit_status,
            stdout,
            stderr,
            original_bytes,
            max_result_bytes,
            truncated,
            reason_code,
            if exit_status == 0 {
                ""
            } else {
                "local executable returned non-zero status"
            },
            if exit_status == 0 {
                ""
            } else {
                "Inspect stderr and executable arguments."
            },
        );

        if exit_status == 0 {
            Ok(ToolExecutionResult::succeeded(output_json))
        } else {
            Ok(ToolExecutionResult::failed_with_evidence(
                "local executable returned non-zero status",
                output_json,
            ))
        }
    }
}
