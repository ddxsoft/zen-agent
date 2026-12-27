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
mod diagnostics;
mod knowledge;
mod mcp;
mod memory;
mod ops;
mod outcome;
mod profile;
mod program;
mod provider;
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
pub use ops::WorkbenchStatusReport;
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
        CanonicalCommand::Daemon(command) => {
            dispatch_daemon_typed(context.client.endpoint(), None, command)
                .await
                .map(|_| ())
                .map_err(anyhow::Error::new)
        }
        CanonicalCommand::Auth(command) => auth::dispatch(&context, command).await,
        CanonicalCommand::Team(command) => team::dispatch_typed(&context, command)
            .await
            .map(|_| ())
            .map_err(anyhow::Error::new),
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
        CanonicalCommand::Program(command) => program::dispatch(&context, command).await,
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
        CanonicalCommand::Daemon(command) => {
            dispatch_daemon_typed(context.client.endpoint(), None, command).await
        }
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
        CanonicalCommand::Program(command) => program::dispatch_typed(context, command).await,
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
        let explicit_endpoint = endpoint.is_some()
            || std::env::var("ZEN_AGENT_ENDPOINT")
                .ok()
                .is_some_and(|v| !v.trim().is_empty());
        if let Ok(resolved_ep) =
            crate::config::service_endpoint_with_profile(endpoint.clone(), profile_dir.clone())
        {
            let ep_clone = resolved_ep.clone();
            let pd_clone = profile_dir.clone();
            if let Err(err) = tokio::task::spawn_blocking(move || {
                crate::daemon::ensure_local_personal_daemon(
                    &ep_clone,
                    explicit_endpoint,
                    pd_clone.as_deref(),
                    false,
                )
            })
            .await
            .map_err(|err| anyhow::anyhow!("daemon launch join error: {err}"))
            .and_then(|res| res)
            {
                return RootExecution::command(
                    Err(crate::output::CliError::config(
                        "PERSONAL_DAEMON_START_FAILED",
                        zen_agent_client::redact_sensitive(&err.to_string()),
                    )),
                    output,
                    color,
                );
            }
        }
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
    if matches!(
        &canonical,
        CanonicalCommand::Program(
            ProgramCommand::List { json: true }
                | ProgramCommand::Runs { json: true, .. }
                | ProgramCommand::RefreshDigest { json: true, .. }
                | ProgramCommand::ValidateSchema { json: true, .. }
                | ProgramCommand::Doctor { json: true, .. }
        ) | CanonicalCommand::Ops(OpsCommand::CompatBundle { json: true, .. })
            | CanonicalCommand::Skill(SkillCommand::Eval { json: true, .. })
            | CanonicalCommand::Skill(SkillCommand::Stage {
                command:
                    SkillStageCommand::Set { json: true, .. }
                    | SkillStageCommand::Clear { json: true, .. }
                    | SkillStageCommand::Status { json: true, .. },
            })
    ) && explicit_output.is_none()
        && !json
    {
        output = OutputMode::Json;
    }
    if matches!(
        &canonical,
        CanonicalCommand::Ops(OpsCommand::Metrics {
            command: OpsMetricsCommand::Export { json: true, .. }
        }) | CanonicalCommand::Ops(OpsCommand::Execpolicy {
            command: OpsExecpolicyCommand::Inspect { json: true }
        }) | CanonicalCommand::Ops(OpsCommand::Workbench {
            command: OpsWorkbenchCommand::Status { json: true }
        })
    ) && explicit_output.is_none()
        && !json
    {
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
                crate::doctor::render_doctor_failure_summary(&report),
            )
            .with_details(crate::doctor::render_doctor_failure_details(&report)))
        };
        return RootExecution::command(result, output, color);
    }
    if let CanonicalCommand::Daemon(daemon_cmd) = canonical {
        let resolved_ep = match crate::config::service_endpoint_with_profile(
            endpoint.clone(),
            profile_dir.clone(),
        ) {
            Ok(ep) => ep,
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
        let result = dispatch_daemon_typed(&resolved_ep, profile_dir.as_deref(), daemon_cmd).await;
        return RootExecution::command(result, output, color);
    }
    if let CanonicalCommand::Program(
        cmd @ (ProgramCommand::RefreshDigest { .. }
        | ProgramCommand::ValidateSchema { .. }
        | ProgramCommand::Doctor { .. }),
    ) = canonical
    {
        let resolved_profile = profile_dir.unwrap_or_else(crate::config::default_profile_dir);
        let result = program::dispatch_local(&resolved_profile, cmd).await;
        return RootExecution::command(result, output, color);
    }
    if let CanonicalCommand::Skill(cmd @ SkillCommand::Eval { .. }) = canonical {
        let resolved_profile = profile_dir
            .clone()
            .unwrap_or_else(crate::config::default_profile_dir);
        let result = skills::dispatch_local_skill_eval(&resolved_profile, cmd).await;
        return RootExecution::command(result, output, color);
    }
    if let CanonicalCommand::Ops(
        cmd @ (OpsCommand::Execpolicy { .. } | OpsCommand::Workbench { .. }),
    ) = canonical
    {
        let resolved_profile = profile_dir
            .clone()
            .unwrap_or_else(crate::config::default_profile_dir);
        let result = ops::dispatch_local(&resolved_profile, endpoint.clone(), cmd).await;
        return RootExecution::command(result, output, color);
    }
    let explicit_endpoint = endpoint.is_some()
        || std::env::var("ZEN_AGENT_ENDPOINT")
            .ok()
            .is_some_and(|v| !v.trim().is_empty());
    let endpoint = match crate::config::service_endpoint_with_profile(endpoint, profile_dir.clone())
    {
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
    if !matches!(
        &canonical,
        CanonicalCommand::Auth(_) | CanonicalCommand::Team(_) | CanonicalCommand::Completions(_)
    ) {
        let ep_clone = endpoint.clone();
        let pd_clone = profile_dir.clone();
        let ensured = tokio::task::spawn_blocking(move || {
            crate::daemon::ensure_local_personal_daemon(
                &ep_clone,
                explicit_endpoint,
                pd_clone.as_deref(),
                false,
            )
        })
        .await
        .map_err(|err| anyhow::anyhow!("daemon launch join error: {err}"))
        .and_then(|res| res);
        if let Err(err) = ensured {
            return RootExecution::command(
                Err(crate::output::CliError::config(
                    "PERSONAL_DAEMON_START_FAILED",
                    zen_agent_client::redact_sensitive(&err.to_string()),
                )),
                output,
                color,
            );
        }
    }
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
    context.profile_dir = profile_dir;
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

async fn dispatch_daemon_typed(
    endpoint: &str,
    profile_dir: Option<&std::path::Path>,
    command: DaemonCommand,
) -> CommandResult {
    let ep = endpoint.to_owned();
    let pd = profile_dir.map(std::path::Path::to_path_buf);
    match command {
        DaemonCommand::Status => {
            let status = tokio::task::spawn_blocking(move || {
                crate::daemon::daemon_status(&ep, pd.as_deref())
            })
            .await
            .map_err(|err| map_anyhow_error(anyhow::anyhow!("daemon status join error: {err}")))?;
            let human = format!(
                "zen-personal daemon: running={} reachable={} endpoint={} pid={} profile={}",
                status.running,
                status.endpoint_reachable,
                status.endpoint,
                status
                    .pid
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "none".to_owned()),
                status.profile_dir.display()
            );
            snapshot_outcome(&status, human, None)
        }
        DaemonCommand::Start => {
            let outcome = tokio::task::spawn_blocking(move || {
                crate::daemon::ensure_local_personal_daemon(&ep, false, pd.as_deref(), true)
            })
            .await
            .map_err(|err| map_anyhow_error(anyhow::anyhow!("daemon start join error: {err}")))?
            .map_err(map_anyhow_error)?;
            let message = match &outcome {
                crate::daemon::DaemonEnsureOutcome::Started(rec) => format!(
                    "started local zen-personal daemon (pid={}, endpoint={}, log={})",
                    rec.pid,
                    rec.endpoint,
                    rec.log_path.display()
                ),
                crate::daemon::DaemonEnsureOutcome::AlreadyRunning => {
                    format!("local zen-personal daemon already reachable at {endpoint}")
                }
                crate::daemon::DaemonEnsureOutcome::Skipped(reason) => {
                    format!("skipped local daemon start ({reason})")
                }
                crate::daemon::DaemonEnsureOutcome::BinaryNotFound => {
                    "zen-personal binary not found".to_owned()
                }
            };
            Ok(CommandOutcome::success(CommandPayload::text(
                serde_json::json!({ "status": "ok", "message": message }),
                message,
            )))
        }
        DaemonCommand::Stop => {
            let msg =
                tokio::task::spawn_blocking(move || crate::daemon::daemon_stop(pd.as_deref()))
                    .await
                    .map_err(|err| {
                        map_anyhow_error(anyhow::anyhow!("daemon stop join error: {err}"))
                    })?
                    .map_err(map_anyhow_error)?;
            Ok(CommandOutcome::success(CommandPayload::text(
                serde_json::json!({ "status": "ok", "message": msg }),
                msg,
            )))
        }
    }
}
