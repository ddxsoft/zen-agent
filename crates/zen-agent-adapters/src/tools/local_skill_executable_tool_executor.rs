use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::json;
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, LocalExecutableToolManifestSnapshot,
    RuntimeResolutionState, SandboxExecResult,
};
use zen_agent_ports::{ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

#[derive(Debug, Clone, Default)]
pub struct LocalSkillExecutableToolExecutor {
    manifests: BTreeMap<String, LocalExecutableToolManifestSnapshot>,
}

impl LocalSkillExecutableToolExecutor {
    pub fn map_session_output(
        manifest: &LocalExecutableToolManifestSnapshot,
        output: &SandboxExecResult,
    ) -> ToolExecutionResult {
        map_sandbox_output(manifest, output)
    }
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

    pub fn validate_catalog_entrypoint(&self, tool_name: &str, root: &Path) -> Result<()> {
        let manifest = self
            .manifests
            .get(tool_name)
            .ok_or_else(|| anyhow!("unsupported local skill executable tool: {tool_name}"))?;
        command_plan(root, manifest).map(|_| ())
    }

    pub fn map_sandbox_output(
        &self,
        tool_name: &str,
        output: &SandboxExecResult,
    ) -> Result<ToolExecutionResult> {
        let manifest = self
            .manifests
            .get(tool_name)
            .ok_or_else(|| anyhow!("unsupported local skill executable tool: {tool_name}"))?;
        Ok(map_sandbox_output(manifest, output))
    }
}

fn map_sandbox_output(
    manifest: &LocalExecutableToolManifestSnapshot,
    output: &SandboxExecResult,
) -> ToolExecutionResult {
    let returned_bytes = output.stdout().len() + output.stderr().len();
    let original_bytes = if output.truncated() {
        returned_bytes.saturating_add(1)
    } else {
        returned_bytes
    };
    let reason_code = if output.exit_code() != 0 {
        ExecutableSourceReasonCode::ExecutionFailed
    } else if output.truncated() {
        ExecutableSourceReasonCode::OutputTruncated
    } else {
        ExecutableSourceReasonCode::ExecutionSucceeded
    };
    let failed = output.exit_code() != 0;
    let mut output_json = json!({
        "contract_kind": "local_executable_tool_output",
        "source_kind": manifest.source_kind.as_str(),
        "source_id": manifest.source_id,
        "source_version": manifest.source_version,
        "tool_name": manifest.normalized_tool_name,
        "exit_status": output.exit_code(),
        "stdout": String::from_utf8_lossy(output.stdout()),
        "stderr": String::from_utf8_lossy(output.stderr()),
        "original_bytes": original_bytes,
        "returned_bytes": returned_bytes,
        "max_result_bytes": manifest.max_result_bytes.unwrap_or(8192),
        "truncated": output.truncated(),
        "reason_code": reason_code.as_str(),
        "redaction_marker": manifest.redaction_marker,
        "failure_chain": if failed { "local executable returned non-zero status" } else { "" },
        "recovery_hint": if failed { "Inspect stderr and executable arguments." } else { "" },
        "default_compaction_rule": manifest.default_compaction_rule,
        "required_env_names": manifest.required_env_names,
        "required_config_keys": manifest.required_config_keys,
    });
    if let Some(runtime) = &manifest.runtime_resolution {
        output_json["runtime_kind"] = json!(runtime.runtime_kind.as_str());
        output_json["runtime_source"] = json!(runtime.source.as_str());
        output_json["runtime_state"] = json!(runtime.state.as_str());
        output_json["runtime_version"] = json!(runtime.resolved_version);
        output_json["runtime_path_label"] = json!(runtime.path_label);
    }
    let output_json = output_json.to_string();

    if failed {
        ToolExecutionResult::failed_with_evidence(
            "local executable returned non-zero status",
            output_json,
        )
    } else {
        ToolExecutionResult::succeeded(output_json)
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

#[async_trait]
impl ToolExecutorPort for LocalSkillExecutableToolExecutor {
    fn cancellation_safety(
        &self,
        _: &ToolExecutionRequest,
    ) -> zen_agent_ports::ExecutionCancellationSafety {
        zen_agent_ports::ExecutionCancellationSafety::Cooperative
    }

    async fn execute_tool(&self, _request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        Err(anyhow!("sandbox.backend_unavailable"))
    }
}
