#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpResourceReadSnapshot {
    pub server_id: String,
    pub normalized_resource_uri: String,
    pub outcome: String,
    pub original_bytes: u32,
    pub returned_bytes: u32,
    pub truncated: bool,
    pub reason_code: String,
    pub truncation_reason_code: Option<String>,
    pub reason: String,
    pub audit_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerDiagnosticsSnapshot {
    pub server_id: String,
    pub transport: Option<String>,
    pub endpoint_summary: Option<String>,
    pub network_egress_posture: Option<String>,
    pub tls_policy: Option<String>,
    pub connection_state: String,
    pub catalog_state: String,
    pub trust_state: Option<String>,
    pub read_only: bool,
    pub tool_count: u32,
    pub resource_count: u32,
    pub conflict_owners: Vec<String>,
    pub reason_code: Option<String>,
    pub degraded_reason: Option<String>,
    pub latest_check_reason_code: Option<String>,
    pub latest_check_message: Option<String>,
    pub latest_check_checked_at: Option<String>,
    pub latest_check_transport: Option<String>,
    pub latest_check_network_egress_posture: Option<String>,
    pub latest_check_tls_policy: Option<String>,
    pub latest_runtime_kind: Option<String>,
    pub latest_runtime_source: Option<String>,
    pub latest_runtime_state: Option<String>,
    pub latest_runtime_version: Option<String>,
    pub latest_runtime_path_label: Option<String>,
    pub latest_runtime_reason_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpResourceReadOutcomeSnapshot {
    pub server_id: String,
    pub transport: Option<String>,
    pub normalized_resource_uri: String,
    pub outcome: String,
    pub original_bytes: u32,
    pub returned_bytes: u32,
    pub truncated: bool,
    pub reason_code: String,
    pub truncation_reason_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolInvokeOutcomeSnapshot {
    pub server_id: String,
    pub transport: Option<String>,
    pub normalized_tool_name: String,
    pub raw_tool_name: String,
    pub outcome: String,
    pub original_bytes: u32,
    pub returned_bytes: u32,
    pub truncated: bool,
    pub reason_code: String,
    pub truncation_reason_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRuntimeDiagnosticsSnapshot {
    pub configured_server_count: u32,
    pub active_connection_count: u32,
    pub degraded_connection_count: u32,
    pub conflict_count: u32,
    pub servers: Vec<McpServerDiagnosticsSnapshot>,
    pub latest_resource_read: Option<McpResourceReadOutcomeSnapshot>,
    pub latest_tool_invoke: Option<McpToolInvokeOutcomeSnapshot>,
}
