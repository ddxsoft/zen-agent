mod remote_common;
use anyhow::Result;
use remote_common::*;
use std::sync::atomic::Ordering;
use zen_agent_domain::mobile_access::*;
#[tokio::test]
async fn cancel_request_does_not_claim_remote_stop() -> Result<()> {
    let f = Fixture::new().await?;
    let session = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    f.control.model_uncancellable.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &session.session_id, message("cancel"))
        .await?;
    f.control.model_started.acquire().await?.forget();
    let requested = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        f.service
            .remote_sessions()
            .cancel_turn(&f.principal(), &session.session_id, &r.turn_id),
    )
    .await??;
    assert_eq!(requested.status, PublicTurnStatus::Cancelling);
    assert!(requested.execution_blocked);
    assert!(requested.revision > r.revision);
    assert_eq!(
        f.service
            .remote_sessions()
            .accept_message(&f.principal(), &session.session_id, message("next"))
            .await
            .unwrap_err()
            .status,
        409
    );
    f.control.model_release.add_permits(1);
    let done = f.terminal(&session.session_id, &r.turn_id).await?;
    assert_eq!(done.status, PublicTurnStatus::Cancelled);
    assert!(!done.execution_blocked);
    assert_eq!(f.control.models.load(Ordering::SeqCst), 1);
    Ok(())
}
#[tokio::test]
async fn bounded_mcp_work_remains_owned_until_it_actually_ends() -> Result<()> {
    let f = Fixture::new().await?;
    let session = f.session().await?;
    *f.control.requested_tool.lock().unwrap() = Some("mcp.fixture.echo".into());
    f.control.blocked.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &session.session_id, message("tool"))
        .await?;
    f.control.started.acquire().await?.forget();
    let requested = f
        .service
        .remote_sessions()
        .cancel_turn(&f.principal(), &session.session_id, &r.turn_id)
        .await?;
    assert_eq!(requested.status, PublicTurnStatus::Cancelling);
    assert!(requested.execution_blocked);
    assert_eq!(f.app.tool_execution_gate().unwrap().inflight(), 1);
    f.control.release.add_permits(1);
    assert_eq!(
        f.terminal(&session.session_id, &r.turn_id).await?.status,
        PublicTurnStatus::Cancelled
    );
    assert_eq!(f.control.models.load(Ordering::SeqCst), 1);
    Ok(())
}
#[tokio::test]
async fn completion_cancel_race_commits_one_terminal() -> Result<()> {
    for _ in 0..4 {
        let f = Fixture::new().await?;
        let session = f.session().await?;
        f.control.model_blocked.store(true, Ordering::SeqCst);
        let r = f
            .service
            .remote_sessions()
            .accept_message(&f.principal(), &session.session_id, message("race"))
            .await?;
        f.control.model_started.acquire().await?.forget();
        let service = f.service.clone();
        let p = f.principal();
        let id = session.session_id.clone();
        let turn = r.turn_id.clone();
        let cancel =
            tokio::spawn(
                async move { service.remote_sessions().cancel_turn(&p, &id, &turn).await },
            );
        f.control.model_release.add_permits(1);
        cancel.await??;
        let done = f.terminal(&session.session_id, &r.turn_id).await?;
        assert!(matches!(
            done.status,
            PublicTurnStatus::Succeeded | PublicTurnStatus::Cancelled
        ));
        let replay = f
            .service
            .remote_sessions()
            .cancel_turn(&f.principal(), &session.session_id, &r.turn_id)
            .await?;
        assert_eq!(replay.status, done.status);
        assert_eq!(replay.revision, done.revision);
        let events = f
            .app
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(
                    e.event_kind.as_str(),
                    "AssistantTurnCompleted" | "TurnCancelled"
                ))
                .count(),
            1
        );
    }
    Ok(())
}
#[tokio::test]
async fn cross_owner_history_events_and_cancel_are_invisible() -> Result<()> {
    let f = Fixture::new().await?;
    let session = f.session().await?;
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &session.session_id, message("one"))
        .await?;
    f.terminal(&session.session_id, &r.turn_id).await?;
    let p = AuthenticatedPrincipal {
        owner: owner("b"),
        valid_until: f.principal().valid_until,
    };
    assert_eq!(
        f.service
            .remote_sessions()
            .history(&p, &session.session_id, &PageQuery::default())
            .await
            .unwrap_err()
            .status,
        404
    );
    assert_eq!(
        f.service
            .remote_sessions()
            .cancel_turn(&p, &session.session_id, &r.turn_id)
            .await
            .unwrap_err()
            .status,
        404
    );
    assert_eq!(
        f.service
            .events()
            .subscribe(&p, &session.session_id)
            .await
            .err()
            .unwrap()
            .status,
        404
    );
    Ok(())
}

#[tokio::test]
async fn revocation_signal_is_not_blocked_by_access_database_writes() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("revoked"))
        .await?;
    f.control.model_started.acquire().await?.forget();
    let pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(f.db_path()),
    )
    .await?;
    let transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    f.control.enabled.store(false, Ordering::SeqCst);
    let stopped = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        f.control.model_stopped.acquire(),
    )
    .await;
    transaction.commit().await?;
    stopped
        .map_err(|_| {
            anyhow::anyhow!("access DB write blocked the actual model cancellation signal")
        })??
        .forget();
    assert_eq!(
        f.terminal(&s.session_id, &r.turn_id).await?.status,
        PublicTurnStatus::Cancelled
    );
    Ok(())
}
