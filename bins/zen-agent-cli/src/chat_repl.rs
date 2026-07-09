use std::io::{self as std_io, IsTerminal};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use clap::ValueEnum;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use zen_agent_client::chat_session::{ChatEventLoopConfig, ChatEventMode, ChatSessionDriver};

const STREAM_CATCH_UP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ChatEventModeArg {
    Stream,
    Poll,
}

impl Default for ChatEventModeArg {
    fn default() -> Self {
        Self::Stream
    }
}

impl From<ChatEventModeArg> for ChatEventMode {
    fn from(value: ChatEventModeArg) -> Self {
        match value {
            ChatEventModeArg::Stream => ChatEventMode::Stream,
            ChatEventModeArg::Poll => ChatEventMode::Poll,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatCommandArgs {
    pub session_id: Option<String>,
    pub skill_names: Vec<String>,
    pub event_mode: ChatEventModeArg,
    pub message: Option<String>,
    pub positional_message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatTerminalState {
    pub stdin_is_terminal: bool,
    pub stdout_is_terminal: bool,
}

impl ChatTerminalState {
    pub fn detect() -> Self {
        Self {
            stdin_is_terminal: std_io::stdin().is_terminal(),
            stdout_is_terminal: std_io::stdout().is_terminal(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatIoMode {
    Repl,
    OneShot(String),
    StdinLine,
    FallbackError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

struct ChatRuntimeState {
    endpoint: String,
    session_id: String,
    active_skills: Vec<String>,
    event_mode: ChatEventMode,
    latest_approval_request_id: Option<String>,
}

impl ChatRuntimeState {
    async fn connect<W>(endpoint: String, args: &ChatCommandArgs, stderr: &mut W) -> Result<Self>
    where
        W: AsyncWrite + Unpin,
    {
        let session_id = match args.session_id.clone() {
            Some(session_id) => session_id,
            None => start_chat_session(&endpoint).await?,
        };

        stderr
            .write_all(format!("session {session_id}\n").as_bytes())
            .await?;

        Ok(Self {
            endpoint,
            session_id,
            active_skills: args.skill_names.clone(),
            event_mode: args.event_mode.into(),
            latest_approval_request_id: None,
        })
    }

    fn driver(&self) -> ChatSessionDriver {
        ChatSessionDriver::new(self.endpoint.clone(), self.session_id.clone())
            .with_active_skills(self.active_skills.clone())
    }
}

pub fn resolve_chat_io_mode(args: &ChatCommandArgs, terminal: ChatTerminalState) -> ChatIoMode {
    if let Some(message) = args.message.as_deref().filter(|value| !value.trim().is_empty()) {
        return ChatIoMode::OneShot(message.to_string());
    }

    if let Some(message) = args
        .positional_message
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        return ChatIoMode::OneShot(message.to_string());
    }

    if terminal.stdin_is_terminal && terminal.stdout_is_terminal {
        return ChatIoMode::Repl;
    }

    if !terminal.stdin_is_terminal {
        return ChatIoMode::StdinLine;
    }

    ChatIoMode::FallbackError
}

pub async fn run_chat_command(endpoint: String, args: ChatCommandArgs) -> Result<()> {
    let terminal = ChatTerminalState::detect();
    let stdin = BufReader::new(tokio::io::stdin());
    let exit_code = run_chat_command_with_io(
        endpoint,
        args,
        terminal,
        stdin,
        tokio::io::stdout(),
        tokio::io::stderr(),
    )
    .await?;

    if exit_code == 0 {
        Ok(())
    } else {
        std::process::exit(exit_code);
    }
}

pub async fn run_chat_command_captured(
    endpoint: String,
    args: ChatCommandArgs,
    stdin_text: &str,
    terminal: ChatTerminalState,
) -> Result<ChatCommandOutput> {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let stdin = BufReader::new(stdin_text.as_bytes());

    let exit_code = run_chat_command_with_io(
        endpoint,
        args,
        terminal,
        stdin,
        &mut stdout,
        &mut stderr,
    )
    .await?;

    Ok(ChatCommandOutput {
        stdout: String::from_utf8(stdout).context("stdout should be utf-8")?,
        stderr: String::from_utf8(stderr).context("stderr should be utf-8")?,
        exit_code,
    })
}

pub async fn run_chat_command_with_io<R, W, E>(
    endpoint: String,
    args: ChatCommandArgs,
    terminal: ChatTerminalState,
    mut stdin: R,
    mut stdout: W,
    mut stderr: E,
) -> Result<i32>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
    E: AsyncWrite + Unpin,
{
    match resolve_chat_io_mode(&args, terminal) {
        ChatIoMode::OneShot(message) => {
            let mut state = ChatRuntimeState::connect(endpoint, &args, &mut stderr).await?;
            submit_and_stream_once(&mut state, &message, &mut stdout, &mut stderr).await?;
            Ok(0)
        }
        ChatIoMode::StdinLine => {
            run_stdin_line_chat(endpoint, args, &mut stdin, &mut stdout, &mut stderr).await?;
            Ok(0)
        }
        ChatIoMode::Repl => {
            run_repl_chat(endpoint, args, &mut stdout, &mut stderr).await?;
            Ok(0)
        }
        ChatIoMode::FallbackError => {
            stderr
                .write_all(
                    b"zen chat requires a TTY, piped stdin, or a message. Use `zen chat -m \"...\"`, pipe lines into `zen chat`, use `zen prompt` for scripts, or open `zen-tui` for the full dashboard.\n",
                )
                .await?;
            stderr.flush().await?;
            Ok(2)
        }
    }
}

async fn start_chat_session(endpoint: &str) -> Result<String> {
    let snapshot = zen_agent_client::start_session(endpoint.to_owned())
        .await
        .context("start chat session")?;
    Ok(snapshot.session_id)
}

async fn submit_and_stream_once<W, E>(
    state: &mut ChatRuntimeState,
    prompt_text: &str,
    stdout: &mut W,
    stderr: &mut E,
) -> Result<bool>
where
    W: AsyncWrite + Unpin,
    E: AsyncWrite + Unpin,
{
    let before =
        zen_agent_client::fetch_session_snapshot(state.endpoint.clone(), state.session_id.clone())
            .await
            .context("fetch session before submit")?;

    let mut watcher = state
        .driver()
        .watch_events(
            before.runtime_event_count,
            ChatEventLoopConfig {
                event_mode: state.event_mode,
                replay_limit: 64,
                batch_limit: 16,
                stream_idle_timeout: Duration::from_secs(3),
                poll_interval: Duration::from_millis(250),
            },
        )
        .await
        .context("watch chat session events")?;

    let reply = state
        .driver()
        .submit_prompt(prompt_text.to_owned())
        .await
        .context("submit chat prompt")?;

    if !reply.approval_request_id.trim().is_empty() {
        state.latest_approval_request_id = Some(reply.approval_request_id.clone());
    }

    let mut wrote_output = false;
    let mut saw_delta = false;
    let mut highest_sequence_no = before.runtime_event_count;

    tokio::time::timeout(STREAM_CATCH_UP_TIMEOUT, async {
        while highest_sequence_no < reply.runtime_event_count {
            let batch = watcher.next_batch().await.context("read chat event batch")?;

            if let Some(notice) = batch.notice {
                stderr
                    .write_all(format!("{}\n", notice.message).as_bytes())
                    .await?;
            }

            if batch.events.is_empty() {
                continue;
            }

            for event in batch.events {
                highest_sequence_no = highest_sequence_no.max(event.sequence_no);

                if let Some(delta_text) = assistant_delta_text(&event) {
                    stdout.write_all(delta_text.as_bytes()).await?;
                    saw_delta = true;
                    wrote_output = true;
                }

                if let Some(approval_request_id) = approval_request_id(&event) {
                    state.latest_approval_request_id = Some(approval_request_id.clone());
                    stderr
                        .write_all(
                            format!("approval_request_id: {approval_request_id}\n").as_bytes(),
                        )
                        .await?;
                }

                if !saw_delta {
                    if let Some(assistant_text) = completed_assistant_text(&event) {
                        if !assistant_text.is_empty() {
                            stdout.write_all(assistant_text.as_bytes()).await?;
                            wrote_output = true;
                        }
                    }
                }
            }
        }

        Ok::<(), anyhow::Error>(())
    })
    .await
    .map_err(|_| {
        anyhow!(
            "timed out waiting for chat events to reach sequence {}",
            reply.runtime_event_count
        )
    })??;

    if !wrote_output && !reply.assistant_text.is_empty() {
        stdout.write_all(reply.assistant_text.as_bytes()).await?;
        wrote_output = true;
    }

    stdout.flush().await?;
    stderr.flush().await?;
    Ok(wrote_output)
}

async fn run_stdin_line_chat<R, W, E>(
    endpoint: String,
    args: ChatCommandArgs,
    stdin: &mut R,
    stdout: &mut W,
    stderr: &mut E,
) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
    E: AsyncWrite + Unpin,
{
    let mut state = ChatRuntimeState::connect(endpoint, &args, stderr).await?;
    stderr.write_all(b"stdin line mode\n").await?;

    let mut lines = stdin.lines();
    let mut wrote_any_output = false;
    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if wrote_any_output {
            stdout.write_all(b"\n").await?;
        }

        let wrote_this_output = submit_and_stream_once(&mut state, trimmed, stdout, stderr).await?;
        wrote_any_output = wrote_any_output || wrote_this_output;
    }

    stdout.flush().await?;
    stderr.flush().await?;
    Ok(())
}

async fn run_repl_chat<W, E>(
    _endpoint: String,
    _args: ChatCommandArgs,
    _stdout: &mut W,
    stderr: &mut E,
) -> Result<()>
where
    W: AsyncWrite + Unpin,
    E: AsyncWrite + Unpin,
{
    stderr
        .write_all(b"zen chat REPL is not implemented in Task 2 yet\n")
        .await?;
    stderr.flush().await?;
    Ok(())
}

fn assistant_delta_text(event: &zen_agent_client::RuntimeEventSnapshot) -> Option<String> {
    if event.event_type != "AssistantDelta" {
        return None;
    }

    json_field(&event.payload_json, "delta_text")
}

fn completed_assistant_text(event: &zen_agent_client::RuntimeEventSnapshot) -> Option<String> {
    if event.event_type != "AssistantTurnCompleted" {
        return None;
    }

    json_field(&event.payload_json, "assistant_text")
}

fn approval_request_id(event: &zen_agent_client::RuntimeEventSnapshot) -> Option<String> {
    if event.event_type != "ApprovalRequired" {
        return None;
    }

    json_field(&event.payload_json, "approval_request_id")
}

fn json_field(payload_json: &str, field: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(payload_json)
        .ok()
        .and_then(|value| value.get(field).and_then(|value| value.as_str()).map(str::to_owned))
}
