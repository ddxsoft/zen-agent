use zen_agent_domain::{
    evaluate_runtime_source_policy, DependencyManagerKind, DependencyPreparationCommandPreview,
    DependencyPreparationDeclaration, DependencyPreparationProposal,
    DependencyPreparationReasonCode, DependencyPreparationReviewDecision,
    DependencyPreparationRunPolicy, DependencyReadinessState, ManagedRuntimeConfig,
    ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeBootstrapEvidence,
    RuntimeCacheCleanupEvidence, RuntimeCacheEntrySnapshot, RuntimeCacheLifecycleReasonCode,
    RuntimeCacheManifestStatus, RuntimeCachePruneProposal, RuntimeCacheVerificationState,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, RuntimeSourcePolicy, RuntimeSourcePolicyReasonCode,
    RuntimeSourcePolicyRule, RuntimeSourcePolicyState, RuntimeVersionRequirement,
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
    assert_eq!(
        ManagedRuntimeReasonCode::SourcePolicyBlocked.as_str(),
        "runtime.source_policy.blocked"
    );
    assert_eq!(
        ManagedRuntimeReasonCode::SourcePolicyChecksumRequired.as_str(),
        "runtime.source_policy.checksum_required"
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
        source_policy_state: Some("allowed".to_owned()),
        source_policy_reason_code: Some("runtime.source_policy.allowed".to_owned()),
        source_policy_label: Some("mirror:fixture".to_owned()),
    };

    assert_eq!(evidence.side_effects.as_str(), "download");
    assert!(!format!("{evidence:?}").contains("C:\\Users"));
    assert!(!format!("{evidence:?}").contains("/home/"));
}

#[test]
fn source_policy_reason_code_strings_are_stable() {
    assert_eq!(
        RuntimeSourcePolicyReasonCode::Allowed.as_str(),
        "runtime.source_policy.allowed"
    );
    assert_eq!(
        RuntimeSourcePolicyReasonCode::Blocked.as_str(),
        "runtime.source_policy.blocked"
    );
    assert_eq!(
        RuntimeSourcePolicyReasonCode::Offline.as_str(),
        "runtime.source_policy.offline"
    );
    assert_eq!(
        RuntimeSourcePolicyReasonCode::ChecksumRequired.as_str(),
        "runtime.source_policy.checksum_required"
    );
    assert_eq!(
        RuntimeSourcePolicyReasonCode::PlatformUnsupported.as_str(),
        "runtime.source_policy.platform_unsupported"
    );
    assert_eq!(
        RuntimeSourcePolicyReasonCode::NotConfigured.as_str(),
        "runtime.source_policy.not_configured"
    );
}

#[test]
fn source_policy_default_blocks_arbitrary_runtime_source() {
    let decision = evaluate_runtime_source_policy(
        &RuntimeSourcePolicy::default(),
        Some("https://runtime.example.invalid/node.tar.gz"),
        Some("sha256:test"),
        "test-platform",
    );

    assert_eq!(decision.state, RuntimeSourcePolicyState::Blocked);
    assert_eq!(decision.reason_code, RuntimeSourcePolicyReasonCode::Blocked);
    assert!(!decision.allowed());
}

#[test]
fn source_policy_allows_allowlisted_mirror_with_checksum() {
    let policy = allowlisted_policy();

    let decision = evaluate_runtime_source_policy(
        &policy,
        Some("https://mirror.example.test/runtime/node-v22.tar.gz"),
        Some("sha256:test"),
        "test-platform",
    );

    assert_eq!(decision.state, RuntimeSourcePolicyState::Allowed);
    assert_eq!(decision.reason_code, RuntimeSourcePolicyReasonCode::Allowed);
    assert_eq!(decision.source_label.as_deref(), Some("mirror:internal"));
}

#[test]
fn source_policy_blocks_offline_and_missing_checksum() {
    let mut policy = allowlisted_policy();
    policy.offline_mode = true;

    let offline = evaluate_runtime_source_policy(
        &policy,
        Some("https://mirror.example.test/runtime/node-v22.tar.gz"),
        Some("sha256:test"),
        "test-platform",
    );
    assert_eq!(offline.reason_code, RuntimeSourcePolicyReasonCode::Offline);

    policy.offline_mode = false;
    let missing_checksum = evaluate_runtime_source_policy(
        &policy,
        Some("https://mirror.example.test/runtime/node-v22.tar.gz"),
        None,
        "test-platform",
    );
    assert_eq!(
        missing_checksum.reason_code,
        RuntimeSourcePolicyReasonCode::ChecksumRequired
    );
}

#[test]
fn source_policy_blocks_unsupported_platform() {
    let decision = evaluate_runtime_source_policy(
        &allowlisted_policy(),
        Some("https://mirror.example.test/runtime/node-v22.tar.gz"),
        Some("sha256:test"),
        "other-platform",
    );

    assert_eq!(
        decision.reason_code,
        RuntimeSourcePolicyReasonCode::PlatformUnsupported
    );
    assert_eq!(decision.source_label.as_deref(), Some("mirror:internal"));
}

fn allowlisted_policy() -> RuntimeSourcePolicy {
    RuntimeSourcePolicy {
        enabled: true,
        offline_mode: false,
        allowlist: vec![RuntimeSourcePolicyRule {
            source_label: "mirror:internal".to_owned(),
            url_prefix: "https://mirror.example.test/runtime/".to_owned(),
            required_checksum: true,
            supported_platforms: vec!["test-platform".to_owned()],
        }],
    }
}

#[test]
fn dependency_preparation_vocabulary_strings_are_stable() {
    assert_eq!(DependencyManagerKind::Npm.as_str(), "npm");
    assert_eq!(DependencyManagerKind::Pip.as_str(), "pip");
    assert_eq!(
        DependencyReadinessState::NotDeclared.as_str(),
        "not_declared"
    );
    assert_eq!(DependencyReadinessState::Declared.as_str(), "declared");
    assert_eq!(DependencyReadinessState::Missing.as_str(), "missing");
    assert_eq!(
        DependencyReadinessState::ProposalReady.as_str(),
        "proposal_ready"
    );
    assert_eq!(
        DependencyReadinessState::PolicyBlocked.as_str(),
        "policy_blocked"
    );
    assert_eq!(DependencyReadinessState::Ready.as_str(), "ready");
    assert_eq!(
        DependencyReadinessState::SetupNeeded.as_str(),
        "setup_needed"
    );
    assert_eq!(
        DependencyPreparationReasonCode::ProposalReady.as_str(),
        "dependency.prepare.proposal_ready"
    );
    assert_eq!(
        DependencyPreparationReasonCode::PolicyBlocked.as_str(),
        "dependency.prepare.policy_blocked"
    );
    assert_eq!(
        DependencyPreparationReasonCode::RunDisabled.as_str(),
        "dependency.prepare.run_disabled"
    );
    assert_eq!(
        DependencyPreparationReasonCode::Approved.as_str(),
        "dependency.prepare.approved"
    );
    assert_eq!(
        DependencyPreparationReasonCode::Rejected.as_str(),
        "dependency.prepare.rejected"
    );
}

#[test]
fn dependency_preparation_command_preview_is_structured_not_shell_string() {
    let declaration = DependencyPreparationDeclaration {
        manager: DependencyManagerKind::Npm,
        manifest_path_label: "package.json".to_owned(),
        lockfile_path_label: Some("package-lock.json".to_owned()),
        dependency_root_label: Some("node_modules".to_owned()),
    };
    let command_preview = DependencyPreparationCommandPreview {
        executable: "npm".to_owned(),
        args: vec!["install".to_owned()],
        working_dir_label: ".".to_owned(),
    };
    let proposal = DependencyPreparationProposal {
        proposal_id: "dependency-proposal-1".to_owned(),
        manager: declaration.manager,
        state: DependencyReadinessState::ProposalReady,
        reason_code: DependencyPreparationReasonCode::ProposalReady,
        command_preview,
        workspace_impact_summary: "Would install npm dependencies for package.json.".to_owned(),
        required_sandbox_capabilities: vec![
            "local_process".to_owned(),
            "workspace_write".to_owned(),
        ],
        requires_approval: true,
        run_policy: DependencyPreparationRunPolicy::Disabled,
        review_decision: Some(DependencyPreparationReviewDecision::Approved),
    };

    assert_eq!(proposal.command_preview.executable, "npm");
    assert_eq!(proposal.command_preview.args, vec!["install"]);
    assert!(!format!("{proposal:?}").contains("npm install"));
    assert!(!format!("{proposal:?}").contains("C:\\Users"));
    assert!(!format!("{proposal:?}").contains("/home/"));
}

#[test]
fn cache_lifecycle_vocabulary_strings_are_stable() {
    assert_eq!(RuntimeCacheManifestStatus::Present.as_str(), "present");
    assert_eq!(RuntimeCacheManifestStatus::Missing.as_str(), "missing");
    assert_eq!(RuntimeCacheManifestStatus::Corrupt.as_str(), "corrupt");
    assert_eq!(
        RuntimeCacheManifestStatus::Incompatible.as_str(),
        "incompatible"
    );

    assert_eq!(RuntimeCacheVerificationState::Verified.as_str(), "verified");
    assert_eq!(
        RuntimeCacheVerificationState::ChecksumMissing.as_str(),
        "checksum_missing"
    );
    assert_eq!(
        RuntimeCacheVerificationState::ChecksumMismatch.as_str(),
        "checksum_mismatch"
    );
    assert_eq!(
        RuntimeCacheVerificationState::VersionMismatch.as_str(),
        "version_mismatch"
    );
    assert_eq!(
        RuntimeCacheVerificationState::ExecutableMissing.as_str(),
        "executable_missing"
    );
    assert_eq!(
        RuntimeCacheVerificationState::ManifestCorrupt.as_str(),
        "manifest_corrupt"
    );

    assert_eq!(
        RuntimeCacheLifecycleReasonCode::Present.as_str(),
        "runtime.cache.present"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::Missing.as_str(),
        "runtime.cache.missing"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::CorruptManifest.as_str(),
        "runtime.cache.corrupt_manifest"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::Orphan.as_str(),
        "runtime.cache.orphan"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::Stale.as_str(),
        "runtime.cache.stale"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::ChecksumVerified.as_str(),
        "runtime.cache.checksum_verified"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::ChecksumMismatch.as_str(),
        "runtime.cache.checksum_mismatch"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::CleanupProposed.as_str(),
        "runtime.cache.cleanup_proposed"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::CleanupApplied.as_str(),
        "runtime.cache.cleanup_applied"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::CleanupRejected.as_str(),
        "runtime.cache.cleanup_rejected"
    );
    assert_eq!(
        RuntimeCacheLifecycleReasonCode::CleanupNoop.as_str(),
        "runtime.cache.cleanup_noop"
    );
}

#[test]
fn cache_lifecycle_proposal_is_dry_run_and_redaction_safe() {
    let entry = RuntimeCacheEntrySnapshot {
        runtime_kind: ManagedRuntimeKind::Node,
        cache_key: "runtime-node/test-platform/22.x".to_owned(),
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        manifest_status: RuntimeCacheManifestStatus::Present,
        verification_state: Some(RuntimeCacheVerificationState::Verified),
        checksum_state: Some("verified".to_owned()),
        source_label: Some("mirror:fixture".to_owned()),
        path_label: "managed-cache".to_owned(),
        reason_code: RuntimeCacheLifecycleReasonCode::ChecksumVerified,
        operator_hint: None,
    };
    let proposal = RuntimeCachePruneProposal {
        proposal_id: "runtime-cache-prune-1".to_owned(),
        dry_run: true,
        entries: vec![entry],
        reason_code: RuntimeCacheLifecycleReasonCode::CleanupProposed,
        requires_operator_intent: true,
    };
    let cleanup = RuntimeCacheCleanupEvidence {
        proposal_id: proposal.proposal_id.clone(),
        applied: false,
        deleted_cache_keys: Vec::new(),
        skipped_cache_keys: vec!["runtime-node/test-platform/22.x".to_owned()],
        reason_code: RuntimeCacheLifecycleReasonCode::CleanupNoop,
        operator_hint: Some("Cleanup requires explicit operator intent.".to_owned()),
    };

    assert!(proposal.dry_run);
    assert!(proposal.requires_operator_intent);
    assert!(!format!("{proposal:?}").contains("rm -rf"));
    assert!(!format!("{cleanup:?}").contains("Remove-Item"));
    assert!(!format!("{proposal:?}").contains("C:\\Users"));
    assert!(!format!("{proposal:?}").contains("/home/"));
    assert!(!proposal.entries[0].cache_key.contains(':'));
}
