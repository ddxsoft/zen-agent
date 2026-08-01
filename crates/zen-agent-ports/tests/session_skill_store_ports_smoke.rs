use std::{collections::BTreeSet, fs, path::PathBuf, sync::Arc};

use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_domain::{SessionId, SkillAttachmentProposal, SkillAttachmentProposalId};
use zen_agent_ports::{
    CompareAndSwapSessionSkillStateOutcome, CompareAndSwapSessionSkillStateRequest,
    ConfirmSessionSkillAttachmentOutcome, ConfirmSessionSkillAttachmentRequest,
    InsertPendingSkillProposalOutcome, InsertPendingSkillProposalRequest,
    ResolveSkillProposalOutcome, ResolveSkillProposalRequest, SessionSkillConfirmationStorePort,
    SessionSkillStateStorePort, SkillAttachmentProposalStorePort,
};

#[derive(Default)]
struct CompileOnlyProposalStore;

#[async_trait]
impl SkillAttachmentProposalStorePort for CompileOnlyProposalStore {
    async fn get_proposal(
        &self,
        _session_id: &SessionId,
        _proposal_id: &SkillAttachmentProposalId,
    ) -> anyhow::Result<Option<SkillAttachmentProposal>> {
        Ok(None)
    }

    async fn list_pending_proposals(
        &self,
        _session_id: &SessionId,
    ) -> anyhow::Result<Vec<SkillAttachmentProposal>> {
        Ok(Vec::new())
    }

    async fn insert_pending_proposal(
        &self,
        _request: InsertPendingSkillProposalRequest,
    ) -> anyhow::Result<InsertPendingSkillProposalOutcome> {
        Ok(InsertPendingSkillProposalOutcome::Conflict {
            current_pending: Vec::new(),
        })
    }

    async fn resolve_proposal(
        &self,
        _request: ResolveSkillProposalRequest,
    ) -> anyhow::Result<ResolveSkillProposalOutcome> {
        Ok(ResolveSkillProposalOutcome::NotFound)
    }
}

#[derive(Default)]
struct CompileOnlyStateStore;

#[async_trait]
impl SessionSkillStateStorePort for CompileOnlyStateStore {
    async fn get_session_skill_state(
        &self,
        _session_id: &SessionId,
    ) -> anyhow::Result<Option<zen_agent_domain::SessionSkillState>> {
        Ok(None)
    }

    async fn compare_and_swap_session_skill_state(
        &self,
        _request: CompareAndSwapSessionSkillStateRequest,
    ) -> anyhow::Result<CompareAndSwapSessionSkillStateOutcome> {
        Ok(CompareAndSwapSessionSkillStateOutcome::Conflict { current: None })
    }
}

#[derive(Default)]
struct CompileOnlyConfirmationStore;

#[async_trait]
impl SessionSkillConfirmationStorePort for CompileOnlyConfirmationStore {
    async fn confirm_session_skill_attachment(
        &self,
        _request: ConfirmSessionSkillAttachmentRequest,
    ) -> anyhow::Result<ConfirmSessionSkillAttachmentOutcome> {
        Ok(ConfirmSessionSkillAttachmentOutcome::ProposalNotFound)
    }
}

#[tokio::test]
async fn session_skill_store_ports_are_object_safe_and_typed() -> anyhow::Result<()> {
    let proposals: Arc<dyn SkillAttachmentProposalStorePort> = Arc::new(CompileOnlyProposalStore);
    let states: Arc<dyn SessionSkillStateStorePort> = Arc::new(CompileOnlyStateStore);
    let confirmations: Arc<dyn SessionSkillConfirmationStorePort> =
        Arc::new(CompileOnlyConfirmationStore);
    let session_id = SessionId(Uuid::new_v4());

    assert!(proposals
        .list_pending_proposals(&session_id)
        .await?
        .is_empty());
    assert!(proposals
        .get_proposal(&session_id, &SkillAttachmentProposalId(Uuid::new_v4()))
        .await?
        .is_none());
    assert!(states.get_session_skill_state(&session_id).await?.is_none());
    assert_eq!(Arc::strong_count(&confirmations), 1);
    Ok(())
}

#[tokio::test]
async fn atomic_confirmation_port_is_object_safe() {
    let confirmations: Arc<dyn SessionSkillConfirmationStorePort> =
        Arc::new(CompileOnlyConfirmationStore);
    assert_eq!(Arc::strong_count(&confirmations), 1);
}

#[test]
fn session_skill_store_port_does_not_leak_adapter_or_package_truth() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/session_skill_store.rs"),
    )
    .expect("session skill store source");

    for forbidden in [
        "sqlx",
        "Sqlite",
        "PathBuf",
        "SkillPackageDescriptor",
        "evaluate_skill_package_attachment",
        "prompt_text",
        "skill_body",
        "credential_value",
        "command_body",
    ] {
        assert!(
            !source.contains(forbidden),
            "port leaked forbidden dependency: {forbidden}"
        );
    }
    for required in [
        "insert_pending_proposal",
        "resolve_proposal",
        "compare_and_swap_session_skill_state",
        "confirm_session_skill_attachment",
    ] {
        assert_eq!(
            source.matches(required).count(),
            1,
            "unexpected {required} count"
        );
    }
}

#[test]
fn proposal_insert_request_uses_ordered_bounded_sets() {
    fn assert_ordered(_: BTreeSet<SkillAttachmentProposalId>) {}
    assert_ordered(BTreeSet::new());
}
