use zen_agent_acp::{
    error::BridgeErrorKind,
    zen_client::{ZenGrpcTurnClient, ZenTurnPort},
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
async fn submit_and_deny_map_unreachable_without_leaking_inputs() {
    let client = ZenGrpcTurnClient::new("http://127.0.0.1:1");

    let submit = client
        .submit_prompt_with_turn("secret-session", "secret-turn", "secret prompt".into())
        .await
        .expect_err("submit must connect");
    let deny = client
        .deny_approval("secret-approval")
        .await
        .expect_err("deny must connect");

    for error in [submit, deny] {
        assert_eq!(error.kind(), BridgeErrorKind::ServiceUnavailable);
        assert_eq!(error.to_string(), "zen.service.unavailable");
        assert!(!error.to_string().contains("secret"));
    }
}
