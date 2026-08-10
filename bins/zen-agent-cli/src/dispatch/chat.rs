use anyhow::Result;

use crate::args::{AskArgs, ChatArgs, Command};

use super::{CommandContext, DispatchRoute};

pub(crate) const fn route_chat() -> DispatchRoute {
    DispatchRoute::new("chat", "chat")
}

pub(crate) const fn route_ask() -> DispatchRoute {
    DispatchRoute::new("chat", "ask")
}

pub(crate) async fn dispatch_chat(context: &CommandContext, args: ChatArgs) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Chat {
            session_id: args.session_id,
            skill_names: args.skill_names,
            event_mode: args.event_mode,
            message: args.message,
            positional_message: args.positional_message,
        },
    )
    .await
}

pub(crate) async fn dispatch_ask(context: &CommandContext, args: AskArgs) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Prompt {
            session_id: args.session_id,
            prompt_text: args.prompt_text,
            skill_names: args.skill_names,
            stream: args.stream,
            stream_limit: args.stream_limit,
        },
    )
    .await
}
