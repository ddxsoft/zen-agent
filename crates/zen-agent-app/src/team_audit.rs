//! External/read operations cannot share a transaction with SQLite. Persist an
//! intent before polling the operation, then record its actual bounded outcome.
use anyhow::Result;
use zen_agent_domain::TeamAuditEvent;
use zen_agent_ports::TeamAuditPort;

pub(crate) async fn observe<T>(
    store: &dyn TeamAuditPort,
    mut event: TeamAuditEvent,
    operation: std::pin::Pin<Box<dyn std::future::Future<Output = Result<T>> + Send + '_>>,
) -> Result<T> {
    // HTTP workspace parameters have not been authorized yet. Team workspaces
    // are UUIDs; do not persist arbitrary submitted URLs or paths as an ID.
    if event
        .workspace_id
        .as_ref()
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_err())
    {
        event.workspace_id = None;
    }
    let operation_id = event.event_id.clone();
    event.execution_status = Some("intent".into());
    event.dedup_key = Some(format!("operation:{operation_id}:intent"));
    store.append_detached(&event).await?;
    let started = std::time::Instant::now();
    let result = operation.await;
    event.event_id = uuid::Uuid::new_v4().to_string();
    event.occurred_at =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
    event.execution_status = Some(
        if result.is_ok() {
            "completed"
        } else {
            "failed"
        }
        .into(),
    );
    if let Err(error) = &result {
        event.reason_code = Some(
            match error.to_string().as_str() {
                "workspace.not_found" => "workspace.not_found",
                "workspace.quota_exceeded" => "workspace.quota_exceeded",
                "workspace.version_conflict" => "workspace.version_conflict",
                "repository.candidate_changed" => "repository.candidate_changed",
                "repository.publish_in_flight" => "repository.publish_in_flight",
                "session.not_prepared" => "session.not_prepared",
                "session.recovery_required" => "session.recovery_required",
                "session.container_unavailable" => "session.container_unavailable",
                "team.user.disabled" => "team.user.disabled",
                "turn.cancelled" => "turn.cancelled",
                _ => "operation.failed",
            }
            .into(),
        );
    }
    event.duration_ms = Some(started.elapsed().as_millis().min(i64::MAX as u128) as i64);
    event.dedup_key = Some(format!("operation:{operation_id}:outcome"));
    // Operation names are fixed codes supplied by the caller. Never persist
    // anyhow messages: they may include paths, remote URLs or credentials.
    store.append_detached(&event).await?;
    result
}
