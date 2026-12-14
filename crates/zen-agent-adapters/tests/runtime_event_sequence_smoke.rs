//! Sequence-allocation smoke coverage for concurrent runtime-event appends.
//!
//! A promoted managed-program handle writes terminal audit events from its
//! background task while the foreground turn keeps writing to the same session.
//! The store must serialize `MAX(sequence_no) + 1` instead of failing the loser
//! with a UNIQUE violation.

use std::sync::Arc;

use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ApprovalTtlPolicy, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
    SessionLifecycleState, SessionRecord, UserId,
};
use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};

fn ttl() -> Result<ApprovalTtlPolicy> {
    ApprovalTtlPolicy::new(600, 28_800, 86_400)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_appends_allocate_unique_contiguous_sequences() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let configured = directory.path().join("runtime-state");
    let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?);
    let now = OffsetDateTime::now_utc();
    let workspace = directory.path().join("workspace");
    std::fs::create_dir_all(&workspace)?;
    let session = store
        .create_session(SessionRecord {
            owner_id: UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "ws-event-sequence".to_owned(),
            authorization_root: workspace.clone(),
            working_directory: workspace,
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    const WRITERS: usize = 4;
    const EVENTS_PER_WRITER: usize = 8;
    let mut writers = Vec::with_capacity(WRITERS);
    for writer in 0..WRITERS {
        let store = store.clone();
        let session_id = session.session_id.clone();
        writers.push(tokio::spawn(async move {
            for index in 0..EVENTS_PER_WRITER {
                store
                    .append_event(RuntimeEventRecord {
                        event_id: RuntimeEventId(Uuid::new_v4()),
                        session_id: session_id.clone(),
                        sequence_no: 0,
                        event_kind: RuntimeEventKind::ProgramRunProgress,
                        payload_json: format!("{{\"writer\":{writer},\"index\":{index}}}"),
                        recorded_at: OffsetDateTime::now_utc(),
                    })
                    .await?;
            }
            Ok::<(), anyhow::Error>(())
        }));
    }
    for writer in writers {
        writer.await??;
    }

    let events = store.list_session_events(&session.session_id).await?;
    assert_eq!(
        events.len(),
        WRITERS * EVENTS_PER_WRITER,
        "every concurrent append must be persisted"
    );
    let mut sequences: Vec<i64> = events.iter().map(|event| event.sequence_no).collect();
    sequences.sort_unstable();
    assert_eq!(
        sequences,
        (1..=(WRITERS * EVENTS_PER_WRITER) as i64).collect::<Vec<_>>(),
        "concurrent appends must produce one contiguous, duplicate-free sequence"
    );
    Ok(())
}
