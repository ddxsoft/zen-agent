//! CLI command dispatch. Routes clap `Command` to existing `run_*` helpers.
//! Does not own human/JSON formatting policy beyond printing returned strings.

mod approval;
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
mod task;

pub use crate::output::ErrorCategory;
pub use batch::{run_ordered_batch, BatchItem, BatchOutcome, BatchSummary};
pub use context::{ColorMode, CommandContext, OutputMode};
pub use outcome::{CommandEvent, CommandOutcome, CommandPayload, CommandResult, CompletionKind};
pub use route::{route_command, DispatchRoute};

use crate::args::*;
use crate::input::InvocationInput;
use crate::launch::DefaultUiPolicy;
use anyhow::Result;

pub(crate) fn map_anyhow_error(error: anyhow::Error) -> crate::output::CliError {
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
    match canonical {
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
    pub notice: Option<crate::compatibility::DeprecationNotice>,
}

impl RootExecution {
    pub fn command(
        result: CommandResult,
        output: OutputMode,
        color: ColorMode,
        notice: Option<crate::compatibility::DeprecationNotice>,
    ) -> Self {
        Self {
            outcome: RootOutcome::Command(result),
            output,
            color,
            notice,
        }
    }

    pub fn batch(
        batch: BatchOutcome,
        output: OutputMode,
        color: ColorMode,
        notice: Option<crate::compatibility::DeprecationNotice>,
    ) -> Self {
        Self {
            outcome: RootOutcome::Batch(batch),
            output,
            color,
            notice,
        }
    }
}

fn launch_facts(
    cli: &Cli,
    input: &InvocationInput,
) -> Result<crate::launch::LaunchFacts, crate::launch::UsageError> {
    let (intent, chat_ui, message_is_explicit) = match cli.command.as_ref() {
        None => (crate::launch::LaunchIntent::Root, None, false),
        Some(Command::Chat {
            message,
            positional_message,
            plain,
            ui,
            ..
        }) => (
            if *plain {
                crate::launch::LaunchIntent::ChatPlain
            } else if message.is_some() || positional_message.is_some() {
                crate::launch::LaunchIntent::ChatMessage
            } else {
                crate::launch::LaunchIntent::ChatInteractive
            },
            *ui,
            message.is_some() || positional_message.is_some(),
        ),
        Some(Command::Ask(args)) => (
            if args.each_line {
                crate::launch::LaunchIntent::EachLine
            } else {
                crate::launch::LaunchIntent::Ask
            },
            None,
            args.explicit_message().is_some(),
        ),
        Some(_) => (crate::launch::LaunchIntent::Other, None, false),
    };
    if cli.ui.is_some() && chat_ui.is_some() {
        return Err(crate::launch::UsageError::invalid_ui_combination());
    }
    let explicit_ui = cli.ui.or(chat_ui).map(|value| match value {
        ExplicitUiArg::Legacy => crate::launch::ExplicitUi::Legacy,
    });
    Ok(crate::launch::LaunchFacts::from_terminal_with_message(
        intent,
        explicit_ui,
        input.terminal,
        message_is_explicit,
    ))
}

pub async fn run_cli_typed(cli: Cli, input: InvocationInput) -> RootExecution {
    run_cli_typed_with_policy(cli, input, DefaultUiPolicy::Next).await
}

pub async fn run_cli_typed_with_policy(
    cli: Cli,
    input: InvocationInput,
    policy: DefaultUiPolicy,
) -> RootExecution {
    let launch_facts = launch_facts(&cli, &input);
    let mut piped_stdin = input.piped_stdin;
    let Cli {
        endpoint,
        profile_dir,
        output: explicit_output,
        color,
        json,
        ui: _,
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
            return RootExecution::command(Err(error), fallback_output, color, None);
        }
    };

    let launch_facts = match launch_facts {
        Ok(facts) => facts,
        Err(error) => {
            return RootExecution::command(Err(error.into_cli_error()), output, color, None);
        }
    };
    let target = match crate::launch::resolve_launch(launch_facts, policy) {
        Ok(target) => target,
        Err(error) => {
            return RootExecution::command(Err(error.into_cli_error()), output, color, None);
        }
    };
    if matches!(
        target,
        crate::launch::LaunchTarget::LegacyTui | crate::launch::LaunchTarget::NextTui
    ) {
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
        return RootExecution::command(
            crate::launch::launch_tui(target, request).await,
            output,
            color,
            None,
        );
    }
    let command = command.expect("non-TUI launch always has a command");
    let normalized = match crate::compatibility::normalize(command) {
        Ok(normalized) => normalized,
        Err(error) => {
            return RootExecution::command(Err(map_anyhow_error(error.into())), output, color, None);
        }
    };
    let notice = normalized.notice;
    let canonical = match (target, normalized.command) {
        (crate::launch::LaunchTarget::OneShot, CanonicalCommand::Ask(mut args)) => {
            if args.explicit_message().is_none() {
                args.message = piped_stdin.take();
            }
            if args
                .explicit_message()
                .map_or(true, |message| message.trim().is_empty())
            {
                return RootExecution::command(
                    Err(crate::launch::UsageError::input_required().into_cli_error()),
                    output,
                    color,
                    notice,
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
                    notice,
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
        return RootExecution::command(result, output, color, notice);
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
                notice,
            );
        }
    };
    let context = match CommandContext::from_endpoint_with_modes(endpoint, output, color) {
        Ok(context) => context,
        Err(error) => {
            return RootExecution::command(
                Err(crate::output::CliError::from_client(&error)),
                output,
                color,
                notice,
            );
        }
    };
    if target == crate::launch::LaunchTarget::PlainRepl {
        let CanonicalCommand::Chat(args) = canonical else {
            unreachable!("plain REPL launch target is only valid for chat --plain")
        };
        return RootExecution::command(
            chat::run_plain_repl(context.client.endpoint().to_owned(), args).await,
            output,
            color,
            notice,
        );
    }
    if target == crate::launch::LaunchTarget::Batch {
        let CanonicalCommand::Ask(args) = canonical else {
            unreachable!("batch launch target is only valid for ask --each-line")
        };
        return match chat::dispatch_ask_batch(&context, args, piped_stdin.unwrap_or_default()).await
        {
            Ok(batch) => RootExecution::batch(batch, output, color, notice),
            Err(error) => RootExecution::command(Err(error), output, color, notice),
        };
    }
    RootExecution::command(dispatch_typed(&context, canonical).await, output, color, notice)
}

pub async fn run_cli_command(endpoint: String, command: Command) -> Result<()> {
    let _ = render_cli_command(endpoint, command).await?;
    Ok(())
}

pub(crate) async fn legacy_outcome(endpoint: String, command: Command) -> CommandResult {
    let rendered = render_cli_command(endpoint, command)
        .await
        .map_err(map_anyhow_error)?;
    let data = serde_json::from_str::<serde_json::Value>(&rendered)
        .ok()
        .map(|value| value.get("data").cloned().unwrap_or(value))
        .unwrap_or(serde_json::Value::Null);
    Ok(CommandOutcome::success(CommandPayload::text(
        data, rendered,
    )))
}

pub(crate) fn rendered_outcome(result: Result<String>) -> CommandResult {
    let rendered = result.map_err(map_anyhow_error)?;
    let data = serde_json::from_str::<serde_json::Value>(&rendered)
        .ok()
        .map(|value| value.get("data").cloned().unwrap_or(value))
        .unwrap_or(serde_json::Value::Null);
    Ok(CommandOutcome::success(CommandPayload::text(
        data, rendered,
    )))
}

pub async fn render_cli_command(endpoint: String, command: Command) -> Result<String> {
    let mut rendered = String::new();
    macro_rules! emit {
        ($($argument:tt)*) => {{
            rendered.push_str(&format!($($argument)*));
        }};
    }
    match command {
        Command::Completions { .. } => {
            unreachable!("completions are handled synchronously before runtime initialization")
        }
        Command::Status { json } => {
            if json {
                emit!("{}", crate::run_status_json_command(endpoint).await?);
            } else {
                emit!("{}", crate::run_status_command(endpoint).await?);
            }
        }
        Command::Ops { command } => {
            let legacy = match command {
                OpsCommand::Status { json } => Command::Status { json },
                OpsCommand::Doctor { .. } => {
                    unreachable!("canonical doctor is handled before endpoint resolution")
                }
                OpsCommand::Compatibility => Command::Compatibility,
                OpsCommand::Readiness {
                    session_id,
                    prompt_text,
                    skill_names,
                    shell_command,
                    path,
                    json,
                } => Command::Readiness {
                    session_id,
                    prompt_text,
                    skill_names,
                    shell_command,
                    path,
                    json,
                },
                OpsCommand::Diagnostics { command } => Command::Diagnostics { command },
                OpsCommand::Approval { command } => match command {
                    ApprovalCommand::Approve {
                        approval_request_id,
                        note,
                        remember,
                    } => Command::Approve {
                        approval_request_id,
                        note,
                        remember,
                    },
                    ApprovalCommand::Deny {
                        approval_request_id,
                        note,
                    } => Command::Deny {
                        approval_request_id,
                        note,
                    },
                    ApprovalCommand::Remembered => Command::RememberedApprovals,
                    ApprovalCommand::RevokeRemembered {
                        remembered_approval_id,
                    } => Command::RevokeRememberedApproval {
                        remembered_approval_id,
                    },
                },
                OpsCommand::Stewardship { command } => Command::Stewardship { command },
                OpsCommand::MemoryEvidence {
                    workspace_id,
                    goal_id,
                    session_id,
                    scope,
                    limit,
                } => Command::MemoryEvidence {
                    workspace_id,
                    goal_id,
                    session_id,
                    scope,
                    limit,
                },
                OpsCommand::Memory { command } => Command::Memory { command },
            };
            rendered.push_str(&Box::pin(render_cli_command(endpoint, legacy)).await?);
        }
        Command::Config { command } => {
            let legacy = match command {
                ConfigCommand::Models => Command::Models,
                ConfigCommand::Provider { command } => match command {
                    ProviderCommand::Status => Command::ProviderStatus,
                    ProviderCommand::Profiles => Command::ProviderProfiles,
                    ProviderCommand::Check { profile_name } => {
                        Command::ProviderCheck { profile_name }
                    }
                    ProviderCommand::SwitchProfile { profile_name } => {
                        Command::SwitchProviderProfile { profile_name }
                    }
                },
                ConfigCommand::Model { command } => match command {
                    ConfigModelCommand::Switch { model } => Command::SwitchModel { model },
                },
                ConfigCommand::Runtime { command } => Command::Runtime { command },
                ConfigCommand::Dependency { command } => Command::Dependency { command },
                ConfigCommand::ExternalSourceTrust { command } => {
                    Command::ExternalSourceTrust { command }
                }
                ConfigCommand::Profile { command } => Command::Profile { command },
                ConfigCommand::Autonomy { command } => Command::Autonomy { command },
            };
            rendered.push_str(&Box::pin(render_cli_command(endpoint, legacy)).await?);
        }
        Command::Call { .. } => unreachable!("call command is handled before endpoint resolution"),
        Command::Doctor { .. } => {
            unreachable!("doctor is handled before endpoint resolution")
        }
        Command::StartSession => {
            emit!("{}", crate::run_start_session_command(endpoint).await?);
        }
        Command::Prompt {
            session_id,
            prompt_text,
            skill_names,
            stream,
            stream_limit,
        } => {
            let output = if stream {
                crate::run_streaming_prompt_command_with_skills(
                    endpoint,
                    session_id,
                    prompt_text,
                    skill_names,
                    stream_limit,
                )
                .await?
            } else {
                crate::run_prompt_command_with_skills(
                    endpoint,
                    session_id,
                    prompt_text,
                    skill_names,
                )
                .await?
            };
            emit!("{output}");
        }
        Command::Ask(args) => {
            let session_id = args.session_id.clone().ok_or_else(|| {
                anyhow::anyhow!("ask requires --session-id")
            })?;
            let prompt_text = args
                .explicit_message()
                .ok_or_else(|| anyhow::anyhow!("ask requires a message"))?
                .to_owned();
            rendered.push_str(
                &Box::pin(render_cli_command(
                    endpoint,
                    Command::Prompt {
                        session_id,
                        prompt_text,
                        skill_names: args.skill_names,
                        stream: args.stream,
                        stream_limit: args.stream_limit,
                    },
                ))
                .await?,
            );
        }
        Command::Chat {
            session_id,
            skill_names,
            event_mode,
            message,
            positional_message,
            plain: _,
            ui: _,
        } => {
            let args = crate::chat_repl::ChatCommandArgs {
                session_id,
                skill_names,
                event_mode,
                message,
                positional_message,
            };
            crate::chat_repl::run_chat_command(endpoint, args).await?;
        }
        Command::Session { command } => {
            let legacy = match command {
                SessionCommand::Create => Command::StartSession,
                SessionCommand::Inspect {
                    session_id,
                    after_sequence_no,
                    limit,
                    json,
                } => Command::InspectSession {
                    session_id,
                    after_sequence_no,
                    limit,
                    json,
                },
                SessionCommand::Transcript { session_id, json } => {
                    Command::Transcript { session_id, json }
                }
                SessionCommand::Interrupt { session_id } => {
                    Command::InterruptSession { session_id }
                }
                SessionCommand::Resume { session_id } => Command::ResumeSession { session_id },
                SessionCommand::Events {
                    session_id,
                    after_sequence_no,
                    replay_limit,
                    limit,
                } => Command::WatchEvents {
                    session_id,
                    after_sequence_no,
                    replay_limit,
                    limit,
                },
                SessionCommand::Skills { command } => Command::SessionSkills { command },
            };
            rendered.push_str(&Box::pin(render_cli_command(endpoint, legacy)).await?);
        }
        Command::Approve {
            approval_request_id,
            note,
            remember,
        } => {
            emit!(
                "{}",
                crate::run_approve_command_with_remember(
                    endpoint,
                    approval_request_id,
                    note,
                    remember,
                )
                .await?
            );
        }
        Command::Deny {
            approval_request_id,
            note,
        } => {
            emit!(
                "{}",
                crate::run_deny_command(endpoint, approval_request_id, note).await?
            );
        }
        Command::Extensions => {
            emit!("{}", crate::run_extensions_command(endpoint).await?);
        }
        Command::Mcp { command } => match command {
            McpCommand::List => {
                emit!("{}", crate::run_mcp_list_command(endpoint).await?);
            }
            McpCommand::Inspect { server_id } => {
                emit!(
                    "{}",
                    crate::run_mcp_inspect_command(endpoint, server_id).await?
                );
            }
            McpCommand::Enable { server_id } => {
                emit!(
                    "{}",
                    crate::run_mcp_set_enabled_command(
                        endpoint,
                        server_id,
                        true,
                        "operator enabled".to_owned(),
                    )
                    .await?
                );
            }
            McpCommand::Disable { server_id, reason } => {
                emit!(
                    "{}",
                    crate::run_mcp_set_enabled_command(endpoint, server_id, false, reason).await?
                );
            }
            McpCommand::Check { server_id } => {
                emit!(
                    "{}",
                    crate::run_mcp_check_command(endpoint, server_id).await?
                );
            }
            McpCommand::Authorize { pkce, server_id } => {
                emit!(
                    "{}",
                    crate::run_mcp_authorize_command(endpoint, server_id, pkce).await?
                );
            }
            McpCommand::AuthorizationStatus { server_id } => {
                emit!(
                    "{}",
                    crate::run_mcp_authorization_status_command(endpoint, server_id).await?
                );
            }
            McpCommand::RevokeAuthorization { server_id } => {
                emit!(
                    "{}",
                    crate::run_mcp_revoke_authorization_command(endpoint, server_id).await?
                );
            }
            McpCommand::RegistryApply {
                workspace_id,
                candidate_id,
                draft_digest,
                expected_config_revision,
            } => {
                emit!(
                    "{}",
                    crate::run_mcp_registry_apply_command(
                        endpoint,
                        workspace_id,
                        candidate_id,
                        draft_digest,
                        expected_config_revision
                    )
                    .await?
                );
            }
            McpCommand::Registry { command } => {
                rendered.push_str(
                    &Box::pin(render_cli_command(endpoint, Command::Registry { command })).await?,
                );
            }
            McpCommand::ExecutableSource { command } => {
                rendered.push_str(
                    &Box::pin(render_cli_command(
                        endpoint,
                        Command::ExecutableSource { command },
                    ))
                    .await?,
                );
            }
        },
        Command::Registry { command } => match command {
            RegistryCommand::List => {
                emit!("{}", crate::run_registry_list_command(endpoint).await?);
            }
            RegistryCommand::Inspect { registry_id } => {
                emit!(
                    "{}",
                    crate::run_registry_inspect_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Refresh { registry_id } => {
                emit!(
                    "{}",
                    crate::run_registry_refresh_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Catalog { registry_id } => {
                emit!(
                    "{}",
                    crate::run_registry_catalog_command(endpoint, registry_id).await?
                );
            }
            RegistryCommand::Entry {
                registry_id,
                entry_id,
            } => {
                emit!(
                    "{}",
                    crate::run_registry_entry_command(endpoint, registry_id, entry_id).await?
                );
            }
            RegistryCommand::Review {
                registry_id,
                entry_id,
            } => {
                emit!(
                    "{}",
                    crate::run_registry_review_command(endpoint, registry_id, entry_id).await?
                );
            }
            RegistryCommand::ApproveReview {
                review_id,
                reviewed_by,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_registry_approve_review_command(
                        endpoint,
                        review_id,
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            RegistryCommand::RejectReview {
                review_id,
                reviewed_by,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_registry_reject_review_command(
                        endpoint,
                        review_id,
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            RegistryCommand::Proposals => {
                emit!("{}", crate::run_registry_proposals_command(endpoint).await?);
            }
        },
        Command::ExecutableSource { command } => match command {
            ExecutableSourceCommand::Inspect {
                source_kind,
                source_id,
            } => {
                emit!(
                    "{}",
                    crate::run_executable_source_inspect_command(endpoint, source_kind, source_id,)
                        .await?
                );
            }
            ExecutableSourceCommand::Enable {
                source_kind,
                source_id,
            } => {
                emit!(
                    "{}",
                    crate::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "enable".to_owned(),
                        "operator enabled".to_owned(),
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Disable {
                source_kind,
                source_id,
                reason,
            } => {
                emit!(
                    "{}",
                    crate::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "disable".to_owned(),
                        reason,
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Degrade {
                source_kind,
                source_id,
                reason,
            } => {
                emit!(
                    "{}",
                    crate::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "degrade".to_owned(),
                        reason,
                        "evidence_only".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::Recover {
                source_kind,
                source_id,
            } => {
                emit!(
                    "{}",
                    crate::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "recover".to_owned(),
                        "operator recovered".to_owned(),
                        "none".to_owned(),
                    )
                    .await?
                );
            }
            ExecutableSourceCommand::RollbackEvidence {
                source_kind,
                source_id,
                reason,
            } => {
                emit!(
                    "{}",
                    crate::run_executable_source_lifecycle_command(
                        endpoint,
                        source_kind,
                        source_id,
                        "rollback_evidence".to_owned(),
                        reason,
                        "evidence_only".to_owned(),
                    )
                    .await?
                );
            }
        },
        Command::SessionSkills { command } => match command {
            SessionSkillsCommand::Attach {
                session_id,
                skill_name,
                json,
            } => emit!(
                "{}",
                crate::run_session_skill_attach_command(endpoint, session_id, skill_name, json)
                    .await?
            ),
            SessionSkillsCommand::Detach {
                session_id,
                skill_name,
                json,
            } => emit!(
                "{}",
                crate::run_session_skill_detach_command(endpoint, session_id, skill_name, json)
                    .await?
            ),
            SessionSkillsCommand::Status { session_id, json } => emit!(
                "{}",
                crate::run_session_skill_status_command(endpoint, session_id, json).await?
            ),
        },
        Command::Skills { command } => match command {
            SkillsCommand::List { refresh, json } => {
                if json {
                    emit!(
                        "{}",
                        crate::run_skills_list_json_command(endpoint, refresh).await?
                    );
                } else {
                    emit!(
                        "{}",
                        crate::run_skills_list_command(endpoint, refresh).await?
                    );
                }
            }
            SkillsCommand::Explain {
                skill_name,
                refresh,
                json,
            } => {
                if json {
                    emit!(
                        "{}",
                        crate::run_skills_explain_json_command(endpoint, skill_name, refresh)
                            .await?
                    );
                } else {
                    emit!(
                        "{}",
                        crate::run_skills_explain_command(endpoint, skill_name, refresh).await?
                    );
                }
            }
            SkillsCommand::Recommend {
                prompt,
                active_skills,
                limit,
                json,
            } => {
                if json {
                    emit!(
                        "{}",
                        crate::run_skills_recommend_json_command(
                            endpoint,
                            prompt,
                            active_skills,
                            limit
                        )
                        .await?
                    );
                } else {
                    emit!(
                        "{}",
                        crate::run_skills_recommend_command(endpoint, prompt, active_skills, limit)
                            .await?
                    );
                }
            }
            SkillsCommand::Create {
                name,
                description,
                category,
                tags,
                json,
            } => {
                if json {
                    emit!(
                        "{}",
                        crate::run_skills_create_json_command(
                            endpoint,
                            name,
                            description,
                            category,
                            tags
                        )
                        .await?
                    );
                } else {
                    emit!(
                        "{}",
                        crate::run_skills_create_command(
                            endpoint,
                            name,
                            description,
                            category,
                            tags
                        )
                        .await?
                    );
                }
            }
            SkillsCommand::Check { name, json } => {
                if json {
                    emit!(
                        "{}",
                        crate::run_skills_check_json_command(endpoint, name).await?
                    );
                } else {
                    emit!("{}", crate::run_skills_check_command(endpoint, name).await?);
                }
            }
            SkillsCommand::DryRun { name, prompt, json } => {
                if json {
                    emit!(
                        "{}",
                        crate::run_skills_dry_run_json_command(endpoint, name, prompt).await?
                    );
                } else {
                    emit!(
                        "{}",
                        crate::run_skills_dry_run_command(endpoint, name, prompt).await?
                    );
                }
            }
            SkillsCommand::FeedbackSummary { name, json } => {
                if json {
                    emit!(
                        "{}",
                        crate::run_skill_feedback_summary_json_command(endpoint, name).await?
                    );
                } else {
                    emit!(
                        "{}",
                        crate::run_skill_feedback_summary_command(endpoint, name).await?
                    );
                }
            }
            SkillsCommand::Feedback { name, choice, json } => {
                let request =
                    crate::build_explicit_skill_feedback_request(name, None, choice.choice())?;
                if json {
                    emit!(
                        "{}",
                        crate::run_record_skill_feedback_json_command(endpoint, request).await?
                    );
                } else {
                    emit!(
                        "{}",
                        crate::run_record_skill_feedback_command(endpoint, request).await?
                    );
                }
            }
        },
        Command::Skill { command } => {
            let legacy = match command {
                SkillCommand::Catalog { command } => Command::Skills { command },
                SkillCommand::Packages { command } => Command::SkillPackages { command },
                SkillCommand::Candidates { command } => Command::SkillCandidates { command },
                SkillCommand::LearningIntents { command } => Command::LearningIntents { command },
                SkillCommand::Lifecycle { command } => Command::SkillLifecycle { command },
                SkillCommand::Extensions => Command::Extensions,
            };
            rendered.push_str(&Box::pin(render_cli_command(endpoint, legacy)).await?);
        }
        Command::SkillPackages { command } => match command {
            SkillPackageCommand::List => {
                emit!(
                    "{}",
                    crate::run_skill_packages_list_command(endpoint).await?
                );
            }
            SkillPackageCommand::Inspect { skill_name } => {
                emit!(
                    "{}",
                    crate::run_skill_packages_inspect_command(endpoint, skill_name).await?
                );
            }
            SkillPackageCommand::View {
                skill_name,
                relative_path,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_packages_view_command(endpoint, skill_name, relative_path)
                        .await?
                );
            }
            SkillPackageCommand::Disable { skill_name, reason } => {
                emit!(
                    "{}",
                    crate::run_skill_packages_disable_command(endpoint, skill_name, reason).await?
                );
            }
            SkillPackageCommand::Enable { skill_name } => {
                emit!(
                    "{}",
                    crate::run_skill_packages_enable_command(endpoint, skill_name).await?
                );
            }
            SkillPackageCommand::Explain { skill_name } => {
                emit!(
                    "{}",
                    crate::run_skill_packages_explain_command(endpoint, skill_name).await?
                );
            }
        },
        Command::Compatibility => {
            emit!("{}", crate::run_compatibility_command(endpoint).await?);
        }
        Command::Models => {
            emit!("{}", crate::run_models_command(endpoint).await?);
        }
        Command::ProviderStatus => {
            emit!("{}", crate::run_provider_status_command(endpoint).await?);
        }
        Command::ProviderProfiles => {
            emit!("{}", crate::run_provider_profiles_command(endpoint).await?);
        }
        Command::ProviderCheck { profile_name } => {
            emit!(
                "{}",
                crate::run_provider_check_command(endpoint, profile_name).await?
            );
        }
        Command::Runtime { command } => match command {
            RuntimeCommand::List => {
                emit!("{}", crate::run_runtime_list_command(endpoint).await?);
            }
            RuntimeCommand::SourcePolicy { command } => match command {
                RuntimeSourcePolicyCommand::List => {
                    emit!(
                        "{}",
                        crate::run_runtime_source_policy_list_command(endpoint).await?
                    );
                }
            },
            RuntimeCommand::Cache { command } => match command {
                RuntimeCacheCommand::List { cache_dir } => {
                    emit!(
                        "{}",
                        crate::run_runtime_cache_list_command(endpoint, cache_dir).await?
                    );
                }
                RuntimeCacheCommand::Inspect {
                    cache_dir,
                    cache_key,
                } => {
                    emit!(
                        "{}",
                        crate::run_runtime_cache_inspect_command(endpoint, cache_dir, cache_key,)
                            .await?
                    );
                }
                RuntimeCacheCommand::Verify {
                    cache_dir,
                    cache_key,
                } => {
                    emit!(
                        "{}",
                        crate::run_runtime_cache_verify_command(endpoint, cache_dir, cache_key,)
                            .await?
                    );
                }
                RuntimeCacheCommand::Prune { cache_dir } => {
                    emit!(
                        "{}",
                        crate::run_runtime_cache_prune_command(endpoint, cache_dir).await?
                    );
                }
                RuntimeCacheCommand::Cleanup { cache_dir, apply } => {
                    emit!(
                        "{}",
                        crate::run_runtime_cache_cleanup_command(endpoint, cache_dir, apply,)
                            .await?
                    );
                }
            },
            RuntimeCommand::Bootstrap {
                runtime_kind,
                download_source,
                checksum,
                cache_dir,
            } => {
                emit!(
                    "{}",
                    crate::run_runtime_bootstrap_command(
                        endpoint,
                        runtime_kind,
                        download_source,
                        checksum,
                        cache_dir,
                    )
                    .await?
                );
            }
        },
        Command::Dependency { command } => match command {
            DependencyCommand::Inspect {
                manager,
                manifest_path_label,
                lockfile_path_label,
                dependency_root_label,
            } => emit!(
                "{}",
                crate::run_dependency_inspect_command(
                    endpoint,
                    manager,
                    manifest_path_label,
                    lockfile_path_label,
                    dependency_root_label,
                )
                .await?
            ),
            DependencyCommand::Prepare {
                manager,
                manifest_path_label,
                lockfile_path_label,
                dependency_root_label,
            } => emit!(
                "{}",
                crate::run_dependency_prepare_command(
                    endpoint,
                    manager,
                    manifest_path_label,
                    lockfile_path_label,
                    dependency_root_label,
                )
                .await?
            ),
            DependencyCommand::Review {
                proposal_id,
                decision,
            } => emit!(
                "{}",
                crate::run_dependency_review_command(endpoint, proposal_id, decision,).await?
            ),
            DependencyCommand::Run { proposal_id } => emit!(
                "{}",
                crate::run_dependency_run_command(endpoint, proposal_id).await?
            ),
        },
        Command::ExternalSourceTrust { command } => match command {
            ExternalSourceTrustCommand::List => emit!(
                "{}",
                crate::run_external_source_trust_command(endpoint).await?
            ),
            ExternalSourceTrustCommand::Upsert {
                source_kind,
                source_id,
                transport,
                allow_network_egress,
                allow_local_process,
                credential_scope,
                permission,
            } => emit!(
                "{}",
                crate::run_external_source_trust_upsert_command(
                    endpoint,
                    crate::client::ExternalSourceTrustUpsertRequest {
                        source_kind,
                        source_id,
                        transport,
                        allow_network_egress,
                        allow_local_process,
                        credential_scope,
                        permission,
                    },
                )
                .await?
            ),
        },
        Command::Readiness {
            session_id,
            prompt_text,
            skill_names,
            shell_command,
            path,
            json,
        } => {
            emit!(
                "{}",
                crate::run_readiness_command(
                    endpoint,
                    crate::client::ReadinessCommand {
                        session_id,
                        prompt_text,
                        skill_names,
                        shell_command,
                        path,
                    },
                    json,
                )
                .await?
            );
        }
        Command::SwitchModel { model } => {
            emit!(
                "{}",
                crate::run_switch_model_command(endpoint, model).await?
            );
        }
        Command::SwitchProviderProfile { profile_name } => {
            emit!(
                "{}",
                crate::run_switch_provider_profile_command(endpoint, profile_name).await?
            );
        }
        Command::GatewaySend {
            gateway_name,
            external_thread_id,
            prompt_text,
            skill_names,
        } => {
            emit!(
                "{}",
                crate::run_gateway_send_command(
                    endpoint,
                    gateway_name,
                    external_thread_id,
                    prompt_text,
                    skill_names,
                )
                .await?
            );
        }
        Command::Channel { command } => match command {
            ChannelCommand::List => {
                emit!("{}", crate::run_channel_list_command(endpoint).await?);
            }
            ChannelCommand::Enable { adapter_id } => {
                emit!(
                    "{}",
                    crate::run_channel_set_enabled_command(endpoint, adapter_id, true).await?
                );
            }
            ChannelCommand::Disable { adapter_id } => {
                emit!(
                    "{}",
                    crate::run_channel_set_enabled_command(endpoint, adapter_id, false).await?
                );
            }
            ChannelCommand::Test { adapter_id } => {
                emit!(
                    "{}",
                    crate::run_channel_test_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::TransportTest { adapter_id } => {
                emit!(
                    "{}",
                    crate::run_channel_transport_test_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::FeishuCheck { adapter_id } => {
                emit!(
                    "{}",
                    crate::run_feishu_check_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::TransportPoll {
                adapter_id,
                cursor,
                limit,
            } => {
                emit!(
                    "{}",
                    crate::run_channel_transport_poll_command(endpoint, adapter_id, cursor, limit)
                        .await?
                );
            }
            ChannelCommand::Submit {
                adapter_id,
                external_message_id,
                external_thread_id,
                external_user_id,
                text,
            } => {
                emit!(
                    "{}",
                    crate::run_channel_submit_command(
                        endpoint,
                        adapter_id,
                        external_message_id,
                        external_thread_id,
                        external_user_id,
                        text,
                    )
                    .await?
                );
            }
            ChannelCommand::Bindings { adapter_id } => {
                emit!(
                    "{}",
                    crate::run_channel_bindings_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::Approve {
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                session_id,
                reason,
                operator,
            } => {
                emit!(
                    "{}",
                    crate::run_channel_approve_command(
                        endpoint,
                        adapter_id,
                        external_user_id,
                        external_thread_id,
                        workspace_id,
                        session_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Reject {
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                reason,
                operator,
            } => {
                emit!(
                    "{}",
                    crate::run_channel_reject_command(
                        endpoint,
                        adapter_id,
                        external_user_id,
                        external_thread_id,
                        workspace_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Reset { command } => match command {
                ChannelResetCommand::Identity {
                    binding_id,
                    reason,
                    operator,
                } => {
                    emit!(
                        "{}",
                        crate::run_channel_reset_command(
                            endpoint,
                            "identity".to_owned(),
                            binding_id,
                            reason,
                            operator,
                        )
                        .await?
                    );
                }
                ChannelResetCommand::Thread {
                    binding_id,
                    reason,
                    operator,
                } => {
                    emit!(
                        "{}",
                        crate::run_channel_reset_command(
                            endpoint,
                            "thread".to_owned(),
                            binding_id,
                            reason,
                            operator,
                        )
                        .await?
                    );
                }
            },
            ChannelCommand::Rebind {
                thread_binding_id,
                session_id,
                workspace_id,
                reason,
                operator,
            } => {
                emit!(
                    "{}",
                    crate::run_channel_rebind_command(
                        endpoint,
                        thread_binding_id,
                        session_id,
                        workspace_id,
                        reason,
                        operator,
                    )
                    .await?
                );
            }
            ChannelCommand::Decisions { adapter_id, limit } => {
                emit!(
                    "{}",
                    crate::run_channel_decisions_command(endpoint, adapter_id, limit).await?
                );
            }
            ChannelCommand::IngressDiagnostics { adapter_id, limit } => {
                emit!(
                    "{}",
                    crate::run_channel_ingress_diagnostics_command(endpoint, adapter_id, limit)
                        .await?
                );
            }
            ChannelCommand::Threads { adapter_id } => {
                emit!(
                    "{}",
                    crate::run_channel_threads_command(endpoint, adapter_id).await?
                );
            }
            ChannelCommand::Delivery { limit } => {
                emit!(
                    "{}",
                    crate::run_channel_delivery_command(endpoint, limit).await?
                );
            }
            ChannelCommand::DeliveryTick { limit } => {
                emit!(
                    "{}",
                    crate::run_channel_delivery_tick_command(endpoint, limit).await?
                );
            }
            ChannelCommand::PairingList { adapter_id, limit } => emit!(
                "{}",
                crate::run_channel_pairing_list_command(endpoint, adapter_id, limit).await?
            ),
            ChannelCommand::PairingSubmit {
                adapter_id,
                external_user_id,
                external_thread_id,
                code,
                action,
            } => emit!(
                "{}",
                crate::run_channel_pairing_submit_command(
                    endpoint,
                    adapter_id,
                    external_user_id,
                    external_thread_id,
                    code,
                    action
                )
                .await?
            ),
            ChannelCommand::BindingStatus {
                adapter_id,
                external_user_id,
                external_thread_id,
            } => emit!(
                "{}",
                crate::run_channel_binding_status_command(
                    endpoint,
                    adapter_id,
                    external_user_id,
                    external_thread_id
                )
                .await?
            ),
            ChannelCommand::TraceInspect { channel_trace_id } => emit!(
                "{}",
                crate::run_channel_trace_inspect_command(endpoint, channel_trace_id).await?
            ),
            ChannelCommand::TraceList { limit } => emit!(
                "{}",
                crate::run_channel_trace_list_command(endpoint, limit).await?
            ),
            ChannelCommand::TransportDeliveryTick { adapter_id, limit } => {
                emit!(
                    "{}",
                    crate::run_channel_transport_delivery_tick_command(endpoint, adapter_id, limit)
                        .await?
                );
            }
            ChannelCommand::GatewaySend {
                gateway_name,
                external_thread_id,
                prompt_text,
                skill_names,
            } => {
                rendered.push_str(
                    &Box::pin(render_cli_command(
                        endpoint,
                        Command::GatewaySend {
                            gateway_name,
                            external_thread_id,
                            prompt_text,
                            skill_names,
                        },
                    ))
                    .await?,
                );
            }
        },
        Command::Scheduler { command } => match command {
            SchedulerCommand::Status { json } => {
                emit!(
                    "{}",
                    crate::run_scheduler_status_command(endpoint, json).await?
                );
            }
            SchedulerCommand::Queue {
                kind,
                state,
                limit,
                json,
            } => {
                emit!(
                    "{}",
                    crate::run_scheduler_queue_command(
                        endpoint,
                        crate::client::SchedulerQueueQuery {
                            kind,
                            execution_state: state,
                            limit,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Inspect { kind, id, json } => {
                emit!(
                    "{}",
                    crate::run_scheduler_inspect_command(
                        endpoint,
                        crate::client::SchedulerWorkRef { kind, work_id: id },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Retry {
                kind,
                id,
                expected_state,
                expected_updated_at,
                reason,
                json,
            } => {
                emit!(
                    "{}",
                    crate::run_scheduler_retry_command(
                        endpoint,
                        crate::client::SchedulerMutationRequest {
                            work: crate::client::SchedulerWorkRef { kind, work_id: id },
                            expected_state,
                            expected_updated_at,
                            operator_reason: reason,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::Cancel {
                kind,
                id,
                expected_state,
                expected_updated_at,
                reason,
                json,
            } => {
                emit!(
                    "{}",
                    crate::run_scheduler_cancel_command(
                        endpoint,
                        crate::client::SchedulerMutationRequest {
                            work: crate::client::SchedulerWorkRef { kind, work_id: id },
                            expected_state,
                            expected_updated_at,
                            operator_reason: reason,
                        },
                        json,
                    )
                    .await?
                );
            }
            SchedulerCommand::RecoverStale { command } => match command {
                SchedulerRecoverStaleCommand::Preview { kind, limit, json } => {
                    emit!(
                        "{}",
                        crate::run_scheduler_recover_stale_preview_command(
                            endpoint, kind, limit, json,
                        )
                        .await?
                    );
                }
                SchedulerRecoverStaleCommand::Apply {
                    preview_token,
                    reason,
                    json,
                } => {
                    emit!(
                        "{}",
                        crate::run_scheduler_recover_stale_apply_command(
                            endpoint,
                            preview_token,
                            reason,
                            json,
                        )
                        .await?
                    );
                }
            },
        },
        Command::Knowledge { command } => match command {
            KnowledgeCommand::List { json } => {
                emit!(
                    "{}",
                    crate::run_knowledge_list_command(endpoint, json).await?
                );
            }
            KnowledgeCommand::Inspect { backend_id, json } => {
                emit!(
                    "{}",
                    crate::run_knowledge_inspect_command(endpoint, backend_id, json).await?
                );
            }
            KnowledgeCommand::Check { backend_id, json } => {
                emit!(
                    "{}",
                    crate::run_knowledge_check_command(endpoint, backend_id, json).await?
                );
            }
            KnowledgeCommand::Search {
                query,
                backend_ids,
                json,
            } => {
                emit!(
                    "{}",
                    crate::run_knowledge_search_command(
                        endpoint,
                        crate::client::KnowledgeSearchCommand {
                            query_text: query,
                            backend_ids,
                            source_ids: Vec::new(),
                            metadata_filter: std::collections::BTreeMap::new(),
                            top_k: 8,
                            token_budget: 2_048,
                            timeout_ms: 2_000,
                        },
                        json,
                    )
                    .await?
                );
            }
        },
        Command::Stewardship { command } => match command {
            StewardshipCommand::Goal { command } => match command {
                StewardshipGoalCommand::Create {
                    title,
                    success_criteria,
                    scope,
                } => {
                    emit!(
                        "{}",
                        crate::run_stewardship_goal_create_command(
                            endpoint,
                            title,
                            success_criteria,
                            scope,
                        )
                        .await?
                    );
                }
                StewardshipGoalCommand::List { state, limit } => {
                    emit!(
                        "{}",
                        crate::run_stewardship_goal_list_command(endpoint, state, limit).await?
                    );
                }
                StewardshipGoalCommand::Inspect { goal_id } => {
                    emit!(
                        "{}",
                        crate::run_stewardship_goal_inspect_command(endpoint, goal_id).await?
                    );
                }
                StewardshipGoalCommand::Close { goal_id, reason } => {
                    emit!(
                        "{}",
                        crate::run_stewardship_goal_close_command(endpoint, goal_id, reason,)
                            .await?
                    );
                }
            },
            StewardshipCommand::FollowUp { command } => match command {
                FollowUpCommand::Create {
                    goal_id,
                    session_id,
                    action_summary,
                } => {
                    emit!(
                        "{}",
                        crate::run_follow_up_create_command(
                            endpoint,
                            goal_id,
                            session_id,
                            action_summary,
                        )
                        .await?
                    );
                }
                FollowUpCommand::List { goal_id, limit } => {
                    emit!(
                        "{}",
                        crate::run_follow_up_list_command(endpoint, goal_id, limit).await?
                    );
                }
                FollowUpCommand::Inspect { follow_up_id } => {
                    emit!(
                        "{}",
                        crate::run_follow_up_inspect_command(endpoint, follow_up_id).await?
                    );
                }
                FollowUpCommand::Cancel {
                    follow_up_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_follow_up_cancel_command(endpoint, follow_up_id, reason,)
                            .await?
                    );
                }
                FollowUpCommand::Explain { follow_up_id } => {
                    emit!(
                        "{}",
                        crate::run_follow_up_explain_command(endpoint, follow_up_id).await?
                    );
                }
                FollowUpCommand::DraftResume {
                    follow_up_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_follow_up_draft_resume_command(endpoint, follow_up_id, reason,)
                            .await?
                    );
                }
            },
            StewardshipCommand::Trigger { command } => match command {
                TriggerCommand::CreateTime {
                    goal_id,
                    follow_up_id,
                    due_at_rfc3339,
                } => {
                    emit!(
                        "{}",
                        crate::run_trigger_create_time_command(
                            endpoint,
                            goal_id,
                            follow_up_id,
                            due_at_rfc3339,
                        )
                        .await?
                    );
                }
                TriggerCommand::List { goal_id, limit } => {
                    emit!(
                        "{}",
                        crate::run_trigger_list_command(endpoint, goal_id, limit).await?
                    );
                }
                TriggerCommand::Tick { limit } => {
                    emit!(
                        "{}",
                        crate::run_trigger_tick_command(endpoint, limit).await?
                    );
                }
                TriggerCommand::Resume {
                    follow_up_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_trigger_resume_command(endpoint, follow_up_id, reason).await?
                    );
                }
            },
            StewardshipCommand::Schedule { command } => match command {
                ScheduleCommand::Preview {
                    schedule_intent_id,
                    now,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_preview_command(endpoint, schedule_intent_id, now,)
                            .await?
                    );
                }
                ScheduleCommand::Inspect { schedule_intent_id } => {
                    emit!(
                        "{}",
                        crate::run_schedule_intent_inspect_command(endpoint, schedule_intent_id,)
                            .await?
                    );
                }
                ScheduleCommand::List {
                    workspace,
                    state,
                    limit,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_intent_list_command(endpoint, workspace, state, limit,)
                            .await?
                    );
                }
                ScheduleCommand::Upcoming {
                    workspace,
                    now,
                    limit,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_upcoming_command(endpoint, workspace, now, limit,)
                            .await?
                    );
                }
                ScheduleCommand::Approve {
                    schedule_intent_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_approve_command(endpoint, schedule_intent_id, reason,)
                            .await?
                    );
                }
                ScheduleCommand::Reject {
                    schedule_intent_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_reject_command(endpoint, schedule_intent_id, reason,)
                            .await?
                    );
                }
                ScheduleCommand::Activate {
                    schedule_intent_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_activate_command(endpoint, schedule_intent_id, reason,)
                            .await?
                    );
                }
                ScheduleCommand::Pause {
                    watch_trigger_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_pause_command(endpoint, watch_trigger_id, reason,)
                            .await?
                    );
                }
                ScheduleCommand::Resume {
                    watch_trigger_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_resume_command(endpoint, watch_trigger_id, reason,)
                            .await?
                    );
                }
                ScheduleCommand::Cancel {
                    watch_trigger_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_schedule_cancel_command(endpoint, watch_trigger_id, reason,)
                            .await?
                    );
                }
            },
            StewardshipCommand::ScheduledAutomation { command } => match command {
                ScheduledAutomationCommand::Tick {
                    workspace_id,
                    limit,
                } => {
                    emit!(
                        "{}",
                        crate::run_scheduled_automation_tick_command(
                            endpoint,
                            workspace_id,
                            limit,
                        )
                        .await?
                    );
                }
                ScheduledAutomationCommand::List { goal_id, limit } => {
                    emit!(
                        "{}",
                        crate::run_scheduled_automation_list_command(endpoint, goal_id, limit,)
                            .await?
                    );
                }
            },
            StewardshipCommand::Memory { command } => match command {
                MemoryCommand::List { goal_id, limit } => {
                    emit!(
                        "{}",
                        crate::run_goal_memory_list_command(endpoint, goal_id, limit).await?
                    );
                }
            },
        },
        Command::MemoryEvidence {
            workspace_id,
            goal_id,
            session_id,
            scope,
            limit,
        } => {
            emit!(
                "{}",
                crate::run_memory_evidence_list_command(
                    endpoint,
                    workspace_id,
                    goal_id,
                    session_id,
                    scope,
                    limit,
                )
                .await?
            );
        }
        Command::Memory { command } => match command {
            OperatorMemoryCommand::Recall {
                workspace_id,
                session_id,
                query,
                scopes,
                limit,
                min_score,
                char_budget,
                verbose_breakdown,
            } => {
                emit!(
                    "{}",
                    crate::run_memory_recall_command_with_options(
                        endpoint,
                        workspace_id,
                        session_id,
                        query,
                        scopes,
                        limit,
                        min_score,
                        char_budget,
                        verbose_breakdown,
                    )
                    .await?
                );
            }
            OperatorMemoryCommand::Importance { command } => match command {
                MemoryImportanceCommand::List {
                    workspace_id,
                    review_state,
                    limit,
                } => {
                    emit!(
                        "{}",
                        crate::run_memory_importance_list_command(
                            endpoint,
                            workspace_id,
                            review_state,
                            limit,
                        )
                        .await?
                    );
                }
                MemoryImportanceCommand::Commit {
                    workspace_id,
                    memory_id,
                    operator_note,
                } => {
                    emit!(
                        "{}",
                        crate::run_memory_importance_commit_command(
                            endpoint,
                            workspace_id,
                            memory_id,
                            operator_note,
                        )
                        .await?
                    );
                }
                MemoryImportanceCommand::Override {
                    workspace_id,
                    memory_id,
                    tag,
                    operator_note,
                } => {
                    emit!(
                        "{}",
                        crate::run_memory_importance_override_command(
                            endpoint,
                            workspace_id,
                            memory_id,
                            tag,
                            operator_note,
                        )
                        .await?
                    );
                }
            },
            OperatorMemoryCommand::Quality { workspace_id } => {
                emit!(
                    "{}",
                    crate::run_memory_quality_command(endpoint, workspace_id).await?
                );
            }
        },
        Command::Autonomy { command } => match command {
            AutonomyCommand::Level { command } => match command {
                AutonomyLevelCommand::Set {
                    workspace_id,
                    level,
                } => {
                    emit!(
                        "{}",
                        crate::run_autonomy_level_set_command(endpoint, workspace_id, level)
                            .await?
                    );
                }
                AutonomyLevelCommand::Get { workspace_id } => {
                    emit!(
                        "{}",
                        crate::run_autonomy_level_get_command(endpoint, workspace_id).await?
                    );
                }
            },
            AutonomyCommand::Delegation { command } => match command {
                DelegationCommand::Grant {
                    workspace_id,
                    goal_id,
                    level,
                    actions,
                    tools,
                    channels,
                    expires_at,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_delegation_grant_command(
                            endpoint,
                            crate::client::GrantDelegationScopeCommand {
                                workspace_id,
                                goal_id,
                                autonomy_level: level,
                                allowed_actions: actions,
                                allowed_tools: tools,
                                allowed_channels: channels,
                                starts_at: String::new(),
                                expires_at,
                                grant_reason: reason,
                            },
                        )
                        .await?
                    );
                }
                DelegationCommand::List {
                    workspace_id,
                    state,
                    limit,
                } => {
                    emit!(
                        "{}",
                        crate::run_delegation_list_command(endpoint, workspace_id, state, limit)
                            .await?
                    );
                }
                DelegationCommand::Revoke {
                    delegation_scope_id,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_delegation_revoke_command(endpoint, delegation_scope_id, reason)
                            .await?
                    );
                }
            },
            AutonomyCommand::Decide {
                workspace_id,
                action_kind,
                goal_id,
                session_id,
                channel_adapter_id,
                tool_name,
                reason,
            } => {
                emit!(
                    "{}",
                    crate::run_autonomy_decide_command(
                        endpoint,
                        crate::client::DecideAutonomyCommand {
                            workspace_id,
                            action_kind,
                            goal_id,
                            session_id,
                            channel_adapter_id,
                            tool_name,
                            reason,
                        },
                    )
                    .await?
                );
            }
            AutonomyCommand::Audit { command } => match command {
                AutonomyAuditCommand::List {
                    workspace_id,
                    limit,
                } => {
                    emit!(
                        "{}",
                        crate::run_autonomy_audit_list_command(endpoint, workspace_id, limit)
                            .await?
                    );
                }
            },
        },
        Command::Diagnostics { command } => match command {
            DiagnosticsCommand::Aggregate {
                session_id,
                goal_id,
                channel_adapter_id,
                limit,
            } => {
                emit!(
                    "{}",
                    crate::run_aggregated_diagnostics_command(
                        endpoint,
                        session_id,
                        goal_id,
                        channel_adapter_id,
                        limit,
                    )
                    .await?
                );
            }
            DiagnosticsCommand::ReductionMetrics {
                workspace_id,
                window_start_unix_secs,
                window_end_unix_secs,
            } => {
                emit!(
                    "{}",
                    crate::run_reduction_metrics_command(
                        endpoint,
                        workspace_id,
                        window_start_unix_secs,
                        window_end_unix_secs,
                    )
                    .await?
                );
            }
            DiagnosticsCommand::CanaryPromotion { command } => match command {
                CanaryPromotionCommand::Record {
                    workspace_id,
                    baseline_policy_digest,
                    canary_policy_digest,
                    baseline_policy_source,
                    canary_policy_source,
                    provider,
                    model,
                    effective_max_context_units,
                    invocation_kind,
                    sample_schema_revision,
                    baseline_window_start_unix_secs,
                    baseline_window_end_unix_secs,
                    canary_window_start_unix_secs,
                    canary_window_end_unix_secs,
                    rollback_owner,
                    operator_note,
                    intent,
                } => {
                    let baseline_key = crate::client::ReductionMetricsRollupKeySnapshot {
                        workspace_id: workspace_id.clone(),
                        policy_digest: baseline_policy_digest,
                        policy_source: baseline_policy_source,
                        provider: provider.clone(),
                        model: model.clone(),
                        effective_max_context_units,
                        invocation_kind: invocation_kind.clone(),
                        sample_schema_revision,
                    };
                    let canary_key = crate::client::ReductionMetricsRollupKeySnapshot {
                        workspace_id: workspace_id.clone(),
                        policy_digest: canary_policy_digest,
                        policy_source: canary_policy_source,
                        provider,
                        model,
                        effective_max_context_units,
                        invocation_kind,
                        sample_schema_revision,
                    };
                    emit!(
                        "{}",
                        crate::run_canary_promotion_record_command(
                            endpoint,
                            crate::client::RecordCanaryPromotionAssessmentInput {
                                workspace_id,
                                baseline_key,
                                canary_key,
                                baseline_window_start_unix_secs,
                                baseline_window_end_unix_secs,
                                canary_window_start_unix_secs,
                                canary_window_end_unix_secs,
                                rollback_owner,
                                operator_note,
                                intent,
                            },
                        )
                        .await?
                    );
                }
                CanaryPromotionCommand::Get { record_id } => {
                    emit!(
                        "{}",
                        crate::run_canary_promotion_get_command(endpoint, record_id).await?
                    );
                }
                CanaryPromotionCommand::List {
                    workspace_id,
                    limit,
                } => {
                    emit!(
                        "{}",
                        crate::run_canary_promotion_list_command(endpoint, workspace_id, limit,)
                            .await?
                    );
                }
            },
        },
        Command::Tasks { json } => {
            if json {
                emit!("{}", crate::run_tasks_json_command(endpoint).await?);
            } else {
                emit!("{}", crate::run_tasks_command(endpoint).await?);
            }
        }
        Command::TaskGraph { command } => match command {
            TaskGraphCommand::List { limit } => {
                emit!(
                    "{}",
                    crate::run_task_graph_list_command(endpoint, limit).await?
                );
            }
            TaskGraphCommand::Inspect { task_id } => {
                emit!(
                    "{}",
                    crate::run_task_graph_inspect_command(endpoint, task_id).await?
                );
            }
            TaskGraphCommand::Plan { command } => match command {
                TaskGraphPlanCommand::Create {
                    parent_task_id,
                    goal,
                    toolsets,
                    sandbox_capabilities,
                    budget_cap_units,
                    approval_posture,
                    reason,
                } => {
                    emit!(
                        "{}",
                        crate::run_task_graph_plan_create_command(
                            endpoint,
                            crate::client::CreateDelegatedTaskPlanCommand {
                                parent_task_id,
                                goal,
                                requested_toolsets: toolsets,
                                requested_sandbox_capabilities: sandbox_capabilities,
                                requested_budget_cap_units: budget_cap_units,
                                requested_approval_posture: approval_posture,
                                operator_reason: reason,
                            },
                        )
                        .await?
                    );
                }
                TaskGraphPlanCommand::Approve { plan_id, reason } => {
                    emit!(
                        "{}",
                        crate::run_task_graph_plan_review_command(
                            endpoint,
                            plan_id,
                            "APPROVED".to_owned(),
                            reason,
                        )
                        .await?
                    );
                }
                TaskGraphPlanCommand::Reject { plan_id, reason } => {
                    emit!(
                        "{}",
                        crate::run_task_graph_plan_review_command(
                            endpoint,
                            plan_id,
                            "REJECTED".to_owned(),
                            reason,
                        )
                        .await?
                    );
                }
            },
            TaskGraphCommand::CancelChild {
                child_task_id,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_task_graph_cancel_child_command(endpoint, child_task_id, note,)
                        .await?
                );
            }
            TaskGraphCommand::Cancel { root_task_id, note } => {
                emit!(
                    "{}",
                    crate::run_task_graph_cancel_command(endpoint, root_task_id, note).await?
                );
            }
            TaskGraphCommand::ResumeParent {
                parent_task_id,
                reason,
            } => {
                emit!(
                    "{}",
                    crate::run_task_graph_resume_parent_command(endpoint, parent_task_id, reason,)
                        .await?
                );
            }
        },
        Command::InspectSession {
            session_id,
            after_sequence_no,
            limit,
            json,
        } => {
            if json {
                emit!(
                    "{}",
                    crate::run_inspect_session_json_command(
                        endpoint,
                        session_id,
                        after_sequence_no,
                        limit,
                    )
                    .await?
                );
            } else {
                emit!(
                    "{}",
                    crate::run_inspect_session_command(
                        endpoint,
                        session_id,
                        after_sequence_no,
                        limit,
                    )
                    .await?
                );
            }
        }
        Command::Task(args) => match (args.command, args.legacy_task_id) {
            (Some(TaskCommand::Get { task_id }), None) | (None, Some(task_id)) => {
                emit!("{}", crate::run_task_command(endpoint, task_id).await?);
            }
            (Some(command), None) => {
                let legacy = match command {
                    TaskCommand::List { json } => Command::Tasks { json },
                    TaskCommand::Inspect {
                        task_id,
                        after_sequence_no,
                        limit,
                        json,
                    } => Command::InspectTask {
                        task_id,
                        after_sequence_no,
                        limit,
                        json,
                    },
                    TaskCommand::Cancel { task_id, note } => Command::CancelTask { task_id, note },
                    TaskCommand::Watch { task_id, limit } => Command::WatchTask { task_id, limit },
                    TaskCommand::Graph { command } => Command::TaskGraph { command },
                    TaskCommand::Get { .. } => unreachable!("task get handled above"),
                };
                rendered.push_str(&Box::pin(render_cli_command(endpoint, legacy)).await?);
            }
            _ => anyhow::bail!("task requires one canonical action or a legacy task id"),
        },
        Command::InspectTask {
            task_id,
            after_sequence_no,
            limit,
            json,
        } => {
            if json {
                emit!(
                    "{}",
                    crate::run_inspect_task_json_command(
                        endpoint,
                        task_id,
                        after_sequence_no,
                        limit,
                    )
                    .await?
                );
            } else {
                emit!(
                    "{}",
                    crate::run_inspect_task_command(endpoint, task_id, after_sequence_no, limit)
                        .await?
                );
            }
        }
        Command::CancelTask { task_id, note } => {
            emit!(
                "{}",
                crate::run_cancel_task_command(endpoint, task_id, note).await?
            );
        }
        Command::Transcript { session_id, json } => {
            if json {
                emit!(
                    "{}",
                    crate::run_transcript_json_command(endpoint, session_id).await?
                );
            } else {
                emit!(
                    "{}",
                    crate::run_transcript_command(endpoint, session_id).await?
                );
            }
        }
        Command::InterruptSession { session_id } => {
            emit!(
                "{}",
                crate::run_interrupt_session_command(endpoint, session_id).await?
            );
        }
        Command::ResumeSession { session_id } => {
            emit!(
                "{}",
                crate::run_resume_session_command(endpoint, session_id).await?
            );
        }
        Command::RememberedApprovals => {
            emit!(
                "{}",
                crate::run_remembered_approvals_command(endpoint).await?
            );
        }
        Command::RevokeRememberedApproval {
            remembered_approval_id,
        } => {
            emit!(
                "{}",
                crate::run_revoke_remembered_approval_command(endpoint, remembered_approval_id,)
                    .await?
            );
        }
        Command::Profile { command } => match command {
            ProfileCommand::List { state, limit } => {
                emit!(
                    "{}",
                    crate::run_profile_list_command(endpoint, state, limit as usize).await?
                );
            }
            ProfileCommand::Get { profile_fact_id } => {
                emit!(
                    "{}",
                    crate::run_profile_get_command(endpoint, profile_fact_id).await?
                );
            }
            ProfileCommand::Explain { profile_fact_id } => {
                emit!(
                    "{}",
                    crate::run_profile_explain_command(endpoint, profile_fact_id).await?
                );
            }
            ProfileCommand::Disable {
                profile_fact_id,
                reason,
            } => {
                emit!(
                    "{}",
                    crate::run_profile_disable_command(endpoint, profile_fact_id, reason).await?
                );
            }
            ProfileCommand::Reset => {
                emit!("{}", crate::run_profile_reset_command(endpoint).await?);
            }
        },
        Command::SkillCandidates { command } => match command {
            SkillCandidateCommand::List { state, limit } => {
                emit!(
                    "{}",
                    crate::run_skill_candidate_list_command(endpoint, state, limit as usize,)
                        .await?
                );
            }
            SkillCandidateCommand::Inspect { skill_candidate_id } => {
                emit!(
                    "{}",
                    crate::run_skill_candidate_get_command(endpoint, skill_candidate_id).await?
                );
            }
            SkillCandidateCommand::Accept {
                skill_candidate_id,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "ACCEPTED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
            SkillCandidateCommand::Reject {
                skill_candidate_id,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "REJECTED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
            SkillCandidateCommand::Archive {
                skill_candidate_id,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_candidate_review_command(
                        endpoint,
                        skill_candidate_id,
                        "ARCHIVED".to_owned(),
                        note,
                    )
                    .await?
                );
            }
        },
        Command::LearningIntents { command } => match command {
            LearningIntentCommand::List { state, limit } => {
                emit!(
                    "{}",
                    crate::run_learning_intent_list_command(endpoint, state, limit as usize)
                        .await?
                );
            }
            LearningIntentCommand::Approve {
                learning_intent_id,
                reviewed_by,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_learning_intent_review_command(
                        endpoint,
                        learning_intent_id,
                        "APPROVED".to_owned(),
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            LearningIntentCommand::Reject {
                learning_intent_id,
                reviewed_by,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_learning_intent_review_command(
                        endpoint,
                        learning_intent_id,
                        "REJECTED".to_owned(),
                        reviewed_by,
                        note,
                    )
                    .await?
                );
            }
            LearningIntentCommand::Route {
                learning_intent_id,
                operator_id,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_learning_intent_route_command(
                        endpoint,
                        learning_intent_id,
                        operator_id,
                        note,
                    )
                    .await?
                );
            }
        },
        Command::SkillLifecycle { command } => match command {
            SkillLifecycleCommand::Import {
                skill_candidate_id,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_lifecycle_import_command(endpoint, skill_candidate_id, note,)
                        .await?
                );
            }
            SkillLifecycleCommand::ImportPackage { skill_name, note } => {
                emit!(
                    "{}",
                    crate::run_skill_lifecycle_import_package_command(endpoint, skill_name, note,)
                        .await?
                );
            }
            SkillLifecycleCommand::ExportPackage {
                skill_registry_entry_id,
                target,
                overwrite,
                note,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_lifecycle_export_package_command(
                        endpoint,
                        skill_registry_entry_id,
                        target,
                        overwrite,
                        note,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::List { state, limit } => {
                emit!(
                    "{}",
                    crate::run_skill_lifecycle_list_command(endpoint, state, limit as usize,)
                        .await?
                );
            }
            SkillLifecycleCommand::Activate {
                skill_registry_entry_id,
                skill_version_id,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_lifecycle_activate_command(
                        endpoint,
                        skill_registry_entry_id,
                        skill_version_id,
                    )
                    .await?
                );
            }
            SkillLifecycleCommand::Disable {
                skill_registry_entry_id,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_lifecycle_disable_command(endpoint, skill_registry_entry_id,)
                        .await?
                );
            }
            SkillLifecycleCommand::Retire {
                skill_registry_entry_id,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_lifecycle_retire_command(endpoint, skill_registry_entry_id,)
                        .await?
                );
            }
            SkillLifecycleCommand::Rollback {
                skill_registry_entry_id,
                target_skill_version_id,
            } => {
                emit!(
                    "{}",
                    crate::run_skill_lifecycle_rollback_command(
                        endpoint,
                        skill_registry_entry_id,
                        target_skill_version_id,
                    )
                    .await?
                );
            }
        },
        Command::WatchEvents {
            session_id,
            after_sequence_no,
            replay_limit,
            limit,
        } => {
            emit!(
                "{}",
                crate::run_watch_events_command(
                    endpoint,
                    session_id,
                    after_sequence_no,
                    replay_limit,
                    limit,
                )
                .await?
            );
        }
        Command::WatchTask { task_id, limit } => {
            emit!(
                "{}",
                crate::run_watch_task_command(endpoint, task_id, limit).await?
            );
        }
    }

    Ok(rendered)
}
