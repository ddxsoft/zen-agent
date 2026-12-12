use anyhow::Result;

use crate::args::{AskArgs, ChatArgs};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) const fn route_chat() -> DispatchRoute {
    DispatchRoute::new("chat", "chat")
}

pub(crate) const fn route_ask() -> DispatchRoute {
    DispatchRoute::new("chat", "ask")
}

pub(crate) async fn dispatch_chat(context: &CommandContext, args: ChatArgs) -> Result<()> {
    dispatch_chat_typed(context, args)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

pub(crate) async fn dispatch_chat_typed(context: &CommandContext, args: ChatArgs) -> CommandResult {
    if let Some(message) = args.message.as_ref().or(args.positional_message.as_ref()) {
        let message = message.clone();
        let session_id = ensure_session_id(context, args.session_id).await?;
        let mut outcome = super::stream::submit_streamed_prompt(
            context,
            session_id,
            message,
            args.skill_names,
            None,
            zen_agent_client::ChatEventLoopConfig {
                event_mode: args.event_mode.into(),
                ..Default::default()
            },
        )
        .await?;
        let answer = outcome.payload.data["assistant_text"]
            .as_str()
            .unwrap_or_default();
        outcome.payload.human = format!("{answer}\n");
        outcome.payload.plain = outcome.payload.human.clone();
        return Ok(outcome);
    }
    crate::chat_repl::run_chat_command(
        context.client.endpoint().to_owned(),
        crate::chat_repl::ChatCommandArgs {
            session_id: args.session_id,
            skill_names: args.skill_names,
            event_mode: args.event_mode,
            message: args.message,
            positional_message: args.positional_message,
        },
    )
    .await
    .map_err(super::map_anyhow_error)?;
    Ok(CommandOutcome::success(CommandPayload::text(
        serde_json::Value::Null,
        String::new(),
    )))
}

pub(crate) async fn run_plain_repl(endpoint: String, args: ChatArgs) -> CommandResult {
    crate::chat_repl::run_plain_repl(
        endpoint,
        crate::chat_repl::ChatCommandArgs {
            session_id: args.session_id,
            skill_names: args.skill_names,
            event_mode: args.event_mode,
            message: None,
            positional_message: None,
        },
    )
    .await
    .map_err(super::map_anyhow_error)?;
    Ok(CommandOutcome::success(CommandPayload::text(
        serde_json::json!({"mode": "plain_repl"}),
        String::new(),
    )))
}

pub(crate) async fn dispatch_ask(context: &CommandContext, args: AskArgs) -> Result<()> {
    dispatch_ask_typed(context, args)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

pub(super) async fn ensure_session_id(
    context: &CommandContext,
    requested: Option<String>,
) -> Result<String, crate::output::CliError> {
    if let Some(session_id) = requested {
        return Ok(session_id);
    }
    crate::client::start_session(context.client.endpoint().to_owned())
        .await
        .map(|snapshot| snapshot.session_id)
        .map_err(|error| crate::output::CliError::from_client(&error))
}

pub(super) async fn submit_ask_once(
    context: &CommandContext,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
    stream: bool,
    stream_limit: usize,
    subagent_preset: Option<crate::args::SubagentPresetArg>,
) -> CommandResult {
    if stream {
        return super::stream::submit_streamed_prompt(
            context,
            session_id,
            prompt_text,
            skill_names,
            subagent_preset,
            zen_agent_client::ChatEventLoopConfig {
                batch_limit: stream_limit.clamp(1, 256),
                ..Default::default()
            },
        )
        .await;
    }

    let snapshot = crate::client::submit_prompt_with_skills(
        context.client.endpoint().to_owned(),
        session_id,
        prompt_text,
        skill_names,
    )
    .await
    .map_err(|error| crate::output::CliError::from_client(&error))?;
    Ok(prompt_outcome(snapshot))
}

pub(super) fn prompt_outcome(mut snapshot: crate::client::SubmitPromptSnapshot) -> CommandOutcome {
    snapshot.assistant_text =
        zen_agent_presentation::redact_conversation_text(&snapshot.assistant_text).0;
    let rendered = format!(
        concat!(
            "session_id: {session_id}\n",
            "task_id: {task_id}\n",
            "task_state: {task_state}\n",
            "approval_request_id: {approval_request_id}\n",
            "approval_state: {approval_state}\n",
            "background_job_id: {background_job_id}\n",
            "background_state: {background_state}\n",
            "skills: {skills}\n",
            "assistant: {assistant}\n"
        ),
        session_id = snapshot.session_id,
        task_id = snapshot.task_id,
        task_state = snapshot.task_lifecycle_state,
        approval_request_id = snapshot.approval_request_id,
        approval_state = snapshot.approval_request_state,
        background_job_id = snapshot.background_job_id,
        background_state = snapshot.background_job_state,
        skills = snapshot.applied_skills.join(","),
        assistant = snapshot.assistant_text,
    );
    let data = serde_json::json!({
        "session_id": snapshot.session_id,
        "turn_id": snapshot.turn_id,
        "task_id": snapshot.task_id,
        "task_state": snapshot.task_lifecycle_state,
        "approval_request_id": snapshot.approval_request_id,
        "approval_state": snapshot.approval_request_state,
        "background_job_id": snapshot.background_job_id,
        "background_state": snapshot.background_job_state,
        "applied_skills": snapshot.applied_skills,
        "assistant_text": snapshot.assistant_text,
    });
    CommandOutcome::success(CommandPayload::text(data, rendered))
}

pub(crate) async fn dispatch_ask_typed(context: &CommandContext, args: AskArgs) -> CommandResult {
    let prompt_text = args
        .explicit_message()
        .filter(|message| !message.trim().is_empty())
        .ok_or_else(|| crate::launch::UsageError::input_required().into_cli_error())?
        .to_owned();
    let session_id = ensure_session_id(context, args.session_id).await?;
    submit_ask_once(
        context,
        session_id,
        prompt_text,
        args.skill_names,
        args.stream,
        args.stream_limit,
        args.parallel_research
            .then_some(crate::args::SubagentPresetArg::WebResearch)
            .or(args.subagent_preset),
    )
    .await
}

pub(crate) async fn dispatch_ask_batch(
    context: &CommandContext,
    args: AskArgs,
    piped_stdin: String,
) -> Result<super::BatchOutcome, crate::output::CliError> {
    let session_id = ensure_session_id(context, args.session_id).await?;
    let skill_names = args.skill_names;
    let stream = args.stream;
    let stream_limit = args.stream_limit;
    Ok(super::run_ordered_batch(
        piped_stdin.lines().map(str::to_owned),
        &context.cancellation,
        move |_, prompt_text| {
            let session_id = session_id.clone();
            let skill_names = skill_names.clone();
            async move {
                submit_ask_once(
                    context,
                    session_id,
                    prompt_text,
                    skill_names,
                    stream,
                    stream_limit,
                    None,
                )
                .await
            }
        },
    )
    .await)
}
