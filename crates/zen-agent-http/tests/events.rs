mod common;
#[path = "../../zen-agent-app/tests/remote_common/mod.rs"]
mod remote_common;
use anyhow::Result;
use remote_common::*;
use serde_json::json;
use std::sync::atomic::Ordering;
#[tokio::test]
async fn sse_emits_only_whitelisted_fields_and_actual_deltas() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    *f.control.stream_deltas.lock().unwrap() = vec!["first ".into(), "second".into()];
    let mut sub = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("stream"))
        .await?;
    let events = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let mut items = Vec::new();
        while let Some(event) = sub.next_event().await {
            let done = event["type"] == "turn.succeeded";
            items.push(event);
            if done {
                break;
            }
        }
        items
    })
    .await?;
    assert!(events.iter().any(|e| e["type"] == "turn.succeeded"));
    let text = events
        .iter()
        .filter(|e| e["type"] == "message.delta")
        .map(|e| e["data"]["text"].as_str().unwrap())
        .collect::<String>();
    assert_eq!(text, "first second");
    for (i, event) in events.iter().enumerate() {
        assert_eq!(event.as_object().unwrap().len(), 7);
        assert_eq!(event["schema_version"], "live-events-v1");
        assert_eq!(event["seq"], (i + 1) as u64);
        assert_eq!(event["turn_id"], r.turn_id);
        assert!(event.to_string().len() <= 65536);
    }
    let raw = serde_json::to_string(&events)?;
    for hidden in [
        "authorization_root",
        "output_json",
        "provider",
        "system",
        "fixture-a",
        "fixture-private-credential",
    ] {
        assert!(!raw.contains(hidden));
    }
    let completed = events
        .iter()
        .find(|e| e["type"] == "message.completed")
        .unwrap();
    assert!(uuid::Uuid::parse_str(completed["data"]["message_id"].as_str().unwrap()).is_ok());
    Ok(())
}
#[tokio::test]
async fn slow_subscriber_has_bounded_queue() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    *f.control.stream_deltas.lock().unwrap() = (0..300).map(|_| "x".into()).collect();
    let mut sub = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("slow"))
        .await?;
    f.terminal(&s.session_id, &r.turn_id).await?;
    tokio::time::timeout(std::time::Duration::from_secs(10), sub.closed()).await?;
    assert!(sub.next_event().await.is_none());
    Ok(())
}
#[tokio::test]
async fn sse_expiry_and_disable_close_stream() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let mut p = f.principal();
    p.valid_until = time::OffsetDateTime::now_utc() + time::Duration::milliseconds(100);
    let sub = f.service.events().subscribe(&p, &s.session_id).await?;
    tokio::time::timeout(std::time::Duration::from_secs(2), sub.closed()).await?;
    let sub = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    f.control.enabled.store(false, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(2), sub.closed()).await?;
    Ok(())
}
#[tokio::test]
async fn member_has_at_most_two_sse_connections() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let a = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    let _b = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    assert_eq!(
        f.service
            .events()
            .subscribe(&f.principal(), &s.session_id)
            .await
            .err()
            .unwrap()
            .status,
        429
    );
    drop(a);
    let _c = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    Ok(())
}
#[tokio::test]
async fn reconnect_then_query_recovers_terminal_state_without_replaying_text() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    *f.control.stream_deltas.lock().unwrap() = vec!["already completed".into()];
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("done"))
        .await?;
    f.terminal(&s.session_id, &r.turn_id).await?;
    let mut sub = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    let until = tokio::time::Instant::now() + std::time::Duration::from_millis(300);
    while let Ok(Some(event)) = tokio::time::timeout_at(until, sub.next_event()).await {
        assert_ne!(event["type"], "message.delta");
        assert_ne!(event["type"], "message.completed");
    }
    let app = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    let (status, body) = common::request(
        app,
        "GET",
        &format!("/api/v1/sessions/{}/turns/{}", s.session_id, r.turn_id),
        "fixture-a",
        json!(null),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["status"], "succeeded");
    Ok(())
}
#[tokio::test]
async fn real_tcp_sse_disconnect_does_not_cancel_an_accepted_turn() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("live"))
        .await?;
    f.control.model_started.acquire().await?.forget();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let app = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let response = reqwest::Client::new()
        .get(format!(
            "http://{address}/api/v1/sessions/{}/events",
            s.session_id
        ))
        .header("host", "mobile.fixture")
        .bearer_auth("fixture-a")
        .send()
        .await?;
    assert_eq!(response.status(), 200);
    assert!(response.headers()["content-type"]
        .to_str()?
        .starts_with("text/event-stream"));
    drop(response);
    assert_eq!(
        f.service
            .remote_sessions()
            .get_turn(&f.principal(), &s.session_id, &r.turn_id)
            .await?
            .status,
        zen_agent_domain::mobile_access::PublicTurnStatus::Running
    );
    f.control.model_release.add_permits(1);
    f.terminal(&s.session_id, &r.turn_id).await?;
    server.abort();
    Ok(())
}

#[tokio::test]
async fn unadmitted_core_turns_do_not_become_public_mobile_events() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    *f.control.stream_deltas.lock().unwrap() = vec!["private core continuation".into()];
    let mut sub = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    f.app
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: s.session_id.clone(),
                turn_id: None,
                prompt_text: "core-only prompt".into(),
                skill_names: vec![],
            },
            zen_agent_app::TrustedIngressContext::remote_http(),
        )
        .await?;
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), sub.next_event())
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn nonstreaming_completion_is_not_relabelled_as_live_deltas() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let mut sub = f
        .service
        .events()
        .subscribe(&f.principal(), &s.session_id)
        .await?;
    f.service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("complete"))
        .await?;
    let events = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut events = Vec::new();
        while let Some(event) = sub.next_event().await {
            let end = event["type"] == "turn.succeeded";
            events.push(event);
            if end {
                break;
            }
        }
        events
    })
    .await?;
    assert!(!events.iter().any(|e| e["type"] == "message.delta"));
    assert!(events
        .iter()
        .any(|e| e["type"] == "message.completed" && e["data"]["text"] == "fixture final answer"));
    Ok(())
}
