mod executor;
mod scope;

pub use executor::*;
pub use scope::*;

use crate::app::{
    ApprovalDecision, ChannelsViewData, ConversationBlock, DiagnosticsViewData, McpViewData,
    OperatorMutation, PendingOperatorMutation, SessionSummary, SkillsViewData, SubmitDisposition,
};
use zen_agent_client::ApprovalScopeSnapshot;
use zen_agent_presentation::StatusBlock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effect {
    pub id: EffectId,
    pub scope: EffectScope,
    pub kind: EffectKind,
}

impl Effect {
    pub fn new(id: EffectId, scope: EffectScope, kind: EffectKind) -> Self {
        Self { id, scope, kind }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectKind {
    Connect,
    CreateSession,
    ListSessions,
    LoadSession {
        session_id: String,
    },
    LoadPendingInteraction {
        session_id: String,
    },
    LoadExecutionTodo { session_id: String },
    ResolveInteraction {
        interaction: zen_agent_client::PendingTurnInteraction,
        answer: String,
    },
    SetSessionPlanMode {
        session_id: String,
        enabled: bool,
    },
    WebResearchCommand {
        session_id: String,
        command: zen_agent_client::WebResearchCommand,
    },
    WatchEvents {
        session_id: String,
        after_sequence: u64,
    },
    SubmitPrompt {
        session_id: String,
        text: String,
        skills: Vec<String>,
    },
    InterruptSession {
        session_id: String,
    },
    ResyncSession {
        session_id: String,
    },
    Reconnect {
        session_id: String,
        after_sequence: u64,
        attempt: u32,
    },
    CancelScope {
        cancelled_scope: EffectScope,
    },
    RespondApproval {
        session_id: String,
        approval_request_id: String,
        decision: ApprovalDecision,
        approval_scope: ApprovalScopeSnapshot,
    },
    FetchStatusSnapshot,
    FetchStatusSkillCatalog,
    FetchTasks,
    FetchSkills {
        refresh_catalog: bool,
    },
    FetchSkillUsagePage {
        page_token: String,
    },
    PrepareSkillUse {
        skill_name: String,
    },
    ConfirmSkillUse {
        request: zen_agent_client::ConfirmSkillUseRequest,
    },
    RejectSkillReview {
        request: zen_agent_client::ResolveSkillAttachmentProposalRequest,
    },
    FetchMcp,
    FetchChannels {
        filter: String,
    },
    FetchDiagnostics {
        session_id: Option<String>,
        goal_id: Option<String>,
        channel_adapter_id: Option<String>,
        limit: u32,
    },
    ExecuteOperatorMutation {
        pending: PendingOperatorMutation,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectCompletion {
    pub id: EffectId,
    pub scope: EffectScope,
    pub result: EffectResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectResult {
    Connected,
    SessionCreated {
        session_id: String,
    },
    SessionsListed(Vec<SessionSummary>),
    PendingInteractionLoaded(Option<zen_agent_client::PendingTurnInteraction>),
    ExecutionTodoLoaded(Option<zen_agent_client::snapshots::ExecutionTodoSnapshot>),
    SessionPlanModeChanged { enabled: bool },
    WebResearchCommandCompleted(String),
    InteractionResolved {
        interaction_id: String,
        succeeded: bool,
    },
    SessionLoaded {
        session_id: String,
        blocks: Vec<ConversationBlock>,
        applied_sequence: u64,
        pending_approval: Option<LoadedApproval>,
    },
    SessionResynced {
        session_id: String,
        blocks: Vec<ConversationBlock>,
        applied_sequence: u64,
    },
    SubmitReconciled {
        session_id: String,
        blocks: Vec<ConversationBlock>,
        applied_sequence: u64,
        disposition: SubmitDisposition,
        pending_approval: Option<LoadedApproval>,
    },
    Reconnected {
        session_id: String,
        after_sequence: u64,
    },
    WatchFailed {
        session_id: String,
    },
    ReconnectFailed {
        session_id: String,
        attempt: u32,
    },
    Interrupted {
        session_id: String,
        blocks: Vec<ConversationBlock>,
        applied_sequence: u64,
    },
    ApprovalResponded {
        session_id: String,
        approval_request_id: String,
        decision: ApprovalDecision,
        effective_scope: ApprovalScopeSnapshot,
        blocks: Vec<ConversationBlock>,
        applied_sequence: u64,
    },
    ApprovalResponseFailed {
        session_id: String,
        approval_request_id: String,
        decision: ApprovalDecision,
        blocks: Vec<ConversationBlock>,
        applied_sequence: u64,
    },
    ScopeCancelled,
    StatusSnapshotFetched(Vec<StatusBlock>),
    StatusSkillCatalogFetched(Vec<StatusBlock>),
    TasksFetched(Vec<zen_agent_presentation::TaskStatusBlock>),
    SkillsFetched(SkillsViewData),
    SkillUsePrepared(zen_agent_client::SkillUseReviewSnapshot),
    SkillUseConfirmed(zen_agent_client::SkillUseMutationSnapshot),
    SkillReviewRejected,
    McpFetched(McpViewData),
    ChannelsFetched(ChannelsViewData),
    DiagnosticsFetched(DiagnosticsViewData),
    OperatorMutationApplied {
        intent: OperatorMutation,
    },
    Failed(EffectFailureCode),
}

impl EffectResult {
    pub const fn is_sessions_listed(&self) -> bool {
        matches!(self, Self::SessionsListed(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedApproval {
    pub approval_request_id: String,
    pub block: zen_agent_presentation::ApprovalBlock,
    pub legal_scopes: Vec<ApprovalScopeSnapshot>,
    pub reusable_approval_allowed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectFailureCode {
    AuthenticationRequired,
    CredentialStorageUnavailable,
    ConnectFailed,
    CreateSessionFailed,
    ListSessionsFailed,
    LoadSessionFailed,
    SubmitFailed,
    InterruptFailed,
    ReconnectFailed,
    WatchFailed,
    ResyncFailed,
    ApprovalFailed,
    Cancelled,
    OperatorFetchFailed,
    OperatorMutationFailed,
}
