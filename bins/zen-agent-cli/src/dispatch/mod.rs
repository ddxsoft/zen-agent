//! CLI command dispatch. Routes clap `Command` to existing `run_*` helpers.
//! Does not own human/JSON formatting policy beyond printing returned strings.

mod approval;
mod auth;
mod autonomy;
mod batch;
mod call;
mod channels;
mod chat;
mod config;
mod context;
mod core;
mod diagnostics;
mod extensions;
mod knowledge;
mod mcp;
mod memory;
mod ops;
mod outcome;
mod profile;
mod provider;
mod registry;
mod route;
mod scheduler;
mod session;
mod skills;
mod sources;
mod stewardship;
mod stream;
mod task;
mod team;

pub use crate::output::ErrorCategory;
pub use batch::{run_ordered_batch, BatchItem, BatchOutcome, BatchSummary};
pub use context::{ColorMode, CommandContext, OutputMode};
pub use outcome::{CommandEvent, CommandOutcome, CommandPayload, CommandResult, CompletionKind};
pub use route::{route_command, DispatchRoute};
pub(crate) use stream::submit_streamed_prompt;

use crate::args::*;
use crate::input::InvocationInput;
use anyhow::Result;

pub(crate) fn map_anyhow_error(error: anyhow::Error) -> crate::output::CliError {
    if let Some(error) = error.downcast_ref::<crate::output::CliError>() {
        return error.clone();
    }
    error
        .downcast_ref::<zen_agent_client::ClientError>()
        .map(crate::output::CliError::from_client)
        .unwrap_or_else(|| {
            crate::output::CliError::protocol(
                "CLI_ERROR",
                zen_agent_client::redact_sensitive(&error.to_string()),
            )
        })
}

pub async fn dispatch(context: CommandContext, canonical: CanonicalCommand) -> Result<()> {
    match canonical {
        CanonicalCommand::Auth(command) => auth::dispatch(&context, command).await,
        CanonicalCommand::Team(command) => team::dispatch_typed(&context, command).await.map(|_| ()).map_err(anyhow::Error::new),
        CanonicalCommand::Chat(args) => chat::dispatch_chat(&context, args).await,
        CanonicalCommand::Ask(args) => chat::dispatch_ask(&context, args).await,
        CanonicalCommand::Session(command) => session::dispatch(&context, command).await,
        CanonicalCommand::Task(command) => task::dispatch(&context, command).await,
        CanonicalCommand::Skill(command) => skills::dispatch(&context, command).await,
        CanonicalCommand::Mcp(command) => mcp::dispatch(&context, command).await,
        CanonicalCommand::Channel(command) => channels::dispatch(&context, command).await,
        CanonicalCommand::Knowledge(command) => knowledge::dispatch(&context, command).await,
        CanonicalCommand::Scheduler(command) => scheduler::dispatch(&context, command).await,
        CanonicalCommand::Ops(command) => ops::dispatch(&context, command).await,
        CanonicalCommand::Config(command) => config::dispatch(&context, command).await,
        CanonicalCommand::Call(args) => call::dispatch(&context, args).await,
        CanonicalCommand::Completions(_) => {
            unreachable!("completions are handled synchronously before runtime initialization")
        }
    }
}

pub async fn dispatch_typed(
    context: &CommandContext,
    canonical: CanonicalCommand,
) -> CommandResult {
    tokio::select! {
        biased;
        _ = context.cancellation.cancelled() => Err(crate::output::CliError::cancelled()),
        result = async { match canonical {
        CanonicalCommand::Auth(command) => auth::dispatch_typed(context, command).await,
        CanonicalCommand::Team(command) => team::dispatch_typed(context, command).await,
        CanonicalCommand::Chat(args) => chat::dispatch_chat_typed(context, args).await,
        CanonicalCommand::Ask(args) => chat::dispatch_ask_typed(context, args).await,
        CanonicalCommand::Session(command) => session::dispatch_typed(context, command).await,
        CanonicalCommand::Task(command) => task::dispatch_typed(context, command).await,
        CanonicalCommand::Skill(command) => skills::dispatch_typed(context, command).await,
        CanonicalCommand::Mcp(command) => mcp::dispatch_typed(context, command).await,
        CanonicalCommand::Channel(command) => channels::dispatch_typed(context, command).await,
        CanonicalCommand::Knowledge(command) => knowledge::dispatch_typed(context, command).await,
        CanonicalCommand::Scheduler(command) => scheduler::dispatch_typed(context, command).await,
        CanonicalCommand::Ops(command) => ops::dispatch_typed(context, command).await,
        CanonicalCommand::Config(command) => config::dispatch_typed(context, command).await,
        CanonicalCommand::Call(args) => call::dispatch_typed(context, args).await,
        CanonicalCommand::Completions(_) => {
            unreachable!("completions are handled synchronously before runtime initialization")
        }
    } } => result,
    }
}

#[derive(Debug)]
pub enum RootOutcome {
    Command(CommandResult),
    Batch(BatchOutcome),
}

#[derive(Debug)]
pub struct RootExecution {
    pub outcome: RootOutcome,
    pub output: OutputMode,
    pub color: ColorMode,
}

impl RootExecution {
    pub fn command(result: CommandResult, output: OutputMode, color: ColorMode) -> Self {
        Self {
            outcome: RootOutcome::Command(result),
            output,
            color,
        }
    }

    pub fn batch(batch: BatchOutcome, output: OutputMode, color: ColorMode) -> Self {
        Self {
            outcome: RootOutcome::Batch(batch),
            output,
            color,
        }
    }
}

fn launch_facts(
    cli: &Cli,
    input: &InvocationInput,
) -> Result<crate::launch::LaunchFacts, crate::launch::UsageError> {
    let (intent, message_is_explicit) = match cli.command.as_ref() {
        None => (crate::launch::LaunchIntent::Root, false),
        Some(Command::Chat {
            message,
            positional_message,
            plain,
            ..
        }) => (
            if *plain {
                crate::launch::LaunchIntent::ChatPlain
            } else if message.is_some() || positional_message.is_some() {
                crate::launch::LaunchIntent::ChatMessage
            } else {
                crate::launch::LaunchIntent::ChatInteractive
            },
            message.is_some() || positional_message.is_some(),
        ),
        Some(Command::Ask(args)) => (
            if args.each_line {
                crate::launch::LaunchIntent::EachLine
            } else {
                crate::launch::LaunchIntent::Ask
            },
            args.explicit_message().is_some(),
        ),
        Some(_) => (crate::launch::LaunchIntent::Other, false),
    };
    Ok(crate::launch::LaunchFacts::from_terminal_with_message(
        intent,
        input.terminal,
        message_is_explicit,
    ))
}

pub async fn run_cli_typed(cli: Cli, input: InvocationInput) -> RootExecution {
    run_cli_typed_with_control(cli, input, tokio_util::sync::CancellationToken::new(), None).await
}

pub async fn run_cli_typed_with_control(
    cli: Cli,
    input: InvocationInput,
    cancellation: tokio_util::sync::CancellationToken,
    event_sender: Option<tokio::sync::mpsc::Sender<CommandEvent>>,
) -> RootExecution {
    let launch_facts = launch_facts(&cli, &input);
    let mut piped_stdin = input.piped_stdin;
    let Cli {
        endpoint,
        profile_dir,
        output: explicit_output,
        color,
        json,
        command,
    } = cli;
    let fallback_output = explicit_output.unwrap_or(if json {
        OutputMode::Json
    } else {
        OutputMode::Human
    });
    let mut output = match crate::output::resolve_output_mode(explicit_output, json) {
        Ok(output) => output,
        Err(error) => {
            return RootExecution::command(Err(error), fallback_output, color);
        }
    };

    let launch_facts = match launch_facts {
        Ok(facts) => facts,
        Err(error) => {
            return RootExecution::command(Err(error.into_cli_error()), output, color);
        }
    };
    let target = match crate::launch::resolve_launch(launch_facts) {
        Ok(target) => target,
        Err(error) => {
            return RootExecution::command(Err(error.into_cli_error()), output, color);
        }
    };
    if target == crate::launch::LaunchTarget::Tui {
        let request = match command {
            None => crate::launch::CliTuiRequest {
                endpoint,
                profile_dir,
                session_id: None,
                skill_names: Vec::new(),
                event_mode: crate::chat_repl::ChatEventModeArg::Stream,
            },
            Some(Command::Chat {
                session_id,
                skill_names,
                event_mode,
                ..
            }) => crate::launch::CliTuiRequest {
                endpoint,
                profile_dir,
                session_id,
                skill_names,
                event_mode,
            },
            Some(_) => unreachable!("resolver only selects a TUI for root or interactive chat"),
        };
        return RootExecution::command(crate::launch::launch_tui(request).await, output, color);
    }
    let command = command.expect("non-TUI launch always has a command");
    let canonical = match (target, crate::args::into_canonical(command)) {
        (crate::launch::LaunchTarget::OneShot, CanonicalCommand::Ask(mut args)) => {
            if args.explicit_message().is_none() {
                args.message = piped_stdin.take();
            }
            if args
                .explicit_message()
                .is_none_or(|message| message.trim().is_empty())
            {
                return RootExecution::command(
                    Err(crate::launch::UsageError::input_required().into_cli_error()),
                    output,
                    color,
                );
            }
            CanonicalCommand::Ask(args)
        }
        (_, canonical) => canonical,
    };
    if matches!(&canonical, CanonicalCommand::Call(_)) && explicit_output.is_none() && !json {
        output = OutputMode::Json;
    }
    if let CanonicalCommand::Ops(OpsCommand::Doctor {
        json: doctor_json,
        continue_on_failure,
    }) = canonical
    {
        if doctor_json && explicit_output.is_none() && !json {
            output = OutputMode::Json;
        }
        let report = crate::doctor::run_doctor_command(crate::doctor::DoctorOptions {
            endpoint,
            profile_dir,
            continue_on_failure,
        })
        .await;
        let data = match serde_json::to_value(&report) {
            Ok(data) => data,
            Err(_) => {
                return RootExecution::command(
                    Err(crate::output::CliError::output_write_failed()),
                    output,
                    color,
                );
            }
        };
        let result = if report.ok {
            Ok(CommandOutcome::success(CommandPayload::text(
                data,
                crate::doctor::render_doctor_human(&report),
            )))
        } else if report.exit_code == 2 {
            Err(crate::output::CliError::from_client(
                &zen_agent_client::ClientError::Unreachable {
                    endpoint: "doctor service probe".to_owned(),
                },
            ))
        } else {
            Err(crate::output::CliError::config(
                "DOCTOR_CHECK_FAILED",
                "one or more local doctor checks failed",
            ))
        };
        return RootExecution::command(result, output, color);
    }
    let endpoint = match crate::config::service_endpoint_with_profile(endpoint, profile_dir) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            return RootExecution::command(
                Err(crate::output::CliError::config(
                    "INVALID_ENDPOINT",
                    zen_agent_client::redact_sensitive(&error.to_string()),
                )),
                output,
                color,
            );
        }
    };
    let mut context = match CommandContext::from_endpoint_with_modes(endpoint, output, color) {
        Ok(context) => context,
        Err(error) => {
            return RootExecution::command(
                Err(crate::output::CliError::from_client(&error)),
                output,
                color,
            );
        }
    };
    context.cancellation = cancellation;
    context.event_sender = event_sender;
    if target == crate::launch::LaunchTarget::PlainRepl {
        let CanonicalCommand::Chat(args) = canonical else {
            unreachable!("plain REPL launch target is only valid for chat --plain")
        };
        return RootExecution::command(
            chat::run_plain_repl(context.client.endpoint().to_owned(), args).await,
            output,
            color,
        );
    }
    if target == crate::launch::LaunchTarget::Batch {
        let CanonicalCommand::Ask(args) = canonical else {
            unreachable!("batch launch target is only valid for ask --each-line")
        };
        return match chat::dispatch_ask_batch(&context, args, piped_stdin.unwrap_or_default()).await
        {
            Ok(batch) => RootExecution::batch(batch, output, color),
            Err(error) => RootExecution::command(Err(error), output, color),
        };
    }
    RootExecution::command(dispatch_typed(&context, canonical).await, output, color)
}

pub(crate) fn rendered_outcome(result: Result<String>) -> CommandResult {
    let rendered = result.map_err(map_anyhow_error)?;
    let data = serde_json::from_str::<serde_json::Value>(&rendered)
        .ok()
        .map(|value| value.get("data").cloned().unwrap_or(value))
        .unwrap_or_else(|| serde_json::json!({ "text": rendered }));
    Ok(CommandOutcome::success(CommandPayload::text(
        data, rendered,
    )))
}

pub(crate) fn snapshot_outcome<T: serde::Serialize + ?Sized>(
    snapshot: &T,
    human: String,
    legacy_rendered: Option<String>,
) -> CommandResult {
    let data = serde_json::to_value(snapshot).map_err(|error| map_anyhow_error(error.into()))?;
    Ok(CommandOutcome::success(CommandPayload::text(
        data,
        legacy_rendered.unwrap_or(human),
    )))
}
