mod remote_common;
use anyhow::Result;
use remote_common::*;
use std::sync::atomic::Ordering;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::AccessStorePort;
#[tokio::test]
async fn accepted_message_is_queryable_before_202() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("one"))
        .await?;
    let stored = f
        .store
        .get_admission(&owner("a"), &s.session_id, &r.turn_id)
        .await?
        .unwrap();
    assert_eq!(stored.turn_id, r.turn_id);
    assert!(stored.status.is_active());
    assert!(stored.execution_blocked);
    f.control.model_started.acquire().await?.forget();
    f.control.model_release.add_permits(1);
    let done = f.terminal(&s.session_id, &r.turn_id).await?;
    assert_eq!(done.status, PublicTurnStatus::Succeeded);
    assert!(!done.execution_blocked);
    assert!(done.final_message_id.is_some());
    assert_eq!(f.control.models.load(Ordering::SeqCst), 1);
    Ok(())
}
#[tokio::test]
async fn duplicate_client_message_does_not_spawn_twice() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("same"))
        .await?;
    f.control.model_started.acquire().await?.forget();
    let replay = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("same"))
        .await?;
    assert_eq!(replay.turn_id, r.turn_id);
    let mut changed = message("same");
    changed.text = "changed".into();
    assert_eq!(
        f.service
            .remote_sessions()
            .accept_message(&f.principal(), &s.session_id, changed)
            .await
            .unwrap_err()
            .status,
        409
    );
    assert_eq!(f.control.models.load(Ordering::SeqCst), 1);
    f.control.model_release.add_permits(1);
    f.terminal(&s.session_id, &r.turn_id).await?;
    Ok(())
}
#[tokio::test]
async fn same_session_concurrent_admission_conflicts() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let principal = f.principal();
    let (a, b) = tokio::join!(
        f.service
            .remote_sessions()
            .accept_message(&principal, &s.session_id, message("a")),
        f.service
            .remote_sessions()
            .accept_message(&principal, &s.session_id, message("b"))
    );
    let (accepted, error) = match (a, b) {
        (Ok(a), Err(b)) | (Err(b), Ok(a)) => (a, b),
        other => panic!("{other:?}"),
    };
    assert_eq!(error.status, 409);
    f.control.model_release.add_permits(1);
    f.terminal(&s.session_id, &accepted.turn_id).await?;
    Ok(())
}
#[tokio::test]
async fn context_is_loaded_from_owned_artifact() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let result = f
        .service
        .call_tool(
            &f.principal(),
            ToolCallCommand {
                tool_binding_id: "echo".into(),
                request_id: "snapshot".into(),
                arguments: serde_json::json!({}),
            },
        )
        .await?;
    let artifact = f
        .service
        .save_artifact(
            &f.principal(),
            &SaveArtifactCommand {
                source_result_id: result["result_id"].as_str().unwrap().into(),
                title: None,
            },
        )
        .await?
        .artifact;
    let mut c = message("context");
    c.context_refs.push(ArtifactRef {
        artifact_id: artifact.id.clone(),
    });
    let foreign = AuthenticatedPrincipal {
        owner: owner("b"),
        valid_until: f.principal().valid_until,
    };
    assert_eq!(
        f.service
            .remote_sessions()
            .accept_message(&foreign, &s.session_id, c.clone())
            .await
            .unwrap_err()
            .status,
        404
    );
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, c)
        .await?;
    f.terminal(&s.session_id, &r.turn_id).await?;
    let requests = f.control.requests.lock().unwrap();
    let content = serde_json::to_string(&requests[0].messages)?;
    assert!(content.contains("0.9741978540146911"));
    assert!(content.contains(&artifact.id));
    assert!(!content.contains("issuer.fixture"));
    Ok(())
}
#[tokio::test]
async fn core_preparation_failure_never_starts_model_or_reports_success() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    // Interrupting the actual core makes preparation fail after the access claim.
    f.app
        .session()
        .interrupt_session(s.session_id.clone())
        .await?;
    assert_eq!(
        f.service
            .remote_sessions()
            .accept_message(&f.principal(), &s.session_id, message("failure"))
            .await
            .unwrap_err()
            .status,
        503
    );
    let page = f
        .store
        .list_admissions(&owner("a"), &s.session_id, &PageQuery::default())
        .await?;
    assert_eq!(page.items.len(), 1);
    assert_ne!(page.items[0].status, PublicTurnStatus::Succeeded);
    assert_eq!(f.control.models.load(Ordering::SeqCst), 0);
    Ok(())
}
#[tokio::test]
async fn failure_after_core_admit_cannot_start_unsupervised_execution() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.access_sql("CREATE TRIGGER reject_running BEFORE UPDATE ON message_admissions WHEN NEW.status='running' BEGIN SELECT RAISE(ABORT,'fixture running write failed'); END").await?;
    assert_eq!(
        f.service
            .remote_sessions()
            .accept_message(&f.principal(), &s.session_id, message("failure"))
            .await
            .unwrap_err()
            .status,
        503
    );
    let page = f
        .store
        .list_admissions(&owner("a"), &s.session_id, &PageQuery::default())
        .await?;
    assert_eq!(page.items.len(), 1);
    let done = f.terminal(&s.session_id, &page.items[0].turn_id).await?;
    assert_eq!(done.status, PublicTurnStatus::Interrupted);
    assert!(done.execution_blocked);
    assert_eq!(f.control.models.load(Ordering::SeqCst), 0);
    Ok(())
}
#[tokio::test]
async fn final_access_commit_failure_never_claims_success() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.access_sql("CREATE TRIGGER reject_success BEFORE UPDATE ON message_admissions WHEN NEW.status='succeeded' BEGIN SELECT RAISE(ABORT,'fixture terminal write failed'); END").await?;
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("failure"))
        .await?;
    let done = f.terminal(&s.session_id, &r.turn_id).await?;
    assert_eq!(done.status, PublicTurnStatus::Interrupted);
    assert!(done.execution_blocked);
    assert!(done.final_message_id.is_none());
    let transcript = f.app.session().get_session_transcript(s.session_id).await?;
    assert!(transcript
        .items
        .iter()
        .any(|m| m.role == "assistant" && m.text == "fixture final answer"));
    Ok(())
}

#[tokio::test]
async fn instance_capacity_is_two_turns_without_queueing() -> Result<()> {
    let f = Fixture::new().await?;
    let a = f.session().await?;
    let b = f.session().await?;
    let c = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let one = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &a.session_id, message("one"))
        .await?;
    let two = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &b.session_id, message("two"))
        .await?;
    assert_eq!(
        f.service
            .remote_sessions()
            .accept_message(&f.principal(), &c.session_id, message("three"))
            .await
            .unwrap_err()
            .status,
        429
    );
    f.control.model_release.add_permits(2);
    f.terminal(&a.session_id, &one.turn_id).await?;
    f.terminal(&b.session_id, &two.turn_id).await?;
    Ok(())
}
#[tokio::test]
async fn disconnect_during_claim_is_still_owned_by_the_service() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(f.db_path()),
    )
    .await?;
    let tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let service = f.service.clone();
    let principal = f.principal();
    let id = s.session_id.clone();
    let request = tokio::spawn(async move {
        service
            .remote_sessions()
            .accept_message(&principal, &id, message("disconnect"))
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while f.service.remote_sessions().supervisor().inflight() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    request.abort();
    tx.commit().await?;
    let admitted = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let p = f
                .store
                .list_admissions(&owner("a"), &s.session_id, &PageQuery::default())
                .await
                .unwrap();
            if let Some(a) = p.items.first() {
                break a.clone();
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert_eq!(
        f.terminal(&s.session_id, &admitted.turn_id).await?.status,
        PublicTurnStatus::Succeeded
    );
    assert_eq!(f.control.models.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn failed_coordination_remains_supervised_until_interruption_is_persisted() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.access_sql("CREATE TRIGGER reject_updates BEFORE UPDATE ON message_admissions BEGIN SELECT RAISE(ABORT,'fixture update outage'); END").await?;
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        f.service.remote_sessions().accept_message(
            &f.principal(),
            &s.session_id,
            message("write-outage"),
        ),
    )
    .await?;
    assert_eq!(result.unwrap_err().status, 503);
    f.access_sql("DROP TRIGGER reject_updates").await?;
    let page = f
        .store
        .list_admissions(&owner("a"), &s.session_id, &PageQuery::default())
        .await?;
    let done = f.terminal(&s.session_id, &page.items[0].turn_id).await?;
    assert_eq!(done.status, PublicTurnStatus::Interrupted);
    assert!(done.execution_blocked);
    assert_eq!(f.control.models.load(Ordering::SeqCst), 0);
    Ok(())
}
