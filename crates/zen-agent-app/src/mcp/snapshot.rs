#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpResourceReadSnapshot {
    pub server_id: String,
    pub normalized_resource_uri: String,
    pub outcome: String,
    pub original_bytes: u32,
    pub returned_bytes: u32,
    pub truncated: bool,
    pub reason_code: String,
    pub reason: String,
    pub audit_json: String,
}
