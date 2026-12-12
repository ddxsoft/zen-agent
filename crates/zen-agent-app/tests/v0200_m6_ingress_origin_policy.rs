use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    RuntimeTestBuilder, SubmitPromptDispatchMode, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_domain::{ExecutionOrigin, SessionAuthorityRestriction, SessionId};
use zen_agent_ports::SessionStorePort;

fn local() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

#[test]
fn local_ingress_requires_loopback_listener_and_observed_peer() {
    for (listener, peer) in [
        ("0.0.0.0:50051", Some("127.0.0.1:50052")),
        ("127.0.0.1:50051", Some("192.0.2.1:50052")),
        ("127.0.0.1:50051", None),
        ("[::]:50051", Some("[::1]:50052")),
    ] {
        assert!(TrustedIngressContext::local_loopback_control_plane(
            listener.parse().unwrap(),
            peer.map(|value| value.parse().unwrap()),
        )
        .is_err());
    }
    assert!(local().allows_reusable());
    assert!(TrustedIngressContext::local_loopback_control_plane(
        "[::1]:50051".parse().unwrap(),
        Some("[::1]:50052".parse().unwrap()),
    )
    .unwrap()
    .allows_reusable());
}

#[tokio::test]
async fn historical_session_defaults_once_only_and_unclassified_submit_stays_restricted(
) -> Result<()> {
    use std::str::FromStr;
    let directory = tempfile::tempdir()?;
    let database = directory.path().join("runtime.sqlite3");
    let database_url = format!("sqlite://{}", database.display());
    let options =
        sqlx::sqlite::SqliteConnectOptions::from_str(&database_url)?.create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await?;
    sqlx::query("CREATE TABLE sessions(session_id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, authorization_root TEXT, working_directory TEXT)").execute(&pool).await?;
    let historical_id = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO sessions VALUES(?, 'historical', 'IDLE', '2026-09-15T00:00:00Z', '2026-09-15T00:00:00Z', ?, ?)")
        .bind(historical_id.to_string()).bind(directory.path().to_string_lossy().as_ref())
        .bind(directory.path().to_string_lossy().as_ref()).execute(&pool).await?;
    pool.close().await;
    SqliteRuntimeStateStore::prepare_session_ownership(&database, true).await?;
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    assert_eq!(
        store
            .session_authority_restriction(&SessionId(historical_id))
            .await?,
        SessionAuthorityRestriction::Unclassified
    );
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(&database_url)
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let session_id = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
    assert_eq!(
        store.session_authority_restriction(&session_id).await?,
        SessionAuthorityRestriction::LocalCapable
    );
    app.session()
        .submit_prompt(session.session_id.clone(), "unclassified".to_owned())
        .await?;
    assert_eq!(
        store.session_authority_restriction(&session_id).await?,
        SessionAuthorityRestriction::Unclassified
    );
    app.session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id,
                turn_id: None,
                prompt_text: "local after unknown".to_owned(),
                skill_names: vec![],
            },
            local(),
        )
        .await?;
    assert_eq!(
        store.session_authority_restriction(&session_id).await?,
        SessionAuthorityRestriction::Unclassified
    );
    Ok(())
}

#[tokio::test]
async fn restrictive_ingress_survives_generic_submit_update_and_restart() -> Result<()> {
    for ingress in [
        TrustedIngressContext::acp_bridge(),
        TrustedIngressContext::channel(),
        TrustedIngressContext::scheduler(),
        TrustedIngressContext::remote_http(),
        TrustedIngressContext::remote_sse(),
    ] {
        assert!(!ingress.allows_reusable());
        let directory = tempfile::tempdir()?;
        let database_url = format!(
            "sqlite://{}",
            directory.path().join("runtime.sqlite3").display()
        );
        let app = RuntimeTestBuilder::sqlite()
            .with_database_url(&database_url)
            .build_app()
            .await?;
        let session = app.session().start_session().await?;
        let session_id = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
        let store = SqliteRuntimeStateStore::connect(&database_url).await?;
        let original = store.get_session(&session_id).await?.unwrap();
        let reply = app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id.clone(),
                    turn_id: None,
                    prompt_text: "hello".to_owned(),
                    skill_names: vec![],
                },
                ingress.clone(),
            )
            .await?;
        if reply.task_lifecycle_state == "PLANNED" {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let events = app
                        .session()
                        .list_runtime_events_after(session.session_id.clone(), 0)
                        .await?;
                    if events
                        .iter()
                        .any(|event| event.event_kind == "AssistantTurnCompleted")
                    {
                        return Ok::<_, anyhow::Error>(());
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await??;
        }
        let expected = SessionAuthorityRestriction::Restricted(ingress.origin().unwrap());
        assert_eq!(
            store.session_authority_restriction(&session_id).await?,
            expected
        );
        // A stale session update must not reset the separate authority restriction.
        store.update_session(original).await?;
        app.session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id.clone(),
                    turn_id: None,
                    prompt_text: "hello again".to_owned(),
                    skill_names: vec![],
                },
                local(),
            )
            .await?;
        assert_eq!(
            store.session_authority_restriction(&session_id).await?,
            expected
        );
        let restarted = RuntimeTestBuilder::sqlite()
            .with_database_url(&database_url)
            .build_app()
            .await?;
        restarted
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id,
                    turn_id: None,
                    prompt_text: "hello after restart".to_owned(),
                    skill_names: vec![],
                },
                local(),
            )
            .await?;
        assert_eq!(
            store.session_authority_restriction(&session_id).await?,
            expected
        );
        assert!(store
            .restrict_session_ingress(&session_id, Some(ExecutionOrigin::LocalInteractive))
            .await
            .is_err());
    }
    Ok(())
}

#[tokio::test]
async fn concurrent_restrictions_never_widen_and_unknown_persistence_is_denied() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let database_url = format!(
        "sqlite://{}",
        directory.path().join("runtime.sqlite3").display()
    );
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(&database_url)
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let session_id = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let (acp, channel) = tokio::join!(
        store.restrict_session_ingress(&session_id, Some(ExecutionOrigin::Acp)),
        store.restrict_session_ingress(&session_id, Some(ExecutionOrigin::Channel)),
    );
    assert_eq!(acp?, channel?);
    let pool = sqlx::SqlitePool::connect(&database_url).await?;
    sqlx::query(
        "UPDATE sessions SET ingress_authority_restriction='future_origin' WHERE session_id=?",
    )
    .bind(session.session_id.clone())
    .execute(&pool)
    .await?;
    assert!(store
        .session_authority_restriction(&session_id)
        .await
        .is_err());
    assert!(app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id,
                turn_id: None,
                prompt_text: "must deny".to_owned(),
                skill_names: vec![],
            },
            local()
        )
        .await
        .is_err());
    assert!(store
        .restrict_session_ingress(&session_id, Some(ExecutionOrigin::Acp))
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn uuid_turn_id_is_correlation_not_acp_authority() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    let session = app.session().start_session().await?;
    let turn_id = uuid::Uuid::new_v4().to_string();
    let probe = app
        .session()
        .admit_submit_prompt_for_test(SubmitPromptInput {
            session_id: session.session_id,
            turn_id: Some(turn_id.clone()),
            prompt_text: "hello".to_owned(),
            skill_names: vec![],
        })
        .await?;
    assert_eq!(probe.ack.turn_id, turn_id);
    assert_eq!(probe.mode, SubmitPromptDispatchMode::SyncQuiescent);
    Ok(())
}
