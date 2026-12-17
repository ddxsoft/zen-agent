use std::io::{self as std_io, IsTerminal};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use clap::ValueEnum;
use rustyline::DefaultEditor;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use zen_agent_client::chat_session::{
    format_skill_status, parse_skill_directive, ActiveSkillSet, ChatEventLoopConfig, ChatEventMode,
    ChatSessionDriver, SkillDirectiveParseResult,
};

const STREAM_CATCH_UP_TIMEOUT: Duration = Duration::from_secs(30);
const LATEST_USER_PROMPT_MAX_CHARS: usize = 4_096;
const DAILY_PLAN_PROMPT_MAX_BYTES: usize = 4_096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum ChatEventModeArg {
    #[default]
    Stream,
    Poll,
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

pub trait ChatLineReader {
    fn read_line(&mut self, prompt: &str) -> Result<Option<String>>;
    fn add_history_entry(&mut self, line: &str) -> Result<()>;
}

pub struct RustylineChatLineReader {
    editor: DefaultEditor,
}

impl RustylineChatLineReader {
    pub fn new() -> Result<Self> {
        Ok(Self {
            editor: DefaultEditor::new().context("create chat line editor")?,
        })
    }
}

impl ChatLineReader for RustylineChatLineReader {
    fn read_line(&mut self, prompt: &str) -> Result<Option<String>> {
        let _ = prompt;
        match self.editor.readline("") {
            Ok(line) => Ok(Some(line)),
            Err(rustyline::error::ReadlineError::Interrupted)
            | Err(rustyline::error::ReadlineError::Eof) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn add_history_entry(&mut self, line: &str) -> Result<()> {
        let _ = self.editor.add_history_entry(line)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatSlashCommand {
    Quit,
    Status,
    Session,
    New,
    Approve(Option<String>),
    Deny(Option<String>),
    Skills,
    SkillRecommend(Option<String>),
    SkillUse(String),
    SkillRemove(String),
    SkillConfirmCurrent,
    SkillRejectCurrent,
    SkillPreview(String),
    SkillConfirm(String),
    SkillReject(String),
    SkillExplain(String),
    SkillFeedback {
        stable_skill_name: String,
        choice: zen_agent_client::ExplicitSkillFeedbackChoice,
    },
    Cancel,
    Model(Option<String>),
    Profile(Option<String>),
    Skill(String),
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatDailyPlanRequestObservation {
    pub focus_skill_name: Option<String>,
    pub prompt_preview: Option<String>,
    pub active_skill_names: Vec<String>,
    pub limit: u32,
}

struct ChatRuntimeState {
    endpoint: String,
    skills: zen_agent_client::SkillClient,
    session_id: String,
    legacy_turn_overrides: ActiveSkillSet,
    confirmed_state: zen_agent_client::SessionSkillStateSnapshot,
    event_mode: ChatEventMode,
    interactive_questions: bool,
    latest_approval_request_id: Option<String>,
    latest_user_prompt: Option<String>,
    pending_skill_feedback: Option<PendingSkillFeedback>,
    pending_skill_review: Option<crate::skill_review::PendingSkillReview>,
}

#[derive(Debug, Clone)]
struct PendingSkillFeedback {
    stable_skill_name: String,
    choice: zen_agent_client::ExplicitSkillFeedbackChoice,
    request: zen_agent_client::RecordExplicitSkillFeedbackRequest,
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

        let skills = zen_agent_client::SkillClient::connect(&endpoint).await?;
        let confirmed_state = skills.get_session_skill_state(session_id.clone()).await?;
        Ok(Self {
            endpoint,
            skills,
            session_id,
            legacy_turn_overrides: ActiveSkillSet::from_names(args.skill_names.clone()),
            confirmed_state,
            event_mode: args.event_mode.into(),
            interactive_questions: false,
            latest_approval_request_id: None,
            latest_user_prompt: None,
            pending_skill_feedback: None,
            pending_skill_review: None,
        })
    }

    fn driver(&self) -> ChatSessionDriver {
        ChatSessionDriver::new(self.endpoint.clone(), self.session_id.clone())
            .with_active_skills(self.legacy_turn_overrides.to_vec())
    }
}

fn format_session_skill_state(state: &zen_agent_client::SessionSkillStateSnapshot) -> String {
    let mut output = format!("confirmed_session_skills revision={}\n", state.revision);
    if state.active.is_empty() {
        output.push_str("  active: none\n");
    } else {
        for attachment in &state.active {
            output.push_str(&format!(
                "  active: {} attached_by={}\n",
                attachment.stable_skill_name,
                attachment.attached_by.as_str()
            ));
        }
    }
    for proposal in &state.pending {
        output.push_str(&format!(
            "  pending: {} proposal={} status={}\n",
            proposal.stable_skill_name,
            proposal.proposal_id,
            proposal.status.as_str()
        ));
    }
    output.push_str("legacy_turn_overrides\n");
    output
}

pub fn resolve_chat_io_mode(args: &ChatCommandArgs, terminal: ChatTerminalState) -> ChatIoMode {
    if let Some(message) = args
        .message
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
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

pub fn parse_chat_slash_command(line: &str) -> Option<ChatSlashCommand> {
    let trimmed = line.trim();
    if !trimmed.starts_with('/') {
        return None;
    }

    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let command = parts.next().unwrap_or_default();
    let rest = parts
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    Some(match command {
        "/quit" | "/exit" => ChatSlashCommand::Quit,
        "/status" => ChatSlashCommand::Status,
        "/session" => ChatSlashCommand::Session,
        "/new" => ChatSlashCommand::New,
        "/approve" => ChatSlashCommand::Approve(rest.map(ToOwned::to_owned)),
        "/deny" => ChatSlashCommand::Deny(rest.map(ToOwned::to_owned)),
        "/cancel" if rest.is_none() => ChatSlashCommand::Cancel,
        "/model" => ChatSlashCommand::Model(rest.map(ToOwned::to_owned)),
        "/profile" => ChatSlashCommand::Profile(rest.map(ToOwned::to_owned)),
        "/skills" if rest.is_none() => ChatSlashCommand::Skills,
        "/skills" => ChatSlashCommand::Unknown(trimmed.to_owned()),
        "/skill" => parse_skill_discovery_command(trimmed, rest),
        other => ChatSlashCommand::Unknown(other.to_string()),
    })
}

fn parse_skill_discovery_command(trimmed: &str, rest: Option<&str>) -> ChatSlashCommand {
    let Some(rest) = rest else {
        return ChatSlashCommand::Skill(trimmed.to_owned());
    };
    let mut parts = rest.splitn(2, char::is_whitespace);
    let subcommand = parts.next().unwrap_or_default();
    let argument = parts
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    match subcommand {
        "use" if argument.is_some() => {
            single_skill_argument(trimmed, argument, ChatSlashCommand::SkillUse)
        }
        "remove" if argument.is_some() => {
            single_skill_argument(trimmed, argument, ChatSlashCommand::SkillRemove)
        }
        "confirm" if argument.is_none() => ChatSlashCommand::SkillConfirmCurrent,
        "reject" if argument.is_none() => ChatSlashCommand::SkillRejectCurrent,
        "recommend" => ChatSlashCommand::SkillRecommend(argument.map(ToOwned::to_owned)),
        "preview" => single_skill_argument(trimmed, argument, ChatSlashCommand::SkillPreview),
        "confirm" => single_skill_argument(trimmed, argument, ChatSlashCommand::SkillConfirm),
        "reject" => single_skill_argument(trimmed, argument, ChatSlashCommand::SkillReject),
        "explain" => argument
            .filter(|name| !name.chars().any(char::is_whitespace))
            .map(|name| ChatSlashCommand::SkillExplain(name.to_owned()))
            .unwrap_or_else(|| ChatSlashCommand::Unknown(trimmed.to_owned())),
        "feedback" => parse_skill_feedback_command(trimmed, argument),
        _ => ChatSlashCommand::Skill(trimmed.to_owned()),
    }
}

fn single_skill_argument(
    trimmed: &str,
    argument: Option<&str>,
    build: impl FnOnce(String) -> ChatSlashCommand,
) -> ChatSlashCommand {
    argument
        .filter(|value| !value.chars().any(char::is_whitespace))
        .map(|value| build(value.to_owned()))
        .unwrap_or_else(|| ChatSlashCommand::Unknown(trimmed.to_owned()))
}

fn parse_skill_feedback_command(trimmed: &str, argument: Option<&str>) -> ChatSlashCommand {
    let parts = argument
        .map(|value| value.split_whitespace().collect::<Vec<_>>())
        .unwrap_or_default();
    if parts.len() != 2 {
        return ChatSlashCommand::Unknown(trimmed.to_owned());
    }
    let choice = match parts[1] {
        "helpful" => zen_agent_client::ExplicitSkillFeedbackChoice::Helpful,
        "unhelpful" => zen_agent_client::ExplicitSkillFeedbackChoice::Unhelpful,
        "needs-review" => zen_agent_client::ExplicitSkillFeedbackChoice::NeedsReview,
        _ => return ChatSlashCommand::Unknown(trimmed.to_owned()),
    };
    ChatSlashCommand::SkillFeedback {
        stable_skill_name: parts[0].to_owned(),
        choice,
    }
}

pub fn bounded_latest_prompt(prompt: &str) -> Option<String> {
    let trimmed = prompt.trim();
    (!trimmed.is_empty()).then(|| trimmed.chars().take(LATEST_USER_PROMPT_MAX_CHARS).collect())
}

fn bounded_daily_plan_prompt(prompt: &str) -> String {
    prompt
        .chars()
        .scan(0usize, |used_bytes, ch| {
            let next_bytes = *used_bytes + ch.len_utf8();
            (next_bytes <= DAILY_PLAN_PROMPT_MAX_BYTES).then(|| {
                *used_bytes = next_bytes;
                ch
            })
        })
        .collect()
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
        anyhow::bail!("chat session exited with code {exit_code}")
    }
}

pub async fn run_plain_repl(endpoint: String, args: ChatCommandArgs) -> Result<()> {
    let mut stdout = tokio::io::stdout();
    let mut stderr = tokio::io::stderr();
    run_repl_chat(endpoint, args, &mut stdout, &mut stderr).await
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

    let exit_code =
        run_chat_command_with_io(endpoint, args, terminal, stdin, &mut stdout, &mut stderr).await?;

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
    crate::skill_review::clear_skill_review(&mut state.pending_skill_review);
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

    state.latest_user_prompt = bounded_latest_prompt(prompt_text);

    let _ = watcher.establish().await;
    let driver = state.driver();
    let interactive_questions = state.interactive_questions;
    let submit = async {
        if interactive_questions {
            driver.submit_interactive_prompt(prompt_text, &[
                zen_agent_client::InteractionCapability::Question,
                zen_agent_client::InteractionCapability::PlanReview,
            ]).await
        } else {
            driver.submit_prompt(prompt_text).await
        }
    };
    tokio::pin!(submit);
    let mut reply: Option<zen_agent_client::SubmitPromptSnapshot> = None;
    let mut catch_up_deadline = None;

    let mut wrote_output = false;
    let mut saw_delta = false;
    let mut accumulated = String::new();
    let mut visible = String::new();
    let mut highest_sequence_no = before.runtime_event_count;

    while reply
        .as_ref()
        .is_none_or(|reply| highest_sequence_no < reply.runtime_event_count)
    {
        let batch = tokio::select! {
            result = &mut submit, if reply.is_none() => {
                let result = result.context("submit chat prompt")?;
                if !result.approval_request_id.trim().is_empty() { state.latest_approval_request_id = Some(result.approval_request_id.clone()); }
                reply = Some(result);
                catch_up_deadline = Some(tokio::time::Instant::now() + STREAM_CATCH_UP_TIMEOUT);
                continue;
            }
            batch = watcher.next_batch() => batch.context("read chat event batch")?,
            _ = tokio::time::sleep_until(catch_up_deadline.unwrap_or_else(|| tokio::time::Instant::now() + std::time::Duration::from_secs(120))), if reply.is_some() => {
                return Err(anyhow!("timed out waiting for chat events"));
            }
            signal = tokio::signal::ctrl_c() => {
                signal?;
                return Err(crate::output::CliError::cancelled().into());
            }
        };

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

            if event.event_type == "ModelCallStarted" {
                // A previous model call may have streamed a preface before using tools.
                if !visible.is_empty() && !visible.ends_with('\n') {
                    stdout.write_all(b"\n").await?;
                }
                accumulated.clear();
                visible.clear();
                saw_delta = false;
            }

            if let Some(delta_text) = assistant_delta_text(&event) {
                if let Some(full) = json_field(&event.payload_json, "accumulated_text") {
                    accumulated = full;
                } else {
                    accumulated.push_str(&delta_text);
                }
                let safe = zen_agent_presentation::redact_conversation_stream_prefix(&accumulated);
                if let Some(suffix) = safe.strip_prefix(&visible) {
                    stdout.write_all(suffix.as_bytes()).await?;
                    visible = safe;
                }
                saw_delta = true;
                wrote_output = true;
            }

            if let Some(progress) = crate::model_recovery_progress(&event) {
                stderr.write_all(format!("{progress}\n").as_bytes()).await?;
            }

            if let Some(terminal) = crate::model_terminal_output(&event) {
                if !saw_delta {
                    if let Some(partial_text) = preserved_partial_text(&event) {
                        let safe =
                            zen_agent_presentation::redact_conversation_stream_text(&partial_text)
                                .0;
                        stdout.write_all(safe.as_bytes()).await?;
                    }
                }
                stderr
                    .write_all(format!("{}\n", terminal.message).as_bytes())
                    .await?;
                // A typed terminal event is authoritative. Do not fall back to
                // the reply body, which may contain an unredacted provider error.
                wrote_output = true;
            }

            if let Some(approval_request_id) = approval_request_id(&event) {
                crate::skill_review::clear_skill_review(&mut state.pending_skill_review);
                state.latest_approval_request_id = Some(approval_request_id.clone());
                stderr
                    .write_all(format!("approval_request_id: {approval_request_id}\n").as_bytes())
                    .await?;
                stderr
                    .write_all(
                        format_oneshot_approval_hint(&approval_request_id, &state.session_id)
                            .as_bytes(),
                    )
                    .await?;
            }

            if let Some(assistant_text) = completed_assistant_text(&event) {
                let safe = zen_agent_presentation::redact_conversation_text(&assistant_text).0;
                if !safe.is_empty() {
                    if !visible.is_empty() && !safe.starts_with(&visible) {
                        stdout.write_all(b"\n").await?;
                    }
                    stdout
                        .write_all(safe.strip_prefix(&visible).unwrap_or(&safe).as_bytes())
                        .await?;
                    visible = safe;
                    wrote_output = true;
                }
            }
        }
        stdout.flush().await?;
        stderr.flush().await?;
    }
    let reply = reply.expect("submit reply is required to leave the loop");

    if !wrote_output && !reply.assistant_text.is_empty() {
        let safe = zen_agent_presentation::redact_conversation_text(&reply.assistant_text).0;
        stdout.write_all(safe.as_bytes()).await?;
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
    endpoint: String,
    args: ChatCommandArgs,
    stdout: &mut W,
    stderr: &mut E,
) -> Result<()>
where
    W: AsyncWrite + Unpin,
    E: AsyncWrite + Unpin,
{
    let mut reader = RustylineChatLineReader::new()?;
    run_repl_chat_with_reader(endpoint, args, &mut reader, stdout, stderr).await
}

pub async fn run_repl_chat_with_reader<R, W, E>(
    endpoint: String,
    args: ChatCommandArgs,
    reader: &mut R,
    stdout: &mut W,
    stderr: &mut E,
) -> Result<()>
where
    R: ChatLineReader,
    W: AsyncWrite + Unpin,
    E: AsyncWrite + Unpin,
{
    let mut ignore_daily_plan_request = |_: &ChatDailyPlanRequestObservation| {};
    run_repl_chat_with_reader_observed(
        endpoint,
        args,
        reader,
        stdout,
        stderr,
        &mut ignore_daily_plan_request,
    )
    .await
}

#[doc(hidden)]
pub async fn run_repl_chat_with_reader_observed<R, W, E, O>(
    endpoint: String,
    args: ChatCommandArgs,
    reader: &mut R,
    stdout: &mut W,
    stderr: &mut E,
    daily_plan_observer: &mut O,
) -> Result<()>
where
    R: ChatLineReader,
    W: AsyncWrite + Unpin,
    E: AsyncWrite + Unpin,
    O: FnMut(&ChatDailyPlanRequestObservation),
{
    let mut state = ChatRuntimeState::connect(endpoint, &args, stderr).await?;
    stderr.write_all(b"zen chat REPL\n").await?;
    stderr.flush().await?;
    state.interactive_questions = true;

    loop {
        if let Some(interaction) = state.driver().pending_interaction().await? {
            if !resolve_pending_interaction(&mut state, &interaction, reader, stdout, stderr).await? {
                break;
            }
            continue;
        }
        stderr.write_all(b"zen> ").await?;
        stderr.flush().await?;

        let Some(line) = reader.read_line("")? else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        reader.add_history_entry(trimmed)?;

        if let "/plan on" | "/plan off" = trimmed {
            let message = match zen_agent_client::set_session_plan_mode(
                &state.endpoint, &state.session_id, trimmed == "/plan on",
            ).await {
                Ok(true) => "Plan Mode enabled".to_owned(),
                Ok(false) => "Plan Mode disabled".to_owned(),
                Err(error) => zen_agent_client::format_client_error(&error),
            };
            stderr.write_all(format!("{message}\n").as_bytes()).await?;
            continue;
        }

        if let Some(command) = zen_agent_client::WebResearchCommand::parse(trimmed) {
            let message = command.run(&state.endpoint, state.session_id.clone()).await
                .unwrap_or_else(|error| zen_agent_client::format_client_error(&error));
            stderr.write_all(format!("{message}\n").as_bytes()).await?;
            continue;
        }

        if let Some(command) = parse_chat_slash_command(trimmed) {
            if handle_slash_command(&mut state, command, stderr, daily_plan_observer).await? {
                break;
            }
            continue;
        }

        state.pending_skill_feedback = None;
        submit_and_stream_once(&mut state, trimmed, stdout, stderr).await?;
        stdout.write_all(b"\n").await?;
        stdout.flush().await?;
    }

    Ok(())
}

async fn resolve_pending_interaction<R, W, E>(
    state: &mut ChatRuntimeState,
    interaction: &zen_agent_client::PendingTurnInteraction,
    reader: &mut R,
    stdout: &mut W,
    stderr: &mut E,
) -> Result<bool>
where
    R: ChatLineReader,
    W: AsyncWrite + Unpin,
    E: AsyncWrite + Unpin,
{
    use zen_agent_client::{parse_turn_interaction_decision, PlanReviewInteraction, QuestionInteraction};
    let display = |text: &str| zen_agent_presentation::redact_conversation_text(text).0.chars()
        .filter(|character| !character.is_control() || *character == '\n').collect::<String>();
    if let Ok(plan) = PlanReviewInteraction::parse(interaction) {
        stderr.write_all(format!("Plan revision {}\n{}\n", plan.plan_revision, display(&plan.markdown)).as_bytes()).await?;
        stderr.write_all(b"review (/approve, /return with feedback, /cancel, /quit)> ").await?;
    } else {
        let question = QuestionInteraction::parse(interaction)?;
        stderr.write_all(format!("{}\n", display(&question.question)).as_bytes()).await?;
        for (index, option) in question.options.iter().enumerate() {
            stderr.write_all(format!("  {}. {}\n", index + 1, display(&option.label)).as_bytes()).await?;
        }
        stderr.write_all(b"answer (/cancel to skip, /quit to leave)> ").await?;
    }
    stderr.flush().await?;
    let Some(line) = reader.read_line("")? else { return Ok(false); };
    let answer = line.trim();
    if answer == "/quit" { return Ok(false); }
    let Some(decision) = parse_turn_interaction_decision(interaction, answer) else {
        stderr.write_all(b"Enter a valid response.\n").await?;
        return Ok(true);
    };
    let before = zen_agent_client::fetch_session_snapshot(state.endpoint.clone(), state.session_id.clone()).await?;
    let mut watcher = state.driver().watch_events(before.runtime_event_count, ChatEventLoopConfig {
        event_mode: state.event_mode,
        ..Default::default()
    }).await?;
    if let Err(error) = zen_agent_client::resolve_turn_interaction(&state.endpoint, interaction, decision).await {
        stderr.write_all(format!("{}\n", zen_agent_client::format_client_error(&error)).as_bytes()).await?;
        return Ok(true);
    }
    loop {
        let batch = tokio::select! {
            result = watcher.next_batch() => result?,
            signal = tokio::signal::ctrl_c() => { signal?; return Ok(false); }
        };
        for event in batch.events {
            if json_field(&event.payload_json, "turn_id").as_deref() == Some(&interaction.turn_id) {
                if let Some(text) = completed_assistant_text(&event) {
                    stdout.write_all(format!("{}\n", display(&text)).as_bytes()).await?;
                    stdout.flush().await?;
                    return Ok(true);
                }
                if let Some(id) = approval_request_id(&event) {
                    state.latest_approval_request_id = Some(id.clone());
                    stderr.write_all(format_oneshot_approval_hint(&id, &state.session_id).as_bytes()).await?;
                    return Ok(true);
                }
            }
            if event.event_type == "TaskStateChanged"
                && json_field(&event.payload_json, "task_id").as_deref() == Some(&interaction.task_id)
                && matches!(json_field(&event.payload_json, "to_state").as_deref(), Some("WAITING_INTERACTION" | "FAILED" | "CANCELED"))
            {
                return Ok(true);
            }
        }
    }
}

async fn handle_slash_command<E, O>(
    state: &mut ChatRuntimeState,
    command: ChatSlashCommand,
    stderr: &mut E,
    daily_plan_observer: &mut O,
) -> Result<bool>
where
    E: AsyncWrite + Unpin,
    O: FnMut(&ChatDailyPlanRequestObservation),
{
    if matches!(
        &command,
        ChatSlashCommand::Quit
            | ChatSlashCommand::New
            | ChatSlashCommand::Approve(_)
            | ChatSlashCommand::Deny(_)
            | ChatSlashCommand::SkillUse(_)
            | ChatSlashCommand::SkillRemove(_)
            | ChatSlashCommand::SkillPreview(_)
            | ChatSlashCommand::SkillConfirm(_)
            | ChatSlashCommand::SkillReject(_)
            | ChatSlashCommand::SkillFeedback { .. }
            | ChatSlashCommand::Skill(_)
    ) {
        crate::skill_review::clear_skill_review(&mut state.pending_skill_review);
    }
    match command {
        ChatSlashCommand::Quit => {
            state.pending_skill_feedback = None;
            Ok(true)
        }
        ChatSlashCommand::Status => {
            stderr
                .write_all(
                    format!(
                        "session {}\n{}{}\nevent-mode: {}\n",
                        state.session_id,
                        format_session_skill_state(&state.confirmed_state),
                        format_skill_status(state.legacy_turn_overrides.as_slice()),
                        state.event_mode
                    )
                    .as_bytes(),
                )
                .await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::Session => {
            stderr
                .write_all(format!("session {}\n", state.session_id).as_bytes())
                .await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::New => {
            state.pending_skill_feedback = None;
            state.session_id = start_chat_session(&state.endpoint).await?;
            state.latest_approval_request_id = None;
            state.latest_user_prompt = None;
            state.confirmed_state = state
                .skills
                .get_session_skill_state(state.session_id.clone())
                .await?;
            stderr
                .write_all(format!("session {}\n", state.session_id).as_bytes())
                .await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::Approve(note) => {
            state.pending_skill_feedback = None;
            respond_to_latest_approval(state, true, note, stderr).await?;
            Ok(false)
        }
        ChatSlashCommand::Deny(note) => {
            state.pending_skill_feedback = None;
            respond_to_latest_approval(state, false, note, stderr).await?;
            Ok(false)
        }
        ChatSlashCommand::Skills => {
            if let Ok(usage) = state
                .skills
                .get_skill_usage(zen_agent_client::GetSkillUsageRequest {
                    session_id: Some(state.session_id.clone()),
                    workspace_id: None,
                    page_size: 100,
                    page_token: None,
                    refresh: false,
                })
                .await
            {
                stderr
                    .write_all(
                        crate::commands::skill_usage::format_skill_usage_status(&usage).as_bytes(),
                    )
                    .await?;
            }
            stderr
                .write_all(
                    format!(
                        "{}\n{}",
                        format_session_skill_state(&state.confirmed_state),
                        format_skill_status(state.legacy_turn_overrides.as_slice())
                    )
                    .as_bytes(),
                )
                .await?;
            if let Some(prompt) = state.latest_user_prompt.clone() {
                let prompt = bounded_daily_plan_prompt(&prompt);
                daily_plan_observer(&ChatDailyPlanRequestObservation {
                    focus_skill_name: None,
                    prompt_preview: Some(prompt.clone()),
                    active_skill_names: state
                        .confirmed_state
                        .active
                        .iter()
                        .map(|attachment| attachment.stable_skill_name.clone())
                        .collect(),
                    limit: 5,
                });
                let snapshot = crate::run_skills_recommend_plan_command(
                    state.endpoint.clone(),
                    prompt,
                    state
                        .confirmed_state
                        .active
                        .iter()
                        .map(|attachment| attachment.stable_skill_name.clone())
                        .collect(),
                    5,
                )
                .await?;
                stderr
                    .write_all(crate::format_skill_daily_plan(&snapshot).as_bytes())
                    .await?;
            }
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::SkillRecommend(explicit_prompt) => {
            let prompt = explicit_prompt
                .as_deref()
                .and_then(bounded_latest_prompt)
                .or_else(|| state.latest_user_prompt.clone());
            let Some(prompt) = prompt else {
                stderr
                    .write_all(b"usage: /skill recommend <prompt>\n")
                    .await?;
                stderr.flush().await?;
                return Ok(false);
            };
            let prompt = bounded_daily_plan_prompt(&prompt);
            daily_plan_observer(&ChatDailyPlanRequestObservation {
                focus_skill_name: None,
                prompt_preview: Some(prompt.clone()),
                active_skill_names: state
                    .confirmed_state
                    .active
                    .iter()
                    .map(|attachment| attachment.stable_skill_name.clone())
                    .collect(),
                limit: 5,
            });
            let snapshot = crate::run_skills_recommend_plan_command(
                state.endpoint.clone(),
                prompt,
                state
                    .confirmed_state
                    .active
                    .iter()
                    .map(|attachment| attachment.stable_skill_name.clone())
                    .collect(),
                5,
            )
            .await?;
            stderr
                .write_all(crate::format_skill_daily_plan(&snapshot).as_bytes())
                .await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::SkillUse(name) => review_skill_for_chat(state, stderr, name).await,
        command
        @ (ChatSlashCommand::SkillConfirmCurrent | ChatSlashCommand::SkillRejectCurrent) => {
            // Consume before any await: duplicate input can never reuse the cursor.
            let pending = state.pending_skill_review.take();
            let pending = match pending {
                Some(p)
                    if p.session_id == state.session_id
                        && state.latest_approval_request_id.is_none() =>
                {
                    Some(p)
                }
                _ => None,
            };
            let other_approval = load_pending_approval(&state.endpoint, &state.session_id).await;
            if pending.is_none() || !matches!(other_approval, Ok(None)) {
                stderr
                    .write_all(b"no current skill review available; review the skill again.\n")
                    .await?;
                stderr.flush().await?;
                return Ok(false);
            }
            let pending = pending.expect("checked local cursor");
            let result = if matches!(command, ChatSlashCommand::SkillConfirmCurrent) {
                state
                    .skills
                    .confirm_skill_use(zen_agent_client::ConfirmSkillUseRequest {
                        session_id: pending.session_id,
                        skill_name: pending.skill_name,
                        proposal_id: pending.proposal_id,
                        expected_revision: pending.expected_revision,
                        operator_source: "operator_cli".into(),
                    })
                    .await
                    .map(|reply| (reply.state, reply.human_summary))
            } else {
                state
                    .skills
                    .resolve_skill_attachment_proposal(
                        zen_agent_client::ResolveSkillAttachmentProposalRequest {
                            session_id: pending.session_id,
                            proposal_id: pending.proposal_id,
                            decision: "reject".into(),
                            expected_revision: pending.expected_revision,
                            operator_source: "operator_cli".into(),
                        },
                    )
                    .await
                    .map(|reply| (reply.state, reply.human_summary))
            };
            match result {
                Ok((current, summary)) => {
                    state.confirmed_state = current;
                    stderr.write_all(format!("{summary}\n").as_bytes()).await?;
                }
                Err(error) => {
                    stderr
                        .write_all(
                            format!("skill confirmation failed: {error}; review again.\n")
                                .as_bytes(),
                        )
                        .await?;
                }
            }
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::SkillRemove(name) => {
            match crate::commands::skill_usage::request_skill_remove_on_client(
                &state.skills,
                state.session_id.clone(),
                name,
            )
            .await
            {
                Ok(reply) => {
                    let rendered = crate::commands::skill_usage::format_skill_remove(&reply);
                    state.confirmed_state = reply.mutation.state;
                    stderr.write_all(rendered.as_bytes()).await?;
                }
                Err(error) => {
                    stderr
                        .write_all(format!("skill removal failed: {error}\n").as_bytes())
                        .await?;
                }
            }
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::SkillPreview(name) => {
            let snapshot = state
                .skills
                .preview_skill_for_session(zen_agent_client::PreviewSkillForSessionRequest {
                    session_id: state.session_id.clone(),
                    skill_name: name,
                    intent_summary: state.latest_user_prompt.clone(),
                })
                .await?;
            stderr
                .write_all(
                    format!(
                        "{}\nproposal: {}\n",
                        snapshot.human_summary,
                        snapshot
                            .proposal
                            .as_ref()
                            .map(|proposal| proposal.proposal_id.as_str())
                            .unwrap_or("none")
                    )
                    .as_bytes(),
                )
                .await?;
            stderr.flush().await?;
            Ok(false)
        }
        command @ (ChatSlashCommand::SkillConfirm(_) | ChatSlashCommand::SkillReject(_)) => {
            let (proposal_id, decision) = match command {
                ChatSlashCommand::SkillConfirm(proposal_id) => (proposal_id, "accept"),
                ChatSlashCommand::SkillReject(proposal_id) => (proposal_id, "reject"),
                _ => unreachable!(),
            };
            let snapshot = state
                .skills
                .resolve_skill_attachment_proposal(
                    zen_agent_client::ResolveSkillAttachmentProposalRequest {
                        session_id: state.session_id.clone(),
                        proposal_id,
                        decision: decision.to_owned(),
                        expected_revision: state.confirmed_state.revision,
                        operator_source: "operator_cli".to_owned(),
                    },
                )
                .await?;
            state.confirmed_state = snapshot.state;
            stderr
                .write_all(format!("{}\n", snapshot.human_summary).as_bytes())
                .await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::SkillExplain(name) => {
            daily_plan_observer(&ChatDailyPlanRequestObservation {
                focus_skill_name: Some(name.clone()),
                prompt_preview: None,
                active_skill_names: Vec::new(),
                limit: 1,
            });
            let snapshot =
                crate::run_skills_focus_plan_command(state.endpoint.clone(), name).await?;
            stderr
                .write_all(crate::format_skill_daily_plan(&snapshot).as_bytes())
                .await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::SkillFeedback {
            stable_skill_name,
            choice,
        } => {
            let confirmed = state
                .pending_skill_feedback
                .as_ref()
                .is_some_and(|pending| {
                    pending.stable_skill_name == stable_skill_name && pending.choice == choice
                });
            if !confirmed {
                let request = crate::build_explicit_skill_feedback_request(
                    stable_skill_name.clone(),
                    None,
                    choice,
                )?;
                state.pending_skill_feedback = Some(PendingSkillFeedback {
                    stable_skill_name: stable_skill_name.clone(),
                    choice,
                    request,
                });
                stderr
                    .write_all(
                        format!(
                            "confirm skill feedback for {stable_skill_name}: repeat the same command; /cancel to cancel\n"
                        )
                        .as_bytes(),
                    )
                    .await?;
                stderr.flush().await?;
                return Ok(false);
            }

            let pending = state
                .pending_skill_feedback
                .take()
                .expect("confirmed pending feedback");
            match crate::run_record_skill_feedback(state.endpoint.clone(), pending.request).await {
                Ok(reply) => {
                    stderr
                        .write_all(
                            format!(
                                "skill feedback {}\n{}",
                                reply.status,
                                crate::format_skill_effectiveness_feedback(&reply.stable_snapshot)
                            )
                            .as_bytes(),
                        )
                        .await?;
                }
                Err(error) => {
                    stderr
                        .write_all(format!("skill feedback failed: {error}\n").as_bytes())
                        .await?;
                }
            }
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::Cancel => {
            let message = if state.pending_skill_review.take().is_some() {
                "skill review closed; pending proposal expires automatically\n"
            } else if state.pending_skill_feedback.take().is_some() {
                "skill feedback canceled\n"
            } else {
                "nothing to cancel\n"
            };
            stderr.write_all(message.as_bytes()).await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::Model(target_model) => {
            let result = match target_model {
                Some(model) => crate::run_switch_model_command(state.endpoint.clone(), model).await,
                None => crate::run_models_command(state.endpoint.clone()).await,
            };
            let output = match result {
                Ok(rendered) => format!("{rendered}\n"),
                Err(err) => format!(
                    "model command failed: {}\n",
                    zen_agent_client::redact_sensitive(&err.to_string())
                ),
            };
            stderr.write_all(output.as_bytes()).await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::Profile(target_profile) => {
            let result = match target_profile {
                Some(profile_id) => {
                    crate::run_switch_provider_profile_command(state.endpoint.clone(), profile_id)
                        .await
                }
                None => crate::run_provider_profiles_command(state.endpoint.clone()).await,
            };
            let output = match result {
                Ok(rendered) => format!("{rendered}\n"),
                Err(err) => format!(
                    "profile command failed: {}\n",
                    zen_agent_client::redact_sensitive(&err.to_string())
                ),
            };
            stderr.write_all(output.as_bytes()).await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::Skill(raw_directive) => {
            state.pending_skill_feedback = None;
            let message = match parse_skill_directive(&raw_directive) {
                SkillDirectiveParseResult::Directive(directive) => {
                    let Some(name) = directive.name else {
                        return Ok(false);
                    };
                    let result = match directive.action {
                        zen_agent_client::SkillDirectiveAction::Add => {
                            return review_skill_for_chat(state, stderr, name).await;
                        }
                        zen_agent_client::SkillDirectiveAction::Remove => {
                            state
                                .skills
                                .detach_session_skill(zen_agent_client::DetachSessionSkillRequest {
                                    session_id: state.session_id.clone(),
                                    skill_name: name,
                                    expected_revision: state.confirmed_state.revision,
                                    operator_source: "operator_cli".to_owned(),
                                })
                                .await
                        }
                        zen_agent_client::SkillDirectiveAction::List => unreachable!(),
                    };
                    match result {
                        Ok(snapshot) => {
                            state.confirmed_state = snapshot.state;
                            snapshot.human_summary
                        }
                        Err(error) => format!("session skill mutation failed: {error}"),
                    }
                }
                SkillDirectiveParseResult::InvalidUsage(message) => message,
                SkillDirectiveParseResult::NotADirective => {
                    format_session_skill_state(&state.confirmed_state)
                }
            };
            stderr.write_all(format!("{message}\n").as_bytes()).await?;
            stderr.flush().await?;
            Ok(false)
        }
        ChatSlashCommand::Unknown(command) => {
            stderr
                .write_all(format!("unknown command {command}\n").as_bytes())
                .await?;
            stderr.flush().await?;
            Ok(false)
        }
    }
}

async fn review_skill_for_chat(
    state: &mut ChatRuntimeState,
    stderr: &mut (impl AsyncWrite + Unpin),
    name: String,
) -> Result<bool> {
    state.pending_skill_feedback = None;
    if !check_skill_review_tool_approval(state, stderr).await? {
        return Ok(false);
    }
    match state
        .skills
        .prepare_skill_use(zen_agent_client::PrepareSkillUseRequest {
            session_id: state.session_id.clone(),
            skill_name: name,
            operator_source: "operator_cli".into(),
        })
        .await
    {
        Ok(review) => {
            // Recheck after prepare so an approval arriving during the request
            // cannot open a confirmable local review.
            if !check_skill_review_tool_approval(state, stderr).await? {
                return Ok(false);
            }
            stderr
                .write_all(
                    crate::commands::skill_usage::format_skill_use_review(&review).as_bytes(),
                )
                .await?;
            state.pending_skill_review =
                crate::skill_review::PendingSkillReview::from_review(&review);
            if state.pending_skill_review.is_some() {
                stderr.write_all(b"/skill confirm to use from the next turn; /cancel to close; /skill reject to reject.\n").await?;
            }
        }
        Err(error) => {
            stderr
                .write_all(format!("skill review unavailable: {error}.\n").as_bytes())
                .await?;
        }
    }
    stderr.flush().await?;
    Ok(false)
}

async fn respond_to_latest_approval<E>(
    state: &mut ChatRuntimeState,
    approve: bool,
    note: Option<String>,
    stderr: &mut E,
) -> Result<()>
where
    E: AsyncWrite + Unpin,
{
    let (approval_request_id, note) = match (state.latest_approval_request_id.clone(), note) {
        (Some(id), note) => {
            // If the operator passed a UUID-shaped argument, treat it as an explicit id.
            if let Some(candidate) = note.as_ref().filter(|value| looks_like_approval_id(value)) {
                (candidate.clone(), None)
            } else {
                (id, note)
            }
        }
        (None, Some(candidate)) if looks_like_approval_id(&candidate) => (candidate, None),
        (None, note) => {
            if let Some(pending) = load_pending_approval(&state.endpoint, &state.session_id).await?
            {
                state.latest_approval_request_id = Some(pending.0.clone());
                (pending.0, note)
            } else {
                stderr.write_all(b"no pending approval\n").await?;
                stderr.flush().await?;
                return Ok(());
            }
        }
    };

    let decision = if approve { "approve" } else { "deny" };
    let note = note.unwrap_or_else(|| {
        if approve {
            "approved from zen chat".to_owned()
        } else {
            "denied from zen chat".to_owned()
        }
    });

    let snapshot = zen_agent_client::respond_approval(
        state.endpoint.clone(),
        approval_request_id,
        decision.to_owned(),
        note,
        false,
    )
    .await
    .context("respond approval")?;

    stderr
        .write_all(
            format!(
                concat!(
                    "approval_request_id: {}\n",
                    "approval_state: {}\n",
                    "task_id: {}\n",
                    "task_state: {}\n"
                ),
                snapshot.approval_request_id,
                snapshot.approval_state,
                snapshot.task_id,
                snapshot.task_lifecycle_state,
            )
            .as_bytes(),
        )
        .await?;

    let pending = match load_pending_approval(&state.endpoint, &state.session_id).await {
        Ok(pending) => Ok(pending),
        Err(error) => Err(error.to_string()),
    };
    let refresh = apply_approval_refresh_after_respond(
        &mut state.latest_approval_request_id,
        &snapshot.approval_request_id,
        pending,
    );
    if !refresh.is_empty() {
        stderr.write_all(refresh.as_bytes()).await?;
    }
    stderr.flush().await?;
    Ok(())
}

pub fn refresh_approval_cursor(
    latest: &mut Option<String>,
    next_pending: Option<(&str, Option<&str>)>,
) -> String {
    match next_pending {
        Some((id, command)) if !id.trim().is_empty() => {
            *latest = Some(id.to_owned());
            let mut message = format!("next_approval_request_id: {id}\n");
            if let Some(command) = command.filter(|value| !value.trim().is_empty()) {
                message.push_str(&format!("next_command: {command}\n"));
            }
            message
        }
        _ => {
            *latest = None;
            String::new()
        }
    }
}

/// After a successful approve/deny, refresh the local cursor from a pending-approval fetch.
/// Fetch failures must not fail the slash command: clear the cursor and emit a warning.
pub fn apply_approval_refresh_after_respond(
    latest: &mut Option<String>,
    approved_request_id: &str,
    pending: Result<Option<(String, Option<String>)>, String>,
) -> String {
    match pending {
        Ok(Some((id, command))) if id != approved_request_id => {
            refresh_approval_cursor(latest, Some((id.as_str(), command.as_deref())))
        }
        Ok(_) => refresh_approval_cursor(latest, None),
        Err(error) => {
            *latest = None;
            format!("warning: could not refresh next approval ({error})\n")
        }
    }
}

pub fn format_oneshot_approval_hint(approval_request_id: &str, session_id: &str) -> String {
    format!("next: zen approve {approval_request_id}\nor:  zen chat --session-id {session_id}\n")
}

fn looks_like_approval_id(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.len() >= 32
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() || ch == '-')
}

async fn load_pending_approval(
    endpoint: &str,
    session_id: &str,
) -> Result<Option<(String, Option<String>)>> {
    let diagnostics =
        zen_agent_client::get_session_diagnostics(endpoint.to_owned(), session_id.to_owned(), 0, 8)
            .await
            .context("fetch session diagnostics for pending approval")?;
    Ok(diagnostics.latest_approval.and_then(|approval| {
        if approval.approval_state.eq_ignore_ascii_case("PENDING")
            && !approval.approval_request_id.trim().is_empty()
        {
            Some((
                approval.approval_request_id,
                approval.command.filter(|value| !value.trim().is_empty()),
            ))
        } else {
            None
        }
    }))
}

async fn check_skill_review_tool_approval<E>(
    state: &ChatRuntimeState,
    stderr: &mut E,
) -> Result<bool>
where
    E: AsyncWrite + Unpin,
{
    let pending = if state.latest_approval_request_id.is_some() {
        Ok(true)
    } else {
        load_pending_approval(&state.endpoint, &state.session_id)
            .await
            .map(|approval| approval.is_some())
    };
    let message: &[u8] = match pending {
        Ok(false) => return Ok(true),
        Ok(true) => b"A tool approval is pending; resolve it before reviewing a skill.\n",
        Err(_) => {
            b"skill review unavailable: pending tool approvals could not be checked; try again.\n"
        }
    };
    stderr.write_all(message).await?;
    stderr.flush().await?;
    Ok(false)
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

fn preserved_partial_text(event: &zen_agent_client::RuntimeEventSnapshot) -> Option<String> {
    if event.event_type != "AssistantTurnInterrupted" {
        return None;
    }
    let value = serde_json::from_str::<serde_json::Value>(&event.payload_json).ok()?;
    if !value
        .get("partial_output_preserved")
        .and_then(|item| item.as_bool())
        .unwrap_or(false)
    {
        return None;
    }
    value
        .get("partial_text")
        .and_then(|item| item.as_str())
        .filter(|text| !text.is_empty())
        .map(bounded_partial_text)
}

fn bounded_partial_text(text: &str) -> String {
    const MAX_CHARS: usize = 4_000;
    let mut chars = text.chars();
    let bounded = chars.by_ref().take(MAX_CHARS).collect::<String>();
    if chars.next().is_some() {
        format!("{bounded}\n[partial output truncated]")
    } else {
        bounded
    }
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
        .and_then(|value| {
            value
                .get(field)
                .and_then(|value| value.as_str())
                .map(str::to_owned)
        })
}

#[cfg(test)]
#[path = "../tests/support/stream_service.rs"]
#[allow(dead_code)]
mod stream_service;

#[cfg(test)]
mod tests {
    use super::{
        apply_approval_refresh_after_respond, format_oneshot_approval_hint, refresh_approval_cursor,
    };

    async fn render_streamed_turn(
        events: Vec<(&'static str, serde_json::Value)>,
        final_text: &'static str,
    ) -> anyhow::Result<String> {
        let (endpoint, server) = super::stream_service::server_with_turn(events, final_text).await;
        let mut state = super::ChatRuntimeState {
            skills: zen_agent_client::SkillClient::connect(&endpoint).await?,
            endpoint,
            session_id: "s".to_owned(),
            legacy_turn_overrides: super::ActiveSkillSet::from_names(Vec::<String>::new()),
            confirmed_state: zen_agent_client::SessionSkillStateSnapshot {
                session_id: "s".to_owned(),
                revision: 0,
                active: Vec::new(),
                pending: Vec::new(),
                active_stage: None,
                updated_at_unix_secs: 0,
            },
            event_mode: super::ChatEventMode::Stream,
            interactive_questions: false,
            latest_approval_request_id: None,
            latest_user_prompt: None,
            pending_skill_feedback: None,
            pending_skill_review: None,
        };
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let result =
            super::submit_and_stream_once(&mut state, "test", &mut stdout, &mut stderr).await;
        server.abort();
        result?;
        Ok(String::from_utf8(stdout)?)
    }

    #[tokio::test]
    async fn streamed_reply_after_tool_preface_appears_once() -> anyhow::Result<()> {
        use serde_json::json;

        let output = render_streamed_turn(
            vec![
                ("ModelCallStarted", json!({})),
                ("AssistantDelta", json!({"delta_text": "I'll check."})),
                ("ModelCallCompleted", json!({})),
                ("ToolCallCompleted", json!({})),
                ("ModelCallStarted", json!({})),
                ("AssistantDelta", json!({"delta_text": "The wiki "})),
                ("AssistantDelta", json!({"delta_text": "is ready."})),
            ],
            "The wiki is ready.",
        )
        .await?;
        assert_eq!(output, "I'll check.\nThe wiki is ready.");
        Ok(())
    }

    #[tokio::test]
    async fn streamed_reply_with_split_urls_never_reprints_its_prefix() -> anyhow::Result<()> {
        use serde_json::json;

        let output = render_streamed_turn(
            vec![
                ("ModelCallStarted", json!({})),
                (
                    "AssistantDelta",
                    json!({"delta_text": "See https://wiki.example"}),
                ),
                (
                    "AssistantDelta",
                    json!({"delta_text": "/guide and https://user:fake"}),
                ),
                (
                    "AssistantDelta",
                    json!({"delta_text": "@wiki.example/private."}),
                ),
            ],
            "See https://wiki.example/guide and https://user:fake@wiki.example/private.",
        )
        .await?;
        assert_eq!(
            output,
            "See https://wiki.example/guide and https://REDACTED@wiki.example/private."
        );
        Ok(())
    }

    #[test]
    fn refresh_approval_cursor_keeps_next_pending() {
        let mut latest = Some("old".to_owned());
        let message =
            refresh_approval_cursor(&mut latest, Some(("new-id", Some("pandoc --version"))));
        assert_eq!(latest.as_deref(), Some("new-id"));
        assert!(message.contains("next_approval_request_id: new-id"));
        assert!(message.contains("next_command: pandoc --version"));
    }

    #[test]
    fn refresh_approval_cursor_clears_when_none() {
        let mut latest = Some("old".to_owned());
        let message = refresh_approval_cursor(&mut latest, None);
        assert!(latest.is_none());
        assert!(message.is_empty());
        assert!(!message.contains("next_approval_request_id"));
    }

    #[test]
    fn oneshot_approval_hint_mentions_approve_and_session() {
        let hint = format_oneshot_approval_hint("apr-1", "sess-1");
        assert!(hint.contains("zen approve apr-1"));
        assert!(hint.contains("zen chat --session-id sess-1"));
    }

    #[test]
    fn post_approve_refresh_fetch_error_clears_cursor_with_warning() {
        let mut latest = Some("approved-id".to_owned());
        let message = apply_approval_refresh_after_respond(
            &mut latest,
            "approved-id",
            Err("diagnostics unavailable".to_owned()),
        );
        assert!(latest.is_none());
        assert!(message.contains("warning:"));
        assert!(message.contains("diagnostics unavailable"));
        assert!(!message.contains("next_approval_request_id"));
    }

    #[test]
    fn post_approve_refresh_applies_next_pending() {
        let mut latest = Some("approved-id".to_owned());
        let message = apply_approval_refresh_after_respond(
            &mut latest,
            "approved-id",
            Ok(Some((
                "next-id".to_owned(),
                Some("where pandoc".to_owned()),
            ))),
        );
        assert_eq!(latest.as_deref(), Some("next-id"));
        assert!(message.contains("next_approval_request_id: next-id"));
        assert!(message.contains("next_command: where pandoc"));
    }
}
