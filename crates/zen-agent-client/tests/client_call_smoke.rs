use serde_json::json;

#[test]
fn readonly_call_whitelist_is_stable_for_m4() {
    assert_eq!(
        zen_agent_client::call::READONLY_CALL_METHODS,
        &[
            "HealthControl.Check",
            "RuntimeControl.GetVersion",
            "SessionControl.GetSessionShell",
            "SessionControl.GetSession",
        ]
    );
}

#[test]
fn call_params_must_be_json_object() {
    let err = zen_agent_client::call::validate_call_params_object(json!("not-object"))
        .expect_err("string params must be rejected");
    assert_eq!(
        err,
        zen_agent_client::ClientError::RpcFailed {
            code: "INVALID_PARAMS".to_owned(),
            message: "--params must be a JSON object".to_owned(),
        }
    );
}

#[tokio::test]
async fn unknown_readonly_call_method_is_rejected_before_rpc() {
    let err = zen_agent_client::call_readonly_rpc(
        "http://127.0.0.1:1".to_owned(),
        "SessionControl.StartSession",
        json!({}),
    )
    .await
    .expect_err("unknown method must fail before connecting");

    assert_eq!(
        err,
        zen_agent_client::ClientError::RpcFailed {
            code: "UNKNOWN_METHOD".to_owned(),
            message: "method SessionControl.StartSession is not allowed in zen call v0.12.0"
                .to_owned(),
        }
    );
}

#[tokio::test]
async fn get_session_call_requires_session_id_param_before_rpc() {
    let err = zen_agent_client::call_readonly_rpc(
        "http://127.0.0.1:1".to_owned(),
        "SessionControl.GetSession",
        json!({}),
    )
    .await
    .expect_err("missing session_id must fail before connecting");

    assert_eq!(
        err,
        zen_agent_client::ClientError::RpcFailed {
            code: "INVALID_PARAMS".to_owned(),
            message: "SessionControl.GetSession requires string field session_id".to_owned(),
        }
    );
}
