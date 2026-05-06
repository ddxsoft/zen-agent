use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{SessionContextProjectionId, SessionContextProjectionRecord, SessionId};
use zen_agent_ports::ContextProjectionStorePort;

#[derive(Clone, Default)]
struct InMemoryProjectionStore {
    projection: Arc<Mutex<Option<SessionContextProjectionRecord>>>,
}

#[async_trait]
impl ContextProjectionStorePort for InMemoryProjectionStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        *self.projection.lock().expect("projection lock poisoned") = Some(projection.clone());
        Ok(projection)
    }

    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        Ok(self
            .projection
            .lock()
            .expect("projection lock poisoned")
            .clone())
    }
}

#[tokio::test]
async fn projection_store_port_roundtrips_latest_projection() -> Result<()> {
    let store = InMemoryProjectionStore::default();
    let projection = SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::nil()),
        session_id: SessionId(Uuid::from_u128(9)),
        workspace_id: "default".to_owned(),
        through_sequence_no: 8,
        source_first_sequence_no: 1,
        source_last_sequence_no: 8,
        source_event_count: 8,
        compression_reason: "legacy_projection".to_owned(),
        compressed_transcript: "Earlier transcript context".to_owned(),
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };

    store
        .upsert_latest_session_projection(projection.clone())
        .await?;
    let loaded = store
        .get_latest_session_projection(&projection.session_id)
        .await?
        .expect("projection should exist");

    assert_eq!(loaded.through_sequence_no, 8);
    assert_eq!(loaded.compressed_transcript, "Earlier transcript context");
    Ok(())
}
