use std::collections::{BTreeSet, VecDeque};

use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, ErrorBlock, MessageBlock, NoticeBlock,
    ReasoningBlock, Sensitivity, TaskStatusBlock, ToolCallBlock, UnknownBlock,
};

use crate::effect::{Effect, EffectFailureCode, EffectId, EffectKind, EffectScope};

use super::{FocusTarget, Overlay, Route};

pub const NOTIFICATION_CAPACITY: usize = 32;
pub const CONVERSATION_BLOCK_CAPACITY: usize = 512;
pub(crate) const OMITTED_BLOCKS_NOTICE_ID: &str = "tui-preview:older-preview-blocks-omitted";
pub(crate) const OMITTED_BLOCKS_NOTICE_CODE: &str = "older_preview_blocks_omitted";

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
    pub notifications: NotificationQueue,
    pub dirty: DirtyRegions,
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
    pub watch_mode: WatchMode,
    pub recovery: RecoveryState,
    pub reconnect_attempt: Option<u32>,
    pub generation: u64,
    pub(crate) next_effect_id: u64,
    pub(crate) active_effects: BTreeSet<EffectId>,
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
    Resyncing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitDisposition {
    Completed,
    WaitingApproval,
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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConversationState {
    pub blocks: Vec<ConversationBlock>,
    pub pending_user: Option<PendingUserProjection>,
    pub applied_sequence: u64,
    pub scroll_offset: usize,
    pub follow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUserProjection {
    pub effect_id: EffectId,
    pub scope: EffectScope,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationBlock {
    User(MessageBlock),
    Assistant(MessageBlock),
    Reasoning(ReasoningBlock),
    Notice(NoticeBlock),
    Error(ErrorBlock),
    Unknown(UnknownBlock),
}

impl ConversationBlock {
    pub fn block_id(&self) -> &zen_agent_presentation::BlockId {
        match self {
            Self::User(block) | Self::Assistant(block) => &block.meta.id,
            Self::Reasoning(block) => &block.meta.id,
            Self::Notice(block) => &block.meta.id,
            Self::Error(block) => &block.meta.id,
            Self::Unknown(block) => &block.meta.id,
        }
    }

    pub fn revision(&self) -> u64 {
        match self {
            Self::User(block) | Self::Assistant(block) => block.meta.revision,
            Self::Reasoning(block) => block.meta.revision,
            Self::Notice(block) => block.meta.revision,
            Self::Error(block) => block.meta.revision,
            Self::Unknown(block) => block.meta.revision,
        }
    }

    pub fn safe_text(&self) -> &str {
        match self {
            Self::User(block) | Self::Assistant(block) => &block.text,
            Self::Reasoning(block) => &block.text,
            Self::Notice(block) => &block.code,
            Self::Error(block) => &block.code,
            Self::Unknown(block) => &block.omission_marker,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedServiceBatch {
    pub scope: EffectScope,
    pub session_id: String,
    pub through_sequence: u64,
    pub conversation: Vec<ConversationBlock>,
    pub task: Option<TaskStatusBlock>,
    pub tool: Option<ToolCallBlock>,
    pub approval: Option<ApprovalBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComposerState {
    pub buffer: String,
    pub cursor: usize,
    pub submission: SubmissionState,
    pub configured_skills: Vec<String>,
    pub interrupt_pending: bool,
    pub(crate) interrupt_effect_id: Option<EffectId>,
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
    pub task: Option<TaskStatusBlock>,
    pub tool: Option<ToolCallBlock>,
    pub approval: Option<ApprovalBlock>,
    pub skills: Vec<SkillSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSummary {
    pub name: String,
    pub state: String,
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
    EffectFailed(EffectFailureCode),
    SubmitFailed,
    SequenceGap,
    WatchDegraded,
    ApprovalRequiresLegacy,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateInvariantError {
    ComposerCursorOutOfBounds,
    PendingWithoutSelectedSession,
    PendingScopeMismatch,
    PendingSubmissionMismatch,
    SubmissionWithoutPendingProjection,
    ResyncingWithoutSelectedSession,
    SessionHighlightMissing,
    SessionHighlightOutOfBounds,
    InterruptWithoutPendingSubmission,
    InterruptIdentityMismatch,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            route: Route::Chat,
            focus: FocusTarget::Composer,
            overlay: None,
            connection: ConnectionState::Disconnected,
            session: SessionState::default(),
            conversation: ConversationState {
                follow: true,
                ..ConversationState::default()
            },
            composer: ComposerState::default(),
            context: ContextState::default(),
            notifications: NotificationQueue::default(),
            dirty: DirtyRegions::ALL,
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
            watch_mode: WatchMode::Stream,
            recovery: RecoveryState::Watching,
            reconnect_attempt: None,
            generation: 0,
            next_effect_id: 1,
            active_effects: BTreeSet::new(),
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
        debug_assert!(self.can_issue_effects(1));
        let id = EffectId(self.session.next_effect_id);
        self.session.next_effect_id = self
            .session
            .next_effect_id
            .checked_add(1)
            .expect("reducer checks effect identity capacity before issuing");
        self.session.active_effects.insert(id);
        Effect::new(id, self.effect_scope(), kind)
    }

    pub(crate) fn retire_effect(&mut self, id: EffectId) -> bool {
        self.session.active_effects.remove(&id)
    }

    pub fn effect_scope(&self) -> EffectScope {
        EffectScope {
            generation: self.session.generation,
            session_id: self.session.selected_session_id.clone(),
        }
    }

    pub fn validate(&self) -> Result<(), StateInvariantError> {
        if self.composer.cursor > self.composer.buffer.len()
            || !self.composer.buffer.is_char_boundary(self.composer.cursor)
        {
            return Err(StateInvariantError::ComposerCursorOutOfBounds);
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

        Ok(())
    }
}

pub(crate) fn omission_notice() -> ConversationBlock {
    ConversationBlock::Notice(NoticeBlock {
        meta: BlockMeta {
            id: BlockId(OMITTED_BLOCKS_NOTICE_ID.to_owned()),
            revision: 0,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::NeverCollapse,
        },
        code: OMITTED_BLOCKS_NOTICE_CODE.to_owned(),
    })
}
