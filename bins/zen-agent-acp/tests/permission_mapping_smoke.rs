use std::time::Duration;

use agent_client_protocol::schema::v1::{
    RequestPermissionOutcome, RequestPermissionResponse, SelectedPermissionOutcome,
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::time::Instant;
use zen_agent_acp::permission::{
    build_permission_request, decode_permission_response, effective_permission_deadline,
    validate_acp_effective_scope, PermissionDecision, PermissionIdentity, ALLOW_ONCE_OPTION_ID,
    REJECT_ONCE_OPTION_ID,
};
use zen_agent_client::ApprovalScopeSnapshot;

fn identity() -> PermissionIdentity {
    PermissionIdentity {
        acp_session_id: "acp-1".into(),
        zen_session_id: "zen-1".into(),
        turn_id: "turn-1".into(),
        tool_call_id: "tool-1".into(),
        approval_request_id: "approval-1".into(),
        decision_request_id: "decision-1".into(),
        cleanup_request_id: "cleanup-1".into(),
    }
}

#[test]
fn mapping_publishes_only_one_shot_options_and_exact_tool_identity() {
    let request = build_permission_request(&identity()).unwrap();
    assert_eq!(request.session_id.0.as_ref(), "acp-1");
    assert_eq!(request.tool_call.tool_call_id.0.as_ref(), "tool-1");
    assert_eq!(request.options.len(), 2);
    assert_eq!(
        request.options[0].option_id.0.as_ref(),
        ALLOW_ONCE_OPTION_ID
    );
    assert_eq!(
        request.options[1].option_id.0.as_ref(),
        REJECT_ONCE_OPTION_ID
    );
}

#[test]
fn grpc_adapter_uses_dedicated_acp_ingress_and_explicit_once_approval() {
    let source = include_str!("../src/zen_client.rs");
    assert!(source.contains("zen_agent_client::submit_acp_prompt("));
    assert!(source.contains("zen_agent_client::respond_approval_scoped("));
    assert!(source.contains("approval_scope: input.approval_scope"));
    assert!(!source.contains("zen_agent_client::submit_prompt_with_turn("));
    assert!(!source.contains("zen_agent_client::respond_approval_correlated("));
}

#[test]
fn acp_rejects_reusable_or_unknown_effective_scope() {
    validate_acp_effective_scope(ApprovalScopeSnapshot::Once).unwrap();
    for scope in [
        ApprovalScopeSnapshot::Session,
        ApprovalScopeSnapshot::ExactRule,
        ApprovalScopeSnapshot::Unspecified,
        ApprovalScopeSnapshot::Unknown(99),
    ] {
        assert_eq!(
            validate_acp_effective_scope(scope)
                .unwrap_err()
                .public_code(),
            "acp.permission.scope_not_once"
        );
    }
}

#[test]
fn response_decoder_accepts_known_once_options_and_rejects_unknown() {
    let selected = |id| {
        RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
            SelectedPermissionOutcome::new(id),
        ))
    };
    assert_eq!(
        decode_permission_response(selected("allow_once")).unwrap(),
        PermissionDecision::ApproveOnce
    );
    assert_eq!(
        decode_permission_response(selected("reject_once")).unwrap(),
        PermissionDecision::RejectOnce
    );
    assert_eq!(
        decode_permission_response(selected("allow_always"))
            .unwrap_err()
            .public_code(),
        "acp.permission.option_invalid"
    );
    assert_eq!(
        decode_permission_response(RequestPermissionResponse::new(
            RequestPermissionOutcome::Cancelled,
        ))
        .unwrap_err()
        .public_code(),
        "acp.permission.cancelled"
    );
}

#[test]
fn session_program_scope_is_offered_and_decoded_only_when_server_allows_it() {
    use zen_agent_acp::permission::{build_permission_request_with_session,
        decode_permission_response_with_session, ALLOW_SESSION_OPTION_ID};
    let request = build_permission_request_with_session(&identity(), true).unwrap();
    assert_eq!(request.options[0].option_id.0.as_ref(), ALLOW_SESSION_OPTION_ID);
    assert_eq!(request.options[0].kind, agent_client_protocol::schema::v1::PermissionOptionKind::AllowOnce);
    assert_eq!(request.options.len(), 3);
    let response = || RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
        SelectedPermissionOutcome::new(ALLOW_SESSION_OPTION_ID)));
    assert_eq!(decode_permission_response_with_session(response(), true).unwrap(), PermissionDecision::ApproveSession);
    assert!(decode_permission_response_with_session(response(), false).is_err());
    assert!(decode_permission_response(response()).is_err());
}

#[test]
fn deadline_uses_service_expiry_and_never_exceeds_local_hard_bounds() {
    let now = Instant::now();
    let now_utc = OffsetDateTime::parse("2026-07-20T00:00:00Z", &Rfc3339).unwrap();
    let expiry = "2026-07-20T00:02:00Z";
    let deadline = effective_permission_deadline(
        now,
        now_utc,
        Some(expiry),
        now + Duration::from_secs(600),
        Duration::from_secs(300),
    )
    .unwrap();
    assert_eq!(deadline.duration_since(now), Duration::from_secs(120));
    assert_eq!(
        effective_permission_deadline(
            now,
            now_utc,
            Some("bad"),
            now + Duration::from_secs(600),
            Duration::from_secs(300),
        )
        .unwrap_err()
        .public_code(),
        "acp.permission.expiry_invalid"
    );
}
