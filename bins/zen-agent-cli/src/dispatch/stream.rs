use super::{chat::prompt_outcome, CommandContext, CommandResult};
use crate::output::CliError;
use zen_agent_client::{ChatEventLoopConfig, ChatEventMode, ChatSessionDriver};

pub(crate) async fn submit_streamed_prompt(
    context: &CommandContext,
    session_id: String,
    prompt: String,
    skills: Vec<String>,
    subagent_preset: Option<crate::args::SubagentPresetArg>,
    config: ChatEventLoopConfig,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let before = zen_agent_client::fetch_session_snapshot(endpoint.clone(), session_id.clone())
        .await
        .map_err(|e| CliError::from_client(&e))?;
    let driver =
        ChatSessionDriver::new(endpoint.clone(), session_id.clone()).with_active_skills(skills);
    let mut watcher = driver
        .watch_events(before.runtime_event_count, config.clone())
        .await
        .map_err(|e| CliError::from_client(&e))?;
    if watcher.establish().await.is_err() {
        watcher = driver
            .watch_events(
                before.runtime_event_count,
                ChatEventLoopConfig {
                    event_mode: ChatEventMode::Poll,
                    ..config
                },
            )
            .await
            .map_err(|e| CliError::from_client(&e))?;
        watcher
            .establish()
            .await
            .map_err(|e| CliError::from_client(&e))?;
    }
    // The subscription is ready before the submit RPC starts.
    let submit = async {
        match subagent_preset {
            Some(crate::args::SubagentPresetArg::Readonly)=>driver.submit_prompt_with_readonly_subagents(prompt).await,
            Some(crate::args::SubagentPresetArg::WebResearch)=>driver.submit_prompt_with_web_research_subagents(prompt).await,
            None=>driver.submit_prompt(prompt).await,
        }
    };
    tokio::pin!(submit);
    let mut reply: Option<zen_agent_client::SubmitPromptSnapshot> = None;
    let mut highest = before.runtime_event_count;
    let mut events = Vec::new();
    let mut event_count = 0;
    let mut accumulated = String::new();
    let mut visible = String::new();
    let mut catch_up_deadline = None;
    let mut terminal_text = None;
    loop {
        if reply
            .as_ref()
            .is_some_and(|r| highest >= r.runtime_event_count)
        {
            break;
        }
        tokio::select! {
            biased;
            _ = context.cancellation.cancelled() => return Err(CliError::cancelled()),
            result = &mut submit, if reply.is_none() => {
                reply = Some(result.map_err(|e| CliError::from_client(&e))?);
                catch_up_deadline = Some(tokio::time::Instant::now() + std::time::Duration::from_secs(30));
            }
            _ = tokio::time::sleep_until(catch_up_deadline.unwrap_or_else(|| tokio::time::Instant::now() + std::time::Duration::from_secs(120))), if reply.is_some() => {
                return Err(CliError::from_client(&zen_agent_client::ClientError::Timeout {endpoint}));
            }
            batch = watcher.next_batch() => {
                let batch = batch.map_err(|e| CliError::from_client(&e))?;
                for event in batch.events {
                    if event.stream_terminal && event.replay_kind == "CURSOR_OUT_OF_RANGE" {
                        return Err(CliError::protocol("STREAM_CURSOR_GAP", "stream cursor is outside retained history"));
                    }
                    if event.sequence_no <= highest { continue; }
                    highest = event.sequence_no;
                    event_count += 1;
                    let payload: serde_json::Value = serde_json::from_str(&event.payload_json).unwrap_or_default();
                    let is_delta = event.event_type == "AssistantDelta";
                    if let Some(terminal) = crate::model_terminal_output(&event) {
                        let partial = payload["partial_text"].as_str().filter(|_| payload["partial_output_preserved"] == true).unwrap_or_default();
                        terminal_text = Some(if partial.is_empty() {terminal.message} else {zen_agent_presentation::redact_conversation_stream_text(partial).0});
                    } else if event.event_type == "AssistantTurnCompleted" {
                        terminal_text = payload["assistant_text"].as_str().map(str::to_owned);
                    }
                    let mut text = String::new();
                    if is_delta {
                        if let Some(full) = payload["accumulated_text"].as_str() { accumulated = full.to_owned(); }
                        else if let Some(delta) = payload["delta_text"].as_str() { accumulated.push_str(delta); }
                        let safe = zen_agent_presentation::redact_conversation_stream_text(&accumulated).0;
                        text = safe.strip_prefix(&visible).unwrap_or(&safe).to_owned();
                        visible = safe;
                    }
                    let output = crate::output::events::chat_stream_event(
                        &event, text, is_delta.then_some(visible.as_str()),
                        payload.get("approval_request_id").and_then(|v|v.as_str()),
                    );
                    if let Some(sender) = &context.event_sender {
                        tokio::select! {
                            _ = context.cancellation.cancelled() => return Err(CliError::cancelled()),
                            sent = sender.send(output) => sent.map_err(|_| CliError::output_write_failed())?,
                        }
                    } else { events.push(output); }
                }
            }
        }
    }
    let mut reply = reply.expect("loop exits only after submit reply");
    if let Some(text) = terminal_text {
        reply.assistant_text = text;
    }
    let mut outcome = prompt_outcome(reply);
    outcome.payload.data["streamed"] = true.into();
    outcome.payload.data["stream_event_count"] = event_count.into();
    outcome.events = events;
    Ok(outcome)
}
