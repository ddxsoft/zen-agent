use anyhow::Result;
use sha2::{Digest, Sha256};
use std::fs;
use tempfile::TempDir;
use zen_agent_adapters::{
    LocalRuntimeBootstrapper, LocalRuntimeCacheLifecycle, LocalRuntimeResolver,
};
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode,
    RuntimeCacheLifecycleReasonCode, RuntimeCacheManifestStatus, RuntimeCacheVerificationState,
    RuntimeResolutionSource, RuntimeResolutionState, RuntimeSourcePolicy,
};
use zen_agent_ports::{
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeCacheCleanupApplyRequest,
    RuntimeCacheLifecycleInspectRequest, RuntimeCacheLifecycleListRequest,
    RuntimeCacheLifecyclePort, RuntimeCacheLifecycleVerifyRequest,
    RuntimeCachePruneProposalRequest, RuntimeResolveRequest, RuntimeResolverPort,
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

#[tokio::test]
async fn lifecycle_lists_inspects_and_verifies_valid_cache_manifest() -> Result<()> {
    let cache_root = TempDir::new()?;
    let config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    write_manifest(&cache_root, "v22.11.0", "bin/node", "sha256:test")?;
    fs::create_dir_all(
        cache_root
            .path()
            .join("runtime-node/test-platform/22.x/bin"),
    )?;
    fs::write(
        cache_root
            .path()
            .join("runtime-node/test-platform/22.x/bin/node"),
        "node",
    )?;

    let lifecycle = LocalRuntimeCacheLifecycle::new();
    let entries = lifecycle
        .list_cache_entries(RuntimeCacheLifecycleListRequest {
            config: config.clone(),
        })
        .await?;
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].manifest_status,
        RuntimeCacheManifestStatus::Present
    );

    let inspected = lifecycle
        .inspect_cache_entry(RuntimeCacheLifecycleInspectRequest {
            config: config.clone(),
            cache_key: "runtime-node/test-platform/22.x".to_owned(),
        })
        .await?;
    assert_eq!(inspected.resolved_version.as_deref(), Some("v22.11.0"));

    let verified = lifecycle
        .verify_cache_entry(RuntimeCacheLifecycleVerifyRequest {
            config,
            cache_key: "runtime-node/test-platform/22.x".to_owned(),
        })
        .await?;
    assert_eq!(
        verified.verification_state,
        Some(RuntimeCacheVerificationState::Verified)
    );
    assert_eq!(
        verified.reason_code,
        RuntimeCacheLifecycleReasonCode::ChecksumVerified
    );
    Ok(())
}

#[tokio::test]
async fn lifecycle_reports_corrupt_stale_orphan_and_missing_executable_entries() -> Result<()> {
    let cache_root = TempDir::new()?;
    let config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    fs::create_dir_all(cache_root.path().join("runtime-node/test-platform/22.x"))?;
    fs::write(
        cache_root
            .path()
            .join("runtime-node/test-platform/22.x/manifest.json"),
        "{not-json",
    )?;
    fs::create_dir_all(
        cache_root
            .path()
            .join("runtime-python/test-platform/3.12.x"),
    )?;
    write_manifest_at(
        cache_root
            .path()
            .join("runtime-node/test-platform/20.x/manifest.json"),
        "node",
        "v20.18.1",
        "bin/node",
        "sha256:test",
    )?;
    write_manifest_at(
        cache_root
            .path()
            .join("runtime-node/test-platform/22.x-missing-exe/manifest.json"),
        "node",
        "v22.11.0",
        "bin/node",
        "sha256:test",
    )?;

    let lifecycle = LocalRuntimeCacheLifecycle::new();
    let corrupt = lifecycle
        .inspect_cache_entry(RuntimeCacheLifecycleInspectRequest {
            config: config.clone(),
            cache_key: "runtime-node/test-platform/22.x".to_owned(),
        })
        .await?;
    assert_eq!(corrupt.manifest_status, RuntimeCacheManifestStatus::Corrupt);
    assert_eq!(
        corrupt.reason_code,
        RuntimeCacheLifecycleReasonCode::CorruptManifest
    );

    let proposal = lifecycle
        .create_prune_proposal(RuntimeCachePruneProposalRequest { config })
        .await?;
    assert!(proposal.dry_run);
    assert!(proposal
        .entries
        .iter()
        .any(|entry| entry.reason_code == RuntimeCacheLifecycleReasonCode::Orphan));
    assert!(proposal
        .entries
        .iter()
        .any(|entry| entry.reason_code == RuntimeCacheLifecycleReasonCode::Stale));
    assert!(proposal.entries.iter().any(|entry| {
        entry.verification_state == Some(RuntimeCacheVerificationState::ExecutableMissing)
    }));
    assert!(cache_root
        .path()
        .join("runtime-node/test-platform/20.x")
        .exists());
    Ok(())
}

#[tokio::test]
async fn lifecycle_cleanup_apply_deletes_only_proposal_entries() -> Result<()> {
    let cache_root = TempDir::new()?;
    let config = bootstrap_config(cache_root.path().to_string_lossy().to_string());
    fs::create_dir_all(cache_root.path().join("runtime-node/test-platform/20.x"))?;
    fs::create_dir_all(cache_root.path().join("runtime-node/test-platform/22.x"))?;

    let lifecycle = LocalRuntimeCacheLifecycle::new();
    let mut proposal = lifecycle
        .create_prune_proposal(RuntimeCachePruneProposalRequest {
            config: config.clone(),
        })
        .await?;
    proposal
        .entries
        .retain(|entry| entry.cache_key == "runtime-node/test-platform/20.x");

    let evidence = lifecycle
        .apply_cleanup(RuntimeCacheCleanupApplyRequest { config, proposal })
        .await?;
    assert!(evidence.applied);
    assert_eq!(
        evidence.deleted_cache_keys,
        vec!["runtime-node/test-platform/20.x"]
    );
    assert!(!cache_root
        .path()
        .join("runtime-node/test-platform/20.x")
        .exists());
    assert!(cache_root
        .path()
        .join("runtime-node/test-platform/22.x")
        .exists());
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

fn write_manifest(
    cache_root: &TempDir,
    version: &str,
    executable_relative_path: &str,
    checksum: &str,
) -> Result<()> {
    write_manifest_at(
        cache_root
            .path()
            .join("runtime-node/test-platform/22.x/manifest.json"),
        "node",
        version,
        executable_relative_path,
        checksum,
    )
}

fn write_manifest_at(
    manifest_path: std::path::PathBuf,
    runtime_kind: &str,
    version: &str,
    executable_relative_path: &str,
    checksum: &str,
) -> Result<()> {
    if let Some(parent) = manifest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        manifest_path,
        format!(
            r#"{{"runtime_kind":"{runtime_kind}","version":"{version}","platform":"test-platform","checksum":"{checksum}","source_label":"mirror:fixture","executable_relative_path":"{executable_relative_path}"}}"#
        ),
    )?;
    Ok(())
}

fn fixture_archive(version: &str, executable_relative_path: &str) -> Vec<u8> {
    format!(r#"{{"version":"{version}","executable_relative_path":"{executable_relative_path}"}}"#)
        .into_bytes()
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
