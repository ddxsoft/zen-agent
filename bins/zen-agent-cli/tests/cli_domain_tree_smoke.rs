use clap::{error::ErrorKind, Parser};
use zen_agent_cli::args::{
    ChannelCommand, Cli, Command, ExecutableSourceCommand, KnowledgeCommand, LearningIntentCommand,
    McpCommand, RegistryCommand, SchedulerCommand, SessionCommand, SessionSkillsCommand,
    SkillCandidateCommand, SkillCommand, SkillLifecycleCommand, SkillPackageCommand, SkillsCommand,
    TaskCommand,
};

#[test]
fn canonical_conversation_and_work_domains() {
    assert!(matches!(
        Cli::try_parse_from(["zen", "chat"]).unwrap().command,
        Command::Chat { .. }
    ));

    match Cli::try_parse_from([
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
            assert_eq!(args.session_id, "session-1");
            assert_eq!(args.prompt_text, "hello");
            assert_eq!(args.skill_names, ["safe-execution"]);
            assert!(args.stream);
            assert_eq!(args.stream_limit, 7);
        }
        _ => panic!("expected ask"),
    }

    assert!(matches!(
        Cli::try_parse_from(["zen", "session", "create"])
            .unwrap()
            .command,
        Command::Session {
            command: SessionCommand::Create
        }
    ));
    assert!(matches!(
        Cli::try_parse_from([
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
        let command = Cli::try_parse_from(["zen", "session", action, "session-1"])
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
        Cli::try_parse_from([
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
    assert!(matches!(
        Cli::try_parse_from([
            "zen",
            "session",
            "skills",
            "status",
            "--session-id",
            "session-1",
            "--json"
        ])
        .unwrap()
        .command,
        Command::Session {
            command: SessionCommand::Skills {
                command: SessionSkillsCommand::Status { session_id, json: true }
            }
        } if session_id == "session-1"
    ));

    assert!(matches!(
        Cli::try_parse_from(["zen", "task", "list", "--json"])
            .unwrap()
            .command,
        Command::Task(args)
            if matches!(args.command, Some(TaskCommand::List { json: true }))
                && args.legacy_task_id.is_none()
    ));
    assert!(matches!(
        Cli::try_parse_from(["zen", "task", "get", "task-1"])
            .unwrap()
            .command,
        Command::Task(args)
            if matches!(args.command, Some(TaskCommand::Get { ref task_id }) if task_id == "task-1")
    ));
    assert!(matches!(
        Cli::try_parse_from([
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
        Command::Task(args)
            if matches!(args.command, Some(TaskCommand::Inspect {
                ref task_id,
                after_sequence_no: 2,
                limit: 5,
                json: true,
            }) if task_id == "task-1")
    ));
    assert!(matches!(
        Cli::try_parse_from(["zen", "task", "cancel", "task-1", "--note", "stop"])
            .unwrap()
            .command,
        Command::Task(args)
            if matches!(args.command, Some(TaskCommand::Cancel { ref task_id, ref note })
                if task_id == "task-1" && note == "stop")
    ));
    assert!(matches!(
        Cli::try_parse_from(["zen", "task", "watch", "task-1", "--limit", "11"])
            .unwrap()
            .command,
        Command::Task(args)
            if matches!(args.command, Some(TaskCommand::Watch { ref task_id, limit: 11 })
                if task_id == "task-1")
    ));
    assert!(matches!(
        Cli::try_parse_from(["zen", "task", "graph", "inspect", "task-1"])
            .unwrap()
            .command,
        Command::Task(args)
            if matches!(args.command, Some(TaskCommand::Graph { .. }))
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
        let error = Cli::try_parse_from(argv).expect_err("command must be rejected");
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
fn legacy_task_positional_still_parses() {
    assert!(matches!(
        Cli::try_parse_from(["zen", "task", "task-legacy"])
            .unwrap()
            .command,
        Command::Task(args)
            if args.command.is_none() && args.legacy_task_id.as_deref() == Some("task-legacy")
    ));
}

#[test]
fn canonical_resource_domains() {
    assert!(matches!(
        Cli::try_parse_from([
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
                    json: true,
                }
            }
        } if prompt == "safe refactor" && active_skills == ["rust"]
    ));
    assert!(matches!(
        Cli::try_parse_from([
            "zen", "skill", "packages", "disable", "demo", "--reason", "hold"
        ])
        .unwrap()
        .command,
        Command::Skill {
            command: SkillCommand::Packages {
                command: SkillPackageCommand::Disable { skill_name, reason }
            }
        } if skill_name == "demo" && reason == "hold"
    ));
    assert!(matches!(
        Cli::try_parse_from([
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
        Cli::try_parse_from([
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
        Cli::try_parse_from([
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
        Cli::try_parse_from(["zen", "skill", "extensions"])
            .unwrap()
            .command,
        Command::Skill {
            command: SkillCommand::Extensions
        }
    ));

    assert!(matches!(
        Cli::try_parse_from([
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
        Cli::try_parse_from([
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
        Cli::try_parse_from(["zen", "mcp", "authorize", "--pkce", "server-1"])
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
        Cli::try_parse_from([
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
        Cli::try_parse_from([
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
        Cli::try_parse_from([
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
        Cli::try_parse_from([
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
