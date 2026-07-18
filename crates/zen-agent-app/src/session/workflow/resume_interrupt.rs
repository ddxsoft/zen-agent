use zen_agent_domain::{RuntimeEventRecord, SessionRecord};

use crate::session::api::InterruptSessionResult;

pub(crate) fn build_interrupt_snapshot(
    session: &SessionRecord,
    events: &[RuntimeEventRecord],
) -> InterruptSessionResult {
    InterruptSessionResult {
        session_id: session.session_id.0.to_string(),
        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
        workspace_id: session.workspace_id.clone(),
        authorization_root: session.authorization_root.clone(),
        working_directory: session.working_directory.clone(),
        runtime_event_count: events.len(),
        last_event_type: events
            .last()
            .map(|event| event.event_kind.as_str().to_owned()),
    }
}
