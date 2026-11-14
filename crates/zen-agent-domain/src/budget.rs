use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BudgetScope {
    Session,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalBudgetLimit {
    pub scope: BudgetScope,
    pub max_tool_units: u32,
    /// When true, tool execution does not stop on this session's consumed units.
    #[serde(default)]
    pub unlimited: bool,
}

impl PersonalBudgetLimit {
    pub fn session_tool_units(max_tool_units: u32) -> Self {
        Self {
            scope: BudgetScope::Session,
            max_tool_units,
            unlimited: false,
        }
    }

    pub fn unlimited_session() -> Self {
        Self {
            scope: BudgetScope::Session,
            max_tool_units: 0,
            unlimited: true,
        }
    }

    /// `None` is the omitted/`null` profile value: no session cap.
    /// `Some` keeps the existing consumed-plus-requested check.
    pub fn from_configured_session_cap(max_tool_units: Option<u32>) -> Self {
        match max_tool_units {
            Some(max_tool_units) => Self::session_tool_units(max_tool_units),
            None => Self::unlimited_session(),
        }
    }

    pub fn is_unlimited(&self) -> bool {
        self.unlimited
    }

    /// Finite cap used by readiness. `None` means the check must not treat the session as exhausted.
    pub fn enforced_max_tool_units(&self) -> Option<u32> {
        if self.unlimited {
            None
        } else {
            Some(self.max_tool_units)
        }
    }

    pub fn allows(&self, consumed_tool_units: u32, requested_tool_units: u32) -> bool {
        if self.unlimited {
            return true;
        }
        consumed_tool_units.saturating_add(requested_tool_units) <= self.max_tool_units
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BudgetChargeId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetChargeRecord {
    pub budget_charge_id: BudgetChargeId,
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub tool_units: u32,
    pub created_at: OffsetDateTime,
}

impl BudgetChargeRecord {
    pub fn test_session_tool_charge(session_id: &str, tool_units: u32) -> Self {
        Self {
            budget_charge_id: BudgetChargeId(Uuid::new_v4()),
            workspace_id: "workspace-1".to_owned(),
            session_id: session_id.to_owned(),
            task_id: "task-1".to_owned(),
            tool_name: "native.echo".to_owned(),
            tool_units,
            created_at: OffsetDateTime::now_utc(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetUsageSnapshot {
    pub session_id: String,
    pub consumed_tool_units: u32,
}

/// Trusted application-side admission; never deserialize this from a client.
#[derive(Debug, Clone)]
pub struct ReserveUserTokensCommand {
    pub user_id: crate::UserId,
    pub attempt_id: String,
    pub invocation_id: String,
    pub estimate_tokens: u64,
    pub max_output_tokens: u64,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReserveUserTokensOutcome {
    Reserved {
        date_utc: String,
    },
    QuotaExceeded,
    /// A duplicate may be observed after a crash; it never authorizes a replay.
    DuplicateAttempt,
}

#[derive(Debug, Clone)]
pub struct SettleUserTokensCommand {
    pub attempt_id: String,
    pub total_tokens: Option<u64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub now: OffsetDateTime,
}

impl SettleUserTokensCommand {
    /// Invalid/missing usage is unknown, rather than a free call. Zero is valid
    /// only when explicitly reported by the provider.
    pub fn legal_total(&self) -> Option<i64> {
        self.total_tokens
            .and_then(|n| i64::try_from(n).ok())
            .or_else(|| {
                self.input_tokens?
                    .checked_add(self.output_tokens?)
                    .and_then(|n| i64::try_from(n).ok())
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettleUserTokensOutcome {
    Settled,
    AlreadySettled,
    NeedsReview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserDailyTokenUsage {
    pub user_id: crate::UserId,
    pub date_utc: String,
    pub quota: u64,
    pub settled_tokens: u64,
    pub reserved_tokens: u64,
}
