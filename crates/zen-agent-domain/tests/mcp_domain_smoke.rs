use zen_agent_domain::{
    ManagedRuntimeKind, ManagedRuntimeReasonCode, McpOperatorAction, McpOperatorReasonCode,
    McpOperatorServerRuntimeState, McpReadinessReasonCode, McpServerCheckEvidence,
    McpServerOperatorSnapshot, McpServerReadinessState, McpTransport, RuntimeResolutionEvidence,
    RuntimeResolutionSource, RuntimeResolutionState, RuntimeSideEffectMode,
};

#[test]
fn mcp_transport_strings_and_parse_are_stable() {
    assert_eq!(McpTransport::Stdio.as_str(), "stdio");
    assert_eq!(McpTransport::Http.as_str(), "http");
    assert_eq!(McpTransport::Sse.as_str(), "sse");

    assert_eq!(McpTransport::parse("stdio").unwrap(), McpTransport::Stdio);
    assert_eq!(McpTransport::parse("http").unwrap(), McpTransport::Http);
    assert_eq!(McpTransport::parse("sse").unwrap(), McpTransport::Sse);
    assert!(McpTransport::parse("websocket").is_err());
}

#[test]
fn mcp_readiness_state_strings_are_stable() {
    assert_eq!(McpServerReadinessState::Configured.as_str(), "configured");
    assert_eq!(McpServerReadinessState::Disabled.as_str(), "disabled");
    assert_eq!(
        McpServerReadinessState::InvalidConfig.as_str(),
        "invalid_config"
    );
    assert_eq!(
        McpServerReadinessState::SetupNeeded.as_str(),
        "setup_needed"
    );
    assert_eq!(
        McpServerReadinessState::TrustBlocked.as_str(),
        "trust_blocked"
    );
    assert_eq!(
        McpServerReadinessState::CatalogVisible.as_str(),
        "catalog_visible"
    );
    assert_eq!(McpServerReadinessState::Degraded.as_str(), "degraded");
    assert_eq!(McpServerReadinessState::Conflicted.as_str(), "conflicted");
}

#[test]
fn mcp_reason_code_strings_are_stable() {
    assert_eq!(
        McpReadinessReasonCode::ConfigDisabled.as_str(),
        "mcp.config.disabled"
    );
    assert_eq!(
        McpReadinessReasonCode::InvalidShape.as_str(),
        "mcp.config.invalid_shape"
    );
    assert_eq!(
        McpReadinessReasonCode::InvalidTransport.as_str(),
        "mcp.config.invalid_transport"
    );
    assert_eq!(
        McpReadinessReasonCode::ReadOnlyRequired.as_str(),
        "mcp.config.read_only_required"
    );
    assert_eq!(
        McpReadinessReasonCode::CommandBlocked.as_str(),
        "mcp.config.command_blocked"
    );
    assert_eq!(
        McpReadinessReasonCode::TrustMissingPolicy.as_str(),
        "mcp.trust.missing_policy"
    );
    assert_eq!(
        McpReadinessReasonCode::TrustBlocked.as_str(),
        "mcp.trust.blocked"
    );
    assert_eq!(
        McpReadinessReasonCode::CatalogConflict.as_str(),
        "mcp.catalog.conflict"
    );
    assert_eq!(
        McpReadinessReasonCode::CatalogUnavailable.as_str(),
        "mcp.catalog.unavailable"
    );
    assert_eq!(
        McpReadinessReasonCode::StaticReady.as_str(),
        "mcp.config.static_ready"
    );
    assert_eq!(
        McpReadinessReasonCode::RuntimeConnectionDegraded.as_str(),
        "mcp.runtime.connection_degraded"
    );
    assert_eq!(
        McpReadinessReasonCode::ResourcePrefixBlocked.as_str(),
        "mcp.resource.prefix_blocked"
    );
    assert_eq!(
        McpReadinessReasonCode::ResourceReadSucceeded.as_str(),
        "mcp.resource.read_succeeded"
    );
    assert_eq!(
        McpReadinessReasonCode::ToolInvokeSucceeded.as_str(),
        "mcp.tool.invoke_succeeded"
    );
    assert_eq!(
        McpReadinessReasonCode::OutputTruncated.as_str(),
        "mcp.output.truncated"
    );
    assert_eq!(
        McpReadinessReasonCode::TransportUnsupported.as_str(),
        "mcp.transport.unsupported"
    );
    assert_eq!(
        McpReadinessReasonCode::EndpointInvalid.as_str(),
        "mcp.transport.endpoint.invalid"
    );
    assert_eq!(
        McpReadinessReasonCode::TlsRequired.as_str(),
        "mcp.transport.tls_required"
    );
    assert_eq!(
        McpReadinessReasonCode::LocalhostDenied.as_str(),
        "mcp.transport.localhost_denied"
    );
    assert_eq!(
        McpReadinessReasonCode::NetworkEgressDenied.as_str(),
        "mcp.transport.network_egress_denied"
    );
    assert_eq!(
        McpReadinessReasonCode::CredentialRefMissing.as_str(),
        "mcp.transport.credential_ref_missing"
    );
    assert_eq!(
        McpReadinessReasonCode::TrustTransportDenied.as_str(),
        "mcp.trust.transport_denied"
    );
    assert_eq!(
        McpReadinessReasonCode::TrustNetworkEgressDenied.as_str(),
        "mcp.trust.network_egress_denied"
    );
}

#[test]
fn mcp_operator_reason_codes_are_stable() {
    assert_eq!(McpOperatorAction::List.as_str(), "list");
    assert_eq!(McpOperatorAction::Inspect.as_str(), "inspect");
    assert_eq!(McpOperatorAction::Enable.as_str(), "enable");
    assert_eq!(McpOperatorAction::Disable.as_str(), "disable");
    assert_eq!(McpOperatorAction::Check.as_str(), "check");

    assert_eq!(McpOperatorServerRuntimeState::Enabled.as_str(), "enabled");
    assert_eq!(McpOperatorServerRuntimeState::Disabled.as_str(), "disabled");
    assert_eq!(McpOperatorServerRuntimeState::Checking.as_str(), "checking");
    assert_eq!(McpOperatorServerRuntimeState::Ready.as_str(), "ready");
    assert_eq!(McpOperatorServerRuntimeState::Degraded.as_str(), "degraded");
    assert_eq!(McpOperatorServerRuntimeState::Blocked.as_str(), "blocked");

    assert_eq!(
        McpOperatorReasonCode::ConfigReady.as_str(),
        "mcp.operator.config.ready"
    );
    assert_eq!(
        McpOperatorReasonCode::ConfigDisabled.as_str(),
        "mcp.operator.config.disabled"
    );
    assert_eq!(
        McpOperatorReasonCode::ConfigInvalid.as_str(),
        "mcp.operator.config.invalid"
    );
    assert_eq!(
        McpOperatorReasonCode::TrustBlocked.as_str(),
        "mcp.operator.trust.blocked"
    );
    assert_eq!(
        McpOperatorReasonCode::CredentialMissing.as_str(),
        "mcp.operator.credential.missing"
    );
    assert_eq!(
        McpOperatorReasonCode::CheckStarted.as_str(),
        "mcp.operator.check.started"
    );
    assert_eq!(
        McpOperatorReasonCode::CheckSucceeded.as_str(),
        "mcp.operator.check.succeeded"
    );
    assert_eq!(
        McpOperatorReasonCode::CheckFailed.as_str(),
        "mcp.operator.check.failed"
    );
    assert_eq!(
        McpOperatorReasonCode::CatalogConflict.as_str(),
        "mcp.operator.catalog.conflict"
    );
    assert_eq!(
        McpOperatorReasonCode::ResourceDegraded.as_str(),
        "mcp.operator.resource.degraded"
    );
    assert_eq!(
        McpOperatorReasonCode::ToolDegraded.as_str(),
        "mcp.operator.tool.degraded"
    );
    assert_eq!(
        McpOperatorReasonCode::TransportConnectFailed.as_str(),
        "mcp.operator.transport.connect_failed"
    );
    assert_eq!(
        McpOperatorReasonCode::TransportTlsFailed.as_str(),
        "mcp.operator.transport.tls_failed"
    );
    assert_eq!(
        McpOperatorReasonCode::TransportUnauthorized.as_str(),
        "mcp.operator.transport.unauthorized"
    );
    assert_eq!(
        McpOperatorReasonCode::TransportForbidden.as_str(),
        "mcp.operator.transport.forbidden"
    );
    assert_eq!(
        McpOperatorReasonCode::TransportSessionExpired.as_str(),
        "mcp.operator.transport.session_expired"
    );
    assert_eq!(
        McpOperatorReasonCode::TransportTimeout.as_str(),
        "mcp.operator.transport.timeout"
    );
    assert_eq!(
        McpOperatorReasonCode::TransportProtocolInvalid.as_str(),
        "mcp.operator.transport.protocol_invalid"
    );
    assert_eq!(
        McpOperatorReasonCode::CatalogDegraded.as_str(),
        "mcp.operator.catalog.degraded"
    );
    assert_eq!(
        McpOperatorReasonCode::OutputTruncated.as_str(),
        "mcp.operator.output.truncated"
    );
}

#[test]
fn mcp_check_evidence_serializes_without_secret_values() {
    let evidence = McpServerCheckEvidence {
        evidence_id: "check-1".to_owned(),
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: "sha256:config".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        message: "check succeeded".to_owned(),
        credential_refs: vec!["DOCS_TOKEN".to_owned()],
        trust_state: Some("trusted".to_owned()),
        startup_result: "started".to_owned(),
        timeout_ms: 1000,
        tool_count: 1,
        resource_count: 2,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        transport: "stdio".to_owned(),
        endpoint_summary: None,
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        response_byte_bound: 0,
        transport_error_category: None,
        redaction_marker: "[redacted:mcp.docs]".to_owned(),
        checked_at: "2026-05-25T00:00:00Z".to_owned(),
        runtime_resolution: None,
        ..Default::default()
    };

    let json = serde_json::to_string(&evidence).expect("serialize");
    assert!(json.contains("DOCS_TOKEN"));
    assert!(!json.contains("DOCS_TOKEN_VALUE"));
}

#[test]
fn mcp_check_evidence_includes_transport_metadata_without_endpoint_secrets() {
    let evidence = McpServerCheckEvidence {
        evidence_id: "check-http-1".to_owned(),
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs_http".to_owned(),
        config_digest: "sha256:config".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        message: "HTTP MCP check succeeded".to_owned(),
        credential_refs: vec!["credential.mcp.docs".to_owned()],
        trust_state: Some("trusted".to_owned()),
        startup_result: "initialized".to_owned(),
        timeout_ms: 8000,
        tool_count: 1,
        resource_count: 2,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        transport: "http".to_owned(),
        endpoint_summary: Some("https://mcp.example.test".to_owned()),
        network_egress_posture: "allowed".to_owned(),
        tls_policy: "required".to_owned(),
        response_byte_bound: 65536,
        transport_error_category: None,
        redaction_marker: "[redacted:mcp.docs_http]".to_owned(),
        checked_at: "2026-05-25T00:00:00Z".to_owned(),
        runtime_resolution: None,
        ..Default::default()
    };

    let json = serde_json::to_string(&evidence).expect("serialize");
    assert!(json.contains("\"transport\":\"http\""));
    assert!(json.contains("https://mcp.example.test"));
    assert!(json.contains("credential.mcp.docs"));
    assert!(!json.contains("sk-live-secret"));
    assert!(!json.contains("Authorization: Bearer"));
}

#[test]
fn mcp_operator_snapshot_includes_latest_check() {
    let snapshot = McpServerOperatorSnapshot {
        server_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        enabled: true,
        transport: "stdio".to_owned(),
        endpoint_summary: None,
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.config.ready".to_owned(),
        config_digest: "sha256:config".to_owned(),
        catalog_digest: String::new(),
        startup_policy: "manual".to_owned(),
        read_only: true,
        operator_attest_read_only: false,
        read_only_source: Some("none".to_owned()),
        credential_refs: vec!["DOCS_TOKEN".to_owned()],
        trust_state: Some("trusted".to_owned()),
        allowed_tool_name_prefixes: vec!["search".to_owned()],
        allowed_resource_uri_prefixes: vec!["file:///".to_owned()],
        latest_check: None,
        next_action: None,
        authorization_state: None,
        authorization_reason_code: None,
        authorization_expiry: None,
        authorization_redaction_marker: None,
        runtime_resolution: None,
        oauth_registration: None,
        ..Default::default()
    };

    assert_eq!(snapshot.server_id, "docs");
    assert!(snapshot.enabled);
    assert_eq!(snapshot.transport, "stdio");
}

#[test]
fn mcp_check_and_operator_snapshot_carry_redacted_runtime_evidence() {
    let runtime_resolution = RuntimeResolutionEvidence {
        runtime_kind: ManagedRuntimeKind::Node,
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        source: RuntimeResolutionSource::ManagedCache,
        state: RuntimeResolutionState::Ready,
        path_label: Some("managed-cache".to_owned()),
        cache_key: Some("runtime-node/test-platform/22.x".to_owned()),
        checksum_state: Some("verified".to_owned()),
        download_source_label: Some("fixture:node".to_owned()),
        reason_code: ManagedRuntimeReasonCode::RuntimeReady,
        operator_hint: None,
        side_effects: RuntimeSideEffectMode::None,
    };

    let latest_check = McpServerCheckEvidence {
        evidence_id: "check-runtime-1".to_owned(),
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs_node".to_owned(),
        config_digest: "sha256:config".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        message: "runtime resolved before stdio startup".to_owned(),
        credential_refs: vec![],
        trust_state: Some("trusted".to_owned()),
        startup_result: "initialized".to_owned(),
        timeout_ms: 1000,
        tool_count: 1,
        resource_count: 0,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        transport: "stdio".to_owned(),
        endpoint_summary: None,
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        response_byte_bound: 8192,
        transport_error_category: None,
        redaction_marker: "[redacted:mcp.docs_node]".to_owned(),
        checked_at: "2026-06-05T00:00:00Z".to_owned(),
        runtime_resolution: Some(runtime_resolution.clone()),
        ..Default::default()
    };

    let snapshot = McpServerOperatorSnapshot {
        server_id: "docs_node".to_owned(),
        display_name: "Docs Node".to_owned(),
        enabled: true,
        transport: "stdio".to_owned(),
        endpoint_summary: None,
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.config.ready".to_owned(),
        config_digest: "sha256:config".to_owned(),
        catalog_digest: String::new(),
        startup_policy: "manual".to_owned(),
        read_only: true,
        operator_attest_read_only: false,
        read_only_source: Some("none".to_owned()),
        credential_refs: vec![],
        trust_state: Some("trusted".to_owned()),
        allowed_tool_name_prefixes: vec!["search".to_owned()],
        allowed_resource_uri_prefixes: vec![],
        latest_check: Some(latest_check),
        next_action: Some("check".to_owned()),
        authorization_state: None,
        authorization_reason_code: None,
        authorization_expiry: None,
        authorization_redaction_marker: None,
        runtime_resolution: Some(runtime_resolution),
        oauth_registration: None,
        ..Default::default()
    };

    let rendered = format!("{snapshot:?}");
    assert!(rendered.contains("managed-cache"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));
    assert_eq!(
        snapshot
            .latest_check
            .as_ref()
            .and_then(|check| check.runtime_resolution.as_ref())
            .map(|evidence| evidence.source),
        Some(RuntimeResolutionSource::ManagedCache)
    );
}
