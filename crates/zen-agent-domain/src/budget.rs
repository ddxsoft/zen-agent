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
}

impl PersonalBudgetLimit {
    pub fn session_tool_units(max_tool_units: u32) -> Self {
        Self {
            scope: BudgetScope::Session,
            max_tool_units,
        }
    }

    pub fn allows(&self, consumed_tool_units: u32, requested_tool_units: u32) -> bool {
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
