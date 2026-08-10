use clap::error::ErrorKind;

use crate::args::*;

use super::{CommandMigration, DeprecationNotice, COMMAND_MIGRATIONS};

#[derive(Debug)]
pub struct NormalizedCommand {
    pub command: CanonicalCommand,
    pub migration: Option<&'static CommandMigration>,
    pub notice: Option<DeprecationNotice>,
}

fn canonical(command: CanonicalCommand) -> Result<NormalizedCommand, clap::Error> {
    Ok(NormalizedCommand {
        command,
        migration: None,
        notice: None,
    })
}

fn legacy(
    historical_variant: &'static str,
    command: CanonicalCommand,
) -> Result<NormalizedCommand, clap::Error> {
    let migration = COMMAND_MIGRATIONS
        .iter()
        .find(|row| row.historical_variant == historical_variant)
        .expect("historical command must have a frozen migration row");
    Ok(NormalizedCommand {
        command,
        migration: Some(migration),
        notice: DeprecationNotice::from_migration(migration),
    })
}

pub fn normalize(command: Command) -> Result<NormalizedCommand, clap::Error> {
    match command {
        Command::Completions { shell } => canonical(CanonicalCommand::Completions(shell)),
        Command::Call { method, params } => {
            canonical(CanonicalCommand::Call(CallArgs { method, params }))
        }
        Command::Chat {
            session_id,
            skill_names,
            event_mode,
            message,
            positional_message,
            plain,
            ui: _,
        } => canonical(CanonicalCommand::Chat(ChatArgs {
            session_id,
            skill_names,
            event_mode,
            message,
            positional_message,
            plain,
        })),
        Command::Ask(args) => canonical(CanonicalCommand::Ask(args)),
        Command::Session { command } => canonical(CanonicalCommand::Session(command)),
        Command::Task(args) => match (args.command, args.legacy_task_id) {
            (Some(command), None) => canonical(CanonicalCommand::Task(command)),
            (None, Some(task_id)) => {
                legacy("Task", CanonicalCommand::Task(TaskCommand::Get { task_id }))
            }
            _ => Err(clap::Error::raw(
                ErrorKind::MissingSubcommand,
                "task requires one canonical action or a legacy task id",
            )),
        },
        Command::Skill { command } => canonical(CanonicalCommand::Skill(command)),
        Command::Mcp { command } => canonical(CanonicalCommand::Mcp(command)),
        Command::Channel { command } => canonical(CanonicalCommand::Channel(command)),
        Command::Knowledge { command } => canonical(CanonicalCommand::Knowledge(command)),
        Command::Scheduler { command } => canonical(CanonicalCommand::Scheduler(command)),
        Command::Ops { command } => canonical(CanonicalCommand::Ops(command)),
        Command::Config { command } => canonical(CanonicalCommand::Config(command)),

        Command::Status { json } => {
            legacy("Status", CanonicalCommand::Ops(OpsCommand::Status { json }))
        }
        Command::Doctor {
            json,
            continue_on_failure,
        } => legacy(
            "Doctor",
            CanonicalCommand::Ops(OpsCommand::Doctor {
                json,
                continue_on_failure,
            }),
        ),
        Command::StartSession => legacy(
            "StartSession",
            CanonicalCommand::Session(SessionCommand::Create),
        ),
        Command::Prompt {
            session_id,
            prompt_text,
            skill_names,
            stream,
            stream_limit,
        } => legacy(
            "Prompt",
            CanonicalCommand::Ask(AskArgs {
                session_id: Some(session_id),
                message: None,
                positional_message: Some(prompt_text),
                each_line: false,
                skill_names,
                stream,
                stream_limit,
            }),
        ),
        Command::Approve {
            approval_request_id,
            note,
            remember,
        } => legacy(
            "Approve",
            CanonicalCommand::Ops(OpsCommand::Approval {
                command: ApprovalCommand::Approve {
                    approval_request_id,
                    note,
                    remember,
                },
            }),
        ),
        Command::Deny {
            approval_request_id,
            note,
        } => legacy(
            "Deny",
            CanonicalCommand::Ops(OpsCommand::Approval {
                command: ApprovalCommand::Deny {
                    approval_request_id,
                    note,
                },
            }),
        ),
        Command::Extensions => legacy(
            "Extensions",
            CanonicalCommand::Skill(SkillCommand::Extensions),
        ),
        Command::Registry { command } => legacy(
            "Registry",
            CanonicalCommand::Mcp(McpCommand::Registry { command }),
        ),
        Command::ExecutableSource { command } => legacy(
            "ExecutableSource",
            CanonicalCommand::Mcp(McpCommand::ExecutableSource { command }),
        ),
        Command::SkillPackages { command } => legacy(
            "SkillPackages",
            CanonicalCommand::Skill(SkillCommand::Packages { command }),
        ),
        Command::Skills { command } => legacy(
            "Skills",
            CanonicalCommand::Skill(SkillCommand::Catalog { command }),
        ),
        Command::SessionSkills { command } => legacy(
            "SessionSkills",
            CanonicalCommand::Session(SessionCommand::Skills { command }),
        ),
        Command::Compatibility => legacy(
            "Compatibility",
            CanonicalCommand::Ops(OpsCommand::Compatibility),
        ),
        Command::Models => legacy("Models", CanonicalCommand::Config(ConfigCommand::Models)),
        Command::ProviderStatus => legacy(
            "ProviderStatus",
            CanonicalCommand::Config(ConfigCommand::Provider {
                command: ProviderCommand::Status,
            }),
        ),
        Command::ProviderProfiles => legacy(
            "ProviderProfiles",
            CanonicalCommand::Config(ConfigCommand::Provider {
                command: ProviderCommand::Profiles,
            }),
        ),
        Command::ProviderCheck { profile_name } => legacy(
            "ProviderCheck",
            CanonicalCommand::Config(ConfigCommand::Provider {
                command: ProviderCommand::Check { profile_name },
            }),
        ),
        Command::Runtime { command } => legacy(
            "Runtime",
            CanonicalCommand::Config(ConfigCommand::Runtime { command }),
        ),
        Command::Dependency { command } => legacy(
            "Dependency",
            CanonicalCommand::Config(ConfigCommand::Dependency { command }),
        ),
        Command::ExternalSourceTrust { command } => legacy(
            "ExternalSourceTrust",
            CanonicalCommand::Config(ConfigCommand::ExternalSourceTrust { command }),
        ),
        Command::Readiness {
            session_id,
            prompt_text,
            skill_names,
            shell_command,
            path,
            json,
        } => legacy(
            "Readiness",
            CanonicalCommand::Ops(OpsCommand::Readiness {
                session_id,
                prompt_text,
                skill_names,
                shell_command,
                path,
                json,
            }),
        ),
        Command::SwitchModel { model } => legacy(
            "SwitchModel",
            CanonicalCommand::Config(ConfigCommand::Model {
                command: ConfigModelCommand::Switch { model },
            }),
        ),
        Command::SwitchProviderProfile { profile_name } => legacy(
            "SwitchProviderProfile",
            CanonicalCommand::Config(ConfigCommand::Provider {
                command: ProviderCommand::SwitchProfile { profile_name },
            }),
        ),
        Command::GatewaySend {
            gateway_name,
            external_thread_id,
            prompt_text,
            skill_names,
        } => legacy(
            "GatewaySend",
            CanonicalCommand::Channel(ChannelCommand::GatewaySend {
                gateway_name,
                external_thread_id,
                prompt_text,
                skill_names,
            }),
        ),
        Command::Stewardship { command } => legacy(
            "Stewardship",
            CanonicalCommand::Ops(OpsCommand::Stewardship { command }),
        ),
        Command::MemoryEvidence {
            workspace_id,
            goal_id,
            session_id,
            scope,
            limit,
        } => legacy(
            "MemoryEvidence",
            CanonicalCommand::Ops(OpsCommand::MemoryEvidence {
                workspace_id,
                goal_id,
                session_id,
                scope,
                limit,
            }),
        ),
        Command::Memory { command } => legacy(
            "Memory",
            CanonicalCommand::Ops(OpsCommand::Memory { command }),
        ),
        Command::Autonomy { command } => legacy(
            "Autonomy",
            CanonicalCommand::Config(ConfigCommand::Autonomy { command }),
        ),
        Command::Diagnostics { command } => legacy(
            "Diagnostics",
            CanonicalCommand::Ops(OpsCommand::Diagnostics { command }),
        ),
        Command::Tasks { json } => {
            legacy("Tasks", CanonicalCommand::Task(TaskCommand::List { json }))
        }
        Command::TaskGraph { command } => legacy(
            "TaskGraph",
            CanonicalCommand::Task(TaskCommand::Graph { command }),
        ),
        Command::InspectSession {
            session_id,
            after_sequence_no,
            limit,
            json,
        } => legacy(
            "InspectSession",
            CanonicalCommand::Session(SessionCommand::Inspect {
                session_id,
                after_sequence_no,
                limit,
                json,
            }),
        ),
        Command::InspectTask {
            task_id,
            after_sequence_no,
            limit,
            json,
        } => legacy(
            "InspectTask",
            CanonicalCommand::Task(TaskCommand::Inspect {
                task_id,
                after_sequence_no,
                limit,
                json,
            }),
        ),
        Command::CancelTask { task_id, note } => legacy(
            "CancelTask",
            CanonicalCommand::Task(TaskCommand::Cancel { task_id, note }),
        ),
        Command::Transcript { session_id, json } => legacy(
            "Transcript",
            CanonicalCommand::Session(SessionCommand::Transcript { session_id, json }),
        ),
        Command::InterruptSession { session_id } => legacy(
            "InterruptSession",
            CanonicalCommand::Session(SessionCommand::Interrupt { session_id }),
        ),
        Command::ResumeSession { session_id } => legacy(
            "ResumeSession",
            CanonicalCommand::Session(SessionCommand::Resume { session_id }),
        ),
        Command::RememberedApprovals => legacy(
            "RememberedApprovals",
            CanonicalCommand::Ops(OpsCommand::Approval {
                command: ApprovalCommand::Remembered,
            }),
        ),
        Command::RevokeRememberedApproval {
            remembered_approval_id,
        } => legacy(
            "RevokeRememberedApproval",
            CanonicalCommand::Ops(OpsCommand::Approval {
                command: ApprovalCommand::RevokeRemembered {
                    remembered_approval_id,
                },
            }),
        ),
        Command::Profile { command } => legacy(
            "Profile",
            CanonicalCommand::Config(ConfigCommand::Profile { command }),
        ),
        Command::SkillCandidates { command } => legacy(
            "SkillCandidates",
            CanonicalCommand::Skill(SkillCommand::Candidates { command }),
        ),
        Command::LearningIntents { command } => legacy(
            "LearningIntents",
            CanonicalCommand::Skill(SkillCommand::LearningIntents { command }),
        ),
        Command::SkillLifecycle { command } => legacy(
            "SkillLifecycle",
            CanonicalCommand::Skill(SkillCommand::Lifecycle { command }),
        ),
        Command::WatchEvents {
            session_id,
            after_sequence_no,
            replay_limit,
            limit,
        } => legacy(
            "WatchEvents",
            CanonicalCommand::Session(SessionCommand::Events {
                session_id,
                after_sequence_no,
                replay_limit,
                limit,
            }),
        ),
        Command::WatchTask { task_id, limit } => legacy(
            "WatchTask",
            CanonicalCommand::Task(TaskCommand::Watch { task_id, limit }),
        ),
    }
}
