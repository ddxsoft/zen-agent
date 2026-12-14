use std::collections::{BTreeSet, VecDeque};

use zen_agent_presentation::{
    ApprovalBlock, BlockMeta, DiagnosticsBlock, ErrorBlock, MessageBlock, NoticeBlock,
    PresentationBlock, ReasoningBlock, StatusBlock, TaskStatusBlock, ToolCallBlock,
    ToolResultBlock, UnknownBlock,
};

use crate::effect::{Effect, EffectFailureCode, EffectId, EffectKind, EffectScope};

use super::{
    ApprovalChoice, ApprovalDecision, FocusTarget, LocalSlashCommand, OperatorMutation, Overlay,
    PendingOperatorMutation, Route,
};

pub const NOTIFICATION_CAPACITY: usize = 32;
pub const MAX_COMPOSER_BYTES: usize = 65_536;
pub const COMPOSER_HISTORY_CAPACITY: usize = 64;
pub const COMPLETION_LIMIT: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    pub route: Route,
    pub focus: FocusTarget,
    pub overlay: Option<Overlay>,
    pub connection: ConnectionState,
    pub session: SessionState,
    pub conversation: ConversationState,
    pub composer: ComposerState,
    pub context: ContextState,
    pub approval: Option<ApprovalUiState>,
    pub pending_interaction: Option<zen_agent_client::PendingTurnInteraction>,
    pub(crate) interaction_load: Option<EffectId>,
    pub(crate) interaction_resolution: Option<EffectId>,
    pub confirmation: Option<Confirmation>,
    pub skill_review: Option<super::SkillReviewState>,
    pub skill_use_result: Option<zen_agent_client::SkillUseMutationSnapshot>,
    pub status_view: StatusViewState,
    pub tasks_view: WorkViewState<Vec<TaskStatusBlock>>,
    pub skills_view: WorkViewState<SkillsViewData>,
    pub skill_page_history: Vec<Option<String>>,
    pub skill_current_page_token: Option<String>,
    pub(crate) pending_skill_page: Option<PendingSkillPage>,
    pub skill_detail_scroll: u16,
    pub mcp_view: WorkViewState<McpViewData>,
    pub channels_view: WorkViewState<ChannelsViewData>,
    pub channel_filter: String,
    pub channel_filter_mode: bool,
    pub diagnostics_view: WorkViewState<DiagnosticsViewData>,
    pub operator_mutation: OperatorMutationState,
    pub(crate) approval_correlation: Option<ApprovalCorrelation>,
    pub notifications: NotificationQueue,
    pub dirty: DirtyRegions,
    pub terminal_columns: u16,
    pub terminal_rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Degraded,
    Reconnecting {
        attempt: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionState {
    pub summaries: Vec<SessionSummary>,
    pub highlighted_index: Option<usize>,
    pub selected_session_id: Option<String>,
    pub loading: SessionLoading,
    pub creation: SessionCreationState,
    pub watch_mode: WatchMode,
    pub requested_watch_mode: WatchMode,
    pub recovery_attempt: u32,
    pub recovery: RecoveryState,
    pub generation: u64,
    pub(crate) next_effect_id: u64,
    pub(crate) active_effects: BTreeSet<EffectId>,
    pub(crate) active_root_effects: BTreeSet<EffectId>,
    pub(crate) latest_sessions_effect: Option<EffectId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WatchMode {
    #[default]
    Stream,
    Poll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecoveryState {
    #[default]
    Watching,
    Reconnecting {
        attempt: u32,
    },
    Resyncing,
    Exhausted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitDisposition {
    Completed,
    WaitingApproval,
    WaitingInteraction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub session_id: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionLoading {
    #[default]
    Idle,
    Listing,
    LoadingSelected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingFirstSubmit {
    pub text: String,
    pub skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SessionCreationState {
    #[default]
    Idle,
    Creating {
        pending: Option<PendingFirstSubmit>,
    },
    LoadingCreated {
        session_id: String,
        pending: Option<PendingFirstSubmit>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConversationState {
    pub scrollback: crate::scrollback::ScrollbackState,
    pub pending_user: Option<PendingUserProjection>,
    pub applied_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUserProjection {
    pub effect_id: EffectId,
    pub scope: EffectScope,
    pub text: String,
    pub refresh_sessions_on_success: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationBlock {
    User(MessageBlock),
    Assistant(MessageBlock),
    Reasoning(ReasoningBlock),
    ToolCall(ToolCallBlock),
    ToolResult(ToolResultBlock),
    Approval(ApprovalBlock),
    TaskStatus(TaskStatusBlock),
    Status(StatusBlock),
    Diagnostics(DiagnosticsBlock),
    Notice(NoticeBlock),
    Error(ErrorBlock),
    Unknown(UnknownBlock),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldPolicy {
    DefaultExpanded,
    DefaultCollapsed,
    NeverCollapse,
}

impl ConversationBlock {
    pub fn semantic_label(&self) -> &'static str {
        match self {
            Self::User(_) => "you",
            Self::Assistant(_) => "assistant",
            Self::Reasoning(_) => "reason",
            Self::ToolCall(_) => "tool",
            Self::ToolResult(_) => "tool result",
            Self::Approval(_) => "approval",
            Self::TaskStatus(_) => "task",
            Self::Status(_) => "status",
            Self::Diagnostics(_) => "diagnostics",
            Self::Notice(_) => "notice",
            Self::Error(_) => "error",
            Self::Unknown(_) => "omitted",
        }
    }

    pub fn semantic_role(&self) -> crate::theme::ThemeRole {
        match self {
            Self::User(_) => crate::theme::ThemeRole::User,
            Self::Assistant(_) => crate::theme::ThemeRole::Assistant,
            Self::Reasoning(_) => crate::theme::ThemeRole::Reasoning,
            Self::ToolCall(_) => crate::theme::ThemeRole::Tool,
            Self::ToolResult(_) => crate::theme::ThemeRole::ToolResult,
            Self::Approval(_) => crate::theme::ThemeRole::Approval,
            Self::TaskStatus(_) => crate::theme::ThemeRole::Task,
            Self::Status(_) => crate::theme::ThemeRole::Status,
            Self::Diagnostics(_) => crate::theme::ThemeRole::Diagnostics,
            Self::Notice(_) => crate::theme::ThemeRole::Notice,
            Self::Error(_) => crate::theme::ThemeRole::Error,
            Self::Unknown(_) => crate::theme::ThemeRole::Unknown,
        }
    }

    pub fn block_id(&self) -> &zen_agent_presentation::BlockId {
        &self.meta().id
    }

    pub fn revision(&self) -> u64 {
        self.meta().revision
    }

    pub fn meta(&self) -> &BlockMeta {
        match self {
            Self::User(block) | Self::Assistant(block) => &block.meta,
            Self::Reasoning(block) => &block.meta,
            Self::ToolCall(block) => &block.meta,
            Self::ToolResult(block) => &block.meta,
            Self::Approval(block) => &block.meta,
            Self::TaskStatus(block) => &block.meta,
            Self::Status(block) => &block.meta,
            Self::Diagnostics(block) => &block.meta,
            Self::Notice(block) => &block.meta,
            Self::Error(block) => &block.meta,
            Self::Unknown(block) => &block.meta,
        }
    }

    pub fn fold_policy(&self) -> FoldPolicy {
        match self {
            Self::Reasoning(_) | Self::ToolCall(_) | Self::ToolResult(_) => {
                FoldPolicy::DefaultCollapsed
            }
            Self::Approval(_) | Self::Error(_) => FoldPolicy::NeverCollapse,
            _ => FoldPolicy::DefaultExpanded,
        }
    }

    pub fn safe_text(&self) -> &str {
        match self {
            Self::User(block) | Self::Assistant(block) => &block.text,
            Self::Reasoning(block) => &block.text,
            Self::ToolCall(block) => &block.summary,
            Self::ToolResult(block) => &block.text,
            Self::Approval(block) => &block.summary,
            Self::TaskStatus(block) => &block.task_id,
            Self::Status(block) => &block.summary,
            Self::Diagnostics(block) => block.codes.first().map(String::as_str).unwrap_or(""),
            Self::Notice(block) => &block.code,
            Self::Error(block) => &block.code,
            Self::Unknown(block) => &block.omission_marker,
        }
    }
}

impl From<PresentationBlock> for ConversationBlock {
    fn from(block: PresentationBlock) -> Self {
        match block {
            PresentationBlock::UserMessage(block) => Self::User(block),
            PresentationBlock::AssistantMessage(block) => Self::Assistant(block),
            PresentationBlock::Reasoning(block) => Self::Reasoning(block),
            PresentationBlock::ToolCall(block) => Self::ToolCall(block),
            PresentationBlock::ToolResult(block) => Self::ToolResult(block),
            PresentationBlock::Approval(block) => Self::Approval(block),
            PresentationBlock::TaskStatus(block) => Self::TaskStatus(block),
            PresentationBlock::Status(block) => Self::Status(block),
            PresentationBlock::Diagnostics(block) => Self::Diagnostics(block),
            PresentationBlock::Notice(block) => Self::Notice(block),
            PresentationBlock::Error(block) => Self::Error(block),
            PresentationBlock::Unknown(block) => Self::Unknown(block),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedServiceBatch {
    pub scope: EffectScope,
    pub session_id: String,
    pub through_sequence: u64,
    pub conversation: Vec<ConversationBlock>,
    pub stream_postures: Vec<StreamPostureUpdate>,
    pub task: Option<TaskStatusBlock>,
    pub tool: Option<ToolCallBlock>,
    pub approval: Option<ApprovalBlock>,
    pub error: Option<ErrorBlock>,
    pub approval_event: Option<ApprovalEventUpdate>,
    pub execution_todo: Option<zen_agent_client::snapshots::ExecutionTodoSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalEventKind {
    Required,
    Resolved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalEventUpdate {
    pub request_id: String,
    pub kind: ApprovalEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamPostureUpdate {
    pub block_id: zen_agent_presentation::BlockId,
    pub posture: crate::render::StreamPosture,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComposerState {
    pub buffer: String,
    pub cursor: usize,
    pub submission: SubmissionState,
    pub configured_skills: Vec<String>,
    pub history: ComposerHistory,
    pub completion: Option<CompletionState>,
    pub interrupt_pending: bool,
    pub(crate) interrupt_effect_id: Option<EffectId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComposerHistory {
    pub entries: VecDeque<String>,
    pub position: Option<usize>,
    pub saved_draft: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionState {
    pub candidates: Vec<LocalSlashCommand>,
    pub selected: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubmissionState {
    #[default]
    Idle,
    Pending {
        effect_id: EffectId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContextState {
    pub execution_todo: Option<zen_agent_client::snapshots::ExecutionTodoSnapshot>,
    pub task: Option<TaskStatusBlock>,
    pub tool: Option<ToolCallBlock>,
    pub approval: Option<ApprovalBlock>,
    pub error: Option<ErrorBlock>,
    pub skills: Vec<SkillSummary>,
    pub scroll_offset: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSummary {
    pub name: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApprovalCorrelation {
    pub(crate) request_id: String,
    pub(crate) session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalUiState {
    pub block: ApprovalBlock,
    pub selected: ApprovalChoice,
    pub legal_scopes: Vec<zen_agent_client::ApprovalScopeSnapshot>,
    pub selected_scope: zen_agent_client::ApprovalScopeSnapshot,
    pub posture: ApprovalPosture,
}

pub(crate) fn approval_block_is_informed(block: &ApprovalBlock) -> bool {
    let fixed_program = block.fields.iter().any(|field| {
        (field.key == "operation_family" && field.value == "fixed_program")
            || (matches!(field.key, "action" | "requested_tool")
                && field.value.starts_with("native.program.run"))
    });
    if fixed_program {
        return fixed_program_envelope_is_informed(block);
    }
    let shell = block.fields.iter().any(|field| {
        matches!(field.key, "action" | "requested_tool") && field.value == "native.shell.run"
    });
    if shell {
        return block
            .fields
            .iter()
            .any(|field| field.key == "command_reviewable" && field.value == "true")
            && block
                .fields
                .iter()
                .any(|field| field.key == "command" && !field.value.trim().is_empty());
    }
    block
        .fields
        .iter()
        .any(|field| matches!(field.key, "action" | "target") && !field.value.trim().is_empty())
}

pub(crate) fn session_program_envelope_is_informed(block: &ApprovalBlock) -> bool {
    let has = |key, value| {
        block
            .fields
            .iter()
            .any(|field| field.key == key && field.value == value)
    };
    block.meta.sensitivity == zen_agent_presentation::Sensitivity::OperatorSafe
        && has("operation_family", "session_container_program")
        && has("backend", "docker")
        && has("risks", "process_execute")
        && has("requested_scope", "session")
        && block
            .fields
            .iter()
            .any(|field| field.key == "reusable_scope")
}

pub(crate) fn fixed_program_envelope_is_informed(block: &ApprovalBlock) -> bool {
    let has = |key, value| {
        block
            .fields
            .iter()
            .any(|field| field.key == key && field.value == value)
    };
    let nonempty = |key| {
        block
            .fields
            .iter()
            .any(|field| field.key == key && !field.value.trim().is_empty())
    };
    let write_ok = !fixed_program_is_write(block) || nonempty("intent_id");
    block.meta.sensitivity == zen_agent_presentation::Sensitivity::OperatorSafe
        && has("operation_family", "fixed_program")
        && has("isolation", "host native, no network namespace")
        && nonempty("program_id")
        && nonempty("subcommand")
        && nonempty("registry_digest")
        && write_ok
}

fn fixed_program_is_write(block: &ApprovalBlock) -> bool {
    let is_fixed_program = block.fields.iter().any(|field| {
        (field.key == "operation_family" && field.value == "fixed_program")
            || (matches!(field.key, "action" | "requested_tool")
                && field.value.starts_with("native.program.run:"))
    });
    if !is_fixed_program {
        return false;
    }
    block
        .fields
        .iter()
        .any(|field| field.key == "classification" && field.value == "write")
        || block.fields.iter().any(|field| {
            matches!(field.key, "action" | "requested_tool") && field.value.ends_with(":write")
        })
}

impl ApprovalUiState {
    pub(crate) fn can_approve(&self) -> bool {
        if fixed_program_is_write(&self.block) {
            return fixed_program_envelope_is_informed(&self.block)
                && self.selected_scope == zen_agent_client::ApprovalScopeSnapshot::Once
                && self.legal_scopes == [zen_agent_client::ApprovalScopeSnapshot::Once];
        }
        approval_block_is_informed(&self.block)
            || (self.selected_scope == zen_agent_client::ApprovalScopeSnapshot::Session
                && session_program_envelope_is_informed(&self.block))
    }

    pub fn selected_scope_label(&self) -> &'static str {
        approval_scope_label(self.selected_scope)
    }

    pub fn legal_scope_labels(&self) -> String {
        self.legal_scopes
            .iter()
            .copied()
            .map(approval_scope_label)
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(crate) fn once_only(block: ApprovalBlock, selected: ApprovalChoice) -> Self {
        Self {
            block,
            selected,
            legal_scopes: vec![zen_agent_client::ApprovalScopeSnapshot::Once],
            selected_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
            posture: ApprovalPosture::AwaitingDecision,
        }
    }
}

fn approval_scope_label(scope: zen_agent_client::ApprovalScopeSnapshot) -> &'static str {
    match scope {
        zen_agent_client::ApprovalScopeSnapshot::Once => "once",
        zen_agent_client::ApprovalScopeSnapshot::Session => "session",
        zen_agent_client::ApprovalScopeSnapshot::ExactRule => "exact_rule",
        zen_agent_client::ApprovalScopeSnapshot::Unspecified
        | zen_agent_client::ApprovalScopeSnapshot::Unknown(_) => "unknown",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalPosture {
    AwaitingDecision,
    Submitting {
        effect_id: EffectId,
        decision: ApprovalDecision,
    },
    Failed {
        decision: ApprovalDecision,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmation {
    AbandonApprovalAndSwitch { target_session_id: String },
    AbandonAndCreateSession,
    OperatorMutation(PendingOperatorMutation),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LoadState<T> {
    #[default]
    Idle,
    Loading {
        effect_id: EffectId,
    },
    Ready(T),
    Degraded {
        last_good: T,
        code: EffectFailureCode,
    },
    Failed(EffectFailureCode),
}

impl<T> LoadState<T> {
    pub(crate) fn is_loading_effect(&self, id: EffectId) -> bool {
        matches!(self, Self::Loading { effect_id } if *effect_id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatusViewState {
    pub control_plane: LoadState<Vec<StatusBlock>>,
    pub skill_catalog: LoadState<Vec<StatusBlock>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkViewState<T> {
    pub data: LoadState<T>,
    pub selected: usize,
    pub detail_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorRow<T> {
    pub block: T,
    pub intents: Vec<PendingOperatorMutation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SkillsViewData {
    pub usage: Option<zen_agent_client::SessionSkillUsageSnapshot>,
    pub summary: Vec<StatusBlock>,
    pub rows: Vec<OperatorRow<StatusBlock>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SkillPageNavigation {
    Forward(String),
    Backward(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingSkillPage {
    pub navigation: SkillPageNavigation,
    pub previous_data: LoadState<SkillsViewData>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct McpViewData {
    pub rows: Vec<OperatorRow<StatusBlock>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChannelsViewData {
    pub rows: Vec<OperatorRow<StatusBlock>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiagnosticsViewData {
    pub blocks: Vec<DiagnosticsBlock>,
}

impl<T> Default for WorkViewState<T> {
    fn default() -> Self {
        Self {
            data: LoadState::Idle,
            selected: 0,
            detail_open: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum OperatorMutationState {
    #[default]
    Idle,
    Submitting {
        pending: PendingOperatorMutation,
        effect_id: EffectId,
    },
    Failed {
        pending: PendingOperatorMutation,
    },
}

impl OperatorMutationState {
    pub(crate) fn matches_submission(&self, id: EffectId, intent: &OperatorMutation) -> bool {
        matches!(
            self,
            Self::Submitting { pending, effect_id }
                if *effect_id == id && pending.intent == *intent
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotificationQueue {
    items: VecDeque<AppNotice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppNotice {
    pub code: AppNoticeCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppNoticeCode {
    InvalidAction,
    ComposerInputTruncated,
    EffectFailed(EffectFailureCode),
    SubmitFailed,
    SequenceGap,
    WatchDegraded,
    ReconnectExhausted,
    ApprovalRequiresLegacy,
    ApprovalOnceApplied,
    ApprovalSessionApplied,
    ApprovalExactRuleApplied,
    ApprovalScopeUnknown,
    UseCtrlQToQuit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirtyRegions {
    pub header: bool,
    pub sessions: bool,
    pub conversation: bool,
    pub context: bool,
    pub composer: bool,
    pub status_bar: bool,
    pub overlay: bool,
    pub work_view: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateInvariantError {
    ComposerCursorOutOfBounds,
    ComposerBufferTooLarge,
    ComposerHistoryTooLarge,
    ComposerCompletionTooLarge,
    ApprovalMissingCorrelation,
    ApprovalSessionMismatch,
    ApprovalSubmittingEffectInactive,
    OperatorMutationEffectInactive,
    PendingWithoutSelectedSession,
    PendingScopeMismatch,
    PendingSubmissionMismatch,
    SubmissionWithoutPendingProjection,
    ResyncingWithoutSelectedSession,
    SessionHighlightMissing,
    SessionHighlightOutOfBounds,
    InterruptWithoutPendingSubmission,
    InterruptIdentityMismatch,
    ScrollbackAnchorMissing,
    ScrollbackIndexLengthMismatch,
    ScrollbackSegmentTooTall,
    FollowWithUnseenBlocks,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            route: Route::Chat,
            focus: FocusTarget::Composer,
            overlay: None,
            connection: ConnectionState::Disconnected,
            session: SessionState::default(),
            conversation: ConversationState::default(),
            composer: ComposerState::default(),
            context: ContextState::default(),
            approval: None,
            pending_interaction: None,
            interaction_load: None,
            interaction_resolution: None,
            confirmation: None,
            skill_review: None,
            skill_use_result: None,
            status_view: StatusViewState::default(),
            tasks_view: WorkViewState::default(),
            skills_view: WorkViewState::default(),
            skill_page_history: Vec::new(),
            skill_current_page_token: None,
            pending_skill_page: None,
            skill_detail_scroll: 0,
            mcp_view: WorkViewState::default(),
            channels_view: WorkViewState::default(),
            channel_filter: String::new(),
            channel_filter_mode: false,
            diagnostics_view: WorkViewState::default(),
            operator_mutation: OperatorMutationState::Idle,
            approval_correlation: None,
            notifications: NotificationQueue::default(),
            dirty: DirtyRegions::ALL,
            terminal_columns: 0,
            terminal_rows: 0,
        }
    }
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            summaries: Vec::new(),
            highlighted_index: None,
            selected_session_id: None,
            loading: SessionLoading::Idle,
            creation: SessionCreationState::Idle,
            watch_mode: WatchMode::Stream,
            requested_watch_mode: WatchMode::Stream,
            recovery_attempt: 0,
            recovery: RecoveryState::Watching,
            generation: 0,
            next_effect_id: 1,
            active_effects: BTreeSet::new(),
            active_root_effects: BTreeSet::new(),
            latest_sessions_effect: None,
        }
    }
}

impl DirtyRegions {
    pub const NONE: Self = Self::new(false);
    pub const ALL: Self = Self::new(true);

    const fn new(value: bool) -> Self {
        Self {
            header: value,
            sessions: value,
            conversation: value,
            context: value,
            composer: value,
            status_bar: value,
            overlay: value,
            work_view: value,
        }
    }
}

impl NotificationQueue {
    pub fn push(&mut self, notice: AppNotice) {
        if self.items.len() == NOTIFICATION_CAPACITY {
            self.items.pop_front();
        }
        self.items.push_back(notice);
    }

    pub fn back(&self) -> Option<&AppNotice> {
        self.items.back()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl AppState {
    pub(crate) fn can_issue_effects(&self, count: u64) -> bool {
        self.session.next_effect_id.checked_add(count).is_some()
    }

    pub(crate) fn issue_effect(&mut self, kind: EffectKind) -> Effect {
        self.issue_session_effect(kind)
    }

    pub fn effect_scope(&self) -> EffectScope {
        EffectScope {
            generation: self.session.generation,
            session_id: self.session.selected_session_id.clone(),
        }
    }

    pub fn validate(&self) -> Result<(), StateInvariantError> {
        if self.composer.buffer.len() > MAX_COMPOSER_BYTES {
            return Err(StateInvariantError::ComposerBufferTooLarge);
        }
        if self.composer.cursor > self.composer.buffer.len()
            || !self.composer.buffer.is_char_boundary(self.composer.cursor)
        {
            return Err(StateInvariantError::ComposerCursorOutOfBounds);
        }
        if self.composer.history.entries.len() > COMPOSER_HISTORY_CAPACITY {
            return Err(StateInvariantError::ComposerHistoryTooLarge);
        }
        if self
            .composer
            .completion
            .as_ref()
            .is_some_and(|completion| completion.candidates.len() > COMPLETION_LIMIT)
        {
            return Err(StateInvariantError::ComposerCompletionTooLarge);
        }
        if let Some(approval) = &self.approval {
            let Some(correlation) = &self.approval_correlation else {
                return Err(StateInvariantError::ApprovalMissingCorrelation);
            };
            if self.session.selected_session_id.as_deref() != Some(correlation.session_id.as_str())
            {
                return Err(StateInvariantError::ApprovalSessionMismatch);
            }
            if let ApprovalPosture::Submitting { effect_id, .. } = approval.posture {
                if !self.session.active_effects.contains(&effect_id) {
                    return Err(StateInvariantError::ApprovalSubmittingEffectInactive);
                }
            }
        }
        if let OperatorMutationState::Submitting { effect_id, .. } = self.operator_mutation {
            if !self.session.active_effects.contains(&effect_id) {
                return Err(StateInvariantError::OperatorMutationEffectInactive);
            }
        }

        match (&self.conversation.pending_user, self.composer.submission) {
            (Some(pending), SubmissionState::Pending { effect_id }) => {
                if self.session.selected_session_id.is_none() {
                    return Err(StateInvariantError::PendingWithoutSelectedSession);
                }
                if pending.scope != self.effect_scope() {
                    return Err(StateInvariantError::PendingScopeMismatch);
                }
                if pending.effect_id != effect_id {
                    return Err(StateInvariantError::PendingSubmissionMismatch);
                }
            }
            (Some(_), SubmissionState::Idle) => {
                return Err(StateInvariantError::PendingSubmissionMismatch);
            }
            (None, SubmissionState::Pending { .. }) => {
                return Err(StateInvariantError::SubmissionWithoutPendingProjection);
            }
            (None, SubmissionState::Idle) => {}
        }

        if self.session.recovery == RecoveryState::Resyncing
            && self.session.selected_session_id.is_none()
        {
            return Err(StateInvariantError::ResyncingWithoutSelectedSession);
        }

        match (
            self.session.summaries.is_empty(),
            self.session.highlighted_index,
        ) {
            (true, None) => {}
            (false, None) => return Err(StateInvariantError::SessionHighlightMissing),
            (_, Some(index)) if index >= self.session.summaries.len() => {
                return Err(StateInvariantError::SessionHighlightOutOfBounds);
            }
            (true, Some(_)) => return Err(StateInvariantError::SessionHighlightOutOfBounds),
            (false, Some(_)) => {}
        }

        if self.composer.interrupt_pending
            && !matches!(self.composer.submission, SubmissionState::Pending { .. })
        {
            return Err(StateInvariantError::InterruptWithoutPendingSubmission);
        }
        if self.composer.interrupt_pending != self.composer.interrupt_effect_id.is_some() {
            return Err(StateInvariantError::InterruptIdentityMismatch);
        }

        let scrollback = &self.conversation.scrollback;
        if scrollback.index.len() != scrollback.store.segments().len() {
            return Err(StateInvariantError::ScrollbackIndexLengthMismatch);
        }
        if !scrollback.heights.all_heights_below(32_768) {
            return Err(StateInvariantError::ScrollbackSegmentTooTall);
        }
        if let Some(anchor) = scrollback.viewport.anchor() {
            let exists = scrollback
                .store
                .blocks()
                .iter()
                .any(|block| block.block_id() == &anchor.segment_id.block_id);
            if !exists {
                return Err(StateInvariantError::ScrollbackAnchorMissing);
            }
        }
        if scrollback.viewport.follow() && scrollback.viewport.unseen_blocks() != 0 {
            return Err(StateInvariantError::FollowWithUnseenBlocks);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fixed_program_envelope_is_informed, AppState, ApprovalBlock, ApprovalChoice,
        ApprovalPosture, ApprovalUiState, BlockMeta, StateInvariantError,
    };
    use zen_agent_presentation::BlockId;

    #[test]
    fn scrollback_invariants_reject_corrupt_internal_state() {
        let mut index_mismatch = AppState::default();
        index_mismatch
            .conversation
            .scrollback
            .index
            .rebuild([1_u32]);
        assert_eq!(
            index_mismatch.validate(),
            Err(StateInvariantError::ScrollbackIndexLengthMismatch)
        );

        let mut too_tall = AppState::default();
        too_tall.conversation.scrollback.heights.insert_unchecked(
            crate::scrollback::HeightCacheKey {
                segment_id: crate::scrollback::SegmentId {
                    block_id: BlockId("test-height".to_owned()),
                    sanitized_content_start_byte: 0,
                },
                revision: 1,
                layout: crate::scrollback::LayoutKey {
                    width: 1,
                    theme_id: 0,
                    color_depth: 0,
                },
            },
            crate::scrollback::SegmentLayout::new(vec![0; 32_768]),
        );
        assert_eq!(
            too_tall.validate(),
            Err(StateInvariantError::ScrollbackSegmentTooTall)
        );

        let mut missing_anchor = AppState::default();
        missing_anchor.conversation.scrollback.viewport.anchor =
            Some(crate::scrollback::SegmentAnchor {
                segment_id: crate::scrollback::SegmentId {
                    block_id: BlockId("missing".to_owned()),
                    sanitized_content_start_byte: 0,
                },
                source_byte_offset: 0,
                visual_row_bias: 0,
            });
        assert_eq!(
            missing_anchor.validate(),
            Err(StateInvariantError::ScrollbackAnchorMissing)
        );

        let mut unseen_while_following = AppState::default();
        unseen_while_following
            .conversation
            .scrollback
            .viewport
            .unseen_blocks = 1;
        assert_eq!(
            unseen_while_following.validate(),
            Err(StateInvariantError::FollowWithUnseenBlocks)
        );
    }

    #[test]
    fn fixed_program_session_approval_is_informed_in_tui_state() {
        let block = ApprovalBlock {
            meta: BlockMeta {
                id: BlockId("approval-fp-1".to_owned()),
                revision: 1,
                stream_key: None,
                sequence_no: None,
                occurred_at: None,
                sensitivity: zen_agent_presentation::Sensitivity::OperatorSafe,
                collapse: zen_agent_presentation::CollapsePosture::Expanded,
            },
            request_digest: "req-fp-1".to_owned(),
            state: "pending".to_owned(),
            summary: "action=native.program.run:anim:read | program=anim pipeline status | isolation=host native, no network namespace".to_owned(),
            reason_code: Some("sandbox.fixed_program.read".to_owned()),
            fields: vec![
                zen_agent_presentation::PresentationField {
                    key: "action",
                    value: "native.program.run:anim:read".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "target",
                    value: "bound sandbox operation".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "operation_family",
                    value: "fixed_program".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "isolation",
                    value: "host native, no network namespace".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "program_id",
                    value: "anim".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "subcommand",
                    value: "pipeline status".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "registry_digest",
                    value: "sha256:abc".to_owned(),
                },
            ],
        };
        assert!(fixed_program_envelope_is_informed(&block));
        let state = ApprovalUiState {
            block: block.clone(),
            selected: ApprovalChoice::Approve,
            legal_scopes: vec![
                zen_agent_client::ApprovalScopeSnapshot::Once,
                zen_agent_client::ApprovalScopeSnapshot::Session,
            ],
            selected_scope: zen_agent_client::ApprovalScopeSnapshot::Session,
            posture: ApprovalPosture::AwaitingDecision,
        };
        assert!(state.can_approve());
        let once_state = ApprovalUiState {
            selected_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
            ..state.clone()
        };
        assert!(once_state.can_approve());

        // Missing or mismatched isolation must block both Once and Session approval.
        let mut missing_isolation = block.clone();
        missing_isolation
            .fields
            .retain(|field| field.key != "isolation");
        for scope in [
            zen_agent_client::ApprovalScopeSnapshot::Once,
            zen_agent_client::ApprovalScopeSnapshot::Session,
        ] {
            let invalid = ApprovalUiState {
                block: missing_isolation.clone(),
                selected_scope: scope,
                ..state.clone()
            };
            assert!(!invalid.can_approve());
        }

        // Empty or missing registry_digest must block both Once and Session approval.
        let mut empty_digest = block.clone();
        if let Some(digest_field) = empty_digest
            .fields
            .iter_mut()
            .find(|field| field.key == "registry_digest")
        {
            digest_field.value = "   ".to_owned();
        }
        for scope in [
            zen_agent_client::ApprovalScopeSnapshot::Once,
            zen_agent_client::ApprovalScopeSnapshot::Session,
        ] {
            let invalid = ApprovalUiState {
                block: empty_digest.clone(),
                selected_scope: scope,
                ..state.clone()
            };
            assert!(!invalid.can_approve());
        }

        // RestrictedOmitted sensitivity must block both Once and Session approval.
        let mut restricted_block = block;
        restricted_block.meta.sensitivity = zen_agent_presentation::Sensitivity::RestrictedOmitted;
        for scope in [
            zen_agent_client::ApprovalScopeSnapshot::Once,
            zen_agent_client::ApprovalScopeSnapshot::Session,
        ] {
            let invalid = ApprovalUiState {
                block: restricted_block.clone(),
                selected_scope: scope,
                ..state.clone()
            };
            assert!(!invalid.can_approve());
        }
    }

    #[test]
    fn fixed_program_write_requires_once_only_scope_and_intent_id_in_tui_state() {
        let mut write_block = ApprovalBlock {
            meta: BlockMeta {
                id: BlockId("approval-fp-write-1".to_owned()),
                revision: 1,
                stream_key: None,
                sequence_no: None,
                occurred_at: None,
                sensitivity: zen_agent_presentation::Sensitivity::OperatorSafe,
                collapse: zen_agent_presentation::CollapsePosture::Expanded,
            },
            request_digest: "req-fp-write-1".to_owned(),
            state: "pending".to_owned(),
            summary: "action=native.program.run:anim:write | program=anim shot generate | isolation=host native, no network namespace | once-only write".to_owned(),
            reason_code: Some("sandbox.fixed_program.write".to_owned()),
            fields: vec![
                zen_agent_presentation::PresentationField {
                    key: "action",
                    value: "native.program.run:anim:write".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "target",
                    value: "bound sandbox operation".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "operation_family",
                    value: "fixed_program".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "isolation",
                    value: "host native, no network namespace".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "program_id",
                    value: "anim".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "subcommand",
                    value: "shot generate".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "classification",
                    value: "write".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "intent_id",
                    value: "intent_write_1".to_owned(),
                },
                zen_agent_presentation::PresentationField {
                    key: "registry_digest",
                    value: "sha256:abc".to_owned(),
                },
            ],
        };

        let valid_once = ApprovalUiState::once_only(write_block.clone(), ApprovalChoice::Approve);
        assert!(valid_once.can_approve());

        // If `Session` mistakenly appeared in `legal_scopes`, `can_approve` must fail closed.
        let leaked_session_scope = ApprovalUiState {
            legal_scopes: vec![
                zen_agent_client::ApprovalScopeSnapshot::Once,
                zen_agent_client::ApprovalScopeSnapshot::Session,
            ],
            ..valid_once.clone()
        };
        assert!(!leaked_session_scope.can_approve());

        // Missing `intent_id` must block `write` approval.
        write_block.fields.retain(|field| field.key != "intent_id");
        let missing_intent = ApprovalUiState::once_only(write_block, ApprovalChoice::Approve);
        assert!(!missing_intent.can_approve());
    }
}
