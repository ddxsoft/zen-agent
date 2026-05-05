use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{BudgetChargeRecord, BudgetUsageSnapshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetUsageQuery {
    pub session_id: String,
}

impl BudgetUsageQuery {
    pub fn session(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_owned(),
        }
    }
}

#[async_trait]
pub trait BudgetLedgerPort: Send + Sync {
    async fn record_budget_charge(&self, charge: BudgetChargeRecord) -> Result<()>;

    async fn get_budget_usage(&self, query: BudgetUsageQuery) -> Result<BudgetUsageSnapshot>;
}
