use zen_agent_acp::{
    cancel::{CancelIdentity, CancelTurnInput, ACP_CANCEL_REASON},
    error::BridgeErrorKind,
    zen_client::{ApprovalDecisionInput, ZenGrpcTurnClient, ZenTurnPort},
};

fn assert_turn_port<T: ZenTurnPort>() {}

#[test]
fn grpc_turn_client_implements_public_turn_port_contract() {
    assert_turn_port::<ZenGrpcTurnClient>();
}

#[tokio::test]
async fn watcher_is_established_before_the_adapter_returns() {
    let client = ZenGrpcTurnClient::new("http://127.0.0.1:1");

    let error = match client.establish_event_watcher("session-1", 41).await {
        Ok(_) => panic!("an unreachable endpoint must fail during establishment"),
        Err(error) => error,
    };

    assert_eq!(error.kind(), BridgeErrorKind::ServiceUnavailable);
    assert_eq!(error.public_code(), "zen.service.unavailable");
}

#[tokio::test]
async fn submit_maps_unreachable_without_leaking_inputs() {
    let client = ZenGrpcTurnClient::new("http://127.0.0.1:1");

    let submit = client
        .submit_prompt_with_turn("secret-session", "secret-turn", "secret prompt".into())
        .await
        .expect_err("submit must connect");
    assert_eq!(submit.kind(), BridgeErrorKind::ServiceUnavailable);
    assert_eq!(submit.to_string(), "zen.service.unavailable");
    assert!(!submit.to_string().contains("secret"));
}

#[tokio::test]
async fn correlated_approval_maps_unreachable_without_leaking_inputs() {
    let client = ZenGrpcTurnClient::new("http://127.0.0.1:1");
    let error = client
        .respond_approval(ApprovalDecisionInput {
            approval_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
            approval_request_id: "secret-approval".into(),
            zen_session_id: "secret-session".into(),
            turn_id: "secret-turn".into(),
            tool_call_id: "secret-tool".into(),
            request_id: "secret-request".into(),
            decision: "approve".into(),
            note: "acp_allow_once".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.kind(), BridgeErrorKind::ServiceUnavailable);
    assert_eq!(error.to_string(), "zen.service.unavailable");
    assert!(!error.to_string().contains("secret"));
}

#[tokio::test]
async fn cancel_maps_unreachable_without_leaking_inputs() {
    let client = ZenGrpcTurnClient::new("http://127.0.0.1:1");
    let error = client
        .cancel_turn(CancelTurnInput {
            identity: CancelIdentity::new(
                "secret-acp-session",
                "secret-zen-session",
                "secret-turn",
            ),
            reason: ACP_CANCEL_REASON.into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.kind(), BridgeErrorKind::ServiceUnavailable);
    assert_eq!(error.to_string(), "zen.service.unavailable");
    assert!(!error.to_string().contains("secret"));
}
