use clap::{error::ErrorKind, Parser};
use zen_agent_cli::args::{Cli, Command, SessionCommand, SessionSkillsCommand, TaskCommand};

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
