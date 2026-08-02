use agent_client_protocol::{
    schema::{v1::InitializeRequest, ProtocolVersion},
    ErrorCode,
};
use serde_json::json;
use zen_agent_acp::{
    error::{method_not_found_error, BridgeErrorKind},
    methods::initialize::handle_initialize,
};

#[test]
fn initialize_v1_advertises_only_the_supported_baseline() {
    let response = handle_initialize(InitializeRequest::new(ProtocolVersion::V1))
        .expect("ACP v1 should be supported");

    assert_eq!(response.protocol_version, ProtocolVersion::V1);
    assert!(!response.agent_capabilities.load_session);
    assert!(!response.agent_capabilities.prompt_capabilities.image);
    assert!(!response.agent_capabilities.prompt_capabilities.audio);
    assert!(
        !response
            .agent_capabilities
            .prompt_capabilities
            .embedded_context
    );
    assert!(response.auth_methods.is_empty());

    let info = response.agent_info.expect("agent info");
    assert_eq!(info.name, "zen-agent-acp");
    assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(info.version, "0.17.0");
}

#[test]
fn initialize_uses_the_official_v1_wire_shape() {
    let response = handle_initialize(InitializeRequest::new(ProtocolVersion::V1))
        .expect("ACP v1 should be supported");
    let value = serde_json::to_value(response).expect("serialize initialize response");

    assert_eq!(value["protocolVersion"], json!(1));
    assert_eq!(value["agentInfo"]["name"], json!("zen-agent-acp"));
    assert!(value.get("agentCapabilities").is_some());
    assert!(value.get("authMethods").is_some());
    assert!(value.get("agent_capabilities").is_none());
}

#[test]
fn initialize_rejects_protocol_v0_with_a_typed_public_error() {
    let error = handle_initialize(InitializeRequest::new(ProtocolVersion::V0))
        .expect_err("ACP v0 must be rejected");

    assert_eq!(error.kind(), BridgeErrorKind::InvalidParams);
    assert_eq!(error.public_code(), "acp.protocol_version.unsupported");
    let rpc_error = error.into_rpc_error();
    assert_eq!(rpc_error.code, ErrorCode::InvalidParams);
    assert_eq!(rpc_error.data, None);
}

#[test]
fn unknown_method_uses_the_standard_method_not_found_error() {
    let error = method_not_found_error();

    assert_eq!(error.code, ErrorCode::MethodNotFound);
    assert_eq!(error.data, None);
}
