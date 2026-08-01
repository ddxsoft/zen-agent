use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{RuntimeBuilder, SessionSkillMaintenancePolicy, SessionSkillMaintenanceRunner};
use zen_agent_domain::{
    RuntimeEventRecord, SessionId, SkillAttachmentProposalId, SkillAttachmentProposalStatus,
};
use zen_agent_ports::{
    CleanupSessionSkillProposalEvent, CleanupSessionSkillProposalsOutcome,
    CleanupSessionSkillProposalsRequest, RuntimeEventStorePort, SessionRuntimeEventSummary,
    SessionSkillMetricsQuery, SessionSkillMetricsRollup, SessionSkillOperationsStorePort,
    SessionSkillStoreCounts,
};

struct FakeOperationsStore {
    calls: AtomicUsize,
    fail: bool,
    outcomes: Mutex<VecDeque<CleanupSessionSkillProposalsOutcome>>,
}

#[async_trait]
impl SessionSkillOperationsStorePort for FakeOperationsStore {
    async fn inspect_session_skill_store(
        &self,
        _now: OffsetDateTime,
    ) -> Result<SessionSkillStoreCounts> {
        Err(anyhow!("not used"))
    }

    async fn cleanup_session_skill_proposals(
        &self,
        _request: CleanupSessionSkillProposalsRequest,
    ) -> Result<CleanupSessionSkillProposalsOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(anyhow!("cleanup unavailable"));
        }
        Ok(self
            .outcomes
            .lock()
            .expect("outcome lock")
            .pop_front()
            .unwrap_or_else(empty_cleanup_outcome))
    }

    async fn load_session_skill_metrics(
        &self,
        _query: SessionSkillMetricsQuery,
    ) -> Result<SessionSkillMetricsRollup> {
        Err(anyhow!("not used"))
    }
}

#[derive(Default)]
struct RecordingRuntimeEvents {
    events: Mutex<Vec<RuntimeEventRecord>>,
}

#[async_trait]
impl RuntimeEventStorePort for RecordingRuntimeEvents {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        self.events.lock().expect("event lock").push(event.clone());
        Ok(event)
    }

    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
        Ok(self
            .events
            .lock()
            .expect("event lock")
            .iter()
            .filter(|event| &event.session_id == session_id)
            .cloned()
            .collect())
    }

    async fn summarize_session_events(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionRuntimeEventSummary> {
        let events = self.list_session_events(session_id).await?;
        let last = events.iter().max_by_key(|event| event.sequence_no);
        Ok(SessionRuntimeEventSummary {
            event_count: events.len(),
            last_sequence_no: last.map(|event| event.sequence_no),
            last_event_kind: last.map(|event| event.event_kind.as_str().to_owned()),
            last_recorded_at: last.map(|event| event.recorded_at),
        })
    }

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        Ok(self
            .list_session_events(session_id)
            .await?
            .into_iter()
            .filter(|event| event.sequence_no > after_sequence_no)
            .collect())
    }

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        Ok(self
            .list_session_events_after(session_id, after_sequence_no)
            .await?
            .into_iter()
            .take(limit)
            .collect())
    }

    async fn list_session_events_by_kinds(
        &self,
        session_id: &SessionId,
        event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>> {
        Ok(self
            .list_session_events(session_id)
            .await?
            .into_iter()
            .filter(|event| event_kinds.contains(&event.event_kind.as_str()))
            .collect())
    }
}

#[tokio::test]
async fn cleanup_runner_is_bounded_idempotent_and_emits_expiry_evidence() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let operations = Arc::new(FakeOperationsStore {
        calls: AtomicUsize::new(0),
        fail: false,
        outcomes: Mutex::new(VecDeque::from([
            CleanupSessionSkillProposalsOutcome {
                expired: vec![CleanupSessionSkillProposalEvent {
                    session_id: session_id.clone(),
                    proposal_id: SkillAttachmentProposalId(Uuid::new_v4()),
                    status: SkillAttachmentProposalStatus::Expired,
                }],
                deleted_terminal_count: 3,
                skipped_referenced_count: 1,
                has_more: true,
            },
            empty_cleanup_outcome(),
        ])),
    });
    let events = Arc::new(RecordingRuntimeEvents::default());
    let runner =
        SessionSkillMaintenanceRunner::new(operations.clone(), events.clone(), enabled_policy())?;

    let first = runner.run_once().await?;
    assert_eq!(first.expired_count, 1);
    assert_eq!(first.deleted_terminal_count, 3);
    assert_eq!(first.skipped_referenced_count, 1);
    assert!(first.has_more);
    let recorded = events.list_session_events(&session_id).await?;
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0].event_kind.as_str(),
        "SkillAttachmentProposalExpired"
    );
    assert!(!recorded[0].payload_json.contains("skill_body"));

    let second = runner.run_once().await?;
    assert_eq!(second.expired_count, 0);
    assert_eq!(events.list_session_events(&session_id).await?.len(), 1);
    assert_eq!(operations.calls.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn disabled_cleanup_is_passive_and_store_failure_is_returned() -> Result<()> {
    let disabled_operations = Arc::new(FakeOperationsStore {
        calls: AtomicUsize::new(0),
        fail: false,
        outcomes: Mutex::new(VecDeque::new()),
    });
    let events = Arc::new(RecordingRuntimeEvents::default());
    let mut policy = enabled_policy();
    policy.enabled = false;
    let disabled =
        SessionSkillMaintenanceRunner::new(disabled_operations.clone(), events.clone(), policy)?;
    assert_eq!(disabled.run_once().await?.expired_count, 0);
    assert_eq!(disabled_operations.calls.load(Ordering::SeqCst), 0);
    assert!(events.events.lock().expect("event lock").is_empty());

    let failing = SessionSkillMaintenanceRunner::new(
        Arc::new(FakeOperationsStore {
            calls: AtomicUsize::new(0),
            fail: true,
            outcomes: Mutex::new(VecDeque::new()),
        }),
        events,
        enabled_policy(),
    )?;
    assert!(failing.run_once().await.is_err());
    Ok(())
}

fn enabled_policy() -> SessionSkillMaintenancePolicy {
    SessionSkillMaintenancePolicy {
        enabled: true,
        interval: Duration::from_secs(60),
        terminal_retention: Duration::from_secs(604_800),
        batch_limit: 100,
    }
}

fn empty_cleanup_outcome() -> CleanupSessionSkillProposalsOutcome {
    CleanupSessionSkillProposalsOutcome {
        expired: Vec::new(),
        deleted_terminal_count: 0,
        skipped_referenced_count: 0,
        has_more: false,
    }
}

#[tokio::test]
async fn sqlite_runtime_exposes_default_cleanup_runner_without_running_it() -> Result<()> {
    let app = RuntimeBuilder::sqlite_defaults().build().await?;
    let runner = app.session_skill_maintenance_runner();
    assert!(runner.policy().enabled);
    assert_eq!(runner.policy().interval, Duration::from_secs(60));
    assert_eq!(
        runner.policy().terminal_retention,
        Duration::from_secs(604_800)
    );
    assert_eq!(runner.policy().batch_limit, 100);
    Ok(())
}
