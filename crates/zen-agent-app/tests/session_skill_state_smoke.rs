use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_app::{RuntimeBuilder, RuntimeSessionSkillDeps};
use zen_agent_domain::{
    SessionId, SessionSkillState, SkillAttachmentProposal, SkillAttachmentProposalId,
};
use zen_agent_ports::{
    CleanupSessionSkillProposalsOutcome, CleanupSessionSkillProposalsRequest,
    CompareAndSwapSessionSkillStateOutcome, CompareAndSwapSessionSkillStateRequest,
    ConfirmSessionSkillAttachmentOutcome, ConfirmSessionSkillAttachmentRequest,
    InsertPendingSkillProposalOutcome, InsertPendingSkillProposalRequest,
    ResolveSkillProposalOutcome, ResolveSkillProposalRequest, SessionSkillConfirmationStorePort,
    SessionSkillMetricsQuery, SessionSkillMetricsRollup, SessionSkillOperationsStorePort,
    SessionSkillStateStorePort, SessionSkillStoreCounts, SkillAttachmentProposalStorePort,
};

#[derive(Default)]
struct RecordingProposalStore {
    calls: AtomicUsize,
}

#[tokio::test]
async fn preview_for_session_creates_proposal_without_activating_state() -> Result<()> {
    let app = RuntimeBuilder::sqlite_defaults().build().await?;
    let session = app.session().start_session().await?;
    let request = zen_agent_app::PreviewSkillForSessionRequest {
        session_id: session.session_id.clone(),
        skill_name: "skill.safe-execution".to_owned(),
        intent_summary: Some("inspect safety posture".to_owned()),
    };

    let before = app
        .session_skill_state_for_test(session.session_id.clone())
        .await?;
    let first = app
        .preview_skill_for_session_for_test(request.clone())
        .await?;
    let second = app.preview_skill_for_session_for_test(request).await?;
    let after = app
        .session_skill_state_for_test(session.session_id.clone())
        .await?;

    assert_eq!(before, after);
    let first_proposal = first.proposal().expect("ready preview proposal");
    let second_proposal = second.proposal().expect("reused preview proposal");
    assert_eq!(first_proposal.proposal_id(), second_proposal.proposal_id());
    assert_eq!(first_proposal.expires_at(), second_proposal.expires_at());
    let events = app
        .session_event_watch_runner()
        .list_runtime_events_after_bounded(session.session_id.clone(), 0, 32)
        .await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "SkillAttachmentProposed")
            .count(),
        2
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "SkillPreviewed")
            .count(),
        2
    );
    Ok(())
}

#[async_trait]
impl SkillAttachmentProposalStorePort for RecordingProposalStore {
    async fn get_proposal(
        &self,
        _session_id: &SessionId,
        _proposal_id: &SkillAttachmentProposalId,
    ) -> Result<Option<SkillAttachmentProposal>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }

    async fn list_pending_proposals(
        &self,
        _session_id: &SessionId,
    ) -> Result<Vec<SkillAttachmentProposal>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }

    async fn insert_pending_proposal(
        &self,
        _request: InsertPendingSkillProposalRequest,
    ) -> Result<InsertPendingSkillProposalOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(anyhow!("unexpected proposal mutation during runtime build"))
    }

    async fn resolve_proposal(
        &self,
        _request: ResolveSkillProposalRequest,
    ) -> Result<ResolveSkillProposalOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(anyhow!(
            "unexpected proposal resolution during runtime build"
        ))
    }
}

#[derive(Default)]
struct RecordingStateStore {
    calls: AtomicUsize,
    writes: AtomicUsize,
}

#[derive(Default)]
struct RecordingOperationsStore {
    calls: AtomicUsize,
}

#[async_trait]
impl SessionSkillOperationsStorePort for RecordingOperationsStore {
    async fn inspect_session_skill_store(
        &self,
        _now: time::OffsetDateTime,
    ) -> Result<SessionSkillStoreCounts> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(anyhow!(
            "unexpected operations inspection during runtime build"
        ))
    }

    async fn cleanup_session_skill_proposals(
        &self,
        _request: CleanupSessionSkillProposalsRequest,
    ) -> Result<CleanupSessionSkillProposalsOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(anyhow!("unexpected cleanup during runtime build"))
    }

    async fn load_session_skill_metrics(
        &self,
        _query: SessionSkillMetricsQuery,
    ) -> Result<SessionSkillMetricsRollup> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(anyhow!("unexpected metrics read during runtime build"))
    }
}

#[async_trait]
impl SessionSkillStateStorePort for RecordingStateStore {
    async fn get_session_skill_state(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionSkillState>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }

    async fn compare_and_swap_session_skill_state(
        &self,
        _request: CompareAndSwapSessionSkillStateRequest,
    ) -> Result<CompareAndSwapSessionSkillStateOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.writes.fetch_add(1, Ordering::SeqCst);
        Err(anyhow!("unexpected state mutation during runtime build"))
    }
}

#[async_trait]
impl SessionSkillConfirmationStorePort for RecordingStateStore {
    async fn confirm_session_skill_attachment(
        &self,
        _request: ConfirmSessionSkillAttachmentRequest,
    ) -> Result<ConfirmSessionSkillAttachmentOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.writes.fetch_add(1, Ordering::SeqCst);
        Err(anyhow!(
            "unexpected atomic confirmation during runtime build"
        ))
    }
}

#[tokio::test]
async fn session_recommendation_uses_session_truth_and_preview_store_failure_degrades() -> Result<()>
{
    let proposal_store = Arc::new(RecordingProposalStore::default());
    let state_store = Arc::new(RecordingStateStore::default());
    let operations_store = Arc::new(RecordingOperationsStore::default());
    let app = RuntimeBuilder::sqlite_defaults()
        .with_session_skill_deps(RuntimeSessionSkillDeps {
            proposal_store: proposal_store.clone(),
            state_store: state_store.clone(),
            confirmation_store: state_store.clone(),
            operations_store: operations_store.clone(),
        })
        .build()
        .await?;
    let session = app.session().start_session().await?;

    let recommendation = app
        .recommend_skills_for_session_for_test(
            session.session_id.clone(),
            "skill safe execution".to_owned(),
            5,
        )
        .await?;
    assert!(recommendation.returned_count() >= 1);

    let preview = app
        .preview_skill_for_session_for_test(zen_agent_app::PreviewSkillForSessionRequest {
            session_id: session.session_id,
            skill_name: "skill.safe-execution".to_owned(),
            intent_summary: None,
        })
        .await?;
    assert_eq!(
        preview.posture(),
        &zen_agent_app::SkillPreviewPosture::Degraded
    );
    assert!(preview.proposal().is_none());
    assert!(preview
        .reason_codes()
        .iter()
        .any(|reason| reason.as_str() == "skill.proposal.store_unavailable"));
    assert_eq!(state_store.writes.load(Ordering::SeqCst), 0);
    assert!(proposal_store.calls.load(Ordering::SeqCst) >= 1);
    assert_eq!(operations_store.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn preview_for_unknown_session_fails_before_proposal_access() -> Result<()> {
    let proposal_store = Arc::new(RecordingProposalStore::default());
    let state_store = Arc::new(RecordingStateStore::default());
    let operations_store = Arc::new(RecordingOperationsStore::default());
    let app = RuntimeBuilder::sqlite_defaults()
        .with_session_skill_deps(RuntimeSessionSkillDeps {
            proposal_store: proposal_store.clone(),
            state_store: state_store.clone(),
            confirmation_store: state_store,
            operations_store: operations_store.clone(),
        })
        .build()
        .await?;
    let error = app
        .preview_skill_for_session_for_test(zen_agent_app::PreviewSkillForSessionRequest {
            session_id: uuid::Uuid::new_v4().to_string(),
            skill_name: "skill.safe-execution".to_owned(),
            intent_summary: None,
        })
        .await
        .expect_err("unknown session must fail closed");
    assert_eq!(error.reason_code(), "skill.preview.session_not_found");
    assert_eq!(proposal_store.calls.load(Ordering::SeqCst), 0);
    assert_eq!(operations_store.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn runtime_builder_injects_session_skill_dependencies_without_prompt_activation() -> Result<()>
{
    let proposal_store = Arc::new(RecordingProposalStore::default());
    let state_store = Arc::new(RecordingStateStore::default());
    let operations_store = Arc::new(RecordingOperationsStore::default());
    let app = RuntimeBuilder::sqlite_defaults()
        .with_session_skill_deps(RuntimeSessionSkillDeps {
            proposal_store: proposal_store.clone(),
            state_store: state_store.clone(),
            confirmation_store: state_store.clone(),
            operations_store: operations_store.clone(),
        })
        .build()
        .await?;
    let snapshot = app.runtime_architecture_snapshot_for_test();

    assert_eq!(snapshot.service_count, 16);
    assert!(snapshot
        .service_names
        .windows(2)
        .any(|names| names == ["session", "session_skill_state"]));
    assert!(snapshot
        .dependency_counts
        .contains(&("session_skill_state".to_owned(), 3)));
    assert_eq!(proposal_store.calls.load(Ordering::SeqCst), 0);
    assert_eq!(state_store.calls.load(Ordering::SeqCst), 0);
    assert_eq!(operations_store.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn session_skill_foundation_is_not_connected_to_prompt_or_tool_execution() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for relative in [
        "session/workflow/submit_prompt.rs",
        "../../zen-agent-context/src/workflow/replay.rs",
        "app/services/tool.rs",
    ] {
        let source = std::fs::read_to_string(root.join(relative)).expect("application source");
        for forbidden in ["SessionSkillStateService", "session_skill_state"] {
            assert!(
                !source.contains(forbidden),
                "{relative} unexpectedly references {forbidden}"
            );
        }
    }
}
