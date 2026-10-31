#[path = "support/zenkb_runtime.rs"]
mod support;
use anyhow::Result;
use serde_json::json;
use support::{http, Fixture};
use zen_agent_domain::*;
use zen_agent_ports::*;
#[tokio::test]
async fn real_model_search_fetch_consumption_and_citation_keep_private_evidence_out_of_audit(
) -> Result<()> {
    let f = Fixture::start().await?;
    let result = f
        .app
        .session()
        .submit_prompt(f.a.session_id.clone(), "按知识库回答".into())
        .await?;
    assert!(result.assistant_text.contains("[source: "));
    let requests = f.model.0.lock().unwrap().2.clone();
    assert_eq!(requests.len(), 3);
    let fetch = requests[2]
        .messages
        .iter()
        .find(|m| {
            m.role == ModelMessageRole::Tool && m.tool_name.as_deref() == Some("knowledge.fetch")
        })
        .unwrap();
    let payload: serde_json::Value = serde_json::from_str(&fetch.content)?;
    assert_eq!(payload["content"], http::TEXT);
    assert_eq!(payload["adapter_kind"], "zenkb_http");
    assert!(fetch.content.len() <= 65536);
    assert!(!fetch
        .content
        .contains(http::citation()["reference"].as_str().unwrap()));
    let usage = f
        .http
        .trust
        .usage(&KnowledgeUsageQuery {
            workspace_id: f.a.workspace_id.clone(),
            days: 7,
        })
        .await?;
    assert_eq!(
        (usage.searches, usage.fetched, usage.consumed, usage.cited),
        (1, 1, 1, 1)
    );
    let events = f
        .http
        .trust
        .list_session_events(&SessionId(uuid::Uuid::parse_str(&f.a.session_id)?))
        .await?;
    let audits = events
        .iter()
        .filter(|e| e.event_kind == RuntimeEventKind::ToolCallCompleted)
        .map(|e| serde_json::from_str::<serde_json::Value>(&e.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(audits.len(), 2);
    // Started receipts must redact questions just as completed receipts redact bodies.
    for event in events
        .iter()
        .filter(|e| e.event_kind == RuntimeEventKind::ToolCallStarted)
    {
        for forbidden in [
            support::QUERY,
            http::TEXT,
            "synthetic-zenkb-client-key",
            http::citation()["reference"].as_str().unwrap(),
        ] {
            assert!(!event.payload_json.contains(forbidden));
        }
    }
    for audit in &audits {
        let _: ToolCallCompletedPayload = serde_json::from_value(audit.clone())?;
        assert_eq!(audit["retrieval_evidence"]["provider"], "zenkb_http");
        assert_eq!(audit["retrieval_evidence"]["dispatched"], true);
        assert!(audit["retrieval_evidence"]["provider_request_id"]
            .as_str()
            .is_some());
        let text = audit.to_string();
        for forbidden in [
            support::QUERY,
            http::TEXT,
            "synthetic-zenkb-client-key",
            http::citation()["reference"].as_str().unwrap(),
        ] {
            assert!(!text.contains(forbidden));
        }
    }
    f.close().await
}
#[tokio::test]
async fn fetch_typed_failures_remain_explicit_without_leaking_remote_message() -> Result<()> {
    let f = Fixture::start().await?;
    let r = f.search().await?;
    let handle = r["hits"][0]["reference_id"].as_str().unwrap();
    for (status, code, expected) in [
        (403, "scope_denied", "knowledge.scope_denied"),
        (
            404,
            "resource_unavailable",
            "knowledge.reference_unavailable",
        ),
        (409, "citation_mismatch", "knowledge.resource_changed"),
        (429, "capacity_exceeded", "knowledge.backend_unavailable"),
        (503, "backend_unavailable", "knowledge.backend_unavailable"),
        (504, "deadline_exceeded", "knowledge.timeout"),
    ] {
        f.http.enqueue_resolve(status,json!({"request_id":"safe-fetch","error":{"code":code,"message":"private-remote-secret","retryable":false,"details":{}}}));
        let e = f
            .harness
            .fetch(
                &f.a,
                &json!({"reference_id":handle}).to_string(),
                f.http.deadline(),
                time::OffsetDateTime::now_utc(),
            )
            .await
            .unwrap_err();
        assert_eq!(e.reason_code(), expected);
        assert!(!e.to_string().contains("private-remote-secret"));
    }
    f.close().await
}
#[tokio::test]
async fn session_ttl_and_forged_handles_are_rejected_before_remote_authorization() -> Result<()> {
    let f = Fixture::start().await?;
    let r = f.search().await?;
    let handle = r["hits"][0]["reference_id"].as_str().unwrap();
    let before = f.http.request_count();
    let input = json!({"reference_id":handle}).to_string();
    assert!(f
        .harness
        .fetch(
            &f.b,
            &input,
            f.http.deadline(),
            time::OffsetDateTime::now_utc()
        )
        .await
        .is_err());
    assert!(f
        .harness
        .fetch(
            &f.a,
            &input,
            f.http.deadline(),
            time::OffsetDateTime::now_utc() + time::Duration::minutes(15)
        )
        .await
        .is_err());
    assert!(f
        .harness
        .fetch(
            &f.a,
            &json!({"reference_id":uuid::Uuid::new_v4().to_string()}).to_string(),
            f.http.deadline(),
            time::OffsetDateTime::now_utc()
        )
        .await
        .is_err());
    assert_eq!(f.http.request_count(), before);
    f.close().await
}
#[tokio::test]
async fn cancelling_real_turn_closes_pending_fetch_and_never_consumes_or_cites_it() -> Result<()> {
    let f = Fixture::start().await?;
    let gate = std::sync::Arc::new(http::ResponseGate::default());
    let mut response = http::Response::json(200, f.http.resolve_fixture());
    response.gate = Some((false, gate.clone()));
    f.http.enqueue("/api/v1/citations/resolve", response);
    let turn = uuid::Uuid::new_v4().to_string();
    let app = f.app.clone();
    let session = f.a.session_id.clone();
    let turn_for_run = turn.clone();
    let running = tokio::spawn(async move {
        app.session()
            .submit_prompt_with_input(zen_agent_app::SubmitPromptInput {
                session_id: session,
                turn_id: Some(turn_for_run),
                prompt_text: "读取知识库".into(),
                skill_names: vec![],
            })
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate.started.notified()).await?;
    f.app
        .session()
        .cancel_turn(zen_agent_app::CancelTurnInput {
            session_id: f.a.session_id.clone(),
            turn_id: turn,
            reason: "owned cancellation".into(),
            request_id: uuid::Uuid::new_v4().to_string(),
        })
        .await?;
    assert!(running.await?.is_err());
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.closed.notified()).await?;
    assert_eq!(f.http.request_count(), 4);
    assert_eq!(f.model.0.lock().unwrap().2.len(), 2);
    let usage = f
        .http
        .trust
        .usage(&KnowledgeUsageQuery {
            workspace_id: f.a.workspace_id.clone(),
            days: 7,
        })
        .await?;
    assert_eq!((usage.consumed, usage.cited), (0, 0));
    f.close().await
}

struct BoundaryGuard {
    mode: u8,
    cancel: tokio_util::sync::CancellationToken,
    entered: tokio::sync::Notify,
}
#[async_trait::async_trait]
impl PromptGuardPort for BoundaryGuard {
    async fn evaluate_prompt(&self, r: PromptGuardRequest) -> Result<PromptGuardVerdict> {
        self.entered.notify_one();
        match self.mode {
            1 => PromptGuardVerdict::new(
                PromptGuardVerdictOutcome::Review,
                PromptGuardReasonCode::PossiblePromptInjection,
                r.source_kind,
                90,
                "owned guard rejection",
            ),
            2 => {
                self.cancel.cancel();
                PromptGuardVerdict::allow(r.source_kind, "cancel then allow")
            }
            _ => std::future::pending().await,
        }
    }
}
#[tokio::test]
async fn http_guard_rejection_cancellation_and_slow_guard_publish_no_handles() -> Result<()> {
    use std::sync::Arc;
    use zen_agent_app::retrieval_test_support::KnowledgeToolHarness;
    for mode in [1, 2, 3] {
        let f = Fixture::start().await?;
        let cancel = tokio_util::sync::CancellationToken::new();
        let guard = Arc::new(BoundaryGuard {
            mode,
            cancel: cancel.clone(),
            entered: Default::default(),
        });
        let h = Arc::new(KnowledgeToolHarness::with_guard(&f.app, guard.clone()));
        let result = if mode == 3 {
            let h = h.clone();
            let c = f.a.clone();
            let token = cancel.clone();
            let deadline = f.http.deadline();
            let running = tokio::spawn(async move {
                h.search_projected(
                    &c,
                    r#"{"query":"owned"}"#,
                    deadline,
                    &token,
                    time::OffsetDateTime::now_utc(),
                )
                .await
            });
            tokio::time::timeout(std::time::Duration::from_secs(5), guard.entered.notified())
                .await?;
            cancel.cancel();
            running.await?
        } else {
            h.search_projected(
                &f.a,
                r#"{"query":"owned"}"#,
                f.http.deadline(),
                &cancel,
                time::OffsetDateTime::now_utc(),
            )
            .await
        };
        if mode == 1 {
            let v = result?;
            assert_eq!(v["state"], "failed");
            assert_eq!(v["hits"].as_array().unwrap().len(), 0);
            assert!(!v.to_string().contains(http::TEXT));
        } else {
            assert_eq!(result.unwrap_err().reason_code(), "retrieval.cancelled");
        }
        assert_eq!(h.references().usage().handles, 0);
        assert_eq!(f.http.request_count(), 2);
        f.close().await?;
    }
    Ok(())
}
#[tokio::test]
async fn full_unicode_integrity_precedes_serialized_budget_and_failed_projection_keeps_usage(
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let f = Fixture::start().await?;
    let text = "中\"\\\n".repeat(6000);
    let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
    let mut search = f.http.search_fixture();
    let mut resolve = f.http.resolve_fixture();
    let mut loc = http::locator();
    loc["end_char"] = json!(text.chars().count());
    loc["end_line"] = json!(6001);
    for value in [&mut search["hits"][0], &mut resolve] {
        value["text"] = json!(text);
        value["text_hash"] = json!(hash);
        value["locator"] = loc.clone();
        value["citation"]["text_hash"] = json!(hash);
        value["citation"]["locator"] = loc.clone();
    }
    f.http.enqueue_search(200, search.clone());
    let failure = f
        .harness
        .search_projected(
            &f.a,
            r#"{"query":"owned","token_budget":8192,"max_output_bytes":4096}"#,
            f.http.deadline(),
            &tokio_util::sync::CancellationToken::new(),
            time::OffsetDateTime::now_utc(),
        )
        .await;
    assert!(failure.is_err());
    assert_eq!(f.harness.references().usage().handles, 0);
    f.http.enqueue_search(200, search);
    let v = f
        .harness
        .search_projected(
            &f.a,
            r#"{"query":"owned","token_budget":8192}"#,
            f.http.deadline(),
            &tokio_util::sync::CancellationToken::new(),
            time::OffsetDateTime::now_utc(),
        )
        .await?;
    assert!(serde_json::to_vec(&v)?.len() <= 65536);
    let id = v["hits"][0]["reference_id"].as_str().unwrap();
    f.http.enqueue_resolve(200, resolve);
    let v = f
        .harness
        .fetch(
            &f.a,
            &json!({"reference_id":id,"max_bytes":32768,"max_output_bytes":4096}).to_string(),
            f.http.deadline(),
            time::OffsetDateTime::now_utc(),
        )
        .await?;
    assert!(serde_json::to_vec(&v)?.len() <= 4096);
    let shown = v["content"].as_str().unwrap();
    assert!(text.starts_with(shown));
    assert!(shown.len() <= 32768);
    assert!(v["content_truncated"].as_bool().unwrap());
    assert_eq!(
        v["citation"]["reference"]["content_digest"],
        format!("sha256:{hash}")
    );
    assert_eq!(f.harness.references().usage().handles, 1);
    f.close().await
}
#[tokio::test]
async fn cancellation_during_secret_lookup_never_sends_http_or_issues_a_handle() -> Result<()> {
    let f = Fixture::start().await?;
    let gate = std::sync::Arc::new(http::ResponseGate::default());
    *f.http.credentials.resolution_gate.lock().unwrap() = Some(gate.clone());
    let cancel = tokio_util::sync::CancellationToken::new();
    let token = cancel.clone();
    let h = f.harness.clone();
    let c = f.a.clone();
    let deadline = f.http.deadline();
    let running = tokio::spawn(async move {
        h.search_projected(
            &c,
            r#"{"query":"owned"}"#,
            deadline,
            &token,
            time::OffsetDateTime::now_utc(),
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate.started.notified()).await?;
    cancel.cancel();
    assert_eq!(
        running.await?.unwrap_err().reason_code(),
        "retrieval.cancelled"
    );
    gate.release.notify_one();
    tokio::task::yield_now().await;
    assert_eq!(f.http.request_count(), 0);
    assert_eq!(f.harness.references().usage().handles, 0);
    f.close().await
}
