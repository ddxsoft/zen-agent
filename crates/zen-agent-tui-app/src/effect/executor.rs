use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use zen_agent_client::{
    fetch_session_transcript, get_session_diagnostics, interrupt_session, list_sessions,
    start_session, ApprovalScopeSnapshot, ChatEventLoopConfig, ChatEventMode, ChatSessionDriver,
    ScopedApprovalResponseRequest, ZenAgentClient,
};
use zen_agent_presentation::{
    project_approval, project_control_plane_status, project_operator_channels,
    project_operator_mcp, project_operator_skills, project_safe_aggregated_diagnostics,
    project_skill_catalog_status, project_tasks, DiagnosticsBlock, PresentationBlock,
    ProjectionSession, StatusBlock,
};

use crate::app::{
    ChannelMutationIntent, ChannelsViewData, DiagnosticsViewData, McpMutationIntent, McpViewData,
    OperatorMutation, OperatorRow, PendingOperatorMutation, SessionSummary, SkillMutationIntent,
    SkillsViewData, SubmitDisposition, TaskMutationIntent, WatchMode, OPERATOR_ID,
};
use crate::runtime::{
    classify_safe_runtime_event, session_status_blocks, EffectDispatcher, ScopedServiceBatch,
    SequenceProcessor,
};

use super::{
    Effect, EffectCompletion, EffectFailureCode, EffectId, EffectKind, EffectResult, EffectScope,
    LoadedApproval,
};

pub fn submit_prompt_disposition(
    lifecycle_state: &str,
    task_lifecycle_state: &str,
    approval_request_id: &str,
) -> Option<SubmitDisposition> {
    if !approval_request_id.is_empty()
        || eq_ignore_ascii(lifecycle_state, "WAITING_APPROVAL")
        || eq_ignore_ascii(task_lifecycle_state, "WAITING_APPROVAL")
    {
        return Some(SubmitDisposition::WaitingApproval);
    }
    if eq_ignore_ascii(lifecycle_state, "IDLE") || eq_ignore_ascii(lifecycle_state, "COMPLETED") {
        return Some(SubmitDisposition::Completed);
    }
    None
}

fn eq_ignore_ascii(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

pub const COMPLETION_CHANNEL_CAPACITY: usize = 128;
const RECONNECT_DELAY_CAP: Duration = Duration::from_secs(5);

fn service_decision(decision: crate::app::ApprovalDecision) -> &'static str {
    match decision {
        crate::app::ApprovalDecision::Approve => "approve",
        crate::app::ApprovalDecision::Deny => "deny",
    }
}

fn service_decision_note(decision: crate::app::ApprovalDecision) -> &'static str {
    match decision {
        crate::app::ApprovalDecision::Approve => "Approved from TUI",
        crate::app::ApprovalDecision::Deny => "Denied from TUI",
    }
}

fn status_blocks(document: zen_agent_presentation::PresentationDocument) -> Vec<StatusBlock> {
    document
        .blocks
        .into_iter()
        .filter_map(|block| match block {
            PresentationBlock::Status(status) => Some(status),
            _ => None,
        })
        .collect()
}

fn diagnostics_blocks(
    document: zen_agent_presentation::PresentationDocument,
) -> Vec<DiagnosticsBlock> {
    document
        .blocks
        .into_iter()
        .filter_map(|block| match block {
            PresentationBlock::Diagnostics(block) => Some(block),
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct EffectExecutor {
    completion_tx: mpsc::Sender<EffectCompletion>,
}

impl EffectExecutor {
    pub fn new() -> (Self, mpsc::Receiver<EffectCompletion>) {
        let (completion_tx, completion_rx) = mpsc::channel(COMPLETION_CHANNEL_CAPACITY);
        (Self { completion_tx }, completion_rx)
    }

    #[allow(clippy::result_large_err)] // TrySendError must retain the unsent completion for retry.
    pub fn try_complete(
        &self,
        completion: EffectCompletion,
    ) -> Result<(), mpsc::error::TrySendError<EffectCompletion>> {
        self.completion_tx.try_send(completion)
    }

    pub async fn complete(
        &self,
        completion: EffectCompletion,
    ) -> Result<(), mpsc::error::SendError<EffectCompletion>> {
        self.completion_tx.send(completion).await
    }
}

#[async_trait::async_trait]
pub trait EffectHandler: Send + Sync + 'static {
    async fn run(
        &self,
        effect: Effect,
        service_tx: mpsc::Sender<ScopedServiceBatch>,
        watch_ready: Option<watch::Sender<bool>>,
    ) -> Option<EffectCompletion>;
}

struct RunningEffect {
    scope: EffectScope,
    is_watch: bool,
    handle: JoinHandle<()>,
}

pub struct EffectRuntime<H> {
    handler: Arc<H>,
    completion: EffectExecutor,
    service_tx: mpsc::Sender<ScopedServiceBatch>,
    tasks: HashMap<EffectId, RunningEffect>,
    watch_ready: HashMap<EffectScope, watch::Sender<bool>>,
}

impl<H> EffectRuntime<H>
where
    H: EffectHandler,
{
    pub fn new(
        handler: H,
        completion: EffectExecutor,
        service_tx: mpsc::Sender<ScopedServiceBatch>,
    ) -> Self {
        Self {
            handler: Arc::new(handler),
            completion,
            service_tx,
            tasks: HashMap::new(),
            watch_ready: HashMap::new(),
        }
    }

    pub fn dispatch(&mut self, effect: Effect) {
        self.reap_finished();
        if let EffectKind::CancelScope { cancelled_scope } = &effect.kind {
            self.cancel_scope(cancelled_scope);
            self.spawn_completion(effect, EffectResult::ScopeCancelled);
            return;
        }

        let watch_ready = match effect.kind {
            EffectKind::WatchEvents { .. } => {
                self.cancel_watch(&effect.scope);
                let sender = if let Some(sender) = self.watch_ready.get(&effect.scope) {
                    let sender = sender.clone();
                    sender.send_replace(false);
                    sender
                } else {
                    let (sender, _receiver) = watch::channel(false);
                    self.watch_ready
                        .insert(effect.scope.clone(), sender.clone());
                    sender
                };
                Some(sender)
            }
            EffectKind::SubmitPrompt { .. } => self.watch_ready.get(&effect.scope).cloned(),
            _ => None,
        };
        self.spawn_handler(effect, watch_ready);
    }

    pub fn running_task_count(&mut self) -> usize {
        self.reap_finished();
        self.tasks.len()
    }

    fn spawn_handler(&mut self, effect: Effect, watch_ready: Option<watch::Sender<bool>>) {
        let handler = Arc::clone(&self.handler);
        let completion = self.completion.clone();
        let service_tx = self.service_tx.clone();
        let id = effect.id;
        let scope = effect.scope.clone();
        let wait_for_watch = matches!(effect.kind, EffectKind::SubmitPrompt { .. });
        let is_watch = matches!(effect.kind, EffectKind::WatchEvents { .. });
        let task_scope = scope.clone();
        let handle = tokio::spawn(async move {
            if wait_for_watch {
                let Some(sender) = watch_ready.as_ref() else {
                    let _ = completion
                        .complete(EffectCompletion {
                            id,
                            scope,
                            result: EffectResult::Failed(EffectFailureCode::SubmitFailed),
                        })
                        .await;
                    return;
                };
                let mut receiver = sender.subscribe();
                loop {
                    if *receiver.borrow_and_update() {
                        break;
                    }
                    if receiver.changed().await.is_err() {
                        let _ = completion
                            .complete(EffectCompletion {
                                id,
                                scope,
                                result: EffectResult::Failed(EffectFailureCode::SubmitFailed),
                            })
                            .await;
                        return;
                    }
                }
            }

            if let Some(outcome) = handler.run(effect, service_tx, watch_ready).await {
                let canonical = EffectCompletion {
                    id,
                    scope,
                    result: outcome.result,
                };
                let _ = completion.complete(canonical).await;
            }
        });
        self.tasks.insert(
            id,
            RunningEffect {
                scope: task_scope,
                is_watch,
                handle,
            },
        );
    }

    fn spawn_completion(&mut self, effect: Effect, result: EffectResult) {
        let completion = self.completion.clone();
        let id = effect.id;
        let scope = effect.scope;
        let task_scope = scope.clone();
        let handle = tokio::spawn(async move {
            let _ = completion
                .complete(EffectCompletion { id, scope, result })
                .await;
        });
        self.tasks.insert(
            id,
            RunningEffect {
                scope: task_scope,
                is_watch: false,
                handle,
            },
        );
    }

    fn cancel_scope(&mut self, cancelled_scope: &EffectScope) {
        let cancelled: Vec<_> = self
            .tasks
            .iter()
            .filter_map(|(id, running)| (running.scope == *cancelled_scope).then_some(*id))
            .collect();
        for id in cancelled {
            if let Some(running) = self.tasks.remove(&id) {
                running.handle.abort();
            }
        }
        self.watch_ready.remove(cancelled_scope);
    }

    fn cancel_watch(&mut self, scope: &EffectScope) {
        let watchers: Vec<_> = self
            .tasks
            .iter()
            .filter_map(|(id, running)| {
                (running.is_watch && running.scope == *scope).then_some(*id)
            })
            .collect();
        for id in watchers {
            if let Some(running) = self.tasks.remove(&id) {
                running.handle.abort();
            }
        }
    }

    fn reap_finished(&mut self) {
        let finished: Vec<_> = self
            .tasks
            .iter()
            .filter_map(|(id, running)| running.handle.is_finished().then_some(*id))
            .collect();
        for id in finished {
            self.tasks.remove(&id);
        }
    }
}

impl<H> Drop for EffectRuntime<H> {
    fn drop(&mut self) {
        for (_, running) in self.tasks.drain() {
            running.handle.abort();
        }
    }
}

impl<H> EffectDispatcher for EffectRuntime<H>
where
    H: EffectHandler,
{
    fn dispatch(&mut self, effect: Effect) {
        Self::dispatch(self, effect);
    }
}

pub fn effect_failure_code(kind: &EffectKind) -> EffectFailureCode {
    match kind {
        EffectKind::Connect => EffectFailureCode::ConnectFailed,
        EffectKind::CreateSession => EffectFailureCode::CreateSessionFailed,
        EffectKind::ListSessions => EffectFailureCode::ListSessionsFailed,
        EffectKind::LoadSession { .. } => EffectFailureCode::LoadSessionFailed,
        EffectKind::WatchEvents { .. } => EffectFailureCode::WatchFailed,
        EffectKind::SubmitPrompt { .. } => EffectFailureCode::SubmitFailed,
        EffectKind::InterruptSession { .. } => EffectFailureCode::InterruptFailed,
        EffectKind::ResyncSession { .. } => EffectFailureCode::ResyncFailed,
        EffectKind::Reconnect { .. } => EffectFailureCode::ReconnectFailed,
        EffectKind::CancelScope { .. } => EffectFailureCode::Cancelled,
        EffectKind::RespondApproval { .. } => EffectFailureCode::ApprovalFailed,
        EffectKind::FetchStatusSnapshot | EffectKind::FetchStatusSkillCatalog => {
            EffectFailureCode::OperatorFetchFailed
        }
        EffectKind::FetchTasks => EffectFailureCode::OperatorFetchFailed,
        EffectKind::FetchSkills { .. } => EffectFailureCode::OperatorFetchFailed,
        EffectKind::PrepareSkillUse { .. } | EffectKind::FetchSkillUsagePage { .. } => {
            EffectFailureCode::OperatorFetchFailed
        }
        EffectKind::ConfirmSkillUse { .. } | EffectKind::RejectSkillReview { .. } => {
            EffectFailureCode::OperatorMutationFailed
        }
        EffectKind::FetchMcp => EffectFailureCode::OperatorFetchFailed,
        EffectKind::FetchChannels { .. } => EffectFailureCode::OperatorFetchFailed,
        EffectKind::FetchDiagnostics { .. } => EffectFailureCode::OperatorFetchFailed,
        EffectKind::ExecuteOperatorMutation { .. } => EffectFailureCode::OperatorMutationFailed,
    }
}

pub fn reconnect_delay(attempt: u32) -> Duration {
    let exponent = attempt.saturating_sub(1).min(6);
    let base_ms = 100_u64.saturating_mul(1_u64 << exponent);
    let jitter_ms = u64::from(attempt).wrapping_mul(37) % 101;
    Duration::from_millis((base_ms + jitter_ms).clamp(1, 5_000)).min(RECONNECT_DELAY_CAP)
}

#[derive(Debug, Clone)]
pub struct TypedClientEffectHandler {
    endpoint: String,
    watch_config: ChatEventLoopConfig,
}

impl TypedClientEffectHandler {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            watch_config: ChatEventLoopConfig::default(),
        }
    }

    pub fn with_watch_config(mut self, config: ChatEventLoopConfig) -> Self {
        self.watch_config = config;
        self
    }

    fn project_transcript(
        scope: EffectScope,
        snapshot: &zen_agent_client::SessionTranscriptSnapshot,
    ) -> crate::app::ProjectedServiceBatch {
        let mut projector = SequenceProcessor::new(scope.clone(), 0);
        projector.reset_from_transcript(scope, snapshot)
    }

    fn pending_approval_from_submit(
        scope: &EffectScope,
        disposition: SubmitDisposition,
        submitted: &zen_agent_client::SubmitPromptSnapshot,
        latest_approval: Option<&zen_agent_client::ApprovalRequestSnapshot>,
    ) -> Option<LoadedApproval> {
        if disposition != SubmitDisposition::WaitingApproval
            || submitted.approval_request_id.trim().is_empty()
        {
            return None;
        }
        let matching = latest_approval
            .filter(|approval| approval.approval_request_id == submitted.approval_request_id);
        if let Some(snapshot) = matching {
            return Self::project_loaded_approval(scope, Some(snapshot));
        }
        let approval_state = if submitted.approval_request_state.trim().is_empty() {
            "PENDING".to_owned()
        } else {
            submitted.approval_request_state.clone()
        };
        Self::project_loaded_approval(
            scope,
            Some(&zen_agent_client::ApprovalRequestSnapshot {
                approval_request_id: submitted.approval_request_id.clone(),
                task_id: submitted.task_id.clone(),
                approval_state,
                requested_action: String::new(),
                reason: String::new(),
                resolution_note: String::new(),
                command: None,
                path: None,
                workspace_root: None,
                authorization_root: None,
                working_directory: None,
                sandbox_profile_name: String::new(),
                estimated_tool_units: 0,
                risk_reason: String::new(),
                pattern_key: String::new(),
                operator_explanation: String::new(),
                remembered_decision_state: String::new(),
                sandbox_approval: None,
            }),
        )
    }

    fn project_loaded_approval(
        scope: &EffectScope,
        snapshot: Option<&zen_agent_client::ApprovalRequestSnapshot>,
    ) -> Option<LoadedApproval> {
        let snapshot =
            snapshot.filter(|approval| approval.approval_state.eq_ignore_ascii_case("PENDING"))?;
        let mut projection = ProjectionSession::new(format!(
            "approval:{}:{}",
            scope.generation,
            scope.session_id.as_deref().unwrap_or_default()
        ));
        let block = project_approval(snapshot, &mut projection)
            .blocks
            .into_iter()
            .find_map(|block| match block {
                PresentationBlock::Approval(block) => Some(block),
                _ => None,
            })?;
        if !crate::app::approval_block_is_informed(&block)
            && snapshot.requested_action != "native.shell.run"
        {
            return None;
        }
        let (legal_scopes, reusable_approval_allowed) = snapshot
            .sandbox_approval
            .as_ref()
            .map(|protocol| {
                (
                    protocol.legal_scopes.clone(),
                    block.meta.sensitivity == zen_agent_presentation::Sensitivity::OperatorSafe
                        && reusable_approval_is_safe(protocol),
                )
            })
            .unwrap_or_else(|| (vec![ApprovalScopeSnapshot::Once], false));
        Some(LoadedApproval {
            approval_request_id: snapshot.approval_request_id.clone(),
            block,
            legal_scopes,
            reusable_approval_allowed,
        })
    }
}

fn reusable_approval_is_safe(protocol: &zen_agent_client::SandboxApprovalProtocolSnapshot) -> bool {
    const HIGH_RISK_MARKERS: &[&str] = &[
        "network",
        "install",
        "destructive",
        "credential_access",
        "host_elevation",
    ];
    let (Some(execution), Some(reusable)) = (
        protocol.execution_summary.as_ref(),
        protocol.reusable_scope_summary.as_ref(),
    ) else {
        return false;
    };
    protocol.origin == "local_interactive"
        && protocol.legal_scopes.iter().all(|scope| {
            matches!(
                scope,
                ApprovalScopeSnapshot::Once
                    | ApprovalScopeSnapshot::Session
                    | ApprovalScopeSnapshot::ExactRule
            )
        })
        && execution.risks.iter().chain(&reusable.risks).all(|risk| {
            let risk = risk.to_ascii_lowercase();
            !HIGH_RISK_MARKERS.iter().any(|marker| risk.contains(marker))
        })
}

#[async_trait::async_trait]
impl EffectHandler for TypedClientEffectHandler {
    async fn run(
        &self,
        effect: Effect,
        service_tx: mpsc::Sender<ScopedServiceBatch>,
        watch_ready: Option<watch::Sender<bool>>,
    ) -> Option<EffectCompletion> {
        let id = effect.id;
        let scope = effect.scope;
        let failure = effect_failure_code(&effect.kind);
        let result = match effect.kind {
            EffectKind::Connect => ZenAgentClient::connect(self.endpoint.clone())
                .await
                .map(|_| EffectResult::Connected),
            EffectKind::CreateSession => {
                start_session(self.endpoint.clone()).await.map(|session| {
                    EffectResult::SessionCreated {
                        session_id: session.session_id,
                    }
                })
            }
            EffectKind::Reconnect {
                session_id,
                after_sequence,
                attempt,
            } => {
                tokio::time::sleep(reconnect_delay(attempt)).await;
                let result = match ZenAgentClient::connect(self.endpoint.clone()).await {
                    Ok(_) => EffectResult::Reconnected {
                        session_id,
                        after_sequence,
                    },
                    Err(_) => EffectResult::ReconnectFailed {
                        session_id,
                        attempt,
                    },
                };
                return Some(EffectCompletion { id, scope, result });
            }
            EffectKind::ListSessions => {
                list_sessions(self.endpoint.clone(), 100, None)
                    .await
                    .map(|snapshot| {
                        EffectResult::SessionsListed(
                            snapshot
                                .items
                                .into_iter()
                                .map(|item| SessionSummary {
                                    session_id: item.session_id,
                                    title: item.title_summary,
                                })
                                .collect(),
                        )
                    })
            }
            EffectKind::LoadSession { session_id } => {
                match zen_agent_client::tui::fetch_chat_workflow_snapshot(
                    self.endpoint.clone(),
                    session_id.clone(),
                )
                .await
                {
                    Ok(snapshot) => {
                        let projected =
                            Self::project_transcript(scope.clone(), &snapshot.transcript);
                        let pending_approval = Self::project_loaded_approval(
                            &scope,
                            snapshot.latest_approval.as_ref(),
                        );
                        let task = snapshot.latest_task.as_ref();
                        let mut blocks = projected.conversation;
                        blocks.extend(session_status_blocks(
                            &session_id,
                            task.map(|item| item.task_id.as_str()).unwrap_or(""),
                            task.map(|item| item.lifecycle_state.as_str()).unwrap_or(""),
                            &snapshot.latest_tool_name,
                            &snapshot.latest_tool_outcome,
                        ));
                        Ok(EffectResult::SessionLoaded {
                            session_id,
                            blocks,
                            applied_sequence: projected.through_sequence,
                            pending_approval,
                        })
                    }
                    Err(error) => Err(error),
                }
            }
            EffectKind::ResyncSession { session_id } => {
                match fetch_session_transcript(self.endpoint.clone(), session_id.clone()).await {
                    Ok(snapshot) => {
                        let projected = Self::project_transcript(scope.clone(), &snapshot);
                        Ok(EffectResult::SessionResynced {
                            session_id,
                            blocks: projected.conversation,
                            applied_sequence: projected.through_sequence,
                        })
                    }
                    Err(error) => Err(error),
                }
            }
            EffectKind::WatchEvents {
                session_id,
                after_sequence,
            } => {
                let driver = ChatSessionDriver::new(self.endpoint.clone(), session_id.clone());
                match driver
                    .watch_events(after_sequence, self.watch_config.clone())
                    .await
                {
                    Ok(mut watcher) => {
                        if watcher.establish().await.is_err() {
                            return Some(EffectCompletion {
                                id,
                                scope,
                                result: EffectResult::WatchFailed { session_id },
                            });
                        }
                        if let Some(sender) = watch_ready {
                            sender.send_replace(true);
                        }
                        loop {
                            let batch = match watcher.next_batch().await {
                                Ok(batch) => batch,
                                Err(_) => {
                                    return Some(EffectCompletion {
                                        id,
                                        scope,
                                        result: EffectResult::WatchFailed { session_id },
                                    });
                                }
                            };
                            let effective_mode = match batch.effective_event_mode {
                                ChatEventMode::Stream => WatchMode::Stream,
                                ChatEventMode::Poll => WatchMode::Poll,
                            };
                            let notice_code = batch.notice.as_ref().and_then(|notice| {
                                (notice.code == "stream_fallback_to_poll")
                                    .then_some("stream_fallback_to_poll")
                            });
                            let service = ScopedServiceBatch {
                                effect_id: id,
                                scope: scope.clone(),
                                session_id: batch.session_id,
                                effective_mode,
                                notice_code,
                                events: batch
                                    .events
                                    .iter()
                                    .map(classify_safe_runtime_event)
                                    .collect(),
                            };
                            if service_tx.send(service).await.is_err() {
                                return None;
                            }
                        }
                    }
                    Err(_) => {
                        return Some(EffectCompletion {
                            id,
                            scope,
                            result: EffectResult::WatchFailed { session_id },
                        });
                    }
                }
            }
            EffectKind::SubmitPrompt {
                session_id,
                text,
                skills,
            } => {
                let driver = ChatSessionDriver::new(self.endpoint.clone(), session_id.clone())
                    .with_active_skills(skills);
                match driver.submit_prompt(text).await {
                    Ok(submitted) => {
                        let Some(disposition) = submit_prompt_disposition(
                            submitted.lifecycle_state.as_str(),
                            submitted.task_lifecycle_state.as_str(),
                            submitted.approval_request_id.as_str(),
                        ) else {
                            return Some(EffectCompletion {
                                id,
                                scope,
                                result: EffectResult::Failed(EffectFailureCode::SubmitFailed),
                            });
                        };
                        match fetch_session_transcript(self.endpoint.clone(), session_id.clone())
                            .await
                        {
                            Ok(snapshot) => {
                                let projected = Self::project_transcript(scope.clone(), &snapshot);
                                let latest_approval =
                                    if disposition == SubmitDisposition::WaitingApproval {
                                        get_session_diagnostics(
                                            self.endpoint.clone(),
                                            session_id.clone(),
                                            0,
                                            64,
                                        )
                                        .await
                                        .ok()
                                        .and_then(|diagnostics| diagnostics.latest_approval)
                                    } else {
                                        None
                                    };
                                let pending_approval = Self::pending_approval_from_submit(
                                    &scope,
                                    disposition,
                                    &submitted,
                                    latest_approval.as_ref(),
                                );
                                Ok(EffectResult::SubmitReconciled {
                                    session_id,
                                    blocks: projected.conversation,
                                    applied_sequence: projected.through_sequence,
                                    disposition,
                                    pending_approval,
                                })
                            }
                            Err(error) => Err(error),
                        }
                    }
                    Err(error) => Err(error),
                }
            }
            EffectKind::InterruptSession { session_id } => {
                match interrupt_session(self.endpoint.clone(), session_id.clone()).await {
                    Ok(_) => {
                        match fetch_session_transcript(self.endpoint.clone(), session_id.clone())
                            .await
                        {
                            Ok(snapshot) => {
                                let projected = Self::project_transcript(scope.clone(), &snapshot);
                                Ok(EffectResult::Interrupted {
                                    session_id,
                                    blocks: projected.conversation,
                                    applied_sequence: projected.through_sequence,
                                })
                            }
                            Err(error) => Err(error),
                        }
                    }
                    Err(error) => Err(error),
                }
            }
            EffectKind::CancelScope { .. } => Ok(EffectResult::ScopeCancelled),
            EffectKind::RespondApproval {
                session_id,
                approval_request_id,
                decision,
                approval_scope,
            } => match zen_agent_client::respond_approval_scoped(
                self.endpoint.clone(),
                // The control plane rejects a session id that arrives without
                // turn, tool-call, and request ids. This surface does not yet
                // carry that full quartet, so the response stays uncorrelated
                // and the approval layer can close.
                ScopedApprovalResponseRequest {
                    approval_request_id: approval_request_id.clone(),
                    session_id: String::new(),
                    turn_id: String::new(),
                    tool_call_id: String::new(),
                    request_id: String::new(),
                    decision: service_decision(decision).to_owned(),
                    note: service_decision_note(decision).to_owned(),
                    approval_scope,
                },
            )
            .await
            {
                Ok(response) => {
                    match fetch_session_transcript(self.endpoint.clone(), session_id.clone()).await
                    {
                        Ok(snapshot) => {
                            let projected = Self::project_transcript(scope.clone(), &snapshot);
                            Ok(EffectResult::ApprovalResponded {
                                session_id,
                                approval_request_id,
                                decision,
                                effective_scope: response.effective_scope,
                                blocks: projected.conversation,
                                applied_sequence: projected.through_sequence,
                            })
                        }
                        Err(error) => Err(error),
                    }
                }
                Err(error) => {
                    // A continuation can persist its terminal failure before the RPC
                    // fails. Refresh that safe transcript without claiming success.
                    match fetch_session_transcript(self.endpoint.clone(), session_id.clone()).await
                    {
                        Ok(snapshot) => {
                            let projected = Self::project_transcript(scope.clone(), &snapshot);
                            Ok(EffectResult::ApprovalResponseFailed {
                                session_id,
                                approval_request_id,
                                decision,
                                blocks: projected.conversation,
                                applied_sequence: projected.through_sequence,
                            })
                        }
                        Err(_) => Err(error),
                    }
                }
            },
            EffectKind::FetchStatusSnapshot => {
                zen_agent_client::tui::fetch_status_snapshot(self.endpoint.clone())
                    .await
                    .map(|snapshot| {
                        let mut projection =
                            ProjectionSession::new("operator:status:control-plane");
                        EffectResult::StatusSnapshotFetched(status_blocks(
                            project_control_plane_status(&snapshot, &mut projection),
                        ))
                    })
            }
            EffectKind::FetchStatusSkillCatalog => {
                zen_agent_client::skill::list_skill_catalog(self.endpoint.clone(), false)
                    .await
                    .map(|catalog| {
                        let mut projection =
                            ProjectionSession::new("operator:status:skill-catalog");
                        EffectResult::StatusSkillCatalogFetched(status_blocks(
                            project_skill_catalog_status(&catalog, &mut projection),
                        ))
                    })
            }
            EffectKind::FetchTasks => {
                zen_agent_client::tui::fetch_tasks_snapshot(self.endpoint.clone())
                    .await
                    .map(|snapshots| {
                        let mut projection = ProjectionSession::new("operator:tasks");
                        let blocks = project_tasks(&snapshots, &mut projection)
                            .blocks
                            .into_iter()
                            .filter_map(|block| match block {
                                PresentationBlock::TaskStatus(task) => Some(task),
                                _ => None,
                            })
                            .collect();
                        EffectResult::TasksFetched(blocks)
                    })
            }
            EffectKind::FetchSkills { refresh_catalog } => {
                let usage = match scope.session_id.as_ref() {
                    Some(session_id) => match zen_agent_client::get_session_skill_usage_compatible(
                        self.endpoint.clone(),
                        zen_agent_client::GetSessionSkillUsageRequest {
                            session_id: session_id.clone(),
                            page_size: 100,
                            page_token: None,
                            refresh: refresh_catalog,
                        },
                    )
                    .await
                    {
                        Ok(usage) => Some(usage),
                        Err(_) => {
                            return Some(EffectCompletion {
                                id,
                                scope,
                                result: EffectResult::Failed(
                                    EffectFailureCode::OperatorFetchFailed,
                                ),
                            })
                        }
                    },
                    None => None,
                };
                if let Some(usage) = usage.as_ref().filter(|usage| usage.daily_use_ui_enabled) {
                    return Some(EffectCompletion {
                        id,
                        scope: scope.clone(),
                        result: EffectResult::SkillsFetched(skill_usage_view_data(usage, &scope)),
                    });
                }
                match zen_agent_client::skill::list_skill_catalog(
                    self.endpoint.clone(),
                    refresh_catalog,
                )
                .await
                {
                    Ok(catalog) => {
                        let session_state = match scope.session_id.as_ref() {
                            Some(session_id) => zen_agent_client::skill::get_session_skill_state(
                                self.endpoint.clone(),
                                session_id.clone(),
                            )
                            .await
                            .ok(),
                            None => None,
                        };
                        let active_skill_names = session_state
                            .as_ref()
                            .map(|value| {
                                value
                                    .active
                                    .iter()
                                    .map(|item| item.stable_skill_name.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        let daily = zen_agent_client::skill::preview_skill_daily_plan(
                            self.endpoint.clone(),
                            zen_agent_client::skill::PreviewSkillDailyPlanRequest {
                                workspace_id: catalog.scope.workspace_id.clone(),
                                focus_skill_name: None,
                                prompt_preview: None,
                                active_skill_names,
                                limit: 100,
                            },
                        )
                        .await
                        .ok();
                        // Opening a page must never prepare a persistent proposal.
                        let preview: Option<zen_agent_client::SkillPreviewSnapshot> = None;
                        let mut projection = ProjectionSession::new("operator:skills");
                        let document = project_operator_skills(
                            &catalog,
                            session_state.as_ref(),
                            daily.as_ref(),
                            preview.as_ref(),
                            &mut projection,
                        );
                        let mut statuses = status_blocks(document).into_iter();
                        let summary = statuses.next().into_iter().collect();
                        let rows = statuses
                            .zip(catalog.entries.iter())
                            .map(|(block, entry)| {
                                let mut intents = Vec::new();
                                if let (Some(session_id), Some(current)) =
                                    (scope.session_id.as_ref(), session_state.as_ref())
                                {
                                    if current.active.iter().any(|item| {
                                        item.stable_skill_name == entry.identity.stable_name
                                    }) {
                                        intents.push(PendingOperatorMutation {
                                            intent: OperatorMutation::Skill(
                                                SkillMutationIntent::Detach {
                                                    session_id: session_id.clone(),
                                                    skill_name: entry.identity.stable_name.clone(),
                                                    expected_revision: current.revision,
                                                },
                                            ),
                                            summary_code: "operator.skill.detach",
                                        });
                                    } else if entry.is_attachable {
                                        intents.push(PendingOperatorMutation {
                                            intent: OperatorMutation::Skill(
                                                SkillMutationIntent::Attach {
                                                    session_id: session_id.clone(),
                                                    skill_name: entry.identity.stable_name.clone(),
                                                    expected_revision: current.revision,
                                                },
                                            ),
                                            summary_code: "operator.skill.attach",
                                        });
                                    }
                                    for proposal in current.pending.iter().filter(|proposal| {
                                        proposal.stable_skill_name == entry.identity.stable_name
                                    }) {
                                        for accept in [true, false] {
                                            intents.push(PendingOperatorMutation {
                                                intent: OperatorMutation::Skill(
                                                    SkillMutationIntent::ResolveProposal {
                                                        session_id: session_id.clone(),
                                                        proposal_id: proposal.proposal_id.clone(),
                                                        accept,
                                                        expected_revision: current.revision,
                                                    },
                                                ),
                                                summary_code: if accept {
                                                    "operator.skill.proposal.accept"
                                                } else {
                                                    "operator.skill.proposal.reject"
                                                },
                                            });
                                        }
                                    }
                                }
                                let lifecycle_version_id = preview
                                    .as_ref()
                                    .filter(|value| {
                                        value.content_identity.stable_skill_name
                                            == entry.identity.stable_name
                                    })
                                    .and_then(|value| {
                                        value.content_identity.lifecycle_version_id.clone()
                                    });
                                for (choice, summary_code) in [
                                    (
                                        zen_agent_client::ExplicitSkillFeedbackChoice::Helpful,
                                        "operator.skill.feedback.helpful",
                                    ),
                                    (
                                        zen_agent_client::ExplicitSkillFeedbackChoice::Unhelpful,
                                        "operator.skill.feedback.unhelpful",
                                    ),
                                    (
                                        zen_agent_client::ExplicitSkillFeedbackChoice::NeedsReview,
                                        "operator.skill.feedback.needs_review",
                                    ),
                                ] {
                                    intents.push(PendingOperatorMutation {
                                        intent: OperatorMutation::Skill(
                                            SkillMutationIntent::RecordFeedback {
                                                workspace_id: catalog.scope.workspace_id.clone(),
                                                skill_name: entry.identity.stable_name.clone(),
                                                lifecycle_version_id: lifecycle_version_id.clone(),
                                                choice,
                                            },
                                        ),
                                        summary_code,
                                    });
                                }
                                if usage.as_ref().is_some_and(|value| !value.catalog_available) {
                                    intents.clear();
                                }
                                OperatorRow { block, intents }
                            })
                            .collect();
                        Ok(EffectResult::SkillsFetched(SkillsViewData {
                            usage,
                            summary,
                            rows,
                        }))
                    }
                    Err(error) => Err(error),
                }
            }
            EffectKind::FetchSkillUsagePage { page_token } => {
                let Some(session_id) = scope.session_id.clone() else {
                    return Some(EffectCompletion {
                        id,
                        scope,
                        result: EffectResult::Failed(EffectFailureCode::OperatorFetchFailed),
                    });
                };
                zen_agent_client::get_session_skill_usage_compatible(
                    self.endpoint.clone(),
                    zen_agent_client::GetSessionSkillUsageRequest {
                        session_id,
                        page_size: 100,
                        page_token: Some(page_token),
                        refresh: false,
                    },
                )
                .await
                .map(|usage| EffectResult::SkillsFetched(skill_usage_view_data(&usage, &scope)))
            }
            EffectKind::PrepareSkillUse { skill_name } => {
                let Some(session_id) = scope.session_id.clone() else {
                    return Some(EffectCompletion {
                        id,
                        scope,
                        result: EffectResult::Failed(EffectFailureCode::OperatorFetchFailed),
                    });
                };
                zen_agent_client::prepare_skill_use(
                    self.endpoint.clone(),
                    zen_agent_client::PrepareSkillUseRequest {
                        session_id,
                        skill_name,
                        operator_source: "operator_tui".into(),
                    },
                )
                .await
                .map(EffectResult::SkillUsePrepared)
            }
            EffectKind::ConfirmSkillUse { request } => {
                zen_agent_client::confirm_skill_use(self.endpoint.clone(), request)
                    .await
                    .map(EffectResult::SkillUseConfirmed)
            }
            EffectKind::RejectSkillReview { request } => {
                zen_agent_client::resolve_skill_attachment_proposal(self.endpoint.clone(), request)
                    .await
                    .map(|_| EffectResult::SkillReviewRejected)
            }
            EffectKind::FetchMcp => {
                match zen_agent_client::mcp::list_mcp_servers(self.endpoint.clone()).await {
                    Ok(servers) => {
                        let mut authorizations = Vec::new();
                        for server in &servers {
                            if let Ok(Some(authorization)) =
                                zen_agent_client::mcp::get_mcp_authorization_status(
                                    self.endpoint.clone(),
                                    server.server_id.clone(),
                                )
                                .await
                            {
                                authorizations.push(authorization);
                            }
                        }
                        let mut projection = ProjectionSession::new("operator:mcp");
                        let blocks = status_blocks(project_operator_mcp(
                            &servers,
                            &authorizations,
                            &mut projection,
                        ));
                        let rows = blocks
                            .into_iter()
                            .zip(servers.iter())
                            .map(|(block, server)| {
                                let enabled = !server.enabled;
                                OperatorRow {
                                    block,
                                    intents: vec![PendingOperatorMutation {
                                        intent: OperatorMutation::Mcp(
                                            McpMutationIntent::SetEnabled {
                                                server_id: server.server_id.clone(),
                                                enabled,
                                                reason: if enabled {
                                                    crate::app::McpOperatorReason::Enable
                                                } else {
                                                    crate::app::McpOperatorReason::Disable
                                                },
                                            },
                                        ),
                                        summary_code: if enabled {
                                            "operator.mcp.enable"
                                        } else {
                                            "operator.mcp.disable"
                                        },
                                    }],
                                }
                            })
                            .collect();
                        Ok(EffectResult::McpFetched(McpViewData { rows }))
                    }
                    Err(error) => Err(error),
                }
            }
            EffectKind::FetchChannels { filter: _ } => {
                match zen_agent_client::channel::list_channel_bindings(self.endpoint.clone(), None)
                    .await
                {
                    Ok(bindings) => {
                        let decisions = zen_agent_client::channel::list_channel_binding_decisions(
                            self.endpoint.clone(),
                            None,
                            24,
                        )
                        .await
                        .unwrap_or_default();
                        let diagnostics =
                            zen_agent_client::channel::list_channel_ingress_diagnostics(
                                self.endpoint.clone(),
                                None,
                                24,
                            )
                            .await
                            .unwrap_or_default();
                        let mut projection = ProjectionSession::new("operator:channels");
                        let rows = project_operator_channels(
                            &bindings,
                            &decisions,
                            &diagnostics,
                            &mut projection,
                        )
                        .into_iter()
                        .map(|row| {
                            let mut intents = Vec::new();
                            if let (
                                Some(adapter_id),
                                Some(external_user_id),
                                Some(external_thread_id),
                                Some(workspace_id),
                            ) = (
                                row.adapter_id.clone(),
                                row.external_user_id.clone(),
                                row.external_thread_id.clone(),
                                row.workspace_id.clone(),
                            ) {
                                intents.push(PendingOperatorMutation {
                                    intent: OperatorMutation::Channel(
                                        ChannelMutationIntent::Approve {
                                            adapter_id: adapter_id.clone(),
                                            external_user_id: external_user_id.clone(),
                                            external_thread_id: external_thread_id.clone(),
                                            workspace_id: workspace_id.clone(),
                                            session_id: row.session_id.clone(),
                                        },
                                    ),
                                    summary_code: "operator.channel.approve",
                                });
                                intents.push(PendingOperatorMutation {
                                    intent: OperatorMutation::Channel(
                                        ChannelMutationIntent::Reject {
                                            adapter_id,
                                            external_user_id,
                                            external_thread_id,
                                            workspace_id,
                                        },
                                    ),
                                    summary_code: "operator.channel.reject",
                                });
                            }
                            let reset = row
                                .identity_binding_id
                                .clone()
                                .map(|id| ("identity", id))
                                .or_else(|| row.thread_binding_id.clone().map(|id| ("thread", id)));
                            if let Some((binding_kind, binding_id)) = reset {
                                intents.push(PendingOperatorMutation {
                                    intent: OperatorMutation::Channel(
                                        ChannelMutationIntent::Reset {
                                            binding_kind: binding_kind.to_owned(),
                                            binding_id,
                                        },
                                    ),
                                    summary_code: "operator.channel.reset",
                                });
                            }
                            OperatorRow {
                                block: row.block,
                                intents,
                            }
                        })
                        .collect();
                        Ok(EffectResult::ChannelsFetched(ChannelsViewData { rows }))
                    }
                    Err(error) => Err(error),
                }
            }
            EffectKind::FetchDiagnostics {
                session_id,
                goal_id,
                channel_adapter_id,
                limit,
            } => match zen_agent_client::tui::fetch_aggregated_diagnostics(
                self.endpoint.clone(),
                session_id,
                goal_id,
                channel_adapter_id,
                limit as usize,
            )
            .await
            {
                Ok(snapshot) => {
                    let mut projection = ProjectionSession::new("operator:diagnostics");
                    let blocks = diagnostics_blocks(project_safe_aggregated_diagnostics(
                        &snapshot,
                        &mut projection,
                    ));
                    Ok(EffectResult::DiagnosticsFetched(DiagnosticsViewData {
                        blocks,
                    }))
                }
                Err(error) => Err(error),
            },
            EffectKind::ExecuteOperatorMutation { pending } => match pending.intent.clone() {
                OperatorMutation::Task(TaskMutationIntent::Cancel { task_id, reason }) => {
                    zen_agent_client::task::cancel_task(
                        self.endpoint.clone(),
                        task_id,
                        reason.as_service_note().to_owned(),
                    )
                    .await
                    .map(|_| EffectResult::OperatorMutationApplied {
                        intent: pending.intent,
                    })
                }
                OperatorMutation::Skill(SkillMutationIntent::Attach {
                    session_id,
                    skill_name,
                    expected_revision,
                }) => zen_agent_client::skill::attach_session_skill(
                    self.endpoint.clone(),
                    zen_agent_client::skill::AttachSessionSkillRequest {
                        session_id,
                        skill_name,
                        expected_revision,
                        operator_source: "operator_tui".to_owned(),
                    },
                )
                .await
                .map(|_| EffectResult::OperatorMutationApplied {
                    intent: pending.intent,
                }),
                OperatorMutation::Skill(SkillMutationIntent::ResolveProposal {
                    session_id,
                    proposal_id,
                    accept,
                    expected_revision,
                }) => zen_agent_client::skill::resolve_skill_attachment_proposal(
                    self.endpoint.clone(),
                    zen_agent_client::skill::ResolveSkillAttachmentProposalRequest {
                        session_id,
                        proposal_id,
                        decision: if accept { "accept" } else { "reject" }.to_owned(),
                        expected_revision,
                        operator_source: "operator_tui".to_owned(),
                    },
                )
                .await
                .map(|_| EffectResult::OperatorMutationApplied {
                    intent: pending.intent,
                }),
                OperatorMutation::Skill(SkillMutationIntent::Detach {
                    session_id,
                    skill_name,
                    expected_revision,
                }) => zen_agent_client::skill::detach_session_skill(
                    self.endpoint.clone(),
                    zen_agent_client::skill::DetachSessionSkillRequest {
                        session_id,
                        skill_name,
                        expected_revision,
                        operator_source: "operator_tui".to_owned(),
                    },
                )
                .await
                .map(|_| EffectResult::OperatorMutationApplied {
                    intent: pending.intent,
                }),
                OperatorMutation::Skill(SkillMutationIntent::RecordFeedback {
                    workspace_id,
                    skill_name,
                    lifecycle_version_id,
                    choice,
                }) => {
                    let Ok(occurred_at) = time::OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)
                    else {
                        return Some(EffectCompletion {
                            id,
                            scope,
                            result: EffectResult::Failed(EffectFailureCode::OperatorMutationFailed),
                        });
                    };
                    zen_agent_client::record_explicit_skill_feedback(
                        self.endpoint.clone(),
                        zen_agent_client::RecordExplicitSkillFeedbackRequest {
                            workspace_id,
                            request_id: uuid::Uuid::new_v4().to_string(),
                            stable_skill_name: skill_name,
                            lifecycle_version_id,
                            session_id: scope.session_id.clone(),
                            task_id: None,
                            choice,
                            occurred_at,
                        },
                    )
                    .await
                    .map(|_| EffectResult::OperatorMutationApplied {
                        intent: pending.intent,
                    })
                }
                OperatorMutation::Mcp(McpMutationIntent::SetEnabled {
                    server_id,
                    enabled,
                    reason,
                }) => zen_agent_client::mcp::set_mcp_server_enabled(
                    self.endpoint.clone(),
                    server_id,
                    enabled,
                    reason.as_service_reason().to_owned(),
                )
                .await
                .map(|_| EffectResult::OperatorMutationApplied {
                    intent: pending.intent,
                }),
                OperatorMutation::Channel(ChannelMutationIntent::Approve {
                    adapter_id,
                    external_user_id,
                    external_thread_id,
                    workspace_id,
                    session_id,
                }) => zen_agent_client::channel::approve_channel_binding(
                    self.endpoint.clone(),
                    adapter_id,
                    external_user_id,
                    external_thread_id,
                    workspace_id,
                    session_id,
                    crate::app::ChannelOperatorReason::Approve
                        .as_service_reason()
                        .to_owned(),
                    OPERATOR_ID.to_owned(),
                )
                .await
                .map(|_| EffectResult::OperatorMutationApplied {
                    intent: pending.intent,
                }),
                OperatorMutation::Channel(ChannelMutationIntent::Reject {
                    adapter_id,
                    external_user_id,
                    external_thread_id,
                    workspace_id,
                }) => zen_agent_client::channel::reject_channel_binding(
                    self.endpoint.clone(),
                    adapter_id,
                    external_user_id,
                    external_thread_id,
                    workspace_id,
                    crate::app::ChannelOperatorReason::Reject
                        .as_service_reason()
                        .to_owned(),
                    OPERATOR_ID.to_owned(),
                )
                .await
                .map(|_| EffectResult::OperatorMutationApplied {
                    intent: pending.intent,
                }),
                OperatorMutation::Channel(ChannelMutationIntent::Reset {
                    binding_kind,
                    binding_id,
                }) => zen_agent_client::channel::reset_channel_binding(
                    self.endpoint.clone(),
                    binding_kind,
                    binding_id,
                    crate::app::ChannelOperatorReason::Reset
                        .as_service_reason()
                        .to_owned(),
                    OPERATOR_ID.to_owned(),
                )
                .await
                .map(|_| EffectResult::OperatorMutationApplied {
                    intent: pending.intent,
                }),
            },
        };

        Some(EffectCompletion {
            id,
            scope,
            result: result.unwrap_or(EffectResult::Failed(failure)),
        })
    }
}

#[cfg(test)]
mod approval_safety_tests {
    use super::{reusable_approval_is_safe, EffectScope, TypedClientEffectHandler};
    use zen_agent_client::{
        ApprovalEnvironmentPolicySnapshot, ApprovalMountSnapshot, ApprovalResourceCeilingsSnapshot,
        ApprovalScopeSnapshot, SandboxApprovalProtocolSnapshot, TypedApprovalSummarySnapshot,
    };

    #[test]
    fn reconnected_shell_approval_stays_visible_but_cannot_approve_without_command() {
        let mut snapshot = zen_agent_client::ApprovalRequestSnapshot {
            approval_request_id: "request-1".to_owned(),
            task_id: "task-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            requested_action: "native.shell.run".to_owned(),
            reason: "sandbox.opaque_shell".to_owned(),
            resolution_note: String::new(),
            command: None,
            path: None,
            workspace_root: None,
            authorization_root: None,
            working_directory: None,
            sandbox_profile_name: "docker".to_owned(),
            estimated_tool_units: 0,
            risk_reason: "sandbox.opaque_shell".to_owned(),
            pattern_key: String::new(),
            operator_explanation: "native.shell.run".to_owned(),
            remembered_decision_state: String::new(),
            sandbox_approval: None,
        };
        let mut execution_summary = summary(vec!["process_execute".to_owned()]);
        execution_summary.safe_action = "native.shell.run".to_owned();
        snapshot.sandbox_approval = Some(SandboxApprovalProtocolSnapshot {
            execution_summary: Some(execution_summary),
            reusable_scope_summary: None,
            legal_scopes: vec![ApprovalScopeSnapshot::Once],
            requested_scope: ApprovalScopeSnapshot::Once,
            effective_scope: ApprovalScopeSnapshot::Unspecified,
            origin: "local_interactive".to_owned(),
            sandbox_readiness: None,
        });
        let scope = EffectScope {
            generation: 1,
            session_id: Some("session-1".to_owned()),
        };
        let missing = TypedClientEffectHandler::project_loaded_approval(&scope, Some(&snapshot))
            .expect("pending shell approval remains visible");
        assert!(!crate::app::approval_block_is_informed(&missing.block));
        snapshot
            .sandbox_approval
            .as_mut()
            .expect("typed protocol")
            .execution_summary = None;
        let incomplete = TypedClientEffectHandler::project_loaded_approval(&scope, Some(&snapshot))
            .expect("incomplete shell approval remains visible");
        assert!(!crate::app::approval_block_is_informed(&incomplete.block));
        let mut execution_summary = summary(vec!["process_execute".to_owned()]);
        execution_summary.safe_action = "native.shell.run".to_owned();
        snapshot
            .sandbox_approval
            .as_mut()
            .expect("typed protocol")
            .execution_summary = Some(execution_summary);
        snapshot.command = Some("python3 guess_number.py".to_owned());
        let restored = TypedClientEffectHandler::project_loaded_approval(&scope, Some(&snapshot))
            .expect("saved command");
        assert!(crate::app::approval_block_is_informed(&restored.block));
    }

    #[test]
    fn sparse_typed_shell_approval_can_review_visible_command_without_reuse() {
        let mut execution_summary = summary(vec!["process_execute".to_owned()]);
        execution_summary.safe_action = "native.shell.run".to_owned();
        execution_summary.workspace_id.clear();
        execution_summary.mounts.clear();
        execution_summary.environment_policy = None;
        let mut snapshot = zen_agent_client::ApprovalRequestSnapshot {
            approval_request_id: "request-1".to_owned(),
            task_id: "task-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            requested_action: "native.shell.run".to_owned(),
            reason: "sandbox.opaque_shell".to_owned(),
            resolution_note: String::new(),
            command: Some("printf '1\\n2\\n' | python3 guess_number.py".to_owned()),
            path: None,
            workspace_root: None,
            authorization_root: None,
            working_directory: None,
            sandbox_profile_name: "docker".to_owned(),
            estimated_tool_units: 0,
            risk_reason: "sandbox.opaque_shell".to_owned(),
            pattern_key: String::new(),
            operator_explanation: "native.shell.run".to_owned(),
            remembered_decision_state: "SCOPED_AUTHORITY".to_owned(),
            sandbox_approval: Some(SandboxApprovalProtocolSnapshot {
                execution_summary: Some(execution_summary),
                reusable_scope_summary: None,
                legal_scopes: vec![ApprovalScopeSnapshot::Once],
                requested_scope: ApprovalScopeSnapshot::Once,
                effective_scope: ApprovalScopeSnapshot::Unspecified,
                origin: "local_interactive".to_owned(),
                sandbox_readiness: None,
            }),
        };
        let scope = EffectScope {
            generation: 1,
            session_id: Some("session-1".to_owned()),
        };
        let visible = TypedClientEffectHandler::project_loaded_approval(&scope, Some(&snapshot))
            .expect("pending shell approval");
        assert_eq!(
            visible.block.meta.sensitivity,
            zen_agent_presentation::Sensitivity::RestrictedOmitted
        );
        assert!(crate::app::approval_block_is_informed(&visible.block));
        assert!(!visible.reusable_approval_allowed);

        snapshot.command = Some("echo api_key=hidden".to_owned());
        let redacted = TypedClientEffectHandler::project_loaded_approval(&scope, Some(&snapshot))
            .expect("redacted shell approval remains visible");
        assert!(!crate::app::approval_block_is_informed(&redacted.block));

        snapshot.command = Some("\u{200b}".to_owned());
        let invisible = TypedClientEffectHandler::project_loaded_approval(&scope, Some(&snapshot))
            .expect("invisible shell approval remains visible");
        assert!(!crate::app::approval_block_is_informed(&invisible.block));
    }

    fn summary(risks: Vec<String>) -> TypedApprovalSummarySnapshot {
        TypedApprovalSummarySnapshot {
            safe_action: "brokered.output.apply".to_owned(),
            target: "workspace/output.txt".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            operation_family: "brokered_write".to_owned(),
            risks,
            policy_revision: "policy-1".to_owned(),
            backend: "docker".to_owned(),
            bounded_attestation: "sha256:attestation".to_owned(),
            resource_identity_changed: false,
            mounts: vec![ApprovalMountSnapshot {
                target: "workspace/output.txt".to_owned(),
                access: "write".to_owned(),
            }],
            network_mode: "none".to_owned(),
            environment_policy: Some(ApprovalEnvironmentPolicySnapshot {
                name: "empty".to_owned(),
                digest: "sha256:environment".to_owned(),
            }),
            resource_ceilings: Some(ApprovalResourceCeilingsSnapshot {
                memory_bytes: 1024,
                cpu_millis: 100,
                process_count: 1,
                timeout_millis: 1_000,
            }),
            expires_at: "2026-09-16T12:00:00Z".to_owned(),
            execution_state: "pending".to_owned(),
            breaker_state: "closed".to_owned(),
        }
    }

    fn protocol(origin: &str, risks: Vec<String>) -> SandboxApprovalProtocolSnapshot {
        let execution = summary(risks);
        SandboxApprovalProtocolSnapshot {
            execution_summary: Some(execution.clone()),
            reusable_scope_summary: Some(execution),
            legal_scopes: vec![
                ApprovalScopeSnapshot::Once,
                ApprovalScopeSnapshot::ExactRule,
            ],
            requested_scope: ApprovalScopeSnapshot::Once,
            effective_scope: ApprovalScopeSnapshot::Unspecified,
            origin: origin.to_owned(),
            sandbox_readiness: None,
        }
    }

    #[test]
    fn approval_reuse_requires_local_known_low_risk_metadata() {
        assert!(reusable_approval_is_safe(&protocol(
            "local_interactive",
            vec!["workspace_write".to_owned()],
        )));
        assert!(!reusable_approval_is_safe(&protocol(
            "remote",
            vec!["workspace_write".to_owned()],
        )));
        assert!(!reusable_approval_is_safe(&protocol(
            "local_interactive",
            vec!["network_egress".to_owned()],
        )));
        let mut unknown = protocol("local_interactive", vec!["workspace_write".to_owned()]);
        unknown
            .legal_scopes
            .push(ApprovalScopeSnapshot::Unknown(91));
        assert!(!reusable_approval_is_safe(&unknown));
    }
}

fn skill_usage_view_data(
    usage: &zen_agent_client::SessionSkillUsageSnapshot,
    scope: &EffectScope,
) -> SkillsViewData {
    let mut projection = ProjectionSession::new("operator:skills:usage");
    let mut blocks = status_blocks(zen_agent_presentation::project_skill_usage(
        usage,
        &mut projection,
    ))
    .into_iter();
    let summary = blocks.next().into_iter().collect();
    let rows = blocks
        .zip(usage.items.iter())
        .map(|(block, item)| {
            let mut intents = Vec::new();
            if usage.daily_use_ui_enabled
                && Some(usage.session_id.as_str()) == scope.session_id.as_deref()
            {
                if let (Some(session_id), Some(revision)) =
                    (scope.session_id.as_ref(), usage.revision)
                {
                    let intent = match item.primary_action {
                        zen_agent_client::SkillUsageAction::Use => Some((
                            SkillMutationIntent::Attach {
                                session_id: session_id.clone(),
                                skill_name: item.skill_name.clone(),
                                expected_revision: revision,
                            },
                            "operator.skill.use",
                        )),
                        zen_agent_client::SkillUsageAction::Remove => Some((
                            SkillMutationIntent::Detach {
                                session_id: session_id.clone(),
                                skill_name: item.skill_name.clone(),
                                expected_revision: revision,
                            },
                            "operator.skill.remove",
                        )),
                        _ => None,
                    };
                    if let Some((intent, summary_code)) = intent {
                        intents.push(PendingOperatorMutation {
                            intent: OperatorMutation::Skill(intent),
                            summary_code,
                        });
                    }
                    if item.removal_available
                        && !intents.iter().any(|pending| {
                            matches!(
                                &pending.intent,
                                OperatorMutation::Skill(SkillMutationIntent::Detach { .. })
                            )
                        })
                    {
                        intents.push(PendingOperatorMutation {
                            intent: OperatorMutation::Skill(SkillMutationIntent::Detach {
                                session_id: session_id.clone(),
                                skill_name: item.skill_name.clone(),
                                expected_revision: revision,
                            }),
                            summary_code: "operator.skill.remove",
                        });
                    }
                }
            }
            OperatorRow { block, intents }
        })
        .collect();
    SkillsViewData {
        usage: Some(zen_agent_presentation::operator_safe_skill_usage(usage)),
        summary,
        rows,
    }
}
