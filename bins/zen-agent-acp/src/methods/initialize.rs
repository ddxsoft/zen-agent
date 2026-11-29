use agent_client_protocol::schema::{
    v1::{AgentCapabilities, Implementation, InitializeRequest, InitializeResponse},
    ProtocolVersion,
};

use crate::error::{BridgeError, BridgeErrorKind};

pub fn handle_initialize(request: InitializeRequest) -> Result<InitializeResponse, BridgeError> {
    if request.protocol_version != ProtocolVersion::V1 {
        return Err(BridgeError::new(
            BridgeErrorKind::InvalidParams,
            "acp.protocol_version.unsupported",
        ));
    }

    Ok(InitializeResponse::new(ProtocolVersion::V1)
        .agent_capabilities(AgentCapabilities::new())
        .meta(serde_json::Map::from_iter([(
            "zen.skills.readonly".to_owned(),
            serde_json::Value::Bool(true),
        )]))
        .agent_info(Implementation::new(
            "zen-agent-acp",
            env!("CARGO_PKG_VERSION"),
        )))
}
