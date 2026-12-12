use anyhow::{Context, Result};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{DelegatedTaskPlanDecision, DelegatedTaskPlanState};
use zen_agent_ports::{
    DelegatedPlanReceipt, DelegationParent, ReviewDelegatedPlan, TaskDelegationPlanStorePort,
};

pub(crate) async fn await_spawn_receipt(
    store: &dyn TaskDelegationPlanStorePort,
    parent: &DelegationParent,
    pending: DelegatedPlanReceipt,
    cancellation: CancellationToken,
) -> Result<DelegatedPlanReceipt> {
    let now = OffsetDateTime::now_utc();
    let expires =
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(pending.expires_at_us) * 1000)?;
    let timeout = std::time::Duration::try_from(expires - now).unwrap_or_default();
    let receipt = tokio::select! {
        biased;
        _ = cancellation.cancelled() => anyhow::bail!("turn.cancelled"),
        result = store.wait_delegated_plan_receipt(parent, &pending.plan_id, timeout) => {
            result?.context("subagent.not_found_or_forbidden")?
        }
    };
    anyhow::ensure!(!cancellation.is_cancelled(), "turn.cancelled");
    if receipt.state != DelegatedTaskPlanState::Drafted {
        return Ok(receipt);
    }
    store
        .review_delegated_plan_atomically(ReviewDelegatedPlan {
            plan_id: pending.plan_id,
            session_id: parent.session_id.clone(),
            owner_id: parent.owner_id,
            decision: DelegatedTaskPlanDecision::Reject,
            review_reason: "subagent.plan_expired".into(),
            now: OffsetDateTime::now_utc().max(expires),
        })
        .await
}
