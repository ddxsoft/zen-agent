//! Exercise the exact private production modules without adding a public grant
//! constructor or a test authority bypass to the application API.
#![allow(dead_code)]
pub use zen_agent_app::{CancelTurnInput, CancelTurnOutcome, CancelTurnResult};
#[path = "../src/history/access.rs"]
pub(crate) mod history_access;
#[path = "../src/history/references.rs"]
pub(crate) mod history_references;
#[path = "../src/history/service.rs"]
pub(crate) mod history_service;
#[path = "../src/session/api.rs"]
pub(crate) mod ingress_api;
#[path = "../src/session/cancellation.rs"]
pub(crate) mod turn_cancellation;
mod session {
    pub(crate) use crate::ingress_api as api;
    pub(crate) use crate::turn_cancellation as cancellation;
}
mod history {
    pub(crate) use crate::history_access as access;
    pub(crate) use crate::history_references as references;
}
#[path = "../src/shared/handle_cache.rs"]
pub(crate) mod shared_handle_cache;
mod shared {
    pub(crate) use crate::shared_handle_cache as handle_cache;
}
mod retrieval {
    pub(crate) mod guard {
        pub use zen_agent_app::retrieval_test_support::RetrievalContentGuard;
    }
}

use anyhow::Result;
use history_access::HistoryAccessService;
#[path = "support/v0223_history_service.rs"]
mod service_tests;
use ingress_api::TrustedIngressContext;
use std::sync::Arc;
use time::OffsetDateTime;
use turn_cancellation::{
    TurnCancellationRegistry, TurnExecutionContext, TurnKey, TurnTerminalOutcome,
};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::SessionStorePort;

fn local() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:9000".parse().unwrap(),
        Some("127.0.0.1:9001".parse().unwrap()),
    )
    .unwrap()
}
async fn session(
    store: &SqliteRuntimeStateStore,
    root: &std::path::Path,
    workspace: &str,
) -> Result<SessionRecord> {
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: workspace.into(),
            authorization_root: root.into(),
            working_directory: root.into(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await
}
fn turn(registry: &TurnCancellationRegistry, caller: &SessionRecord) -> TurnExecutionContext {
    registry
        .register(
            TurnKey {
                session_id: caller.session_id.0.to_string(),
                turn_id: Uuid::new_v4().to_string(),
            },
            Uuid::new_v4().to_string(),
        )
        .unwrap()
}

#[tokio::test]
async fn local_scope_filters_workspace_roots_and_restricted_targets() -> Result<()> {
    let root = tempfile::tempdir()?;
    let other_root = tempfile::tempdir()?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let caller = session(&store, root.path(), "one").await?;
    let target = session(&store, root.path(), "one").await?;
    let restricted = session(&store, root.path(), "one").await?;
    let unknown = session(&store, root.path(), "one").await?;
    session(&store, root.path(), "other").await?;
    session(&store, other_root.path(), "one").await?;
    store
        .restrict_session_ingress(&restricted.session_id, Some(ExecutionOrigin::RemoteHttp))
        .await?;
    store
        .restrict_session_ingress(&unknown.session_id, None)
        .await?;
    let registry = TurnCancellationRegistry::new(16);
    let context = turn(&registry, &caller);
    context.bind_history_ingress(&caller, &local()).await;
    let access = HistoryAccessService::new(store.clone());
    let scope = access.resolve(context.history_grant().unwrap()).await?;
    assert_eq!(scope.allowed_session_ids.len(), 2);
    assert!(scope.allowed_session_ids.contains(&target.session_id));
    assert!(scope.allowed_session_ids.contains(&caller.session_id));
    assert_eq!(scope.owner.turn_id, context.turn_id());
    assert_eq!(scope.owner.task_id, context.task_id());
    Ok(())
}

#[tokio::test]
async fn persisted_local_capability_does_not_create_current_ingress() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let caller = session(&store, root.path(), "one").await?;
    assert_eq!(
        store
            .session_authority_restriction(&caller.session_id)
            .await?,
        SessionAuthorityRestriction::LocalCapable
    );
    for ingress in [
        TrustedIngressContext::unclassified_control_plane(),
        TrustedIngressContext::acp_bridge(),
        TrustedIngressContext::channel(),
        TrustedIngressContext::scheduler(),
        TrustedIngressContext::remote_http(),
        TrustedIngressContext::remote_sse(),
        TrustedIngressContext::from_session_restriction(SessionAuthorityRestriction::LocalCapable),
    ] {
        let registry = TurnCancellationRegistry::new(16);
        let context = turn(&registry, &caller);
        context.bind_history_ingress(&caller, &ingress).await;
        assert!(context.history_grant().is_none(), "{:?}", ingress.origin());
    }
    Ok(())
}

#[tokio::test]
async fn authority_tightening_changes_scope_and_revokes_caller() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let caller = session(&store, root.path(), "one").await?;
    let target = session(&store, root.path(), "one").await?;
    let registry = TurnCancellationRegistry::new(16);
    let context = turn(&registry, &caller);
    context.bind_history_ingress(&caller, &local()).await;
    let grant = context.history_grant().unwrap();
    let access = HistoryAccessService::new(store.clone());
    let before = access.resolve(grant).await?;
    store
        .restrict_session_ingress(&target.session_id, Some(ExecutionOrigin::Channel))
        .await?;
    let after = access.resolve(grant).await?;
    assert_ne!(
        before.owner.authorization_digest,
        after.owner.authorization_digest
    );
    assert!(!after.allowed_session_ids.contains(&target.session_id));
    store
        .restrict_session_ingress(&caller.session_id, Some(ExecutionOrigin::RemoteSse))
        .await?;
    assert!(access.resolve(grant).await.is_err());
    Ok(())
}

#[tokio::test]
async fn grant_cannot_outlive_turn_or_move_to_another_task() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let caller = session(&store, root.path(), "one").await?;
    let other = session(&store, root.path(), "one").await?;
    let registry = TurnCancellationRegistry::new(16);
    let context = turn(&registry, &caller);
    context.bind_history_ingress(&caller, &local()).await;
    let grant = context.history_grant().unwrap();
    let another_turn = turn(&registry, &other);
    assert!(grant.ensure_context(&another_turn).is_err());
    let foreign_registry = TurnCancellationRegistry::new(16);
    let foreign_context = foreign_registry.register(
        TurnKey {
            session_id: context.session_id().into(),
            turn_id: context.turn_id().into(),
        },
        context.task_id().into(),
    )?;
    // Equal correlation ids do not make a different runtime's turn identical.
    assert!(grant.ensure_context(&foreign_context).is_err());
    let access = HistoryAccessService::new(store.clone());
    access.resolve(grant).await?;
    assert!(context.try_claim_terminal(TurnTerminalOutcome::Completed));
    assert!(access.resolve(grant).await.is_err());
    context.persist_terminal(1)?;
    let next = turn(&registry, &caller);
    assert!(next.history_grant().is_none());
    assert!(grant.ensure_context(&next).is_err());
    Ok(())
}

#[tokio::test]
async fn abandoned_and_cancelled_turns_revoke_grants() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let caller = session(&store, root.path(), "one").await?;
    let access = HistoryAccessService::new(store.clone());
    for abandon in [true, false] {
        let registry = TurnCancellationRegistry::new(16);
        let context = turn(&registry, &caller);
        context.bind_history_ingress(&caller, &local()).await;
        let grant = context.history_grant().unwrap();
        if abandon {
            registry.abandon(&context);
        } else {
            registry.request_cancel(CancelTurnInput {
                session_id: context.session_id().into(),
                turn_id: context.turn_id().into(),
                reason: "operator".into(),
                request_id: Uuid::new_v4().to_string(),
            })?;
        }
        assert!(access.resolve(grant).await.is_err());
    }
    Ok(())
}

#[tokio::test]
async fn root_or_workspace_rebinding_denies_existing_grant() -> Result<()> {
    let root = tempfile::tempdir()?;
    let other_root = tempfile::tempdir()?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let mut caller = session(&store, root.path(), "one").await?;
    let registry = TurnCancellationRegistry::new(16);
    let context = turn(&registry, &caller);
    context.bind_history_ingress(&caller, &local()).await;
    let access = HistoryAccessService::new(store.clone());
    caller.authorization_root = other_root.path().into();
    store.update_session(caller.clone()).await?;
    assert!(access
        .resolve(context.history_grant().unwrap())
        .await
        .is_err());
    caller.authorization_root = root.path().into();
    caller.workspace_id = "other".into();
    store.update_session(caller).await?;
    assert!(access
        .resolve(context.history_grant().unwrap())
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn scope_paginates_past_operator_list_limit_and_rejects_overflow() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let caller = session(&store, root.path(), "one").await?;
    for _ in 0..129 {
        session(&store, root.path(), "one").await?;
    }
    let registry = TurnCancellationRegistry::new(16);
    let context = turn(&registry, &caller);
    context.bind_history_ingress(&caller, &local()).await;
    let access = HistoryAccessService::new(store.clone());
    assert_eq!(
        access
            .resolve(context.history_grant().unwrap())
            .await?
            .allowed_session_ids
            .len(),
        130
    );
    for _ in 130..1025 {
        session(&store, root.path(), "one").await?;
    }
    let error = access
        .resolve(context.history_grant().unwrap())
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("history.scope_capacity_exceeded"),
        "{error}"
    );
    Ok(())
}

#[tokio::test]
async fn normalized_root_alias_matches_but_retargeted_link_revokes_grant() -> Result<()> {
    let root = tempfile::tempdir()?;
    let a = root.path().join("a");
    let b = root.path().join("b");
    let link = root.path().join("link");
    std::fs::create_dir(&a)?;
    std::fs::create_dir(&b)?;
    create_directory_link(&a, &link)?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let caller = session(&store, &link, "one").await?;
    let target = session(&store, &a.join("..").join("a"), "one").await?;
    let registry = TurnCancellationRegistry::new(16);
    let context = turn(&registry, &caller);
    context.bind_history_ingress(&caller, &local()).await;
    let access = HistoryAccessService::new(store.clone());
    assert!(access
        .resolve(context.history_grant().unwrap())
        .await?
        .allowed_session_ids
        .contains(&target.session_id));
    #[cfg(windows)]
    std::fs::remove_dir(&link)?;
    #[cfg(unix)]
    std::fs::remove_file(&link)?;
    create_directory_link(&b, &link)?;
    assert!(access
        .resolve(context.history_grant().unwrap())
        .await
        .is_err());
    #[cfg(windows)]
    std::fs::remove_dir(&link)?;
    #[cfg(unix)]
    std::fs::remove_file(&link)?;
    Ok(())
}

fn create_directory_link(target: &std::path::Path, link: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link)?;
    #[cfg(windows)]
    {
        let output = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "test junction creation failed: {:?}",
            output
        );
    }
    Ok(())
}
