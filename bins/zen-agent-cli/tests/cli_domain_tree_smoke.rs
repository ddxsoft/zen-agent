use clap::{error::ErrorKind, Parser};
use std::ffi::OsString;
use zen_agent_cli::args::{
    ApprovalCommand, ChannelCommand, Cli, Command, ConfigCommand, ConfigModelCommand,
    DependencyCommand, DiagnosticsCommand, ExecutableSourceCommand, ExternalSourceTrustCommand,
    KnowledgeCommand, LearningIntentCommand, McpCommand, OperatorMemoryCommand, OpsCommand,
    ProfileCommand, ProviderCommand, RegistryCommand, RuntimeCommand, SchedulerCommand,
    SessionCommand, SkillCandidateCommand, SkillCommand, SkillLifecycleCommand,
    SkillPackageCommand, SkillsCommand, TaskCommand,
};

#[derive(Debug)]
struct ParsedCli {
    command: Command,
}

fn parse_cli<I, T>(itr: I) -> Result<ParsedCli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let parsed = Cli::try_parse_from(itr)?;
    Ok(ParsedCli {
        command: parsed.command.expect("domain argv must contain a command"),
    })
}

#[test]
fn canonical_conversation_and_work_domains() {
    assert!(matches!(
        parse_cli(["zen", "chat"]).unwrap().command,
        Command::Chat { .. }
    ));

    match parse_cli([
        "zen",
        "ask",
        "--session-id",
        "session-1",
        "hello",
        "--skill",
        "safe-execution",
        "--stream",
        "--stream-limit",
        "7",
    ])
    .unwrap()
    .command
    {
        Command::Ask(args) => {
            assert_eq!(args.session_id.as_deref(), Some("session-1"));
            assert_eq!(args.explicit_message(), Some("hello"));
            assert!(!args.each_line);
            assert_eq!(args.skill_names, ["safe-execution"]);
            assert!(args.stream);
            assert_eq!(args.stream_limit, 7);
        }
        _ => panic!("expected ask"),
    }

    assert!(matches!(
        parse_cli(["zen", "session", "create"]).unwrap().command,
        Command::Session {
            command: SessionCommand::Create
        }
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "session",
            "inspect",
            "session-1",
            "--after-sequence-no",
            "3",
            "--limit",
            "9",
            "--json"
        ])
        .unwrap()
        .command,
        Command::Session {
            command: SessionCommand::Inspect {
                session_id,
                after_sequence_no: 3,
                limit: 9,
                json: true,
            }
        } if session_id == "session-1"
    ));
    for (action, expected) in [
        ("transcript", "transcript"),
        ("interrupt", "interrupt"),
        ("resume", "resume"),
    ] {
        let command = parse_cli(["zen", "session", action, "session-1"])
            .unwrap()
            .command;
        match (expected, command) {
            (
                "transcript",
                Command::Session {
                    command: SessionCommand::Transcript { session_id, .. },
                },
            )
            | (
                "interrupt",
                Command::Session {
                    command: SessionCommand::Interrupt { session_id },
                },
            )
            | (
                "resume",
                Command::Session {
                    command: SessionCommand::Resume { session_id },
                },
            ) => assert_eq!(session_id, "session-1"),
            _ => panic!("unexpected session action"),
        }
    }
    assert!(matches!(
        parse_cli([
            "zen",
            "session",
            "events",
            "session-1",
            "--after-sequence-no",
            "4",
            "--replay-limit",
            "6",
            "--limit",
            "8"
        ])
        .unwrap()
        .command,
        Command::Session {
            command: SessionCommand::Events {
                session_id,
                after_sequence_no: 4,
                replay_limit: 6,
                limit: 8,
            }
        } if session_id == "session-1"
    ));
    let retired = parse_cli(["zen", "session", "skills", "status"]).unwrap_err();
    assert_eq!(retired.kind(), ErrorKind::InvalidSubcommand);

    let status = Cli::try_parse_from([
        "zen",
        "skill",
        "status",
        "--session-id",
        "session-1",
        "--json",
    ])
    .unwrap();
    assert!(status.json);
    assert!(matches!(
        status.command,
        Some(Command::Skill {
            command: SkillCommand::Status { session_id: Some(session_id), .. }
        }) if session_id == "session-1"
    ));

    assert!(matches!(
        parse_cli(["zen", "task", "list", "--json"])
            .unwrap()
            .command,
        Command::Task {
            command: TaskCommand::List { json: true }
        }
    ));
    assert!(matches!(
        parse_cli(["zen", "task", "get", "task-1"])
            .unwrap()
            .command,
        Command::Task { command: TaskCommand::Get { ref task_id } }
            if task_id == "task-1"
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "task",
            "inspect",
            "task-1",
            "--after-sequence-no",
            "2",
            "--limit",
            "5",
            "--json"
        ])
        .unwrap()
        .command,
        Command::Task { command: TaskCommand::Inspect {
                ref task_id,
                after_sequence_no: 2,
                limit: 5,
                json: true,
            } } if task_id == "task-1"
    ));
    assert!(matches!(
        parse_cli(["zen", "task", "cancel", "task-1", "--note", "stop"])
            .unwrap()
            .command,
        Command::Task { command: TaskCommand::Cancel { ref task_id, ref note } }
            if task_id == "task-1" && note == "stop"
    ));
    assert!(matches!(
        parse_cli(["zen", "task", "watch", "task-1", "--limit", "11"])
            .unwrap()
            .command,
        Command::Task { command: TaskCommand::Watch { ref task_id, limit: 11 } }
            if task_id == "task-1"
    ));
    assert!(matches!(
        parse_cli(["zen", "task", "graph", "inspect", "task-1"])
            .unwrap()
            .command,
        Command::Task {
            command: TaskCommand::Graph { .. }
        }
    ));
}

#[test]
fn canonical_work_domains_reject_missing_or_unknown_actions() {
    for argv in [
        vec!["zen", "session"],
        vec!["zen", "session", "inspect"],
        vec!["zen", "session", "unknown"],
        vec!["zen", "task", "get"],
    ] {
        let error = parse_cli(argv).expect_err("command must be rejected");
        assert!(
            matches!(
                error.kind(),
                ErrorKind::MissingSubcommand
                    | ErrorKind::MissingRequiredArgument
                    | ErrorKind::InvalidSubcommand
                    | ErrorKind::UnknownArgument
                    | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            ),
            "unexpected clap error: {error:?}"
        );
    }
}

#[test]
fn canonical_resource_domains() {
    assert!(matches!(
        parse_cli([
            "zen",
            "skill",
            "catalog",
            "recommend",
            "--prompt",
            "safe refactor",
            "--active-skill",
            "rust",
            "--limit",
            "4",
            "--json"
        ])
        .unwrap()
        .command,
        Command::Skill {
            command: SkillCommand::Catalog {
                command: SkillsCommand::Recommend {
                    prompt,
                    active_skills,
                    limit: 4,
                    workspace_id: None,
                }
            }
        } if prompt == "safe refactor" && active_skills == ["rust"]
    ));
    assert!(matches!(
        parse_cli([
            "zen", "skill", "packages", "disable", "demo", "--reason", "hold"
        ])
        .unwrap()
        .command,
        Command::Skill {
            command: SkillCommand::Packages {
                command: SkillPackageCommand::Disable {
                    skill_name,
                    reason,
                    workspace_id: None,
                }
            }
        } if skill_name == "demo" && reason == "hold"
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "skill",
            "candidates",
            "list",
            "--state",
            "NEW",
            "--limit",
            "6"
        ])
        .unwrap()
        .command,
        Command::Skill {
            command: SkillCommand::Candidates {
                command: SkillCandidateCommand::List { state, limit: 6 }
            }
        } if state.as_deref() == Some("NEW")
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "skill",
            "learning-intents",
            "approve",
            "intent-1",
            "--reviewed-by",
            "operator-1",
            "--note",
            "ok"
        ])
        .unwrap()
        .command,
        Command::Skill {
            command: SkillCommand::LearningIntents {
                command: LearningIntentCommand::Approve {
                    learning_intent_id,
                    reviewed_by,
                    note,
                }
            }
        } if learning_intent_id == "intent-1" && reviewed_by == "operator-1" && note == "ok"
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "skill",
            "lifecycle",
            "export-package",
            "entry-1",
            "--target",
            "out",
            "--overwrite",
            "--note",
            "ship"
        ])
        .unwrap()
        .command,
        Command::Skill {
            command: SkillCommand::Lifecycle {
                command: SkillLifecycleCommand::ExportPackage {
                    skill_registry_entry_id,
                    target,
                    overwrite: true,
                    note,
                }
            }
        } if skill_registry_entry_id == "entry-1"
            && target.as_deref() == Some("out")
            && note == "ship"
    ));
    assert!(matches!(
        parse_cli(["zen", "skill", "extensions"]).unwrap().command,
        Command::Skill {
            command: SkillCommand::Extensions
        }
    ));

    assert!(matches!(
        parse_cli([
            "zen",
            "mcp",
            "registry",
            "approve-review",
            "review-1",
            "--reviewed-by",
            "operator-1",
            "--note",
            "approved"
        ])
        .unwrap()
        .command,
        Command::Mcp {
            command: McpCommand::Registry {
                command: RegistryCommand::ApproveReview {
                    review_id,
                    reviewed_by,
                    note,
                }
            }
        } if review_id == "review-1" && reviewed_by == "operator-1" && note == "approved"
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "mcp",
            "executable-source",
            "rollback-evidence",
            "local",
            "source-1",
            "--reason",
            "verified"
        ])
        .unwrap()
        .command,
        Command::Mcp {
            command: McpCommand::ExecutableSource {
                command: ExecutableSourceCommand::RollbackEvidence {
                    source_kind,
                    source_id,
                    reason,
                }
            }
        } if source_kind == "local" && source_id == "source-1" && reason == "verified"
    ));
    assert!(matches!(
        parse_cli(["zen", "mcp", "authorize", "--pkce", "server-1"])
            .unwrap()
            .command,
        Command::Mcp {
            command: McpCommand::Authorize {
                pkce: true,
                server_id,
            }
        } if server_id == "server-1"
    ));

    assert!(matches!(
        parse_cli([
            "zen",
            "channel",
            "gateway-send",
            "gateway-1",
            "thread-1",
            "hello",
            "--skill",
            "safe-execution"
        ])
        .unwrap()
        .command,
        Command::Channel {
            command: ChannelCommand::GatewaySend {
                gateway_name,
                external_thread_id,
                prompt_text,
                skill_names,
            }
        } if gateway_name == "gateway-1"
            && external_thread_id == "thread-1"
            && prompt_text == "hello"
            && skill_names == ["safe-execution"]
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "channel",
            "transport-poll",
            "adapter-1",
            "--cursor",
            "cursor-1",
            "--limit",
            "7"
        ])
        .unwrap()
        .command,
        Command::Channel {
            command: ChannelCommand::TransportPoll {
                adapter_id,
                cursor,
                limit: 7,
            }
        } if adapter_id == "adapter-1" && cursor.as_deref() == Some("cursor-1")
    ));

    assert!(matches!(
        parse_cli([
            "zen",
            "knowledge",
            "search",
            "question",
            "--backend",
            "one",
            "--backend",
            "two",
            "--json"
        ])
        .unwrap()
        .command,
        Command::Knowledge {
            command: KnowledgeCommand::Search {
                query,
                backend_ids,
                json: true,
            }
        } if query == "question" && backend_ids == ["one", "two"]
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "scheduler",
            "retry",
            "--kind",
            "job",
            "--id",
            "job-1",
            "--expected-state",
            "FAILED",
            "--expected-updated-at",
            "2026-08-10T00:00:00Z",
            "--reason",
            "retry",
            "--json"
        ])
        .unwrap()
        .command,
        Command::Scheduler {
            command: SchedulerCommand::Retry {
                kind,
                id,
                expected_state,
                expected_updated_at,
                reason,
                json: true,
            }
        } if kind == "job"
            && id == "job-1"
            && expected_state == "FAILED"
            && expected_updated_at == "2026-08-10T00:00:00Z"
            && reason == "retry"
    ));
}

#[test]
fn canonical_ops_and_config_domains() {
    assert!(matches!(
        parse_cli(["zen", "ops", "status", "--json"])
            .unwrap()
            .command,
        Command::Ops {
            command: OpsCommand::Status { json: true }
        }
    ));
    assert!(matches!(
        parse_cli(["zen", "ops", "doctor", "--json", "--continue"])
            .unwrap()
            .command,
        Command::Ops {
            command: OpsCommand::Doctor {
                json: true,
                continue_on_failure: true,
            }
        }
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "ops",
            "readiness",
            "--session",
            "session-1",
            "--prompt",
            "hello",
            "--skill",
            "safe-execution",
            "--shell-command",
            "pwd",
            "--path",
            "workspace",
            "--json"
        ])
        .unwrap()
        .command,
        Command::Ops {
            command: OpsCommand::Readiness {
                session_id,
                prompt_text,
                skill_names,
                shell_command,
                path,
                json: true,
            }
        } if session_id.as_deref() == Some("session-1")
            && prompt_text.as_deref() == Some("hello")
            && skill_names == ["safe-execution"]
            && shell_command.as_deref() == Some("pwd")
            && path.as_deref() == Some("workspace")
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "ops",
            "approval",
            "approve",
            "approval-1",
            "--note",
            "ok",
            "--remember"
        ])
        .unwrap()
        .command,
        Command::Ops {
            command: OpsCommand::Approval {
                command: ApprovalCommand::Approve {
                    approval_request_id,
                    note,
                    remember: true,
                    ..
                }
            }
        } if approval_request_id == "approval-1" && note == "ok"
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "ops",
            "diagnostics",
            "aggregate",
            "--session-id",
            "session-1",
            "--limit",
            "8"
        ])
        .unwrap()
        .command,
        Command::Ops {
            command: OpsCommand::Diagnostics {
                command: DiagnosticsCommand::Aggregate {
                    session_id,
                    limit: 8,
                    ..
                }
            }
        } if session_id.as_deref() == Some("session-1")
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "ops",
            "memory-evidence",
            "workspace-1",
            "--goal-id",
            "goal-1",
            "--session-id",
            "session-1",
            "--scope",
            "GOAL",
            "--limit",
            "9"
        ])
        .unwrap()
        .command,
        Command::Ops {
            command: OpsCommand::MemoryEvidence {
                workspace_id,
                goal_id,
                session_id,
                scope,
                limit: 9,
            }
        } if workspace_id == "workspace-1"
            && goal_id.as_deref() == Some("goal-1")
            && session_id.as_deref() == Some("session-1")
            && scope == "GOAL"
    ));
    assert!(matches!(
        parse_cli(["zen", "ops", "memory", "quality", "--workspace-id", "ws"])
            .unwrap()
            .command,
        Command::Ops {
            command: OpsCommand::Memory {
                command: OperatorMemoryCommand::Quality { workspace_id }
            }
        } if workspace_id == "ws"
    ));

    assert!(matches!(
        parse_cli(["zen", "config", "models"]).unwrap().command,
        Command::Config {
            command: ConfigCommand::Models
        }
    ));
    assert!(matches!(
        parse_cli(["zen", "config", "provider", "check", "profile-1"])
            .unwrap()
            .command,
        Command::Config {
            command: ConfigCommand::Provider {
                command: ProviderCommand::Check { profile_name }
            }
        } if profile_name.as_deref() == Some("profile-1")
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "config",
            "provider",
            "switch-profile",
            "profile-2"
        ])
        .unwrap()
        .command,
        Command::Config {
            command: ConfigCommand::Provider {
                command: ProviderCommand::SwitchProfile { profile_name }
            }
        } if profile_name == "profile-2"
    ));
    assert!(matches!(
        parse_cli(["zen", "config", "model", "switch", "model-1"])
            .unwrap()
            .command,
        Command::Config {
            command: ConfigCommand::Model {
                command: ConfigModelCommand::Switch { model }
            }
        } if model == "model-1"
    ));
    assert!(matches!(
        parse_cli(["zen", "config", "runtime", "list"])
            .unwrap()
            .command,
        Command::Config {
            command: ConfigCommand::Runtime {
                command: RuntimeCommand::List
            }
        }
    ));
    assert!(matches!(
        parse_cli([
            "zen",
            "config",
            "dependency",
            "inspect",
            "--manager",
            "cargo",
            "--manifest",
            "Cargo.toml",
            "--lockfile",
            "Cargo.lock",
            "--dependency-root",
            "crates"
        ])
        .unwrap()
        .command,
        Command::Config {
            command: ConfigCommand::Dependency {
                command: DependencyCommand::Inspect {
                    manager,
                    manifest_path_label,
                    lockfile_path_label,
                    dependency_root_label,
                }
            }
        } if manager == "cargo"
            && manifest_path_label == "Cargo.toml"
            && lockfile_path_label.as_deref() == Some("Cargo.lock")
            && dependency_root_label.as_deref() == Some("crates")
    ));
    assert!(matches!(
        parse_cli(["zen", "config", "external-source-trust", "list"])
            .unwrap()
            .command,
        Command::Config {
            command: ConfigCommand::ExternalSourceTrust {
                command: ExternalSourceTrustCommand::List
            }
        }
    ));
    assert!(matches!(
        parse_cli(["zen", "config", "profile", "list", "--limit", "7"])
            .unwrap()
            .command,
        Command::Config {
            command: ConfigCommand::Profile {
                command: ProfileCommand::List { limit: 7, .. }
            }
        }
    ));
}

#[test]
fn auth_commands_parse_without_accepting_tokens() {
    use zen_agent_cli::args::{into_canonical, AuthCommand, CanonicalCommand};
    for action in ["login", "status", "logout"] {
        let parsed = parse_cli(["zen", "auth", action]).unwrap();
        let canonical = into_canonical(parsed.command);
        assert!(matches!(&canonical, CanonicalCommand::Auth(_)));
        assert_eq!(
            zen_agent_cli::dispatch::route_command(&canonical)
                .unwrap()
                .action,
            action
        );
    }
    assert!(matches!(
        into_canonical(
            parse_cli(["zen", "auth", "login", "--label", "work laptop"])
                .unwrap()
                .command
        ),
        CanonicalCommand::Auth(AuthCommand::Login { .. })
    ));
    assert!(parse_cli(["zen", "auth", "login", "--token", "secret"]).is_err());
}
