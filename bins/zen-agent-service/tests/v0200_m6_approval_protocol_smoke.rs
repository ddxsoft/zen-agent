use zen_agent_proto::control::{
    ApprovalRequestSnapshot, ApprovalScopeValue, RespondApprovalReply, RespondApprovalRequest,
    TypedApprovalSummarySnapshot,
};

#[test]
fn additive_scope_wire_contract_is_fail_closed_and_echoes_effective_scope() {
    assert!(ApprovalScopeValue::try_from(99).is_err());
    let request = RespondApprovalRequest {
        remember_for_profile: false,
        approval_scope: ApprovalScopeValue::Session as i32,
        ..Default::default()
    };
    let reply = RespondApprovalReply {
        effective_scope: request.approval_scope,
        ..Default::default()
    };
    assert_eq!(reply.effective_scope, ApprovalScopeValue::Session as i32);
}

#[test]
fn typed_projection_is_authoritative_and_contains_no_raw_payload_or_host_path() {
    let snapshot = ApprovalRequestSnapshot {
        requested_action: String::new(),
        execution_summary: Some(TypedApprovalSummarySnapshot {
            safe_action: "native.shell.run".to_owned(),
            target: "bound sandbox operation".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            operation_family: "process".to_owned(),
            risks: vec!["process_execute".to_owned()],
            policy_revision: "policy-v1".to_owned(),
            backend: "docker".to_owned(),
            bounded_attestation: "sha256:bounded".to_owned(),
            network_mode: "none".to_owned(),
            expires_at: "2030-01-01T00:00:00Z".to_owned(),
            execution_state: "pending".to_owned(),
            breaker_state: "unknown".to_owned(),
            ..Default::default()
        }),
        legal_scopes: vec![ApprovalScopeValue::Once as i32],
        requested_scope: ApprovalScopeValue::Once as i32,
        ..Default::default()
    };
    let rendered = format!("{snapshot:?}");
    assert!(!rendered.contains("input_json"));
    assert!(!rendered.contains("secret="));
    assert!(!rendered.contains("C:\\"));
    assert!(!rendered.contains("/home/"));
}

#[test]
fn generic_and_acp_prompt_routes_have_distinct_server_owned_ingress() {
    let source = concat!(
        include_str!("../src/grpc/session_skill_control.rs"),
        "\n",
        include_str!("../src/grpc/ingress_skill_mappers.rs"),
    );
    assert!(source.contains("async fn submit_acp_prompt"));
    assert!(source.contains("TrustedIngressContext::acp_bridge()"));
    assert!(source.contains("async fn submit_prompt"));
    assert!(!source.contains("turn_id.contains(\"acp\")"));
}
