use anyhow::Result;
use zen_agent_domain::{ContextSignalEmittedPayload, RuntimeEventKind, SessionId};

use super::composition::RuntimeArchitecture;
use crate::memory::workflow::recall_execution::{
    MemoryRecallShadowFailure, SHADOW_COMPARISON_TIMEOUT,
};

impl RuntimeArchitecture {
    pub(crate) async fn append_context_signal_with_shadow_evidence(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        mut payload: ContextSignalEmittedPayload,
    ) -> Result<()> {
        if let Some(shadow) = payload
            .context_control_evidence_v2
            .as_mut()
            .and_then(|e| e.recall.as_mut())
            .and_then(|r| r.shadow.as_mut())
        {
            // Optional comparison persistence has its own deadline and event.
            // It never changes the prepared model request or hides a core journal error.
            let persisted = match serde_json::to_string(&serde_json::json!({
                "task_id": payload.task_id,
                "comparison": shadow,
            })) {
                Ok(json) => matches!(
                    tokio::time::timeout(
                        SHADOW_COMPARISON_TIMEOUT,
                        self.append_runtime_event(
                            session_id,
                            next_sequence_no,
                            RuntimeEventKind::MemoryRecallShadowCompared,
                            json
                        ),
                    )
                    .await,
                    Ok(Ok(_))
                ),
                Err(_) => false,
            };
            if !persisted {
                shadow.failure = Some(
                    MemoryRecallShadowFailure::EvidenceWriteFailed
                        .as_str()
                        .into(),
                );
            }
        }
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ContextSignalEmitted,
            serde_json::to_string(&payload)?,
        )
        .await?;
        Ok(())
    }
}
