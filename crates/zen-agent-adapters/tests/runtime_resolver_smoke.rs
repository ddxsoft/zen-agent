use anyhow::Result;
use tempfile::TempDir;
use zen_agent_adapters::LocalRuntimeResolver;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeResolutionSource,
    RuntimeResolutionState,
};
use zen_agent_ports::{RuntimeResolveRequest, RuntimeResolverPort};

#[tokio::test]
async fn disabled_runtime_returns_disabled_without_side_effects() -> Result<()> {
    let mut config = ManagedRuntimeConfig::default();
    config.node.enabled = false;

    let evidence = LocalRuntimeResolver::new()
        .resolve_runtime(RuntimeResolveRequest {
            kind: ManagedRuntimeKind::Node,
            config,
        })
        .await?;

    assert_eq!(evidence.source, RuntimeResolutionSource::Disabled);
    assert_eq!(evidence.state, RuntimeResolutionState::Disabled);
    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::RuntimeDisabled
    );
    assert_eq!(evidence.side_effects.as_str(), "none");
    Ok(())
}

#[tokio::test]
async fn invalid_manual_path_is_redacted_and_does_not_fall_back() -> Result<()> {
    let mut config = ManagedRuntimeConfig::default();
    config.python.manual_path = Some("C:\\Users\\secret\\missing-python.exe".to_owned());

    let evidence = LocalRuntimeResolver::new()
        .resolve_runtime(RuntimeResolveRequest {
            kind: ManagedRuntimeKind::Python,
            config,
        })
        .await?;

    assert_eq!(evidence.source, RuntimeResolutionSource::Unresolved);
    assert_eq!(evidence.state, RuntimeResolutionState::PathInvalid);
    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::ManualPathInvalid
    );
    assert_eq!(
        evidence.path_label.as_deref(),
        Some("<redacted:absolute-path>")
    );
    assert!(!format!("{evidence:?}").contains("secret"));
    Ok(())
}

#[tokio::test]
async fn cache_manifest_hit_returns_managed_cache_without_network() -> Result<()> {
    let cache_root = TempDir::new()?;
    let runtime_dir = cache_root
        .path()
        .join("runtime-node")
        .join("test-platform")
        .join("22.x");
    std::fs::create_dir_all(&runtime_dir)?;
    std::fs::write(
        runtime_dir.join("manifest.json"),
        r#"{
          "runtime_kind":"node",
          "version":"v22.11.0",
          "platform":"test-platform",
          "checksum":"sha256:test",
          "source_label":"local-test",
          "executable_relative_path":"bin/node"
        }"#,
    )?;

    let config = ManagedRuntimeConfig {
        prefer_system: false,
        cache_dir: Some(cache_root.path().to_string_lossy().to_string()),
        ..ManagedRuntimeConfig::default()
    };

    let evidence = LocalRuntimeResolver::new()
        .resolve_runtime(RuntimeResolveRequest {
            kind: ManagedRuntimeKind::Node,
            config,
        })
        .await?;

    assert_eq!(evidence.source, RuntimeResolutionSource::ManagedCache);
    assert_eq!(evidence.state, RuntimeResolutionState::Ready);
    assert_eq!(evidence.resolved_version.as_deref(), Some("v22.11.0"));
    assert_eq!(
        evidence.cache_key.as_deref(),
        Some("runtime-node/test-platform/22.x")
    );
    assert_eq!(evidence.checksum_state.as_deref(), Some("manifest_present"));
    assert_eq!(
        evidence.download_source_label.as_deref(),
        Some("local-test")
    );
    assert_eq!(evidence.side_effects.as_str(), "none");
    Ok(())
}

#[tokio::test]
async fn unresolved_runtime_reports_download_disabled_by_default() -> Result<()> {
    let cache_root = TempDir::new()?;
    let config = ManagedRuntimeConfig {
        prefer_system: false,
        cache_dir: Some(cache_root.path().to_string_lossy().to_string()),
        ..ManagedRuntimeConfig::default()
    };

    let original_path = std::env::var_os("PATH");
    std::env::set_var("PATH", cache_root.path());

    let evidence = LocalRuntimeResolver::new()
        .resolve_runtime(RuntimeResolveRequest {
            kind: ManagedRuntimeKind::Python,
            config,
        })
        .await;

    if let Some(path) = original_path {
        std::env::set_var("PATH", path);
    } else {
        std::env::remove_var("PATH");
    }

    let evidence = evidence?;

    assert_eq!(evidence.source, RuntimeResolutionSource::Unresolved);
    assert_eq!(evidence.state, RuntimeResolutionState::DownloadDisabled);
    assert_eq!(
        evidence.reason_code,
        ManagedRuntimeReasonCode::DownloadDisabled
    );
    assert_eq!(evidence.side_effects.as_str(), "none");
    Ok(())
}
