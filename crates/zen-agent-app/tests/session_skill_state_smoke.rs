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
    CompareAndSwapSessionSkillStateOutcome, CompareAndSwapSessionSkillStateRequest,
    InsertPendingSkillProposalOutcome, InsertPendingSkillProposalRequest,
    ResolveSkillProposalOutcome, ResolveSkillProposalRequest, SessionSkillStateStorePort,
    SkillAttachmentProposalStorePort,
};

#[derive(Default)]
struct RecordingProposalStore {
    calls: AtomicUsize,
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
        Err(anyhow!("unexpected state mutation during runtime build"))
    }
}

#[tokio::test]
async fn runtime_builder_injects_session_skill_dependencies_without_prompt_activation() -> Result<()>
{
    let proposal_store = Arc::new(RecordingProposalStore::default());
    let state_store = Arc::new(RecordingStateStore::default());
    let app = RuntimeBuilder::sqlite_defaults()
        .with_session_skill_deps(RuntimeSessionSkillDeps {
            proposal_store: proposal_store.clone(),
            state_store: state_store.clone(),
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
        .contains(&("session_skill_state".to_owned(), 2)));
    assert_eq!(proposal_store.calls.load(Ordering::SeqCst), 0);
    assert_eq!(state_store.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn session_skill_foundation_is_not_connected_to_prompt_or_tool_execution() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for relative in [
        "session/workflow/submit_prompt.rs",
        "session/workflow/replay.rs",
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
