use anyhow::Result;
use std::fs;
use zen_agent_adapters::LocalRuntimeCacheLifecycle;
use zen_agent_domain::{
    ManagedRuntimeConfig, RuntimeCacheLifecycleReasonCode, RuntimeCacheManifestStatus,
};

#[tokio::test]
async fn cache_lifecycle_workflow_lists_inspects_and_verifies_without_cleanup() -> Result<()> {
    let cache_root = temp_cache_root("valid");
    let config = cache_config(&cache_root);
    write_manifest(&cache_root, "v22.11.0", "bin/node")?;
    fs::create_dir_all(cache_root.join("runtime-node/test-platform/22.x/bin"))?;
    fs::write(
        cache_root.join("runtime-node/test-platform/22.x/bin/node"),
        "node",
    )?;

    let lifecycle = LocalRuntimeCacheLifecycle::new();
    let entries = zen_agent_app::list_managed_runtime_cache_entries(
        &lifecycle,
        zen_agent_app::ManagedRuntimeCacheLifecycleInput {
            config: config.clone(),
        },
    )
    .await?;
    assert_eq!(entries.len(), 1);

    let inspected = zen_agent_app::inspect_managed_runtime_cache_entry(
        &lifecycle,
        zen_agent_app::ManagedRuntimeCacheEntryInput {
            config: config.clone(),
            cache_key: "runtime-node/test-platform/22.x".to_owned(),
        },
    )
    .await?;
    assert_eq!(
        inspected.manifest_status,
        RuntimeCacheManifestStatus::Present
    );

    let verified = zen_agent_app::verify_managed_runtime_cache_entry(
        &lifecycle,
        zen_agent_app::ManagedRuntimeCacheEntryInput {
            config,
            cache_key: "runtime-node/test-platform/22.x".to_owned(),
        },
    )
    .await?;
    assert_eq!(
        verified.reason_code,
        RuntimeCacheLifecycleReasonCode::ChecksumVerified
    );
    assert!(cache_root.join("runtime-node/test-platform/22.x").exists());
    Ok(())
}

#[tokio::test]
async fn cache_lifecycle_workflow_proposal_is_dry_run_until_explicit_apply() -> Result<()> {
    let cache_root = temp_cache_root("cleanup");
    let config = cache_config(&cache_root);
    fs::create_dir_all(cache_root.join("runtime-node/test-platform/20.x"))?;
    fs::create_dir_all(cache_root.join("runtime-node/test-platform/22.x"))?;

    let lifecycle = LocalRuntimeCacheLifecycle::new();
    let mut proposal = zen_agent_app::create_managed_runtime_cache_prune_proposal(
        &lifecycle,
        zen_agent_app::ManagedRuntimeCacheLifecycleInput {
            config: config.clone(),
        },
    )
    .await?;
    proposal
        .entries
        .retain(|entry| entry.cache_key == "runtime-node/test-platform/20.x");
    assert!(proposal.dry_run);

    let noop = zen_agent_app::apply_managed_runtime_cache_cleanup(
        &lifecycle,
        zen_agent_app::ManagedRuntimeCacheCleanupInput {
            config: config.clone(),
            proposal: proposal.clone(),
            apply: false,
        },
    )
    .await?;
    assert!(!noop.applied);
    assert_eq!(
        noop.reason_code,
        RuntimeCacheLifecycleReasonCode::CleanupNoop
    );
    assert!(cache_root.join("runtime-node/test-platform/20.x").exists());

    let applied = zen_agent_app::apply_managed_runtime_cache_cleanup(
        &lifecycle,
        zen_agent_app::ManagedRuntimeCacheCleanupInput {
            config,
            proposal,
            apply: true,
        },
    )
    .await?;
    assert!(applied.applied);
    assert_eq!(
        applied.deleted_cache_keys,
        vec!["runtime-node/test-platform/20.x"]
    );
    assert!(!format!("{applied:?}").contains(&cache_root.to_string_lossy().to_string()));
    assert!(!cache_root.join("runtime-node/test-platform/20.x").exists());
    assert!(cache_root.join("runtime-node/test-platform/22.x").exists());
    Ok(())
}

fn cache_config(cache_root: &std::path::Path) -> ManagedRuntimeConfig {
    ManagedRuntimeConfig {
        cache_dir: Some(cache_root.to_string_lossy().to_string()),
        ..ManagedRuntimeConfig::default()
    }
}

fn temp_cache_root(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "zen-agent-runtime-cache-{name}-{}",
        uuid::Uuid::new_v4()
    ))
}

fn write_manifest(
    cache_root: &std::path::Path,
    version: &str,
    executable_relative_path: &str,
) -> Result<()> {
    let manifest_path = cache_root.join("runtime-node/test-platform/22.x/manifest.json");
    if let Some(parent) = manifest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        manifest_path,
        format!(
            r#"{{"runtime_kind":"node","version":"{version}","platform":"test-platform","checksum":"sha256:test","source_label":"mirror:fixture","executable_relative_path":"{executable_relative_path}"}}"#
        ),
    )?;
    Ok(())
}
