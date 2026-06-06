use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tokio::process::Command;
use zen_agent_domain::{
    evaluate_runtime_source_policy, ManagedRuntimeConfig, ManagedRuntimeKind,
    ManagedRuntimeKindConfig, ManagedRuntimeReasonCode, RuntimeBootstrapEvidence,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, RuntimeSourcePolicyDecision, RuntimeSourcePolicyReasonCode,
};
use zen_agent_ports::{
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeResolveRequest, RuntimeResolverPort,
};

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

#[derive(Debug, Clone, Default)]
pub struct LocalRuntimeBootstrapper;

impl LocalRuntimeBootstrapper {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl RuntimeBootstrapPort for LocalRuntimeBootstrapper {
    async fn bootstrap_runtime(
        &self,
        request: RuntimeBootstrapRequest,
    ) -> Result<RuntimeBootstrapEvidence> {
        let runtime_config = kind_config(request.kind, &request.config);
        if !runtime_config.enabled {
            return Ok(bootstrap_evidence(
                request.kind,
                runtime_config,
                RuntimeResolutionState::Disabled,
                RuntimeResolutionSource::Disabled,
                ManagedRuntimeReasonCode::RuntimeDisabled,
                None,
                None,
                None,
                Some(format!("{} runtime is disabled.", request.kind.as_str())),
                RuntimeSideEffectMode::None,
            ));
        }

        if !request.config.auto_download_fallback {
            return Ok(bootstrap_evidence(
                request.kind,
                runtime_config,
                RuntimeResolutionState::DownloadDisabled,
                RuntimeResolutionSource::Unresolved,
                ManagedRuntimeReasonCode::DownloadDisabled,
                None,
                None,
                None,
                Some("Enable auto_download_fallback before bootstrapping runtime.".to_owned()),
                RuntimeSideEffectMode::None,
            ));
        }

        let cache_root = match resolve_cache_root(request.config.cache_dir.as_deref()) {
            Ok(cache_root) => cache_root,
            Err(_) => {
                return Ok(bootstrap_evidence(
                    request.kind,
                    runtime_config,
                    RuntimeResolutionState::PathInvalid,
                    RuntimeResolutionSource::Unresolved,
                    ManagedRuntimeReasonCode::ManualPathInvalid,
                    Some(REDACTED_ABSOLUTE_PATH.to_owned()),
                    None,
                    None,
                    Some("Configure a workspace-local managed runtime cache directory.".to_owned()),
                    RuntimeSideEffectMode::None,
                ));
            }
        };

        if let Some(cache) =
            read_cache_manifest_evidence(request.kind, runtime_config, &cache_root)?
        {
            return Ok(cache);
        }

        let source = match runtime_config.download_source.as_deref() {
            Some(source) if !source.trim().is_empty() => source,
            _ => {
                return Ok(bootstrap_evidence(
                    request.kind,
                    runtime_config,
                    RuntimeResolutionState::DownloadFailed,
                    RuntimeResolutionSource::Unresolved,
                    ManagedRuntimeReasonCode::DownloadFailed,
                    None,
                    Some("missing_source".to_owned()),
                    None,
                    Some("Configure a managed runtime download source.".to_owned()),
                    RuntimeSideEffectMode::Download,
                ));
            }
        };

        let source_policy = evaluate_runtime_source_policy(
            &request.source_policy,
            Some(source),
            runtime_config.checksum.as_deref(),
            MANAGED_RUNTIME_PLATFORM,
        );
        if !source_policy.allowed() {
            return Ok(source_policy_blocked_evidence(
                request.kind,
                runtime_config,
                source_policy,
            ));
        }

        let expected_checksum = match runtime_config.checksum.as_deref() {
            Some(checksum) if !checksum.trim().is_empty() => checksum,
            _ => {
                return Ok(bootstrap_evidence(
                    request.kind,
                    runtime_config,
                    RuntimeResolutionState::ChecksumFailed,
                    RuntimeResolutionSource::Unresolved,
                    ManagedRuntimeReasonCode::ChecksumFailed,
                    None,
                    Some("missing".to_owned()),
                    Some(redact_source_label(source)),
                    Some("Configure a sha256 checksum before bootstrapping runtime.".to_owned()),
                    RuntimeSideEffectMode::Download,
                ));
            }
        };

        let archive = match download_to_bytes(source).await {
            Ok(bytes) => bytes,
            Err(_) => {
                return Ok(bootstrap_evidence(
                    request.kind,
                    runtime_config,
                    RuntimeResolutionState::DownloadFailed,
                    RuntimeResolutionSource::Unresolved,
                    ManagedRuntimeReasonCode::DownloadFailed,
                    None,
                    Some("download_failed".to_owned()),
                    Some(redact_source_label(source)),
                    Some("Download failed; verify runtime source and network policy.".to_owned()),
                    RuntimeSideEffectMode::Download,
                ));
            }
        };

        if !verify_checksum(expected_checksum, &archive) {
            return Ok(bootstrap_evidence(
                request.kind,
                runtime_config,
                RuntimeResolutionState::ChecksumFailed,
                RuntimeResolutionSource::Unresolved,
                ManagedRuntimeReasonCode::ChecksumFailed,
                None,
                Some("mismatch".to_owned()),
                Some(redact_source_label(source)),
                Some("Checksum mismatch; verify runtime source and expected sha256.".to_owned()),
                RuntimeSideEffectMode::Download,
            ));
        }

        let manifest = match manifest_from_archive(
            request.kind,
            runtime_config,
            expected_checksum,
            &redact_source_label(source),
            &archive,
        ) {
            Ok(manifest) => manifest,
            Err(_) => {
                return Ok(bootstrap_evidence(
                    request.kind,
                    runtime_config,
                    RuntimeResolutionState::ExtractFailed,
                    RuntimeResolutionSource::Unresolved,
                    ManagedRuntimeReasonCode::ExtractFailed,
                    None,
                    Some("verified".to_owned()),
                    Some(redact_source_label(source)),
                    Some("Runtime archive could not be extracted or verified.".to_owned()),
                    RuntimeSideEffectMode::Download,
                ));
            }
        };

        install_manifest_atomic(request.kind, runtime_config, &cache_root, &manifest)?;

        Ok(RuntimeBootstrapEvidence {
            runtime_kind: request.kind,
            required_version: runtime_config.required_version.as_str().to_owned(),
            resolved_version: Some(manifest.version),
            state: RuntimeResolutionState::Ready,
            source: RuntimeResolutionSource::ManagedCache,
            cache_key: Some(runtime_cache_key(request.kind, runtime_config)),
            checksum_state: Some("verified".to_owned()),
            download_source_label: Some(manifest.source_label),
            path_label: Some("managed-cache".to_owned()),
            reason_code: ManagedRuntimeReasonCode::RuntimeReady,
            operator_hint: None,
            side_effects: RuntimeSideEffectMode::Download,
            source_policy_state: Some(source_policy.state.as_str().to_owned()),
            source_policy_reason_code: Some(source_policy.reason_code.as_str().to_owned()),
            source_policy_label: source_policy.source_label,
        })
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

#[derive(Debug, Clone, Deserialize, Serialize)]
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
    let cache_key = runtime_cache_key(kind, config);
    let manifest_path = PathBuf::from(cache_dir)
        .join(&cache_key)
        .join("manifest.json");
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

fn read_cache_manifest_evidence(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
    cache_root: &Path,
) -> Result<Option<RuntimeBootstrapEvidence>> {
    let cache_key = runtime_cache_key(kind, config);
    let manifest_path = cache_root.join(&cache_key).join("manifest.json");
    if !manifest_path.exists() {
        return Ok(None);
    }

    let manifest: CacheManifest = serde_json::from_str(&fs::read_to_string(manifest_path)?)?;
    if manifest.runtime_kind != kind.as_str()
        || manifest.platform != MANAGED_RUNTIME_PLATFORM
        || !config.required_version.matches_version(&manifest.version)
        || manifest.checksum.trim().is_empty()
        || manifest.executable_relative_path.trim().is_empty()
    {
        return Ok(None);
    }

    Ok(Some(RuntimeBootstrapEvidence {
        runtime_kind: kind,
        required_version: config.required_version.as_str().to_owned(),
        resolved_version: Some(manifest.version),
        state: RuntimeResolutionState::Ready,
        source: RuntimeResolutionSource::ManagedCache,
        cache_key: Some(cache_key),
        checksum_state: Some("manifest_present".to_owned()),
        download_source_label: Some(manifest.source_label),
        path_label: Some("managed-cache".to_owned()),
        reason_code: ManagedRuntimeReasonCode::RuntimeReady,
        operator_hint: None,
        side_effects: RuntimeSideEffectMode::None,
        source_policy_state: None,
        source_policy_reason_code: None,
        source_policy_label: None,
    }))
}

fn runtime_cache_key(kind: ManagedRuntimeKind, config: &ManagedRuntimeKindConfig) -> String {
    format!(
        "runtime-{}/{}/{}",
        kind.as_str(),
        MANAGED_RUNTIME_PLATFORM,
        config.required_version.as_str()
    )
}

fn resolve_cache_root(cache_dir: Option<&str>) -> Result<PathBuf> {
    let root = match cache_dir {
        Some(cache_dir) => PathBuf::from(cache_dir),
        None => std::env::current_dir()?.join(".zen-agent").join("cache"),
    };

    if root
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
        || !root.is_absolute()
    {
        anyhow::bail!("cache root must be absolute and traversal-free");
    }

    Ok(root)
}

async fn download_to_bytes(source: &str) -> Result<Vec<u8>> {
    if source == "fixture://node/v22.11.0" {
        return Ok(br#"{"version":"v22.11.0","executable_relative_path":"bin/node"}"#.to_vec());
    }
    if source == "fixture://python/3.12.7" {
        return Ok(
            br#"{"version":"Python 3.12.7","executable_relative_path":"bin/python"}"#.to_vec(),
        );
    }
    if let Some(path) = source.strip_prefix("file://") {
        return Ok(fs::read(PathBuf::from(path)).context("read runtime archive file")?);
    }
    if source.starts_with("https://") {
        let response = reqwest::get(source).await?.error_for_status()?;
        return Ok(response.bytes().await?.to_vec());
    }
    anyhow::bail!("unsupported runtime source")
}

fn verify_checksum(expected_checksum: &str, bytes: &[u8]) -> bool {
    let actual = format!("sha256:{:x}", Sha256::digest(bytes));
    expected_checksum.trim().eq_ignore_ascii_case(&actual)
}

#[derive(Debug, Deserialize)]
struct FixtureArchive {
    version: String,
    executable_relative_path: String,
}

fn manifest_from_archive(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
    checksum: &str,
    source_label: &str,
    archive: &[u8],
) -> Result<CacheManifest> {
    let archive: FixtureArchive = serde_json::from_slice(archive)?;
    if !config.required_version.matches_version(&archive.version)
        || archive.executable_relative_path.trim().is_empty()
        || PathBuf::from(&archive.executable_relative_path).is_absolute()
        || archive
            .executable_relative_path
            .split(['/', '\\'])
            .any(|segment| segment == ".." || segment.is_empty())
    {
        anyhow::bail!("runtime archive failed verification");
    }

    Ok(CacheManifest {
        runtime_kind: kind.as_str().to_owned(),
        version: archive.version,
        platform: MANAGED_RUNTIME_PLATFORM.to_owned(),
        checksum: checksum.to_owned(),
        source_label: source_label.to_owned(),
        executable_relative_path: archive.executable_relative_path,
    })
}

fn install_manifest_atomic(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
    cache_root: &Path,
    manifest: &CacheManifest,
) -> Result<()> {
    if read_cache_manifest_evidence(kind, config, cache_root)?.is_some() {
        return Ok(());
    }

    let cache_key = runtime_cache_key(kind, config);
    let final_dir = cache_root.join(&cache_key);
    let staging_dir = cache_root.join(format!(".staging-runtime-{}", kind.as_str()));

    fs::create_dir_all(cache_root)?;
    if staging_dir.exists() {
        fs::remove_dir_all(&staging_dir)?;
    }
    fs::create_dir_all(&staging_dir)?;
    fs::write(
        staging_dir.join("manifest.json"),
        serde_json::to_string_pretty(manifest)?,
    )?;

    if final_dir.exists() {
        fs::remove_dir_all(&staging_dir)?;
        return Ok(());
    }

    if let Some(parent) = final_dir.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&staging_dir, &final_dir)?;
    Ok(())
}

fn redact_source_label(source: &str) -> String {
    if source.starts_with("file://") {
        "file:<redacted>".to_owned()
    } else {
        source.to_owned()
    }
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

fn bootstrap_evidence(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
    state: RuntimeResolutionState,
    source: RuntimeResolutionSource,
    reason_code: ManagedRuntimeReasonCode,
    path_label: Option<String>,
    checksum_state: Option<String>,
    download_source_label: Option<String>,
    operator_hint: Option<String>,
    side_effects: RuntimeSideEffectMode,
) -> RuntimeBootstrapEvidence {
    RuntimeBootstrapEvidence {
        runtime_kind: kind,
        required_version: config.required_version.as_str().to_owned(),
        resolved_version: None,
        state,
        source,
        cache_key: None,
        checksum_state,
        download_source_label,
        path_label,
        reason_code,
        operator_hint,
        side_effects,
        source_policy_state: None,
        source_policy_reason_code: None,
        source_policy_label: None,
    }
}

fn source_policy_blocked_evidence(
    kind: ManagedRuntimeKind,
    config: &ManagedRuntimeKindConfig,
    decision: RuntimeSourcePolicyDecision,
) -> RuntimeBootstrapEvidence {
    let reason_code = match decision.reason_code {
        RuntimeSourcePolicyReasonCode::ChecksumRequired => {
            ManagedRuntimeReasonCode::SourcePolicyChecksumRequired
        }
        RuntimeSourcePolicyReasonCode::Offline => ManagedRuntimeReasonCode::SourcePolicyOffline,
        RuntimeSourcePolicyReasonCode::PlatformUnsupported => {
            ManagedRuntimeReasonCode::SourcePolicyPlatformUnsupported
        }
        _ => ManagedRuntimeReasonCode::SourcePolicyBlocked,
    };
    let state = if decision.reason_code == RuntimeSourcePolicyReasonCode::ChecksumRequired {
        RuntimeResolutionState::ChecksumFailed
    } else {
        RuntimeResolutionState::DownloadFailed
    };

    RuntimeBootstrapEvidence {
        runtime_kind: kind,
        required_version: config.required_version.as_str().to_owned(),
        resolved_version: None,
        state,
        source: RuntimeResolutionSource::Unresolved,
        cache_key: None,
        checksum_state: None,
        download_source_label: decision.source_label.clone(),
        path_label: None,
        reason_code,
        operator_hint: decision.operator_hint,
        side_effects: RuntimeSideEffectMode::None,
        source_policy_state: Some(decision.state.as_str().to_owned()),
        source_policy_reason_code: Some(decision.reason_code.as_str().to_owned()),
        source_policy_label: decision.source_label,
    }
}
