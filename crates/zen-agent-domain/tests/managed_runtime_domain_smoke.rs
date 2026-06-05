use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeBootstrapEvidence,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, RuntimeVersionRequirement,
};

#[test]
fn managed_runtime_kind_strings_are_stable() {
    assert_eq!(ManagedRuntimeKind::Node.as_str(), "node");
    assert_eq!(ManagedRuntimeKind::Python.as_str(), "python");
}

#[test]
fn runtime_resolution_source_strings_are_stable() {
    assert_eq!(RuntimeResolutionSource::Disabled.as_str(), "disabled");
    assert_eq!(RuntimeResolutionSource::ManualPath.as_str(), "manual_path");
    assert_eq!(RuntimeResolutionSource::SystemPath.as_str(), "system_path");
    assert_eq!(
        RuntimeResolutionSource::ManagedCache.as_str(),
        "managed_cache"
    );
    assert_eq!(RuntimeResolutionSource::Unresolved.as_str(), "unresolved");
}

#[test]
fn runtime_resolution_state_strings_are_stable() {
    assert_eq!(RuntimeResolutionState::Ready.as_str(), "ready");
    assert_eq!(RuntimeResolutionState::SetupNeeded.as_str(), "setup_needed");
    assert_eq!(
        RuntimeResolutionState::DownloadDisabled.as_str(),
        "download_disabled"
    );
    assert_eq!(
        RuntimeResolutionState::VersionMismatch.as_str(),
        "version_mismatch"
    );
    assert_eq!(RuntimeResolutionState::PathInvalid.as_str(), "path_invalid");
}

#[test]
fn runtime_reason_code_strings_are_stable() {
    assert_eq!(
        ManagedRuntimeReasonCode::RuntimeReady.as_str(),
        "runtime.ready"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::RuntimeDisabled.as_str(),
        "runtime.disabled"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::ManualPathInvalid.as_str(),
        "runtime.manual_path_invalid"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::VersionMismatch.as_str(),
        "runtime.version_mismatch"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::DownloadDisabled.as_str(),
        "runtime.download_disabled"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::SetupNeeded.as_str(),
        "runtime.setup_needed"
    );
}

#[test]
fn default_runtime_config_is_conservative() {
    let config = ManagedRuntimeConfig::default();

    assert!(config.prefer_system);
    assert!(!config.auto_download_fallback);
    assert!(config.cache_dir.is_none());
    assert!(config.node.enabled);
    assert!(config.python.enabled);
    assert_eq!(config.node.required_version.as_str(), "22.x");
    assert_eq!(config.python.required_version.as_str(), "3.12.x");
    assert!(config.node.manual_path.is_none());
    assert!(config.python.manual_path.is_none());
}

#[test]
fn version_requirement_matches_major_and_minor_x_constraints() {
    let node = RuntimeVersionRequirement::parse("22.x").expect("node requirement");
    assert!(node.matches_version("v22.11.0"));
    assert!(node.matches_version("22.0.0"));
    assert!(!node.matches_version("v20.18.1"));

    let python = RuntimeVersionRequirement::parse("3.12.x").expect("python requirement");
    assert!(python.matches_version("Python 3.12.7"));
    assert!(!python.matches_version("Python 3.11.9"));
}

#[test]
fn evidence_debug_does_not_echo_absolute_path() {
    let evidence = RuntimeResolutionEvidence {
        runtime_kind: ManagedRuntimeKind::Python,
        required_version: "3.12.x".to_owned(),
        resolved_version: None,
        source: RuntimeResolutionSource::Unresolved,
        state: RuntimeResolutionState::PathInvalid,
        path_label: Some("<redacted:absolute-path>".to_owned()),
        cache_key: None,
        checksum_state: None,
        download_source_label: None,
        reason_code: ManagedRuntimeReasonCode::ManualPathInvalid,
        operator_hint: Some("Configure a valid absolute Python interpreter path.".to_owned()),
        side_effects: RuntimeSideEffectMode::None,
    };

    let debug = format!("{evidence:?}");
    assert!(!debug.contains("C:\\Users"));
    assert!(!debug.contains("/home/"));
    assert!(debug.contains("<redacted:absolute-path>"));
}

#[test]
fn m2_bootstrap_states_and_reason_codes_are_stable() {
    assert_eq!(
        RuntimeResolutionState::DownloadFailed.as_str(),
        "download_failed"
    );
    assert_eq!(
        RuntimeResolutionState::ChecksumFailed.as_str(),
        "checksum_failed"
    );
    assert_eq!(
        RuntimeResolutionState::ExtractFailed.as_str(),
        "extract_failed"
    );
    assert_eq!(
        RuntimeResolutionState::UnsupportedPlatform.as_str(),
        "unsupported_platform"
    );

    assert_eq!(
        ManagedRuntimeReasonCode::DownloadFailed.as_str(),
        "runtime.download_failed"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::ChecksumFailed.as_str(),
        "runtime.checksum_failed"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::ExtractFailed.as_str(),
        "runtime.extract_failed"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::UnsupportedPlatform.as_str(),
        "runtime.unsupported_platform"
    );
}

#[test]
fn m2_bootstrap_evidence_is_redaction_safe_and_side_effecting() {
    let evidence = RuntimeBootstrapEvidence {
        runtime_kind: ManagedRuntimeKind::Node,
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        state: RuntimeResolutionState::Ready,
        source: RuntimeResolutionSource::ManagedCache,
        cache_key: Some("runtime-node/test-platform/22.x".to_owned()),
        checksum_state: Some("verified".to_owned()),
        download_source_label: Some("https://example.invalid/node-v22.tar.gz".to_owned()),
        path_label: Some("managed-cache".to_owned()),
        reason_code: ManagedRuntimeReasonCode::RuntimeReady,
        operator_hint: None,
        side_effects: RuntimeSideEffectMode::Download,
    };

    assert_eq!(evidence.side_effects.as_str(), "download");
    assert!(!format!("{evidence:?}").contains("C:\\Users"));
    assert!(!format!("{evidence:?}").contains("/home/"));
}
