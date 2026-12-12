use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    BudgetChargeRecord, BudgetUsageSnapshot, ReserveUserTokensCommand, ReserveUserTokensOutcome,
    SettleUserTokensCommand, SettleUserTokensOutcome, UserDailyTokenUsage, UserId,
};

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

    // Fail closed for old/local-only implementations that have no team ledger.
    async fn reserve_user_tokens(
        &self,
        _cmd: ReserveUserTokensCommand,
    ) -> Result<ReserveUserTokensOutcome> {
        anyhow::bail!("team.tokens.ledger_unavailable")
    }

    async fn reserve_user_tokens_for_task(
        &self,
        cmd: ReserveUserTokensCommand,
        _task: &zen_agent_domain::TaskId,
    ) -> Result<ReserveUserTokensOutcome> {
        self.reserve_user_tokens(cmd).await
    }

    async fn settle_user_tokens(
        &self,
        _cmd: SettleUserTokensCommand,
    ) -> Result<SettleUserTokensOutcome> {
        anyhow::bail!("team.tokens.ledger_unavailable")
    }

    /// Only a definitively unsent attempt may be released. Sent/unknown attempts
    /// must instead be settled with missing usage and retained for review.
    async fn release_user_tokens(&self, _attempt_id: &str, _reason_code: &str) -> Result<()> {
        anyhow::bail!("team.tokens.ledger_unavailable")
    }

    async fn user_daily_token_usage(
        &self,
        _user_id: &UserId,
        _date_utc: &str,
    ) -> Result<UserDailyTokenUsage> {
        anyhow::bail!("team.tokens.ledger_unavailable")
    }
}
