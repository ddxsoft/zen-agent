use anyhow::Result;
use tempfile::TempDir;
use zen_agent_adapters::{
    query_native_git_diff, query_native_git_log, query_native_git_show, query_native_git_status,
    LocalRuntimeResolver, NativeGitDiffInput, NativeGitLogInput, NativeGitShowInput,
    NativeGitStatusInput,
};
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeResolutionSource,
    RuntimeResolutionState,
};
use zen_agent_ports::{RuntimeResolveRequest, RuntimeResolverPort};

const BACKEND_UNAVAILABLE: &str = "sandbox.backend_unavailable";

#[tokio::test]
async fn manual_and_system_runtime_probes_fail_closed_without_a_host_process() -> Result<()> {
    let resolver = LocalRuntimeResolver::new();
    let mut manual = ManagedRuntimeConfig::default();
    manual.node.manual_path = Some(std::env::current_exe()?.to_string_lossy().to_string());
    let system = ManagedRuntimeConfig {
        prefer_system: true,
        ..Default::default()
    };

    for config in [manual, system] {
        let evidence = resolver
            .resolve_runtime(RuntimeResolveRequest {
                kind: ManagedRuntimeKind::Node,
                config,
            })
            .await?;
        assert_eq!(evidence.state, RuntimeResolutionState::SetupNeeded);
        assert_eq!(evidence.reason_code, ManagedRuntimeReasonCode::SetupNeeded);
        assert!(evidence
            .operator_hint
            .as_deref()
            .is_some_and(|hint| hint.contains("verified process backend is unavailable")));
    }
    Ok(())
}

#[tokio::test]
async fn cache_manifest_resolution_remains_process_free_and_available() -> Result<()> {
    let cache = TempDir::new()?;
    let manifest = cache
        .path()
        .join("runtime-node/test-platform/22.x/manifest.json");
    std::fs::create_dir_all(manifest.parent().expect("manifest parent"))?;
    std::fs::write(
        manifest,
        r#"{"runtime_kind":"node","version":"v22.11.0","platform":"test-platform","checksum":"sha256:test","source_label":"fixture","executable_relative_path":"bin/node"}"#,
    )?;
    let config = ManagedRuntimeConfig {
        prefer_system: false,
        cache_dir: Some(cache.path().to_string_lossy().to_string()),
        ..Default::default()
    };

    let evidence = LocalRuntimeResolver::new()
        .resolve_runtime(RuntimeResolveRequest {
            kind: ManagedRuntimeKind::Node,
            config,
        })
        .await?;

    assert_eq!(evidence.state, RuntimeResolutionState::Ready);
    assert_eq!(evidence.source, RuntimeResolutionSource::ManagedCache);
    Ok(())
}

#[test]
fn readonly_git_status_log_diff_and_show_fail_closed_before_process_creation() -> Result<()> {
    let workspace = TempDir::new()?;
    let failures = [
        query_native_git_status(
            workspace.path(),
            NativeGitStatusInput {
                include_branch: true,
                max_output_bytes: Some(1024),
            },
        )
        .unwrap_err()
        .to_string(),
        query_native_git_log(
            workspace.path(),
            NativeGitLogInput {
                max_count: Some(1),
                ref_name: Some("HEAD".to_owned()),
                max_output_bytes: Some(1024),
            },
        )
        .unwrap_err()
        .to_string(),
        query_native_git_diff(
            workspace.path(),
            NativeGitDiffInput {
                scope: Some("working_tree".to_owned()),
                pathspecs: Vec::new(),
                max_output_bytes: Some(1024),
            },
        )
        .unwrap_err()
        .to_string(),
        query_native_git_show(
            workspace.path(),
            NativeGitShowInput {
                ref_name: "HEAD".to_owned(),
                path: None,
                max_output_bytes: Some(1024),
            },
        )
        .unwrap_err()
        .to_string(),
    ];

    assert!(failures.iter().all(|reason| reason == BACKEND_UNAVAILABLE));
    Ok(())
}

#[test]
fn fixed_process_sources_have_no_product_child_constructor() {
    for source in [
        include_str!("../src/managed_runtime.rs"),
        include_str!("../src/tools/readonly_git.rs"),
    ] {
        for forbidden in [
            "tokio::process::Command",
            "std::process::Command",
            "Command::new",
            ".spawn()",
        ] {
            assert!(!source.contains(forbidden), "found {forbidden}");
        }
    }
}
