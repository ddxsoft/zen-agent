use crate::{
    block_id_from_parts, BlockMeta, CollapsePosture, ProjectionWarning, Sensitivity, UnknownBlock,
    UNKNOWN_PAYLOAD_OMITTED_MARKER,
};

pub fn project_unknown_runtime_event(
    event_type: &str,
    sequence_no: u64,
) -> (UnknownBlock, ProjectionWarning) {
    (
        unknown_block("unknown", event_type, sequence_no),
        ProjectionWarning::UnknownEventType {
            event_type: event_type.to_owned(),
        },
    )
}

pub fn project_malformed_payload(
    event_type: &str,
    sequence_no: u64,
) -> (UnknownBlock, ProjectionWarning) {
    (
        unknown_block("malformed", event_type, sequence_no),
        ProjectionWarning::MalformedPayload {
            event_type: event_type.to_owned(),
        },
    )
}

pub fn allowlist_str<'a>(
    value: &'a serde_json::Value,
    field: &'static str,
) -> Result<&'a str, ProjectionWarning> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or(ProjectionWarning::MissingField {
            block_kind: "payload",
            field,
        })
}

fn unknown_block(kind: &str, event_type: &str, sequence_no: u64) -> UnknownBlock {
    let sequence = sequence_no.to_string();
    UnknownBlock {
        meta: BlockMeta {
            id: block_id_from_parts(&[kind, event_type, &sequence]),
            revision: sequence_no,
            stream_key: None,
            sequence_no: Some(sequence_no),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::NeverCollapse,
        },
        event_type: event_type.to_owned(),
        omission_marker: UNKNOWN_PAYLOAD_OMITTED_MARKER.to_owned(),
    }
}
