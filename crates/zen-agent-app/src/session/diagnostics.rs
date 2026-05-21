use anyhow::Result;
use zen_agent_domain::SessionId;
use zen_agent_ports::ContextProjectionStorePort;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestCompactionCheckpointDiagnosticsSnapshot {
    pub checkpoint_id: Option<String>,
    pub layer: Option<String>,
    pub trigger_reason: Option<String>,
}

pub async fn build_latest_compaction_checkpoint_diagnostics<P>(
    store: &P,
    session_id: &SessionId,
) -> Result<LatestCompactionCheckpointDiagnosticsSnapshot>
where
    P: ContextProjectionStorePort + ?Sized,
{
    let checkpoint = store.get_latest_compaction_checkpoint(session_id).await?;
    Ok(LatestCompactionCheckpointDiagnosticsSnapshot {
        checkpoint_id: checkpoint
            .as_ref()
            .map(|record| record.evidence.checkpoint_id.0.to_string()),
        layer: checkpoint
            .as_ref()
            .map(|record| record.evidence.layer.as_str().to_owned()),
        trigger_reason: checkpoint
            .as_ref()
            .map(|record| record.evidence.trigger_reason.clone()),
    })
}

pub(crate) fn client_safe_relative_path(path: Option<String>) -> Option<String> {
    let path = path?;
    if path.trim().is_empty() {
        return None;
    }
    let normalized = path.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(":/") || normalized.contains("../") {
        return None;
    }
    Some(normalized)
}
