mod support;

use std::collections::VecDeque;

use zen_agent_cli::chat_repl::{
    parse_chat_slash_command, resolve_chat_io_mode, run_chat_command_captured,
    run_repl_chat_with_reader, ChatCommandArgs, ChatEventModeArg, ChatIoMode, ChatLineReader,
    ChatSlashCommand, ChatTerminalState,
};

struct VecChatLineReader {
    lines: VecDeque<String>,
}

impl VecChatLineReader {
    fn from_lines<I, S>(lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            lines: lines.into_iter().map(Into::into).collect(),
        }
    }
}

impl ChatLineReader for VecChatLineReader {
    fn read_line(&mut self, _prompt: &str) -> anyhow::Result<Option<String>> {
        Ok(self.lines.pop_front())
    }

    fn add_history_entry(&mut self, _line: &str) -> anyhow::Result<()> {
        Ok(())
    }
}

#[test]
fn chat_mode_prefers_message_over_terminal_repl() {
    let args = ChatCommandArgs {
        session_id: None,
        skill_names: vec![],
        event_mode: ChatEventModeArg::Stream,
        message: Some("hello from flag".to_string()),
        positional_message: Some("hello positional".to_string()),
    };

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
        },
    );

    assert_eq!(mode, ChatIoMode::OneShot("hello from flag".to_string()));
}

#[test]
fn chat_mode_uses_positional_message_for_one_shot() {
    let args = ChatCommandArgs {
        session_id: None,
        skill_names: vec![],
        event_mode: ChatEventModeArg::Stream,
        message: None,
        positional_message: Some("hello positional".to_string()),
    };

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
        },
    );

    assert_eq!(mode, ChatIoMode::OneShot("hello positional".to_string()));
}

#[test]
fn chat_mode_uses_repl_when_stdin_and_stdout_are_tty() {
    let args = ChatCommandArgs::default();

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
        },
    );

    assert_eq!(mode, ChatIoMode::Repl);
}

#[test]
fn chat_mode_uses_stdin_line_when_stdin_is_not_tty() {
    let args = ChatCommandArgs::default();

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: false,
            stdout_is_terminal: true,
        },
    );

    assert_eq!(mode, ChatIoMode::StdinLine);
}

#[test]
fn chat_mode_errors_when_no_message_and_stdout_is_not_tty() {
    let args = ChatCommandArgs::default();

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: false,
        },
    );

    assert_eq!(mode, ChatIoMode::FallbackError);
}

#[test]
fn slash_parser_accepts_required_commands() {
    assert_eq!(
        parse_chat_slash_command("/quit"),
        Some(ChatSlashCommand::Quit)
    );
    assert_eq!(
        parse_chat_slash_command("/exit"),
        Some(ChatSlashCommand::Quit)
    );
    assert_eq!(
        parse_chat_slash_command("/status"),
        Some(ChatSlashCommand::Status)
    );
    assert_eq!(
        parse_chat_slash_command("/session"),
        Some(ChatSlashCommand::Session)
    );
    assert_eq!(
        parse_chat_slash_command("/new"),
        Some(ChatSlashCommand::New)
    );
    assert_eq!(
        parse_chat_slash_command("/approve looks good"),
        Some(ChatSlashCommand::Approve(Some("looks good".to_string())))
    );
    assert_eq!(
        parse_chat_slash_command("/deny unsafe"),
        Some(ChatSlashCommand::Deny(Some("unsafe".to_string())))
    );
    assert_eq!(
        parse_chat_slash_command("/skill writer"),
        Some(ChatSlashCommand::Skill("/skill writer".to_string()))
    );
    assert_eq!(
        parse_chat_slash_command("/skill -writer"),
        Some(ChatSlashCommand::Skill("/skill -writer".to_string()))
    );
}

#[tokio::test]
async fn one_shot_mode_prints_assistant_stdout() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = run_chat_command_captured(
        endpoint.clone(),
        ChatCommandArgs {
            message: Some("say hello from one shot".to_string()),
            ..ChatCommandArgs::default()
        },
        "",
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
        },
    )
    .await?;

    assert_eq!(output.exit_code, 0);
    assert!(output.stdout.to_lowercase().contains("hello"));
    assert!(!output.stdout.contains("session "));
    assert!(!output.stdout.contains("stdin line mode"));
    assert!(!output.stderr.contains("stub-echo:"));
    assert!(output.stderr.contains("session"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn stdin_line_mode_reads_pipe() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = run_chat_command_captured(
        endpoint.clone(),
        ChatCommandArgs::default(),
        "first line\n\nsecond line\n",
        ChatTerminalState {
            stdin_is_terminal: false,
            stdout_is_terminal: true,
        },
    )
    .await?;

    assert_eq!(output.exit_code, 0);
    assert!(output.stdout.lines().count() >= 2);
    assert!(!output.stdout.contains("session "));
    assert!(!output.stdout.contains("stdin line mode"));
    assert!(!output.stderr.contains("stub-echo:"));
    assert!(output.stderr.contains("stdin line mode"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn non_tty_no_input_exits_with_hint() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = run_chat_command_captured(
        endpoint.clone(),
        ChatCommandArgs::default(),
        "",
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: false,
        },
    )
    .await?;

    assert_eq!(output.exit_code, 2);
    assert!(output.stdout.is_empty());
    assert!(output.stderr.contains("zen chat -m"));
    assert!(output.stderr.contains("zen prompt"));
    assert!(output.stderr.contains("zen-tui"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn repl_submits_two_turns_integration() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let mut reader = VecChatLineReader::from_lines(["hello one", "hello two", "/quit"]);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();

    run_repl_chat_with_reader(
        endpoint.clone(),
        ChatCommandArgs::default(),
        &mut reader,
        &mut stdout,
        &mut stderr,
    )
    .await?;

    let stdout = String::from_utf8(stdout).expect("stdout utf-8");
    let stderr = String::from_utf8(stderr).expect("stderr utf-8");

    assert!(stdout.to_lowercase().contains("hello"));
    assert!(stdout.lines().count() >= 2);
    assert!(stderr.contains("zen chat REPL"));
    assert!(stderr.contains("session"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn repl_slash_commands_write_status_to_stderr() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let mut reader = VecChatLineReader::from_lines([
        "/status",
        "/session",
        "/skill writer",
        "/status",
        "/skill -writer",
        "/approve",
        "/deny",
        "/new",
        "/wat",
        "/exit",
    ]);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();

    run_repl_chat_with_reader(
        endpoint.clone(),
        ChatCommandArgs::default(),
        &mut reader,
        &mut stdout,
        &mut stderr,
    )
    .await?;

    let stdout = String::from_utf8(stdout).expect("stdout utf-8");
    let stderr = String::from_utf8(stderr).expect("stderr utf-8");

    assert!(
        stdout.is_empty(),
        "slash-only REPL should keep stdout empty"
    );
    assert!(stderr.contains("zen chat REPL"));
    assert!(stderr.contains("zen> "));
    assert!(stderr.contains("session "));
    assert!(stderr.contains("skills: writer"));
    assert!(stderr.contains("skills: none"));
    assert!(stderr.contains("no pending approval"));
    assert!(stderr.contains("unknown command /wat"));
    assert!(!stdout.contains("session "));
    assert!(!stdout.contains("skills:"));
    assert!(!stdout.contains("no pending approval"));
    assert!(!stdout.contains("unknown command"));

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}
