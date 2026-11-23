mod session;
mod session_title;
mod task;

use anyhow::Result;
use zen_agent_domain::{ApprovalRequestLifecycle, TaskId};
use zen_agent_ports::ApprovalAuthorityStorePort;

pub use session::{
    build_session_snapshot, SessionListItemSnapshot, SessionListSnapshot, SessionQueries,
    SessionQueryPorts, SessionRuntimeSnapshot,
};
pub use task::{TaskQueries, TaskQueryPorts, TaskRuntimeSnapshot};

async fn latest_approval_status(
    store: &dyn ApprovalAuthorityStorePort,
    task_id: &TaskId,
) -> Result<Option<(String, String)>> {
    Ok(store
        .get_latest_scoped_request_for_task(task_id)
        .await?
        .map(|record| {
            (
                record.request_id.to_string(),
                scoped_approval_state_label(record.state).to_owned(),
            )
        }))
}

pub const fn scoped_approval_state_label(state: ApprovalRequestLifecycle) -> &'static str {
    match state {
        ApprovalRequestLifecycle::Pending => "PENDING",
        ApprovalRequestLifecycle::Approved => "APPROVED",
        ApprovalRequestLifecycle::Denied => "DENIED",
        ApprovalRequestLifecycle::Expired => "EXPIRED",
        ApprovalRequestLifecycle::Stale => "STALE",
        ApprovalRequestLifecycle::Orphaned => "ORPHANED",
        ApprovalRequestLifecycle::Consumed => "CONSUMED",
    }
}
