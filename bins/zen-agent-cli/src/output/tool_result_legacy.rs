//! The single v0.18.0 CLI production path for raw Tool Result output.

use crate::client::{RuntimeEventSnapshot, ToolCallSnapshot};

pub fn output_text(snapshot: &ToolCallSnapshot) -> String {
    snapshot.output_json.clone()
}

pub fn runtime_event_payload(event: &RuntimeEventSnapshot) -> String {
    event.payload_json.clone()
}
