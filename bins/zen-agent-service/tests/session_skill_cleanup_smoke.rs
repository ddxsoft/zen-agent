use std::{collections::BTreeSet, time::Duration as StdDuration};

use anyhow::{anyhow, Result};
use time::{Duration, OffsetDateTime};
use tokio::{net::TcpListener, sync::oneshot, time::sleep};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    SessionId, SessionLifecycleState, SessionRecord, SessionSkillAttachedBy,
    SessionSkillAttachment, SessionSkillIdentityValue, SessionSkillName, SessionSkillReasonCode,
    SessionSkillSourceKind, SessionSkillState, SkillAttachmentBudgetPosture,
    SkillAttachmentBudgetProjection, SkillAttachmentContentIdentity, SkillAttachmentProposal,
    SkillAttachmentProposalId, SkillAttachmentProposalStatus,
};
use zen_agent_ports::{
    CompareAndSwapSessionSkillStateRequest, InsertPendingSkillProposalOutcome,
    InsertPendingSkillProposalRequest, SessionSkillStateStorePort, SessionStorePort,
    SkillAttachmentProposalStorePort,
};

#[tokio::test]
async fn session_skill_cleanup_continues_across_service_restart() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let database_path = temp.path().join("cleanup.sqlite3");
    let database_url = format!(
        "sqlite://{}",
        database_path.to_string_lossy().replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let session = create_session(&store).await?;
    let now = OffsetDateTime::now_utc();
    let active_state = SessionSkillState::try_from_parts(
        session.session_id.clone(),
        1,
        vec![SessionSkillAttachment {
            skill_identity: identity("active", "sha256:active")?,
            proposal_id: None,
            attached_by: SessionSkillAttachedBy::OperatorApi,
            attached_at: now,
        }],
        now,
    )?;
    store
        .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
            session_id: session.session_id.clone(),
            expected_revision: 0,
            replacement: active_state.clone(),
        })
        .await?;

    let first = expired_proposal(session.session_id.clone(), "first", now)?;
    insert_proposal(&store, first.clone()).await?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        Some(database_url.clone()),
        Some(layout.profile_dir.clone()),
    )?;
    config.workspace_root = temp.path().to_path_buf();
    config.session_skill_cleanup_enabled = true;
    config.session_skill_cleanup_interval_secs = 1;
    config.session_skill_proposal_retention_secs = 300;
    config.session_skill_cleanup_batch_limit = 100;

    run_until_expired(config.clone(), &store, &first).await?;
    assert_eq!(
        store.get_session_skill_state(&session.session_id).await?,
        Some(active_state.clone())
    );

    let second = expired_proposal(session.session_id.clone(), "second", now)?;
    insert_proposal(&store, second.clone()).await?;
    run_until_expired(config, &store, &second).await?;
    assert_eq!(
        store.get_session_skill_state(&session.session_id).await?,
        Some(active_state)
    );
    Ok(())
}

async fn run_until_expired(
    config: zen_agent_service::config::ResolvedServiceConfig,
    store: &SqliteRuntimeStateStore,
    proposal: &SkillAttachmentProposal,
) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let service = tokio::spawn(async move {
        zen_agent_service::grpc::serve_with_listener_shutdown_and_config(
            listener,
            config,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(5);
    loop {
        let status = store
            .get_proposal(&proposal.session_id, &proposal.proposal_id)
            .await?
            .map(|proposal| proposal.status);
        if status == Some(SkillAttachmentProposalStatus::Expired) {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = shutdown_tx.send(());
            return Err(anyhow!("cleanup ticker did not expire proposal"));
        }
        sleep(StdDuration::from_millis(50)).await;
    }
    let _ = shutdown_tx.send(());
    service.await??;
    Ok(())
}

async fn create_session(store: &SqliteRuntimeStateStore) -> Result<SessionRecord> {
    let now = OffsetDateTime::now_utc();
    let root = std::env::current_dir()?;
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "workspace-cleanup".to_owned(),
            authorization_root: root.clone(),
            working_directory: root,
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await
}

fn expired_proposal(
    session_id: SessionId,
    name: &str,
    now: OffsetDateTime,
) -> Result<SkillAttachmentProposal> {
    SkillAttachmentProposal::pending(
        SkillAttachmentProposalId(Uuid::new_v4()),
        session_id,
        identity(name, &format!("sha256:{name}"))?,
        SessionSkillIdentityValue::new("sha256:decision")?,
        SkillAttachmentBudgetProjection {
            estimated_context_bytes: 1_024,
            estimated_context_tokens: 256,
            context_limit_tokens: Some(4_096),
            posture: SkillAttachmentBudgetPosture::Fits,
        },
        vec![SessionSkillReasonCode::ProposalPending],
        now - Duration::minutes(10),
        now - Duration::minutes(5),
    )
}

fn identity(name: &str, hash: &str) -> Result<SkillAttachmentContentIdentity> {
    Ok(SkillAttachmentContentIdentity {
        identity_version: 1,
        stable_skill_name: SessionSkillName::new(name)?,
        source_kind: SessionSkillSourceKind::Workspace,
        source_root_identity: SessionSkillIdentityValue::new("workspace-root")?,
        package_version: Some(SessionSkillIdentityValue::new("1.0.0")?),
        lifecycle_version_id: None,
        content_hash: SessionSkillIdentityValue::new(hash)?,
        catalog_scope_fingerprint: SessionSkillIdentityValue::new("sha256:catalog")?,
    })
}

async fn insert_proposal(
    store: &SqliteRuntimeStateStore,
    proposal: SkillAttachmentProposal,
) -> Result<()> {
    let outcome = store
        .insert_pending_proposal(InsertPendingSkillProposalRequest {
            proposal,
            expected_pending_ids: BTreeSet::new(),
            supersede_pending_ids: BTreeSet::new(),
        })
        .await?;
    assert!(matches!(
        outcome,
        InsertPendingSkillProposalOutcome::Created(_)
    ));
    Ok(())
}
