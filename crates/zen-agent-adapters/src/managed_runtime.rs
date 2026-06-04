use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tokio::process::Command;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeKindConfig,
    ManagedRuntimeReasonCode, RuntimeResolutionEvidence, RuntimeResolutionSource,
    RuntimeResolutionState, RuntimeSideEffectMode,
};
use zen_agent_ports::{RuntimeResolveRequest, RuntimeResolverPort};

const MANAGED_RUNTIME_PLATFORM: &str = "test-platform";
const REDACTED_ABSOLUTE_PATH: &str = "<redacted:absolute-path>";

#[derive(Debug, Clone, Default)]
pub struct LocalRuntimeResolver;

impl LocalRuntimeResolver {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl RuntimeResolverPort for LocalRuntimeResolver {
    async fn resolve_runtime(
        &self,
        request: RuntimeResolveRequest,
    ) -> Result<RuntimeResolutionEvidence> {
        let runtime_config = kind_config(request.kind, &request.config);
        if !runtime_config.enabled {
            return Ok(evidence(
                request.kind,
                runtime_config,
                None,
                RuntimeResolutionSource::Disabled,
                RuntimeResolutionState::Disabled,
                ManagedRuntimeReasonCode::RuntimeDisabled,
                Some(format!("{} runtime is disabled.", request.kind.as_str())),
            ));
        }

        if let Some(path) = &runtime_config.manual_path {
            return resolve_manual_path(request.kind, runtime_config, path).await;
        }

        if request.config.prefer_system {
            if let Some(system) = resolve_system_path(request.kind, runtime_config).await? {
                return Ok(system);
            }
        }

        if let Some(cache_dir) = &request.config.cache_dir {
            if let Some(cache) =
                resolve_cache_manifest(request.kind, runtime_config, cache_dir.as_str())?
            {
                return Ok(cache);
            }
        }

        if !request.config.prefer_system {
            if let Some(system) = resolve_system_path(request.kind, runtime_config).await? {
                return Ok(system);
            }
        }

        let (state, reason_code, hint) = if request.config.auto_download_fallback {
            (
                RuntimeResolutionState::SetupNeeded,
                ManagedRuntimeReasonCode::SetupNeeded,
                "Run the explicit managed runtime bootstrap workflow.".to_owned(),
            )
        } else {
            (
                RuntimeResolutionState::DownloadDisabled,
                ManagedRuntimeReasonCode::DownloadDisabled,
                "Enable auto_download_fallback or configure a manual runtime path.".to_owned(),
            )
        };

        Ok(evidence(
            request.kind,
            runtime_config,
            None,
            RuntimeResolutionSource::Unresolved,
            state,
            reason_code,
            Some(hint),
        ))
    }
}

fn kind_config<'a>(
    kind: ManagedRuntimeKind,
    config: &'a ManagedRuntimeConfig,
) -> &'a ManagedRuntimeKindConfig {
    match kind {
        ManagedRuntimeKind::Node => &config.node,
        ManagedRuntimeKind::Python => &config.python,
    }
}

fn executable_names(kind: ManagedRuntimeKind) -> &'static [&'static str] {
    match kind {
        ManagedRuntimeKind::Node => &["node"],
        ManagedRuntimeKind::Python => &["python3.12", "python3", "python"],
    }
}

async fn resolve_manual_path(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
    path: &str,
) -> Result<RuntimeResolutionEvidence> {
    let path_buf = PathBuf::from(path);
    if !path_buf.is_absolute() || !path_buf.exists() {
        return Ok(evidence(
            kind,
            config,
            Some(REDACTED_ABSOLUTE_PATH.to_owned()),
            RuntimeResolutionSource::Unresolved,
            RuntimeResolutionState::PathInvalid,
            ManagedRuntimeReasonCode::ManualPathInvalid,
            Some(format!(
                "Configure a valid absolute {} interpreter path.",
                kind.as_str()
            )),
        ));
    }

    match probe_version(kind, &path_buf).await {
        Ok(version) if config.required_version.matches_version(&version) => {
            Ok(RuntimeResolutionEvidence {
                runtime_kind: kind,
                required_version: config.required_version.as_str().to_owned(),
                resolved_version: Some(version),
                source: RuntimeResolutionSource::ManualPath,
                state: RuntimeResolutionState::Ready,
                path_label: Some(REDACTED_ABSOLUTE_PATH.to_owned()),
                cache_key: None,
                checksum_state: None,
                download_source_label: None,
                reason_code: ManagedRuntimeReasonCode::RuntimeReady,
                operator_hint: None,
                side_effects: RuntimeSideEffectMode::None,
            })
        }
        _ => Ok(evidence(
            kind,
            config,
            Some(REDACTED_ABSOLUTE_PATH.to_owned()),
            RuntimeResolutionSource::Unresolved,
            RuntimeResolutionState::VersionMismatch,
            ManagedRuntimeReasonCode::VersionMismatch,
            Some(format!(
                "Configure a {} interpreter matching {}.",
                kind.as_str(),
                config.required_version.as_str()
            )),
        )),
    }
}

async fn resolve_system_path(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
) -> Result<Option<RuntimeResolutionEvidence>> {
    for name in executable_names(kind) {
        let path = PathBuf::from(name);
        if let Ok(version) = probe_version(kind, &path).await {
            if config.required_version.matches_version(&version) {
                return Ok(Some(RuntimeResolutionEvidence {
                    runtime_kind: kind,
                    required_version: config.required_version.as_str().to_owned(),
                    resolved_version: Some(version),
                    source: RuntimeResolutionSource::SystemPath,
                    state: RuntimeResolutionState::Ready,
                    path_label: Some(format!("system:{name}")),
                    cache_key: None,
                    checksum_state: None,
                    download_source_label: None,
                    reason_code: ManagedRuntimeReasonCode::RuntimeReady,
                    operator_hint: None,
                    side_effects: RuntimeSideEffectMode::None,
                }));
            }
        }
    }
    Ok(None)
}

async fn probe_version(kind: ManagedRuntimeKind, executable: &Path) -> Result<String> {
    let version_arg = match kind {
        ManagedRuntimeKind::Node | ManagedRuntimeKind::Python => "--version",
    };
    let output = Command::new(executable).arg(version_arg).output().await?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Ok(if stdout.is_empty() { stderr } else { stdout })
}

#[derive(Debug, Deserialize)]
struct CacheManifest {
    runtime_kind: String,
    version: String,
    platform: String,
    checksum: String,
    source_label: String,
    executable_relative_path: String,
}

fn resolve_cache_manifest(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
    cache_dir: &str,
) -> Result<Option<RuntimeResolutionEvidence>> {
    let cache_key = format!(
        "runtime-{}/{}/{}",
        kind.as_str(),
        MANAGED_RUNTIME_PLATFORM,
        config.required_version.as_str()
    );
    let manifest_path = PathBuf::from(cache_dir).join(&cache_key).join("manifest.json");
    if !manifest_path.exists() {
        return Ok(None);
    }

    let manifest: CacheManifest = serde_json::from_str(&std::fs::read_to_string(manifest_path)?)?;
    if manifest.runtime_kind != kind.as_str()
        || manifest.platform != MANAGED_RUNTIME_PLATFORM
        || !config.required_version.matches_version(&manifest.version)
        || manifest.checksum.trim().is_empty()
        || manifest.executable_relative_path.trim().is_empty()
    {
        return Ok(None);
    }

    Ok(Some(RuntimeResolutionEvidence {
        runtime_kind: kind,
        required_version: config.required_version.as_str().to_owned(),
        resolved_version: Some(manifest.version),
        source: RuntimeResolutionSource::ManagedCache,
        state: RuntimeResolutionState::Ready,
        path_label: Some("managed-cache".to_owned()),
        cache_key: Some(cache_key),
        checksum_state: Some("manifest_present".to_owned()),
        download_source_label: Some(manifest.source_label),
        reason_code: ManagedRuntimeReasonCode::RuntimeReady,
        operator_hint: None,
        side_effects: RuntimeSideEffectMode::None,
    }))
}

fn evidence(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
    path_label: Option<String>,
    source: RuntimeResolutionSource,
    state: RuntimeResolutionState,
    reason_code: ManagedRuntimeReasonCode,
    operator_hint: Option<String>,
) -> RuntimeResolutionEvidence {
    RuntimeResolutionEvidence {
        runtime_kind: kind,
        required_version: config.required_version.as_str().to_owned(),
        resolved_version: None,
        source,
        state,
        path_label,
        cache_key: None,
        checksum_state: None,
        download_source_label: None,
        reason_code,
        operator_hint,
        side_effects: RuntimeSideEffectMode::None,
    }
}
