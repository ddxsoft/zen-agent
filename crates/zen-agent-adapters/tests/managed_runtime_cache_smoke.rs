use anyhow::Result;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use zen_agent_adapters::{LocalRuntimeBootstrapper, LocalRuntimeResolver};
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeResolutionSource,
    RuntimeResolutionState, RuntimeSourcePolicy,
};
use zen_agent_ports::{
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeResolveRequest, RuntimeResolverPort,
};

#[tokio::test]
async fn bootstrap_rejects_cache_root_traversal() -> Result<()> {
    let mut config = bootstrap_config("..\\outside".to_owned());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some(sha256_prefixed(&fixture_archive("v22.11.0", "bin/node")));

    let evidence = LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: disabled_source_policy(),
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::PathInvalid);
    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::ManualPathInvalid
    );
    assert_eq!(
        evidence.path_label.as_deref(),
        Some("<redacted:absolute-path>")
    );
    Ok(())
}

#[tokio::test]
async fn bootstrap_reuses_existing_manifest_on_second_call() -> Result<()> {
    let cache_root = TempDir::new()?;
    let archive = fixture_archive("v22.11.0", "bin/node");
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some(sha256_prefixed(&archive));

    let bootstrapper = LocalRuntimeBootstrapper::new();
    let first = bootstrapper
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config: config.clone(),
            source_policy: disabled_source_policy(),
        })
        .await?;
    let second = bootstrapper
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: disabled_source_policy(),
        })
        .await?;

    assert_eq!(first.source, RuntimeResolutionSource::ManagedCache);
    assert_eq!(second.source, RuntimeResolutionSource::ManagedCache);
    assert_eq!(second.checksum_state.as_deref(), Some("manifest_present"));
    assert_eq!(second.side_effects.as_str(), "none");
    assert!(manifest_path(&cache_root).exists());
    Ok(())
}

#[tokio::test]
async fn resolver_recognizes_manifest_written_by_bootstrap() -> Result<()> {
    let cache_root = TempDir::new()?;
    let archive = fixture_archive("v22.11.0", "bin/node");
    let mut config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some(sha256_prefixed(&archive));

    LocalRuntimeBootstrapper::new()
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config: config.clone(),
            source_policy: disabled_source_policy(),
        })
        .await?;

    let evidence = LocalRuntimeResolver::new()
        .resolve_runtime(RuntimeResolveRequest {
            kind: ManagedRuntimeKind::Node,
            config,
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::Ready);
    assert_eq!(evidence.source, RuntimeResolutionSource::ManagedCache);
    assert_eq!(evidence.resolved_version.as_deref(), Some("v22.11.0"));
    assert_eq!(evidence.checksum_state.as_deref(), Some("manifest_present"));
    Ok(())
}

fn disabled_source_policy() -> RuntimeSourcePolicy {
    RuntimeSourcePolicy {
        enabled: false,
        offline_mode: false,
        allowlist: Vec::new(),
    }
}

fn bootstrap_config(cache_dir: String) -> ManagedRuntimeConfig {
    let mut config = ManagedRuntimeConfig::default();
    config.prefer_system = false;
    config.auto_download_fallback = true;
    config.cache_dir = Some(cache_dir);
    config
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
