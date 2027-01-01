#[path = "support/v0221_knowledge.rs"]
mod knowledge_fixture;
#[path = "support/v0221_runtime.rs"]
mod web_fixture;
use anyhow::Result;
use knowledge_fixture::RetrievalFixture;
use web_fixture::{search_response, RuntimeFixture};
use zen_agent_ports::ApprovalAuthorityStorePort;

#[tokio::test]
async fn expired_or_changed_original_binding_never_dispatches() -> Result<()> {
    for expired in [true, false] {
        let f = RuntimeFixture::start(vec![]).await?;
        let waiting = f.search(r#"{"query":"original"}"#).await?;
        let request_id = zen_agent_domain::ScopedApprovalRequestId::parse(
            waiting.approval_request_id.as_ref().unwrap(),
        )?;
        let mut binding = f
            .policy_authority
            .get_policy_tool_binding(&request_id)
            .await?
            .expect("policy binding");
        if expired {
            let mut web: serde_json::Value =
                serde_json::from_str(binding.web_binding_json.as_deref().unwrap())?;
            web["expires_at"] =
                serde_json::to_value(time::OffsetDateTime::now_utc() - time::Duration::seconds(1))?;
            binding.web_binding_json = Some(web.to_string());
        } else {
            binding.input_json = r#"{"query":"changed"}"#.to_owned();
        }
        f.policy_authority
            .overwrite_policy_tool_binding_for_test(&request_id, &serde_json::to_string(&binding)?)
            .await?;
        let error = f
            .app
            .task()
            .respond_approval(
                waiting.approval_request_id.unwrap(),
                "approve".into(),
                "original".into(),
            )
            .await
            .expect_err("invalid binding fails");
        assert!(error.to_string().contains(if expired {
            "web.approval_expired"
        } else {
            "web.approval_changed"
        }));
        let calls = f.app.task().list_task_tool_calls(waiting.task_id).await?;
        assert!(calls.iter().all(|call| call.lifecycle_state != "SUCCEEDED"));
        assert_eq!(f.http.request_count(), 0);
        assert_eq!(f.pool.secrets.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
    Ok(())
}

#[tokio::test]
async fn web_requires_original_approval_and_dispatches_real_http_exactly_once() -> Result<()> {
    let f = RuntimeFixture::start(vec![search_response()]).await?;
    assert!(f
        .app
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|t| t.name == "native.web.search"));
    let waiting = f
        .search(r#"{"query":"Rust 中文文档","include_domains":["docs.rs"]}"#)
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(f.http.request_count(), 0);
    assert_eq!(f.pool.secrets.load(std::sync::atomic::Ordering::SeqCst), 0);
    let result = f
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "exact call".into(),
        )
        .await?;
    assert_eq!(f.http.request_count(), 1);
    assert_eq!(f.http.requests()[0].body["query"], "Rust 中文文档");
    let calls = f.app.task().list_task_tool_calls(result.task_id).await?;
    assert_eq!(calls[0].lifecycle_state, "SUCCEEDED");
    assert!(calls[0].output_json.as_ref().unwrap().contains("真实来源"));
    Ok(())
}

#[tokio::test]
async fn denied_web_approval_never_resolves_secret_or_dispatches() -> Result<()> {
    let f = RuntimeFixture::start(vec![]).await?;
    let waiting = f.search(r#"{"query":"Rust"}"#).await?;
    let result = f
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "deny".into(),
            "declined".into(),
        )
        .await?;
    assert_eq!(result.approval_state, "DENIED");
    assert_eq!(f.http.request_count(), 0);
    assert_eq!(f.pool.secrets.load(std::sync::atomic::Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn credential_scope_changes_after_approval_request_fail_before_dispatch() -> Result<()> {
    let f = RuntimeFixture::start(vec![]).await?;
    let waiting = f.search(r#"{"query":"Rust"}"#).await?;
    f.pool
        .provider_scope
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let task_id = waiting.task_id.clone();
    let error = f
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "original".into(),
        )
        .await
        .expect_err("original workflow reports failed retrieval");
    assert!(error.to_string().contains("web.credential_missing"));
    let calls = f.app.task().list_task_tool_calls(task_id).await?;
    assert_eq!(calls[0].lifecycle_state, "FAILED");
    assert!(calls[0]
        .output_json
        .as_ref()
        .unwrap()
        .contains("web.credential_missing"));
    assert_eq!(f.http.request_count(), 0);
    Ok(())
}

#[tokio::test]
async fn default_runtime_exposes_no_callable_retrieval_tools() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    assert!(!app
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|t| t.name.starts_with("native.web.") || t.name.starts_with("knowledge.")));
    Ok(())
}

#[tokio::test]
async fn configured_filesystem_knowledge_executes_through_original_tool_lifecycle() -> Result<()> {
    let f = RetrievalFixture::filesystem().await?;
    let tools = f.app.list_visible_tools_for_model().await?;
    assert!(tools.iter().any(|t| t.name == "knowledge.search"));
    assert!(!tools.iter().any(|t| t.name.starts_with("native.web.")));
    let reply = f
        .app
        .session()
        .submit_prompt(
            f.a.session_id.clone(),
            r#"tool:knowledge.search {"query":"知识库","backend_ids":["docs"],"top_k":2}"#.into(),
        )
        .await?;
    let calls = f.app.task().list_task_tool_calls(reply.task_id).await?;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].lifecycle_state, "SUCCEEDED");
    let output: serde_json::Value = serde_json::from_str(calls[0].output_json.as_ref().unwrap())?;
    assert!(output.to_string().contains("知识库"));
    let reference = output["hits"][0]["reference_id"]
        .as_str()
        .expect("issued reference");
    let fetch = f
        .app
        .session()
        .submit_prompt(
            f.a.session_id.clone(),
            format!(
                "tool:knowledge.fetch {}",
                serde_json::json!({"reference_id":reference})
            ),
        )
        .await?;
    let fetched = f.app.task().list_task_tool_calls(fetch.task_id).await?;
    assert_eq!(fetched[0].lifecycle_state, "SUCCEEDED");
    assert!(fetched[0].output_json.as_ref().unwrap().contains("知识库"));
    assert_eq!(f.fetches(), 1);
    Ok(())
}

fn workbench_policy(limit: usize) -> zen_agent_app::WebSearchPolicyOverrides {
    zen_agent_app::WebSearchPolicyOverrides {
        max_results: limit,
        safe_search: "moderate".into(),
        allowed_domains: vec!["docs.rs".into()],
        blocked_domains: vec!["blocked.example".into()],
    }
}

#[tokio::test]
async fn workbench_search_approves_and_dispatches_the_same_effective_request() -> Result<()> {
    for input in [
        r#"{"query":"one","max_results":8}"#,
        r#"{"queries":["one","two"],"max_results":8,"include_domains":["docs.rs","other.example"]}"#,
    ] {
        let f = RuntimeFixture::build(
            vec![search_response(), search_response()],
            web_fixture::http::config(2097152),
            None,
            |deps| std::future::ready(deps.with_search_policy_overrides(workbench_policy(5))),
        )
        .await?;
        let waiting = f.search(input).await?;
        assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
        assert_eq!(f.http.request_count(), 0);
        f.app
            .task()
            .respond_approval(
                waiting.approval_request_id.unwrap(),
                "approve".into(),
                "once".into(),
            )
            .await?;
        assert_eq!(
            f.http.request_count(),
            if input.contains("queries") { 2 } else { 1 }
        );
        for request in f.http.requests() {
            assert_eq!(request.body["max_results"], 5);
            assert_eq!(
                request.body["include_domains"],
                serde_json::json!(["docs.rs"])
            );
            assert_eq!(
                request.body["exclude_domains"],
                serde_json::json!(["blocked.example"])
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn workbench_policy_drift_does_not_consume_or_orphan_the_approval() -> Result<()> {
    let f = RuntimeFixture::build(vec![], web_fixture::http::config(2097152), None, |deps| {
        std::future::ready(deps.with_search_policy_overrides(workbench_policy(5)))
    })
    .await?;
    let waiting = f.search(r#"{"query":"one","max_results":4}"#).await?;
    let id = waiting.approval_request_id.unwrap();
    // Both policies accept four results. An approval still belongs to its original policy.
    let next = f
        .web
        .snapshot()
        .unwrap()
        .with_search_policy_overrides(workbench_policy(6));
    f.web.replace(Some(next));
    let err = f
        .app
        .task()
        .respond_approval(id.clone(), "approve".into(), "once".into())
        .await
        .expect_err("the approved policy changed");
    assert!(err.to_string().contains("web.approval_changed"), "{err}");
    assert_eq!(
        f.app
            .task()
            .list_session_approvals(f.session.clone(), true)
            .await?
            .len(),
        1
    );
    f.app
        .task()
        .respond_approval(id, "deny".into(), "discard stale request".into())
        .await?;
    assert_eq!(f.http.request_count(), 0);
    assert_eq!(f.pool.secrets.load(std::sync::atomic::Ordering::SeqCst), 0);
    Ok(())
}
