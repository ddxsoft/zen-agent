use anyhow::Result;
use zen_agent_app::MemoryAwareZenAgentApp;
use zen_agent_domain::{ContextFinalGuardEvaluatedPayload, FrontierEvidenceWire};

/// Observe the committed frontier at the actual submit boundary. An inspection
/// cannot advance the cursor or invoke the semantic renderer.
pub async fn submit(
    app: &MemoryAwareZenAgentApp,
    session: &str,
    prompt: &str,
) -> Result<FrontierEvidenceWire> {
    app.submit_prompt_and_capture_messages(session.to_owned(), prompt.to_owned())
        .await?;
    let events = app
        .session()
        .list_runtime_events_after(session.to_owned(), 0)
        .await?;
    let signal = events
        .iter()
        .rev()
        .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .expect("submitted final guard");
    Ok(
        serde_json::from_str::<ContextFinalGuardEvaluatedPayload>(&signal.payload_json)?
            .context_control_evidence_v2
            .and_then(|evidence| evidence.frontier)
            .expect("frontier evidence"),
    )
}
