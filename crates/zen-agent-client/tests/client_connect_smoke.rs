#[test]
fn map_status_produces_rpc_failed() {
    let status = tonic::Status::invalid_argument("bad input");
    let err = zen_agent_client::connect::map_status(status);
    assert!(matches!(
        err,
        zen_agent_client::ClientError::RpcFailed { .. }
    ));
}

#[test]
fn map_status_redacts_bearer_token_in_stored_message() {
    let status = tonic::Status::unauthenticated("Bearer secret.token.value denied");
    let err = zen_agent_client::connect::map_status(status);
    match err {
        zen_agent_client::ClientError::RpcFailed { message, .. } => {
            assert!(
                !message.contains("secret.token.value"),
                "raw token leaked into stored rpc message: {message}"
            );
            assert_eq!(message, "Bearer [REDACTED] denied");
        }
        other => panic!("expected RpcFailed, got {other:?}"),
    }
}

#[test]
fn map_status_redacts_common_token_and_secret_keys() {
    let status = tonic::Status::permission_denied(
        "approval_token=APPROVAL_TOKEN_M4_SENTINEL access_token=ACCESS refresh_token=REFRESH secret=SECRET token: TOKEN",
    );
    let err = zen_agent_client::connect::map_status(status);
    match err {
        zen_agent_client::ClientError::RpcFailed { message, .. } => {
            for leaked in [
                "APPROVAL_TOKEN_M4_SENTINEL",
                "ACCESS",
                "REFRESH",
                "SECRET",
                "TOKEN",
            ] {
                assert!(
                    !message.contains(leaked),
                    "raw token leaked into stored rpc message: {message}"
                );
            }
            assert!(message.contains("approval_token=[REDACTED]"));
            assert!(message.contains("access_token=[REDACTED]"));
            assert!(message.contains("refresh_token=[REDACTED]"));
            assert!(message.contains("secret=[REDACTED]"));
            assert!(message.contains("token: [REDACTED]"));
        }
        other => panic!("expected RpcFailed, got {other:?}"),
    }
}

#[tokio::test]
async fn connect_channel_rejects_empty_endpoint() {
    let err = zen_agent_client::connect::connect_channel("")
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        zen_agent_client::ClientError::InvalidEndpoint { .. }
    ));
}
