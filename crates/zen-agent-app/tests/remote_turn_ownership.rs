mod remote_common;
use anyhow::Result;
use remote_common::*;
use std::sync::atomic::Ordering;
use zen_agent_app::{SubmitPromptInput, TrustedIngressContext};
use zen_agent_domain::mobile_access::*;
#[tokio::test]
async fn accepted_work_outlives_http_disconnect() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("one"))
        .await?;
    f.control.model_started.acquire().await?.forget();
    f.control.model_release.add_permits(1);
    assert_eq!(
        f.terminal(&s.session_id, &r.turn_id).await?.status,
        PublicTurnStatus::Succeeded
    );
    Ok(())
}
#[tokio::test]
async fn remote_continuation_preserves_origin_and_tool_allowlist() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    *f.control.requested_tool.lock().unwrap() = Some("mcp.fixture.echo".into());
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("one"))
        .await?;
    assert_eq!(
        f.terminal(&s.session_id, &r.turn_id).await?.status,
        PublicTurnStatus::Succeeded
    );
    let requests = f.control.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    for request in requests.iter() {
        assert_eq!(
            request
                .tools
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp.fixture.echo"]
        );
    }
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 1);
    Ok(())
}
#[tokio::test]
async fn model_cannot_dispatch_unbound_native_or_management_tools() -> Result<()> {
    for tool in [
        "native.shell.run",
        "mcp.unbound.echo",
        "native.skill.search",
    ] {
        let f = Fixture::new().await?;
        let s = f.session().await?;
        *f.control.requested_tool.lock().unwrap() = Some(tool.into());
        let r = f
            .service
            .remote_sessions()
            .accept_message(&f.principal(), &s.session_id, message("one"))
            .await?;
        let done = f.terminal(&s.session_id, &r.turn_id).await?;
        assert_ne!(done.status, PublicTurnStatus::Succeeded);
        assert_eq!(f.control.calls.load(Ordering::SeqCst), 0);
    }
    Ok(())
}
#[tokio::test]
async fn core_admission_defers_model_and_keeps_server_turn_id() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let turn = uuid::Uuid::new_v4().to_string();
    let handle = f
        .app
        .session()
        .admit_remote_prompt(
            SubmitPromptInput {
                session_id: s.session_id.clone(),
                turn_id: Some(turn.clone()),
                prompt_text: "hello".into(),
                skill_names: vec![],
            },
            TrustedIngressContext::remote_http(),
        )
        .await?;
    assert_eq!(handle.turn_id(), turn);
    assert_eq!(
        handle.origin(),
        zen_agent_domain::ExecutionOrigin::RemoteHttp
    );
    assert_eq!(f.control.models.load(Ordering::SeqCst), 0);
    let result = handle.run().await?;
    assert_eq!(result.turn_id, turn);
    assert_eq!(f.control.models.load(Ordering::SeqCst), 1);
    Ok(())
}
#[tokio::test]
async fn closed_supervisor_rejects_before_claim() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.service.remote_sessions().supervisor().close();
    assert_eq!(
        f.service
            .remote_sessions()
            .accept_message(&f.principal(), &s.session_id, message("one"))
            .await
            .unwrap_err()
            .status,
        503
    );
    assert_eq!(f.control.models.load(Ordering::SeqCst), 0);
    Ok(())
}
#[tokio::test]
async fn model_panic_is_observable_and_never_success() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_panics.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("one"))
        .await?;
    let done = f.terminal(&s.session_id, &r.turn_id).await?;
    assert_ne!(done.status, PublicTurnStatus::Succeeded);
    assert!(done.final_message_id.is_none());
    Ok(())
}

#[tokio::test]
async fn remote_admission_rejects_explicit_skills_and_local_provenance() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let input = SubmitPromptInput {
        session_id: s.session_id.clone(),
        turn_id: Some(uuid::Uuid::new_v4().to_string()),
        prompt_text: "hello".into(),
        skill_names: vec!["shell".into()],
    };
    assert!(f
        .app
        .session()
        .admit_remote_prompt(input.clone(), TrustedIngressContext::remote_http())
        .await
        .is_err());
    let mut input = input;
    input.skill_names.clear();
    assert!(f
        .app
        .session()
        .admit_remote_prompt(input, TrustedIngressContext::acp_bridge())
        .await
        .is_err());
    assert_eq!(f.control.models.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn disabled_member_requests_cancellation_while_continuation_keeps_polling() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("disabled"))
        .await?;
    f.control.model_started.acquire().await?.forget();
    f.control.enabled.store(false, Ordering::SeqCst);
    let done = f.terminal(&s.session_id, &r.turn_id).await?;
    assert_ne!(done.status, PublicTurnStatus::Succeeded);
    assert!(done.final_message_id.is_none());
    Ok(())
}

#[tokio::test]
async fn unrelated_direct_work_does_not_delay_a_completed_remote_turn() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.blocked.store(true, Ordering::SeqCst);
    let service = f.service.clone();
    let principal = f.principal();
    let direct = tokio::spawn(async move {
        service
            .call_tool(
                &principal,
                ToolCallCommand {
                    tool_binding_id: "echo".into(),
                    request_id: "unrelated".into(),
                    arguments: serde_json::json!({}),
                },
            )
            .await
    });
    f.control.started.acquire().await?.forget();
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("independent"))
        .await?;
    let done = f.terminal(&s.session_id, &r.turn_id).await;
    f.control.release.add_permits(1);
    direct.await??;
    assert_eq!(done?.status, PublicTurnStatus::Succeeded);
    Ok(())
}

#[tokio::test]
async fn remote_session_is_restricted_before_its_first_message() -> Result<()> {
    use zen_agent_ports::SessionStorePort;
    let f = Fixture::new().await?;
    let session = f.session().await?;
    let layout = zen_agent_adapters::migrate_approval_authority_v0200(
        &f.dir.path().join("runtime.sqlite3"),
    )
    .await?;
    let db = zen_agent_adapters::SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        layout.database_path.display()
    ))
    .await?;
    let restriction = db
        .session_authority_restriction(&zen_agent_domain::SessionId(uuid::Uuid::parse_str(
            &session.session_id,
        )?))
        .await?;
    assert_eq!(
        restriction,
        zen_agent_domain::SessionAuthorityRestriction::Restricted(
            zen_agent_domain::ExecutionOrigin::RemoteHttp
        )
    );
    Ok(())
}

#[tokio::test]
async fn uncancellable_model_keeps_session_blocked_until_actual_completion() -> Result<()> {
    use zen_agent_ports::mobile_access::AccessStorePort;
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    f.control.model_uncancellable.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("unbounded"))
        .await?;
    f.control.model_started.acquire().await?.forget();
    f.control.enabled.store(false, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let current = f
                .store
                .get_admission(&owner("a"), &s.session_id, &r.turn_id)
                .await
                .unwrap()
                .unwrap();
            assert!(
                current.status.is_active(),
                "reached terminal before model release: {current:?}; calls={}",
                f.control.models.load(Ordering::SeqCst)
            );
            if current.status == PublicTurnStatus::Cancelling {
                assert!(current.execution_blocked);
                assert!(current.final_message_id.is_none());
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    f.control.model_release.add_permits(1);
    let done = f.terminal(&s.session_id, &r.turn_id).await?;
    assert_ne!(done.status, PublicTurnStatus::Succeeded);
    Ok(())
}
