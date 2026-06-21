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
                recoverable: false,
                rollback_posture: Some("none".to_owned()),
                latest_evidence: Some("static catalog".to_owned()),
                next_action: None,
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
                recoverable: false,
                rollback_posture: Some("evidence_only".to_owned()),
                latest_evidence: Some("readiness".to_owned()),
                next_action: None,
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
            recoverable: false,
            rollback_posture: Some("none".to_owned()),
            latest_evidence: Some("catalog conflict".to_owned()),
            next_action: None,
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
fn local_ecosystem_marks_degraded_executable_source_recoverable() {
    let snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
        sources: vec![EcosystemSourceProjectionInput {
            source_id: "plugin.echo".to_owned(),
            display_name: "Echo Plugin".to_owned(),
            source_kind: "plugin.local_executable".to_owned(),
            state: "degraded".to_owned(),
            reason_code: "executable_source.lifecycle.runtime_degraded".to_owned(),
            trust_state: Some("trust.plugin.echo".to_owned()),
            credential_refs: vec!["ECHO_TOKEN".to_owned()],
            lifecycle_state: Some("degraded".to_owned()),
            recoverable: true,
            rollback_posture: Some("recoverable".to_owned()),
            latest_evidence: Some("executable_source.lifecycle.runtime_degraded".to_owned()),
            next_action: Some("recover".to_owned()),
        }],
        tools: vec![],
    });

    assert!(!snapshot.ecosystem_ready);
    assert_eq!(snapshot.degraded_count, 1);
    assert!(snapshot.sources[0].recoverable);
    assert_eq!(snapshot.sources[0].rollback_posture, "recoverable");
    assert_eq!(
        snapshot.sources[0].latest_evidence.as_deref(),
        Some("executable_source.lifecycle.runtime_degraded")
    );
    assert_eq!(snapshot.sources[0].next_actions, vec!["recover".to_owned()]);
}

#[test]
fn local_ecosystem_counts_mcp_http_and_sse_sources_as_mcp_servers() {
    let snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
        sources: vec![
            EcosystemSourceProjectionInput {
                source_id: "mcp.docs_http".to_owned(),
                display_name: "Docs HTTP".to_owned(),
                source_kind: "mcp.http".to_owned(),
                state: "catalog_hidden".to_owned(),
                reason_code: "mcp.transport.credential_ref_missing".to_owned(),
                trust_state: Some("needs_review".to_owned()),
                credential_refs: vec!["credential.mcp.docs".to_owned()],
                lifecycle_state: Some("configured".to_owned()),
                recoverable: false,
                rollback_posture: Some("evidence_only".to_owned()),
                latest_evidence: Some("static readiness".to_owned()),
                next_action: Some("Add credential ref for docs_http.".to_owned()),
            },
            EcosystemSourceProjectionInput {
                source_id: "mcp.docs_sse".to_owned(),
                display_name: "Docs SSE".to_owned(),
                source_kind: "mcp.sse".to_owned(),
                state: "trust_blocked".to_owned(),
                reason_code: "mcp.trust.transport_denied".to_owned(),
                trust_state: Some("blocked".to_owned()),
                credential_refs: vec![],
                lifecycle_state: Some("configured".to_owned()),
                recoverable: false,
                rollback_posture: Some("evidence_only".to_owned()),
                latest_evidence: Some("static readiness".to_owned()),
                next_action: Some("Review MCP trust policy for docs_sse.".to_owned()),
            },
        ],
        tools: vec![],
    });

    assert!(!snapshot.ecosystem_ready);
    assert_eq!(snapshot.mcp_server_count, 2);
    assert_eq!(snapshot.credential_missing_count, 0);
    assert_eq!(snapshot.trust_blocked_count, 1);
    assert_eq!(snapshot.sources[0].source_kind, "mcp.http");
    assert_eq!(
        snapshot.sources[0].reason_code,
        "ecosystem.source.credential.missing"
    );
    assert_eq!(
        snapshot.sources[1].reason_code,
        "ecosystem.source.trust.blocked"
    );
}

#[test]
fn local_ecosystem_counts_remote_registry_sources_without_visible_tools() {
    let snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
        sources: vec![EcosystemSourceProjectionInput {
            source_id: "registry.docs".to_owned(),
            display_name: "Docs Registry".to_owned(),
            source_kind: "remote_registry.http".to_owned(),
            state: "trust_blocked".to_owned(),
            reason_code: "remote_registry.trust.blocked".to_owned(),
            trust_state: Some("blocked".to_owned()),
            credential_refs: vec!["credential.registry.docs".to_owned()],
            lifecycle_state: Some("configured".to_owned()),
            recoverable: false,
            rollback_posture: Some("evidence_only".to_owned()),
            latest_evidence: Some("static readiness".to_owned()),
            next_action: Some("Review registry trust policy.".to_owned()),
        }],
        tools: vec![],
    });

    assert!(!snapshot.ecosystem_ready);
    assert_eq!(snapshot.source_count, 1);
    assert_eq!(snapshot.visible_tool_count, 0);
    assert_eq!(snapshot.hidden_tool_count, 0);
    assert_eq!(snapshot.trust_blocked_count, 1);
    assert_eq!(snapshot.sources[0].source_kind, "remote_registry.http");
    assert_eq!(
        snapshot.sources[0].reason_code,
        "ecosystem.source.trust.blocked"
    );
}

#[test]
fn local_ecosystem_registry_source_can_reference_refresh_evidence_without_tools() {
    let snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
        sources: vec![EcosystemSourceProjectionInput {
            source_id: "registry.docs".to_owned(),
            display_name: "Docs Registry".to_owned(),
            source_kind: "remote_registry.http".to_owned(),
            state: "catalog_hidden".to_owned(),
            reason_code: "remote_registry.entry.review_required".to_owned(),
            trust_state: Some("needs_review".to_owned()),
            credential_refs: vec!["credential.registry.docs".to_owned()],
            lifecycle_state: Some("refreshed".to_owned()),
            recoverable: false,
            rollback_posture: Some("evidence_only".to_owned()),
            latest_evidence: Some("remote_registry.refresh.succeeded".to_owned()),
            next_action: Some("Review refreshed catalog entries.".to_owned()),
        }],
        tools: vec![],
    });

    assert_eq!(snapshot.visible_tool_count, 0);
    assert_eq!(
        snapshot.sources[0].latest_evidence.as_deref(),
        Some("remote_registry.refresh.succeeded")
    );
}

#[tokio::test]
async fn remote_registry_staged_proposal_not_child_tool() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(started.session_id, "parent task".to_owned())
        .await?;

    let err = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id,
            "child should not execute marketplace proposal".to_owned(),
            vec!["remote.registry".to_owned()],
            vec!["workspace_read".to_owned()],
            1,
            "parent_or_stricter".to_owned(),
            "operator requested marketplace child".to_owned(),
        )
        .await
        .expect_err("remote registry staged proposal must not become executable child tool");

    assert!(err
        .to_string()
        .contains("delegated task scope cannot widen"));
    Ok(())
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
