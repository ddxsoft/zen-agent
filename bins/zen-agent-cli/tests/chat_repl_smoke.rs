mod support;

use zen_agent_cli::chat_repl::{
    resolve_chat_io_mode, run_chat_command_captured, ChatCommandArgs, ChatEventModeArg,
    ChatIoMode, ChatTerminalState,
};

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
