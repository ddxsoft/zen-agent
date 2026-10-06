pub use super::jsonl::Sequence;
/// Build the displayable event at the output boundary; dispatch owns only stream orchestration.
pub(crate) fn chat_stream_event(
    event: &zen_agent_client::RuntimeEventSnapshot,
    text: String,
    accumulated: Option<&str>,
    approval_request_id: Option<&str>,
) -> crate::dispatch::CommandEvent {
    crate::dispatch::CommandEvent {
        event_type: if accumulated.is_some() {
            "assistant.delta"
        } else {
            "chat.event"
        },
        session_id: Some(event.session_id.clone()),
        data: serde_json::json!({
            "sequence_no": event.sequence_no, "event_type": event.event_type,
            "terminal": crate::is_terminal_prompt_event(event),
            "text": text, "accumulated_text": accumulated,
            "rendered": super::format_runtime_event_line(event),
            "approval_request_id": approval_request_id,
        }),
    }
}
