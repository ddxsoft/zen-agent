use crate::error::ClientError;
use crate::snapshots::{RuntimeEventSnapshot, SubmitPromptSnapshot};
use futures::FutureExt;
use std::str::FromStr;
use tokio::time::{timeout, Duration};

const SKILL_STATUS_MAX_NAMES_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebResearchCommand {
    Status,
    Revoke,
    Open,
    Invalid,
}

impl WebResearchCommand {
    pub fn parse(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        if words.next()? != "/research" {
            return None;
        }
        Some(match words.next() {
            Some("status") | None if words.next().is_none() => Self::Status,
            Some("off") if words.next().is_none() => Self::Revoke,
            Some("on") => Self::Open,
            _ => Self::Invalid,
        })
    }

    pub async fn run(self, endpoint: &str, session_id: String) -> Result<String, ClientError> {
        use zen_agent_proto::control::{session_control_client::SessionControlClient,
            GetWebResearchGrantRequest, RevokeWebResearchGrantRequest};

        match self {
            Self::Open => return Ok("Creating a web research grant requires verified human confirmation. This entry point uses per-call approval.".into()),
            Self::Invalid => return Ok("Usage /research status | /research off | /research on".into()),
            _ => {}
        }
        let mut client = SessionControlClient::new(crate::connect::connect_channel(endpoint).await?);
        let reply = client.get_web_research_grant(GetWebResearchGrantRequest {
            session_id: session_id.clone(),
        }).await.map_err(crate::connect::map_status)?.into_inner();
        let Some(grant) = reply.grant else {
            return Ok("No web research grant. Web tools use per-call approval.".into());
        };
        if self == Self::Revoke {
            client.revoke_web_research_grant(RevokeWebResearchGrantRequest {
                session_id,
                grant_id: grant.grant_id,
                authorization_revision: grant.authorization_revision,
            }).await.map_err(crate::connect::map_status)?;
            return Ok("Web research grant revoked.".into());
        }
        Ok(format!("Web research grant {} · credit {}/{} · calls {}/{} · expires {}",
            grant.status, grant.credits_used, grant.credit_cap, grant.calls_used,
            grant.call_cap, grant.expires_at))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveSkillSet {
    names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillDirectiveAction {
    Add,
    Remove,
    List,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDirective {
    pub action: SkillDirectiveAction,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillDirectiveParseResult {
    NotADirective,
    Directive(SkillDirective),
    InvalidUsage(String),
}

const SKILL_DIRECTIVE_USAGE: &str =
    "usage: /skill <name> (or /skill -<name>); put the prompt on the next line";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDirectiveOutcome {
    pub changed: bool,
    pub active_skills: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSubmitPromptCommand {
    pub session_id: String,
    pub prompt_text: String,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChatEventMode {
    #[default]
    Stream,
    Poll,
}

impl FromStr for ChatEventMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "stream" => Ok(Self::Stream),
            "poll" => Ok(Self::Poll),
            other => Err(format!("unsupported chat event mode {other}")),
        }
    }
}

impl std::fmt::Display for ChatEventMode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Stream => "stream",
            Self::Poll => "poll",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEventLoopConfig {
    pub event_mode: ChatEventMode,
    pub replay_limit: u32,
    pub batch_limit: usize,
    pub stream_idle_timeout: Duration,
    pub poll_interval: Duration,
}

impl Default for ChatEventLoopConfig {
    fn default() -> Self {
        Self {
            event_mode: ChatEventMode::Stream,
            replay_limit: 64,
            batch_limit: 16,
            stream_idle_timeout: Duration::from_secs(3),
            poll_interval: Duration::from_millis(250),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEventLoopNotice {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEventLoopBatch {
    pub session_id: String,
    pub events: Vec<RuntimeEventSnapshot>,
    pub effective_event_mode: ChatEventMode,
    pub notice: Option<ChatEventLoopNotice>,
}

pub struct ChatEventWatcher {
    endpoint: String,
    session_id: String,
    cursor: u64,
    config: ChatEventLoopConfig,
    stream: Option<crate::events::SessionEventStream>,
    effective_event_mode: ChatEventMode,
    fallback_notice_sent: bool,
    established: bool,
    pending_events: Vec<RuntimeEventSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSessionDriver {
    endpoint: String,
    session_id: String,
    active_skills: ActiveSkillSet,
}

impl ActiveSkillSet {
    pub fn from_names<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut set = Self::default();
        for name in names {
            set.add(name);
        }
        set
    }

    pub fn as_slice(&self) -> &[String] {
        &self.names
    }

    pub fn to_vec(&self) -> Vec<String> {
        self.names.clone()
    }

    pub fn add(&mut self, name: impl Into<String>) -> bool {
        let normalized = normalize_skill_name(name);
        if normalized.is_empty() || self.names.iter().any(|item| item == &normalized) {
            return false;
        }
        self.names.push(normalized);
        true
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let normalized = normalize_skill_name(name);
        let before = self.names.len();
        self.names.retain(|item| item != &normalized);
        self.names.len() != before
    }

    pub fn apply_directive(&mut self, directive: SkillDirective) -> SkillDirectiveOutcome {
        let changed = match (&directive.action, directive.name.as_deref()) {
            (SkillDirectiveAction::Add, Some(name)) => self.add(name),
            (SkillDirectiveAction::Remove, Some(name)) => self.remove(name),
            (SkillDirectiveAction::List, _) => false,
            (_, None) => false,
        };
        let active_skills = self.to_vec();
        SkillDirectiveOutcome {
            changed,
            message: format_skill_status(&active_skills),
            active_skills,
        }
    }
}

pub fn parse_skill_directive(input: &str) -> SkillDirectiveParseResult {
    let trimmed = input.trim();
    if trimmed == "/skill" {
        return SkillDirectiveParseResult::Directive(SkillDirective {
            action: SkillDirectiveAction::List,
            name: None,
        });
    }
    let Some(rest) = trimmed.strip_prefix("/skill ") else {
        return SkillDirectiveParseResult::NotADirective;
    };
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.is_empty() {
        return SkillDirectiveParseResult::Directive(SkillDirective {
            action: SkillDirectiveAction::List,
            name: None,
        });
    }
    if tokens.len() > 1 {
        return SkillDirectiveParseResult::InvalidUsage(SKILL_DIRECTIVE_USAGE.to_owned());
    }
    let name = normalize_skill_name(tokens[0]);
    if name.is_empty() {
        return SkillDirectiveParseResult::Directive(SkillDirective {
            action: SkillDirectiveAction::List,
            name: None,
        });
    }
    if let Some(remove) = name.strip_prefix('-') {
        let remove = normalize_skill_name(remove);
        return SkillDirectiveParseResult::Directive(SkillDirective {
            action: SkillDirectiveAction::Remove,
            name: (!remove.is_empty()).then_some(remove),
        });
    }
    SkillDirectiveParseResult::Directive(SkillDirective {
        action: SkillDirectiveAction::Add,
        name: Some(name),
    })
}

pub fn format_skill_status(active_skills: &[String]) -> String {
    if active_skills.is_empty() {
        return "skills: none".to_owned();
    }
    let joined = active_skills.join(",");
    if joined.chars().count() <= SKILL_STATUS_MAX_NAMES_CHARS {
        format!("skills: {joined}")
    } else {
        let truncated: String = joined.chars().take(SKILL_STATUS_MAX_NAMES_CHARS).collect();
        format!("skills: {truncated}...")
    }
}

fn normalize_skill_name(name: impl Into<String>) -> String {
    name.into().trim().to_owned()
}

impl ChatSessionDriver {
    pub fn new(endpoint: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            session_id: session_id.into(),
            active_skills: ActiveSkillSet::default(),
        }
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn active_skills(&self) -> &[String] {
        self.active_skills.as_slice()
    }

    pub fn set_active_skills<I, S>(&mut self, names: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.active_skills = ActiveSkillSet::from_names(names);
    }

    pub fn with_active_skills<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.set_active_skills(names);
        self
    }

    pub fn apply_skill_directive(&mut self, directive: SkillDirective) -> SkillDirectiveOutcome {
        self.active_skills.apply_directive(directive)
    }

    pub fn submit_command(&self, prompt_text: impl Into<String>) -> ChatSubmitPromptCommand {
        ChatSubmitPromptCommand {
            session_id: self.session_id.clone(),
            prompt_text: prompt_text.into(),
            skill_names: self.active_skills.to_vec(),
        }
    }

    pub async fn submit_prompt(
        &self,
        prompt_text: impl Into<String>,
    ) -> Result<SubmitPromptSnapshot, ClientError> {
        let command = self.submit_command(prompt_text);
        crate::session::submit_prompt_with_skills(
            self.endpoint.clone(),
            command.session_id,
            command.prompt_text,
            command.skill_names,
        )
        .await
    }

    pub async fn submit_interactive_prompt(
        &self,
        prompt_text: impl Into<String>,
        capabilities: &[crate::InteractionCapability],
    ) -> Result<SubmitPromptSnapshot, ClientError> {
        let command = self.submit_command(prompt_text);
        crate::submit_prompt_with_interactions(
            self.endpoint.clone(), command.session_id, String::new(), command.prompt_text,
            command.skill_names, capabilities,
        ).await
    }

    pub async fn submit_prompt_with_readonly_subagents(
        &self, prompt_text: impl Into<String>,
    ) -> Result<SubmitPromptSnapshot, ClientError> {
        let command = self.submit_command(prompt_text);
        crate::session::submit_prompt_with_readonly_subagents(
            self.endpoint.clone(), command.session_id, command.prompt_text, command.skill_names,
        ).await
    }

    pub async fn submit_prompt_with_web_research_subagents(&self,prompt_text:impl Into<String>)->Result<SubmitPromptSnapshot,ClientError>{
        let command=self.submit_command(prompt_text);
        crate::session::submit_prompt_with_web_research_subagents(
            self.endpoint.clone(),command.session_id,command.prompt_text,command.skill_names).await
    }

    pub async fn pending_interaction(&self) -> Result<Option<crate::PendingTurnInteraction>, ClientError> {
        crate::fetch_pending_turn_interaction(&self.endpoint, &self.session_id).await
    }

    pub async fn execution_todo(&self) -> Result<Option<crate::snapshots::ExecutionTodoSnapshot>, ClientError> {
        crate::session::fetch_execution_todo(&self.endpoint, &self.session_id).await
    }

    pub async fn watch_events(
        &self,
        after_sequence_no: u64,
        config: ChatEventLoopConfig,
    ) -> Result<ChatEventWatcher, ClientError> {
        Ok(ChatEventWatcher {
            endpoint: self.endpoint.clone(),
            session_id: self.session_id.clone(),
            cursor: after_sequence_no,
            effective_event_mode: config.event_mode,
            config,
            stream: None,
            fallback_notice_sent: false,
            established: false,
            pending_events: Vec::new(),
        })
    }
}

impl ChatEventWatcher {
    pub fn cursor(&self) -> u64 {
        self.cursor
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn effective_event_mode(&self) -> ChatEventMode {
        self.effective_event_mode
    }

    pub async fn establish(&mut self) -> Result<(), ClientError> {
        if self.established {
            return Ok(());
        }
        if self.effective_event_mode == ChatEventMode::Stream {
            self.stream = Some(
                crate::events::watch_session_events_stream(
                    self.endpoint.clone(),
                    self.session_id.clone(),
                    self.cursor,
                    self.config.replay_limit,
                )
                .await?,
            );
        }
        self.established = true;
        Ok(())
    }

    pub async fn next_batch(&mut self) -> Result<ChatEventLoopBatch, ClientError> {
        match self.effective_event_mode {
            ChatEventMode::Poll => self.next_poll_batch(None).await,
            ChatEventMode::Stream => match self.next_stream_batch().await {
                Ok(batch) => Ok(batch),
                Err(stream_error) if matches!(&stream_error, ClientError::RpcFailed { code, .. } if matches!(code.as_str(), "UNAUTHENTICATED" | "PERMISSION_DENIED" | "FAILED_PRECONDITION")) => {
                    Err(stream_error)
                }
                Err(stream_error) => {
                    self.stream = None;
                    self.established = false;
                    self.effective_event_mode = ChatEventMode::Poll;
                    let notice = if self.fallback_notice_sent {
                        None
                    } else {
                        self.fallback_notice_sent = true;
                        Some(ChatEventLoopNotice {
                            code: "stream_fallback_to_poll".to_owned(),
                            message: format!(
                                "stream unavailable; fell back to poll: {}",
                                crate::redact_sensitive(&stream_error.to_string())
                            ),
                        })
                    };
                    self.next_poll_batch(notice).await
                }
            },
        }
    }

    async fn next_stream_batch(&mut self) -> Result<ChatEventLoopBatch, ClientError> {
        if self.stream.is_none() {
            self.established = false;
            self.establish().await?;
        }

        let stream = self.stream.as_mut().expect("stream initialized above");
        let mut stream_closed = false;
        match timeout(self.config.stream_idle_timeout, stream.next_event()).await {
            Ok(Ok(Some(event))) => self.pending_events.push(event),
            Ok(Ok(None)) => stream_closed = true,
            Ok(Err(error)) => return Err(error),
            Err(_) => {}
        }
        // Coalesce ready data without waiting for another event after receiving the first.
        while !stream_closed
            && !self.pending_events.is_empty()
            && self.pending_events.len() < self.config.batch_limit.max(1)
        {
            match stream.next_event().now_or_never() {
                Some(Ok(Some(event))) => self.pending_events.push(event),
                Some(Ok(None)) => stream_closed = true,
                Some(Err(error)) if matches!(&error, ClientError::RpcFailed { code, .. } if matches!(code.as_str(), "UNAUTHENTICATED" | "PERMISSION_DENIED" | "FAILED_PRECONDITION")) => {
                    return Err(error)
                }
                Some(Err(_)) => {
                    stream_closed = true;
                    break;
                }
                None => break,
            }
        }
        if stream_closed {
            self.stream = None;
            self.established = false;
        }
        let events = std::mem::take(&mut self.pending_events);
        for event in &events {
            Self::advance_cursor_from_event(&mut self.cursor, event);
        }

        Ok(ChatEventLoopBatch {
            session_id: self.session_id.clone(),
            events,
            effective_event_mode: ChatEventMode::Stream,
            notice: None,
        })
    }

    async fn next_poll_batch(
        &mut self,
        notice: Option<ChatEventLoopNotice>,
    ) -> Result<ChatEventLoopBatch, ClientError> {
        let events = crate::events::watch_session_events_until(
            self.endpoint.clone(),
            self.session_id.clone(),
            self.cursor,
            self.config.replay_limit,
            self.config.batch_limit,
        )
        .await?;
        if events.is_empty() {
            tokio::time::sleep(self.config.poll_interval).await;
        }
        for event in &events {
            Self::advance_cursor_from_event(&mut self.cursor, event);
        }
        Ok(ChatEventLoopBatch {
            session_id: self.session_id.clone(),
            events,
            effective_event_mode: ChatEventMode::Poll,
            notice,
        })
    }

    fn advance_cursor_from_event(cursor: &mut u64, event: &RuntimeEventSnapshot) {
        if event.stream_terminal && event.replay_kind == "CURSOR_OUT_OF_RANGE" {
            *cursor = event.latest_sequence_no;
        } else {
            *cursor = (*cursor).max(event.sequence_no);
        }
    }
}
