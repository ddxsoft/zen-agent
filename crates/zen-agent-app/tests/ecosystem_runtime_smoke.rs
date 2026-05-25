use zen_agent_app::ecosystem::{
    build_local_ecosystem_snapshot, EcosystemSourceProjectionInput, EcosystemToolProjectionInput,
    LocalEcosystemBuildInput,
};
use zen_agent_app::readiness::workflow::{
    build_ecosystem_readiness_check, EcosystemReadinessInput,
};

#[test]
fn local_ecosystem_snapshot_counts_sources_and_hidden_tools() {
    let snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
        sources: vec![
            EcosystemSourceProjectionInput {
                source_id: "mcp.docs".to_owned(),
                display_name: "Docs MCP".to_owned(),
                source_kind: "mcp.stdio".to_owned(),
                state: "catalog_visible".to_owned(),
                reason_code: "mcp.catalog.visible".to_owned(),
                trust_state: Some("trusted".to_owned()),
                credential_refs: vec![],
                lifecycle_state: Some("enabled".to_owned()),
                latest_evidence: Some("static catalog".to_owned()),
            },
            EcosystemSourceProjectionInput {
                source_id: "plugin.echo".to_owned(),
                display_name: "Echo Plugin".to_owned(),
                source_kind: "plugin.local_executable".to_owned(),
                state: "trust_blocked".to_owned(),
                reason_code: "executable_source.trust.blocked".to_owned(),
                trust_state: Some("blocked".to_owned()),
                credential_refs: vec!["plugin.echo.token".to_owned()],
                lifecycle_state: Some("configured".to_owned()),
                latest_evidence: Some("readiness".to_owned()),
            },
        ],
        tools: vec![
            EcosystemToolProjectionInput {
                tool_name: "mcp.docs.search".to_owned(),
                source_id: "mcp.docs".to_owned(),
                model_visible: true,
                reason_code: "mcp.catalog.visible".to_owned(),
                requires_approval: false,
                required_sandbox_capabilities: vec![],
            },
            EcosystemToolProjectionInput {
                tool_name: "plugin.echo.run".to_owned(),
                source_id: "plugin.echo".to_owned(),
                model_visible: false,
                reason_code: "executable_source.trust.blocked".to_owned(),
                requires_approval: true,
                required_sandbox_capabilities: vec!["process".to_owned()],
            },
        ],
    });

    assert!(!snapshot.ecosystem_ready);
    assert_eq!(snapshot.source_count, 2);
    assert_eq!(snapshot.visible_tool_count, 1);
    assert_eq!(snapshot.hidden_tool_count, 1);
    assert_eq!(snapshot.mcp_server_count, 1);
    assert_eq!(snapshot.plugin_source_count, 1);
    assert_eq!(snapshot.trust_blocked_count, 1);
    assert_eq!(snapshot.side_effects, "none");
    assert!(snapshot
        .next_actions
        .iter()
        .any(|action| action.contains("plugin.echo")));
}

#[test]
fn local_ecosystem_snapshot_maps_conflicts_to_hidden_tools() {
    let snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
        sources: vec![EcosystemSourceProjectionInput {
            source_id: "mcp.docs".to_owned(),
            display_name: "Docs MCP".to_owned(),
            source_kind: "mcp.stdio".to_owned(),
            state: "conflicted".to_owned(),
            reason_code: "mcp.catalog.conflict".to_owned(),
            trust_state: Some("trusted".to_owned()),
            credential_refs: vec![],
            lifecycle_state: Some("enabled".to_owned()),
            latest_evidence: Some("catalog conflict".to_owned()),
        }],
        tools: vec![EcosystemToolProjectionInput {
            tool_name: "mcp.docs.search".to_owned(),
            source_id: "mcp.docs".to_owned(),
            model_visible: false,
            reason_code: "mcp.catalog.conflict".to_owned(),
            requires_approval: false,
            required_sandbox_capabilities: vec![],
        }],
    });

    assert!(!snapshot.ecosystem_ready);
    assert_eq!(snapshot.conflicted_count, 1);
    assert_eq!(snapshot.tools[0].visibility, "hidden");
    assert_eq!(snapshot.tools[0].reason_code, "ecosystem.catalog.conflict");
}

#[test]
fn ecosystem_readiness_reports_side_effect_free_summary() {
    let snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
        sources: vec![],
        tools: vec![],
    });

    let check = build_ecosystem_readiness_check(EcosystemReadinessInput { snapshot });

    assert_eq!(check.check_id, "ecosystem.local");
    assert_eq!(check.state, "ready");
    assert!(check.message.contains("sources=0"));
    assert!(check.message.contains("visible_tools=0"));
    assert!(check.message.contains("side_effects=none"));
    assert!(check.next_action.is_none());
}
