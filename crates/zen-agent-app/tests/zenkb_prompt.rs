#[path = "support/zenkb_runtime.rs"]
mod support;
use anyhow::Result;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use support::{http, Fixture};
use zen_agent_domain::*;
use zen_agent_ports::*;

struct QwenBudgetEnv(Option<std::ffi::OsString>);
impl Drop for QwenBudgetEnv {
    fn drop(&mut self) {
        if let Some(value) = &self.0 {
            std::env::set_var("ZENKB_SEARCH_BUDGET_MS", value);
        } else {
            std::env::remove_var("ZENKB_SEARCH_BUDGET_MS");
        }
    }
}
struct DelayedKnowledgeGuard;
#[async_trait::async_trait]
impl PromptGuardPort for DelayedKnowledgeGuard {
    async fn evaluate_prompt(&self, r: PromptGuardRequest) -> Result<PromptGuardVerdict> {
        if r.source_kind != PromptGuardSourceKind::ToolResultReentry {
            return zen_agent_adapters::BuiltinPromptInjectionGuard
                .evaluate_prompt(r)
                .await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(650)).await;
        PromptGuardVerdict::allow(r.source_kind, "owned delayed knowledge guard")
    }
}

#[tokio::test]
async fn explicit_qwen_budget_reaches_real_turn() -> Result<()> {
    let _env = QwenBudgetEnv(std::env::var_os("ZENKB_SEARCH_BUDGET_MS"));
    std::env::set_var("ZENKB_SEARCH_BUDGET_MS", "15000");
    let f = Fixture::start_options(
        "automatic",
        false,
        false,
        Some(Arc::new(DelayedKnowledgeGuard)),
    )
    .await?;
    f.app
        .session()
        .submit_prompt(f.a.session_id.clone(), "质保维修".into())
        .await?;
    assert!(
        messages(&f).contains("[Retrieved Knowledge]"),
        "explicit budget was clamped before real turn"
    );
    let requests = f.http.requests();
    let searches = requests
        .iter()
        .filter(|r| r.path == "/api/v1/search")
        .collect::<Vec<_>>();
    assert_eq!(searches.len(), 1);
    assert!(searches.iter().all(|r| r.body["deadline_ms"]
        .as_u64()
        .is_some_and(|ms| ms > 10000 && ms <= 15000)));
    f.close().await
}
fn messages(f: &Fixture) -> String {
    f.model
        .0
        .lock()
        .unwrap()
        .2
        .iter()
        .flat_map(|r| r.messages.iter().map(|m| m.content.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}
async fn event(f: &Fixture) -> Result<serde_json::Value> {
    let events = f
        .http
        .trust
        .list_session_events(&SessionId(uuid::Uuid::parse_str(&f.a.session_id)?))
        .await?;
    let e = events
        .iter()
        .rev()
        .find(|e| e.event_kind == RuntimeEventKind::KnowledgeRetrievalCompleted)
        .ok_or_else(|| anyhow::anyhow!("missing actual automatic retrieval event"))?;
    Ok(serde_json::from_str(&e.payload_json)?)
}
#[tokio::test]
async fn automatic_http_evidence_reaches_actual_model_with_version_identity_and_safe_audit(
) -> Result<()> {
    let f = Fixture::start_options("automatic", false, false, None).await?;
    let r = f
        .app
        .session()
        .submit_prompt(f.a.session_id.clone(), "质保维修".into())
        .await?;
    assert_eq!(r.task_lifecycle_state, "COMPLETED");
    assert_eq!(f.model.0.lock().unwrap().2.len(), 1);
    let body = messages(&f);
    assert!(body.contains("[Retrieved Knowledge]"));
    assert!(body.contains(&http::TEXT.replace('\n', " ")));
    assert!(body.contains(http::REVISION));
    assert!(!body.contains(http::citation()["reference"].as_str().unwrap()));
    assert_eq!(f.http.request_count(), 2);
    let requests = f.http.requests();
    let search = requests
        .iter()
        .find(|r| r.path == "/api/v1/search")
        .unwrap();
    assert_eq!(
        search.body["collection_ids"],
        serde_json::json!([http::COLLECTION])
    );
    assert!(search.body["deadline_ms"].as_u64().unwrap() <= 500);
    let e = event(&f).await?;
    assert!(e["rendered_bytes"].as_u64().unwrap() <= 4096);
    assert_eq!(e["token_budget"], 1024);
    assert!(e["selected_hit_count"].as_u64().unwrap() <= 8);
    assert_eq!(e["backend_diagnostics"][0]["adapter_kind"], "zenkb_http");
    assert_eq!(e["backend_diagnostics"][0]["backend_id"], "zenkb-local");
    assert_eq!(
        e["backend_diagnostics"][0]["backend_request_id"],
        "fixture-search"
    );
    assert!(!e.to_string().contains(http::TEXT));
    f.close().await
}
#[tokio::test]
async fn disabled_and_manual_prompt_modes_issue_no_remote_requests() -> Result<()> {
    for mode in ["disabled", "manual"] {
        let f = Fixture::start_options(mode, false, false, None).await?;
        f.app
            .session()
            .submit_prompt(f.a.session_id.clone(), "普通问题".into())
            .await?;
        assert_eq!(f.http.request_count(), 0);
        assert_eq!(f.model.0.lock().unwrap().2.len(), 1);
        assert!(!messages(&f).contains("[Retrieved Knowledge]"));
        f.close().await?;
    }
    Ok(())
}
#[tokio::test]
async fn optional_failure_continues_while_required_failure_prevents_model_dispatch() -> Result<()> {
    for required in [false, true] {
        let f = Fixture::start_options("automatic", required, false, None).await?;
        f.http
            .enqueue_search(503, http::error("backend_unavailable"));
        let r = f
            .app
            .session()
            .submit_prompt(f.a.session_id.clone(), "质保维修".into())
            .await?;
        assert_eq!(
            r.task_lifecycle_state,
            if required { "FAILED" } else { "COMPLETED" }
        );
        assert_eq!(f.model.0.lock().unwrap().2.len(), usize::from(!required));
        assert!(!messages(&f).contains("[Retrieved Knowledge]"));
        assert_eq!(f.http.request_count(), 2);
        f.close().await?;
    }
    Ok(())
}
#[tokio::test]
async fn slow_headers_and_body_share_the_automatic_deadline_and_close_connections() -> Result<()> {
    for headers in [true, false] {
        for required in [false, true] {
            let f = Fixture::start_options("automatic", required, false, None).await?;
            let gate = Arc::new(http::ResponseGate::default());
            let mut response = http::Response::json(200, f.http.search_fixture());
            response.gate = Some((headers, gate.clone()));
            f.http.enqueue("/api/v1/search", response);
            let app = f.app.clone();
            let session = f.a.session_id.clone();
            let start = std::time::Instant::now();
            let running = tokio::spawn(async move {
                app.session()
                    .submit_prompt(session, "质保维修".into())
                    .await
            });
            tokio::time::timeout(std::time::Duration::from_secs(2), gate.started.notified())
                .await?;
            let r = tokio::time::timeout(std::time::Duration::from_secs(2), running).await???;
            assert!(start.elapsed() < std::time::Duration::from_secs(2));
            assert_eq!(
                r.task_lifecycle_state,
                if required { "FAILED" } else { "COMPLETED" }
            );
            tokio::time::timeout(std::time::Duration::from_secs(1), gate.closed.notified()).await?;
            gate.release.notify_one();
            assert!(!messages(&f).contains("[Retrieved Knowledge]"));
            assert_eq!(f.http.request_count(), 2);
            f.close().await?;
        }
    }
    Ok(())
}
struct Active(Arc<AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
struct ControlledGuard {
    block: bool,
    entered: tokio::sync::Notify,
    active: Arc<AtomicUsize>,
}
#[async_trait::async_trait]
impl PromptGuardPort for ControlledGuard {
    async fn evaluate_prompt(&self, r: PromptGuardRequest) -> Result<PromptGuardVerdict> {
        if r.source_kind != PromptGuardSourceKind::ToolResultReentry {
            return zen_agent_adapters::BuiltinPromptInjectionGuard
                .evaluate_prompt(r)
                .await;
        }
        self.active.fetch_add(1, Ordering::SeqCst);
        let _active = Active(self.active.clone());
        self.entered.notify_one();
        if self.block {
            PromptGuardVerdict::new(
                PromptGuardVerdictOutcome::Review,
                PromptGuardReasonCode::PossiblePromptInjection,
                r.source_kind,
                90,
                "owned guard refusal",
            )
        } else {
            std::future::pending().await
        }
    }
}
#[tokio::test]
async fn guard_rejection_prevents_http_content_from_reaching_model() -> Result<()> {
    for required in [false, true] {
        let g = Arc::new(ControlledGuard {
            block: true,
            entered: Default::default(),
            active: Default::default(),
        });
        let f = Fixture::start_options("automatic", required, false, Some(g.clone())).await?;
        let r = f
            .app
            .session()
            .submit_prompt(f.a.session_id.clone(), "质保维修".into())
            .await?;
        assert_eq!(
            r.task_lifecycle_state,
            if required { "FAILED" } else { "COMPLETED" }
        );
        assert!(!messages(&f).contains("[Retrieved Knowledge]"));
        assert_eq!(g.active.load(Ordering::SeqCst), 0);
        let e = event(&f).await?;
        assert_eq!(e["blocked_backend_count"], 1);
        assert_eq!(e["state"], "degraded");
        assert_eq!(f.http.request_count(), 2);
        f.close().await?;
    }
    Ok(())
}
#[tokio::test]
async fn slow_guard_is_inside_the_same_500ms_budget_and_future_is_dropped() -> Result<()> {
    for required in [false, true] {
        let g = Arc::new(ControlledGuard {
            block: false,
            entered: Default::default(),
            active: Default::default(),
        });
        let f = Fixture::start_options("automatic", required, false, Some(g.clone())).await?;
        let app = f.app.clone();
        let session = f.a.session_id.clone();
        let running = tokio::spawn(async move {
            app.session()
                .submit_prompt(session, "质保维修".into())
                .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(2), g.entered.notified()).await?;
        let r = tokio::time::timeout(std::time::Duration::from_secs(2), running).await???;
        assert_eq!(
            r.task_lifecycle_state,
            if required { "FAILED" } else { "COMPLETED" }
        );
        assert_eq!(g.active.load(Ordering::SeqCst), 0);
        assert!(!messages(&f).contains("[Retrieved Knowledge]"));
        f.close().await?;
    }
    Ok(())
}
#[tokio::test]
async fn actual_turn_cancellation_during_automatic_http_or_guard_never_dispatches_model(
) -> Result<()> {
    for in_guard in [false, true] {
        let g = Arc::new(ControlledGuard {
            block: false,
            entered: Default::default(),
            active: Default::default(),
        });
        let f = Fixture::start_options(
            "automatic",
            false,
            false,
            if in_guard { Some(g.clone()) } else { None },
        )
        .await?;
        let gate = Arc::new(http::ResponseGate::default());
        if !in_guard {
            let mut response = http::Response::json(200, f.http.search_fixture());
            response.gate = Some((false, gate.clone()));
            f.http.enqueue("/api/v1/search", response);
        }
        let turn = uuid::Uuid::new_v4().to_string();
        let run_turn = turn.clone();
        let app = f.app.clone();
        let session = f.a.session_id.clone();
        let running = tokio::spawn(async move {
            app.session()
                .submit_prompt_with_input(zen_agent_app::SubmitPromptInput {
                    session_id: session,
                    turn_id: Some(run_turn),
                    prompt_text: "质保维修".into(),
                    skill_names: vec![],
                })
                .await
        });
        if in_guard {
            tokio::time::timeout(std::time::Duration::from_secs(2), g.entered.notified()).await?;
        } else {
            tokio::time::timeout(std::time::Duration::from_secs(2), gate.started.notified())
                .await?;
        }
        f.app
            .session()
            .cancel_turn(zen_agent_app::CancelTurnInput {
                session_id: f.a.session_id.clone(),
                turn_id: turn,
                reason: "owned automatic cancellation".into(),
                request_id: uuid::Uuid::new_v4().to_string(),
            })
            .await?;
        assert!(running.await?.is_err());
        assert_eq!(f.model.0.lock().unwrap().2.len(), 0);
        assert_eq!(g.active.load(Ordering::SeqCst), 0);
        if !in_guard {
            tokio::time::timeout(std::time::Duration::from_secs(1), gate.closed.notified()).await?;
        }
        assert_eq!(f.http.request_count(), 2);
        f.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn time_spent_reading_http_body_is_not_given_again_to_guard() -> Result<()> {
    let g = Arc::new(ControlledGuard {
        block: false,
        entered: Default::default(),
        active: Default::default(),
    });
    let f = Fixture::start_options("automatic", false, false, Some(g.clone())).await?;
    let gate = Arc::new(http::ResponseGate::default());
    let mut response = http::Response::json(200, f.http.search_fixture());
    response.gate = Some((false, gate.clone()));
    f.http.enqueue("/api/v1/search", response);
    let app = f.app.clone();
    let session = f.a.session_id.clone();
    let start = tokio::time::Instant::now();
    let mut running = tokio::spawn(async move {
        app.session()
            .submit_prompt(session, "质保维修".into())
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.started.notified()).await?;
    // A deliberate budget timer, after the gate confirms the request is active.
    tokio::time::sleep_until(start + std::time::Duration::from_millis(300)).await;
    gate.release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(1), g.entered.notified()).await?;
    let result = tokio::time::timeout(std::time::Duration::from_millis(350), &mut running).await;
    if result.is_err() {
        running.abort();
        let _ = running.await;
        anyhow::bail!("guard reset the already spent automatic budget");
    }
    let r = result???;
    assert_eq!(r.task_lifecycle_state, "COMPLETED");
    assert_eq!(g.active.load(Ordering::SeqCst), 0);
    assert!(!messages(&f).contains("[Retrieved Knowledge]"));
    let e = event(&f).await?;
    assert_eq!(e["state"], "degraded");
    assert!(e["reason_codes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r == "knowledge.backend.timeout"));
    f.close().await
}
