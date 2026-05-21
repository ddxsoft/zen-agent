use zen_agent_domain::McpConnectionState;
use zen_agent_ports::{
    McpConnectionStatus, McpInitializeRequest, McpListResourcesRequest, McpListToolsRequest,
};

#[test]
fn mcp_port_contracts_expose_static_request_shapes() {
    let init = McpInitializeRequest {
        server_id: "docs".to_owned(),
    };
    let tools = McpListToolsRequest {
        server_id: "docs".to_owned(),
    };
    let resources = McpListResourcesRequest {
        server_id: "docs".to_owned(),
    };
    let status = McpConnectionStatus {
        server_id: "docs".to_owned(),
        state: McpConnectionState::NotStarted.as_str().to_owned(),
        message: "not initialized".to_owned(),
    };

    assert_eq!(init.server_id, tools.server_id);
    assert_eq!(tools.server_id, resources.server_id);
    assert_eq!(status.state, "not_started");
}
