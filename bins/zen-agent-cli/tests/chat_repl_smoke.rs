use zen_agent_cli::chat_repl::{
    resolve_chat_io_mode, ChatCommandArgs, ChatEventModeArg, ChatIoMode, ChatTerminalState,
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
