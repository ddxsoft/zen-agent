use std::time::Instant;

use zen_agent_presentation::BlockId;

use crate::effect::{EffectCompletion, EffectScope};

use super::{ConnectionState, OverlayKind, ProjectedServiceBatch, WatchMode};

#[derive(Debug, Clone, PartialEq, Eq)]
// M3 freezes owned Action messages; boxing Service would change the public runtime contract.
#[allow(clippy::large_enum_variant)]
pub enum Action {
    Bootstrap { watch_mode: WatchMode },
    Terminal(TerminalAction),
    Navigation(NavigationAction),
    Composer(ComposerAction),
    Approval(ApprovalAction),
    Confirmation(ConfirmationAction),
    Operator(OperatorAction),
    SkillReview(SkillReviewAction),
    Chat(ChatAction),
    Session(SessionAction),
    Service(ServiceAction),
    EffectCompleted(EffectCompletion),
    Pointer(PointerAction),
    Tick(Instant),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerAction {
    PrimaryClick { column: u16, row: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalAction {
    QuitRequested,
    Resized { width: u16, height: u16 },
    RenderProfileChanged { theme_id: u64, color_depth: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationAction {
    FocusNext,
    FocusPrevious,
    MovePrevious,
    MoveNext,
    Activate,
    OpenOverlay(OverlayKind),
    CloseOverlay,
    Escape,
    InterruptOrClear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalSlashCommand {
    NewSession,
    Reconnect,
    Help,
    Sessions,
    Context,
    Clear,
    Status,
    Tasks,
    Skills,
    Mcp,
    Channels,
    Diagnostics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorAction {
    Open(super::WorkViewKind),
    ReturnToChat,
    Refresh,
    MovePrevious,
    MoveNext,
    Activate,
    Escape,
    SetFilter(String),
    RequestMutation(OperatorMutation),
    RetryMutation,
    CancelMutation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskOperatorReason {
    Cancel,
}

impl TaskOperatorReason {
    pub const fn as_service_note(self) -> &'static str {
        match self {
            Self::Cancel => "canceled from tui dashboard",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskMutationIntent {
    Cancel {
        task_id: String,
        reason: TaskOperatorReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpOperatorReason {
    Enable,
    Disable,
}

impl McpOperatorReason {
    pub const fn as_service_reason(self) -> &'static str {
        match self {
            Self::Enable => "enabled from tui dashboard",
            Self::Disable => "disabled from tui dashboard",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpMutationIntent {
    SetEnabled {
        server_id: String,
        enabled: bool,
        reason: McpOperatorReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelOperatorReason {
    Approve,
    Reject,
    Reset,
}

impl ChannelOperatorReason {
    pub const fn as_service_reason(self) -> &'static str {
        match self {
            Self::Approve => "approved from tui dashboard",
            Self::Reject => "rejected from tui dashboard",
            Self::Reset => "reset from tui dashboard",
        }
    }
}

pub const OPERATOR_ID: &str = "tui-dashboard";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelMutationIntent {
    Approve {
        adapter_id: String,
        external_user_id: String,
        external_thread_id: String,
        workspace_id: String,
        session_id: Option<String>,
    },
    Reject {
        adapter_id: String,
        external_user_id: String,
        external_thread_id: String,
        workspace_id: String,
    },
    Reset {
        binding_kind: String,
        binding_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillMutationIntent {
    Attach {
        session_id: String,
        skill_name: String,
        expected_revision: u64,
    },
    ResolveProposal {
        session_id: String,
        proposal_id: String,
        accept: bool,
        expected_revision: u64,
    },
    Detach {
        session_id: String,
        skill_name: String,
        expected_revision: u64,
    },
    RecordFeedback {
        workspace_id: String,
        skill_name: String,
        lifecycle_version_id: Option<String>,
        choice: zen_agent_client::ExplicitSkillFeedbackChoice,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorMutation {
    Task(TaskMutationIntent),
    Skill(SkillMutationIntent),
    Mcp(McpMutationIntent),
    Channel(ChannelMutationIntent),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOperatorMutation {
    pub intent: OperatorMutation,
    pub summary_code: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approve,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalChoice {
    Approve,
    Deny,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAction {
    Open,
    MovePrevious,
    MoveNext,
    MoveScopePrevious,
    MoveScopeNext,
    Submit,
    Retry,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationAction {
    Confirm,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerAction {
    ConfigureSkills(Vec<String>),
    ReplaceBuffer(String),
    InsertText(String),
    Paste(String),
    Backspace,
    Delete,
    MoveLeft,
    MoveRight,
    InsertNewline,
    HistoryPrevious,
    HistoryNext,
    RefreshCompletion,
    AcceptCompletion,
    Clear,
    Submit { skills: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatAction {
    ScrollBy(i32),
    FollowLatest,
    ToggleFold(BlockId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAction {
    Create,
    Reconnect,
    HighlightPrevious,
    HighlightNext,
    ActivateHighlighted,
    Select(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
// ProjectedServiceBatch intentionally owns all safe projections as one atomic reducer input.
#[allow(clippy::large_enum_variant)]
pub enum ServiceAction {
    ConnectionChanged(ConnectionState),
    EventsApplied(ProjectedServiceBatch),
    SequenceGap {
        scope: EffectScope,
        session_id: String,
        expected: u64,
        observed: u64,
    },
    WatchModeChanged {
        scope: EffectScope,
        mode: WatchMode,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillReviewAction {
    Prepare(String),
    Confirm,
    Cancel,
    Reject,
}
