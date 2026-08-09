use crate::{
    block_id_from_parts, semantic_digest_of_redacted_fields, BlockMeta, CollapsePosture,
    PresentationBlock, PresentationDocument, PresentationField, ProjectionSession, Sensitivity,
    StatusBlock, PRESENTATION_SCHEMA_VERSION,
};
use zen_agent_client::snapshots::{McpAuthorizationSnapshot, McpServerOperatorSnapshot};

pub fn project_operator_mcp(
    servers: &[McpServerOperatorSnapshot],
    authorizations: &[McpAuthorizationSnapshot],
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let blocks = servers
        .iter()
        .map(|server| {
            let authorization = authorizations
                .iter()
                .find(|value| value.server_id == server.server_id);
            let fields = vec![
                field("enabled", server.enabled.to_string()),
                field("transport", &server.transport),
                field("runtime_state", &server.runtime_state),
                field("trust_state", &server.trust_state),
                field("reason_code", &server.reason_code),
                field("next_action", &server.next_action),
                field(
                    "authorization_state",
                    authorization
                        .map(|value| value.state.as_str())
                        .or(server.authorization_state.as_deref())
                        .unwrap_or("unavailable"),
                ),
                field(
                    "authorization_reason",
                    authorization
                        .map(|value| value.reason_code.as_str())
                        .or(server.authorization_reason_code.as_deref())
                        .unwrap_or("none"),
                ),
                field(
                    "authorization_next_action",
                    authorization.map_or("none", |value| value.next_action.as_str()),
                ),
                field(
                    "authorization_marker",
                    authorization.map_or("none", |value| value.redaction_marker.as_str()),
                ),
                field(
                    "authorization_server_marker",
                    server
                        .authorization_redaction_marker
                        .as_deref()
                        .unwrap_or("none"),
                ),
            ];
            let state = if server.enabled {
                "enabled"
            } else {
                "disabled"
            };
            let id = block_id_from_parts(&["operator", "mcp", &server.server_id]);
            let mut digest = vec![state, server.server_id.as_str()];
            for value in &fields {
                digest.extend([value.key, value.value.as_str()]);
            }
            let update =
                session.observe_snapshot_block(&id, &semantic_digest_of_redacted_fields(&digest));
            PresentationBlock::Status(StatusBlock {
                meta: BlockMeta {
                    id: update.block_id,
                    revision: update.revision,
                    stream_key: None,
                    sequence_no: None,
                    occurred_at: None,
                    sensitivity: Sensitivity::OperatorSafe,
                    collapse: CollapsePosture::Expanded,
                },
                category: "mcp_server",
                state: state.to_owned(),
                summary: server.server_id.clone(),
                fields,
                reason_codes: vec![server.reason_code.clone()],
            })
        })
        .collect();
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks,
        warnings: vec![],
    }
}
fn field(key: &'static str, value: impl Into<String>) -> PresentationField {
    PresentationField {
        key,
        value: value.into(),
    }
}
