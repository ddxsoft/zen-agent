use zen_agent_domain::{
    AssistantTurnCompletedPayload, ProviderErrorClassifiedPayload, RuntimeEventKind,
    RuntimeEventRecord,
};

pub(crate) fn latest_provider_error_payload(
    events: &[RuntimeEventRecord],
) -> Option<ProviderErrorClassifiedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ProviderErrorClassified)
        .and_then(|event| {
            serde_json::from_str::<ProviderErrorClassifiedPayload>(&event.payload_json).ok()
        })
}

pub(crate) fn latest_assistant_text(runtime_events: &[RuntimeEventRecord]) -> Option<String> {
    runtime_events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::AssistantTurnCompleted {
            return None;
        }
        serde_json::from_str::<AssistantTurnCompletedPayload>(&event.payload_json)
            .ok()
            .map(|payload| payload.assistant_text)
    })
}
