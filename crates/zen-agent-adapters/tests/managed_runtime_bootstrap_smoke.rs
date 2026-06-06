use anyhow::Result;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use zen_agent_adapters::LocalRuntimeBootstrapper;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeResolutionSource,
    RuntimeResolutionState, RuntimeSideEffectMode, RuntimeSourcePolicy, RuntimeSourcePolicyRule,
};
use zen_agent_ports::{RuntimeBootstrapPort, RuntimeBootstrapRequest};

#[tokio::test]
async fn bootstrap_missing_checksum_fails_without_manifest() -> Result<()> {
    let cache_root = TempDir::new()?;
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = None;

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: disabled_source_policy(),
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::ChecksumFailed);
    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::ChecksumFailed
    );
    assert_eq!(evidence.source, RuntimeResolutionSource::Unresolved);
    assert_eq!(evidence.side_effects, RuntimeSideEffectMode::Download);
    assert!(!manifest_path(&cache_root).exists());
    Ok(())
}

#[tokio::test]
async fn bootstrap_checksum_mismatch_does_not_extract_or_finalize() -> Result<()> {
    let cache_root = TempDir::new()?;
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some("sha256:bad".to_owned());

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: disabled_source_policy(),
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::ChecksumFailed);
    assert_eq!(evidence.checksum_state.as_deref(), Some("mismatch"));
    assert!(!manifest_path(&cache_root).exists());
    assert!(!cache_root.path().join(".staging-runtime-node").exists());
    Ok(())
}

#[tokio::test]
async fn bootstrap_success_writes_manifest_and_reports_managed_cache() -> Result<()> {
    let cache_root = TempDir::new()?;
    let archive = fixture_archive("v22.11.0", "bin/node");
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some(sha256_prefixed(&archive));

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: disabled_source_policy(),
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::Ready);
    assert_eq!(evidence.source, RuntimeResolutionSource::ManagedCache);
    assert_eq!(evidence.resolved_version.as_deref(), Some("v22.11.0"));
    assert_eq!(evidence.checksum_state.as_deref(), Some("verified"));
    assert_eq!(evidence.path_label.as_deref(), Some("managed-cache"));
    assert_eq!(evidence.side_effects, RuntimeSideEffectMode::Download);
    assert!(manifest_path(&cache_root).exists());
    Ok(())
}

#[tokio::test]
async fn bootstrap_extract_failure_leaves_final_cache_untouched() -> Result<()> {
    let cache_root = TempDir::new()?;
    let archive = br#"{"version":"v22.11.0"}"#;
    let archive_path = cache_root.path().join("broken-runtime.json");
    std::fs::write(&archive_path, archive)?;

    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some(format!("file://{}", archive_path.to_string_lossy()));
    config.node.checksum = Some(sha256_prefixed(archive));

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: disabled_source_policy(),
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::ExtractFailed);
    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::ExtractFailed
    );
    assert!(!manifest_path(&cache_root).exists());
    Ok(())
}

#[tokio::test]
async fn source_policy_blocks_unallowlisted_bootstrap_before_download() -> Result<()> {
    let cache_root = TempDir::new()?;
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some("sha256:test".to_owned());

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: RuntimeSourcePolicy::default(),
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::DownloadFailed);
    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::SourcePolicyBlocked
    );
    assert_eq!(evidence.side_effects, RuntimeSideEffectMode::None);
    assert_eq!(evidence.source_policy_state.as_deref(), Some("blocked"));
    assert_eq!(
        evidence.source_policy_reason_code.as_deref(),
        Some("runtime.source_policy.blocked")
    );
    assert!(!manifest_path(&cache_root).exists());
    Ok(())
}

#[tokio::test]
async fn source_policy_allows_allowlisted_bootstrap_with_checksum() -> Result<()> {
    let cache_root = TempDir::new()?;
    let archive = fixture_archive("v22.11.0", "bin/node");
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some(sha256_prefixed(&archive));

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: allowlisted_fixture_policy(),
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::Ready);
    assert_eq!(evidence.source_policy_state.as_deref(), Some("allowed"));
    assert_eq!(
        evidence.source_policy_reason_code.as_deref(),
        Some("runtime.source_policy.allowed")
    );
    assert_eq!(
        evidence.source_policy_label.as_deref(),
        Some("mirror:fixture")
    );
    assert!(manifest_path(&cache_root).exists());
    Ok(())
}

#[tokio::test]
async fn source_policy_blocks_missing_checksum_before_download() -> Result<()> {
    let cache_root = TempDir::new()?;
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = None;

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: allowlisted_fixture_policy(),
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::ChecksumFailed);
    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::SourcePolicyChecksumRequired
    );
    assert_eq!(evidence.side_effects, RuntimeSideEffectMode::None);
    assert_eq!(
        evidence.source_policy_reason_code.as_deref(),
        Some("runtime.source_policy.checksum_required")
    );
    assert!(!manifest_path(&cache_root).exists());
    Ok(())
}

#[tokio::test]
async fn source_policy_offline_mode_blocks_allowlisted_source() -> Result<()> {
    let cache_root = TempDir::new()?;
    let archive = fixture_archive("v22.11.0", "bin/node");
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some(sha256_prefixed(&archive));
    let mut policy = allowlisted_fixture_policy();
    policy.offline_mode = true;

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: policy,
        })
        .await?;

    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::SourcePolicyOffline
    );
    assert_eq!(evidence.side_effects, RuntimeSideEffectMode::None);
    assert_eq!(
        evidence.source_policy_reason_code.as_deref(),
        Some("runtime.source_policy.offline")
    );
    assert!(!manifest_path(&cache_root).exists());
    Ok(())
}

fn bootstrap_config(cache_dir: String) -> ManagedRuntimeConfig {
    let mut config = ManagedRuntimeConfig::default();
    config.prefer_system = false;
    config.auto_download_fallback = true;
    config.cache_dir = Some(cache_dir);
    config
}

fn disabled_source_policy() -> RuntimeSourcePolicy {
    RuntimeSourcePolicy {
        enabled: false,
        offline_mode: false,
        allowlist: Vec::new(),
    }
}

fn allowlisted_fixture_policy() -> RuntimeSourcePolicy {
    RuntimeSourcePolicy {
        enabled: true,
        offline_mode: false,
        allowlist: vec![RuntimeSourcePolicyRule {
            source_label: "mirror:fixture".to_owned(),
            url_prefix: "fixture://node/".to_owned(),
            required_checksum: true,
            supported_platforms: vec!["test-platform".to_owned()],
        }],
    }
}

fn manifest_path(cache_root: &TempDir) -> std::path::PathBuf {
    cache_root
        .path()
        .join("runtime-node")
        .join("test-platform")
        .join("22.x")
        .join("manifest.json")
}

fn fixture_archive(version: &str, executable_relative_path: &str) -> Vec<u8> {
    format!(r#"{{"version":"{version}","executable_relative_path":"{executable_relative_path}"}}"#)
        .into_bytes()
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
