#[test]
fn map_status_produces_rpc_failed() {
    let status = tonic::Status::invalid_argument("bad input");
    let err = zen_agent_client::connect::map_status(status);
    assert!(matches!(
        err,
        zen_agent_client::ClientError::RpcFailed { .. }
    ));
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
