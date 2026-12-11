#[path = "support/v0221_runtime.rs"]
mod web_fixture;

use anyhow::Result;
use serde_json::{json, Value};
use std::time::Duration;
use web_fixture::{http::FixtureResponse, search_response, RuntimeFixture};
use zen_agent_app::retrieval_test_support::{runtime_web_usage, WebCreditBudget};
use zen_agent_domain::WebSearchInput;
use zen_agent_ports::ApprovalAuthorityStorePort;

fn input_is_valid(value: Value) -> bool {
    serde_json::from_value::<WebSearchInput>(value)
        .map(|input| input.normalized().is_ok())
        .unwrap_or(false)
}

#[test]
fn batch_accepts_one_to_five_queries_after_trimming() {
    assert!(input_is_valid(
        json!({"queries":[" first ", "second", "first"]})
    ));
    assert!(input_is_valid(json!({"query":"single"})));
    for invalid in [
        json!({}),
        json!({"query":"first", "queries":["second"]}),
        json!({"query":"", "queries":["second"]}),
        json!({"queries":[]}),
        json!({"queries":["first", "  "]}),
        json!({"queries":["one","two","three","four","five","six"]}),
    ] {
        assert!(!input_is_valid(invalid.clone()), "accepted {invalid}");
    }
}

async fn approve(fixture: &RuntimeFixture, input: &str) -> Result<Value> {
    let waiting = fixture.search(input).await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(fixture.http.request_count(), 0);
    let result = fixture
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "bounded test search".into(),
        )
        .await?;
    let calls = fixture
        .app
        .task()
        .list_task_tool_calls(result.task_id)
        .await?;
    Ok(serde_json::from_str(
        calls[0].output_json.as_ref().unwrap(),
    )?)
}

#[tokio::test]
async fn duplicate_queries_and_urls_merge_with_associations_in_input_order() -> Result<()> {
    let fixture = RuntimeFixture::start(vec![search_response(), search_response()]).await?;
    let result = approve(
        &fixture,
        r#"{"queries":[" first ","second","first"],"max_results":1,"max_output_bytes":4096}"#,
    )
    .await?;
    let mut actual_queries: Vec<_> = fixture
        .http
        .requests()
        .into_iter()
        .map(|request| request.body["query"].as_str().unwrap().to_owned())
        .collect();
    actual_queries.sort();
    assert_eq!(actual_queries, ["first", "second"]);
    assert_eq!(result["returned_count"], 1);
    assert_eq!(
        result["results"][0]["matched_queries"],
        json!(["first", "second"])
    );
    assert_eq!(result["results"][0]["source_class"], "documentation");
    assert_eq!(result["results"][0].get("age_days"), Some(&Value::Null));
    assert_eq!(result["query_results"].as_array().unwrap().len(), 2);
    for query in result["query_results"].as_array().unwrap() {
        assert_eq!(query["state"], "ready");
        assert_eq!(query["returned_count"], 1);
    }
    assert_eq!(result["usage"]["budget_charged_credits"], 2);
    assert!(serde_json::to_vec(&result)?.len() <= 4096);
    Ok(())
}

#[tokio::test]
async fn one_provider_failure_keeps_other_results_and_charges_both_requests() -> Result<()> {
    let mut unavailable = FixtureResponse::json(json!({}));
    unavailable.status = 503;
    let fixture = RuntimeFixture::start(vec![unavailable, search_response()]).await?;
    let result = approve(&fixture, r#"{"queries":["first","second"]}"#).await?;
    assert_eq!(result["state"], "degraded");
    assert_eq!(result["returned_count"], 1);
    assert_eq!(result["usage"]["budget_charged_credits"], 2);
    let outcomes = result["query_results"].as_array().unwrap();
    let failed = outcomes
        .iter()
        .find(|query| query["state"] == "failed")
        .unwrap();
    assert_eq!(failed["returned_count"], 0);
    assert!(failed["reason_code"].as_str().is_some());
    assert_eq!(
        outcomes
            .iter()
            .filter(|query| query["state"] == "ready")
            .count(),
        1
    );
    Ok(())
}

#[test]
fn batch_reserves_both_limits_and_refunds_only_uncommitted_children() {
    let budget = WebCreditBudget::new(5, 6);
    let mut batch = budget
        .try_reserve_batch("workspace", "session", &[2, 2, 1])
        .unwrap();
    assert_eq!(budget.usage("workspace", "session").runtime_used, 5);
    assert!(budget
        .try_reserve_batch("workspace", "session", &[1])
        .is_err());
    assert!(budget
        .try_reserve_batch("workspace", "other", &[1, 1])
        .is_err());
    batch[0].mark_dispatched();
    batch[0].settle_reported(Some(0)).unwrap();
    drop(batch);
    assert_eq!(budget.usage("workspace", "session").session_used, 2);
    assert_eq!(budget.usage("workspace", "other").runtime_used, 2);
    let uncommitted = budget
        .try_reserve_batch("workspace", "other", &[2, 2])
        .unwrap();
    drop(uncommitted);
    assert_eq!(budget.usage("workspace", "session").runtime_used, 2);
}

#[tokio::test]
async fn reported_usage_is_validated_per_child_even_when_total_fits() -> Result<()> {
    let mut excessive = FixtureResponse::json(json!({"results":[], "usage":{"credits":2}}));
    excessive.delay_millis = 100;
    let zero = FixtureResponse::json(json!({"results":[], "usage":{"credits":0}}));
    let fixture = RuntimeFixture::start(vec![excessive, zero]).await?;
    let result = approve(&fixture, r#"{"queries":["first","second"]}"#).await?;
    assert_eq!(result["usage"]["budget_charged_credits"], 2);
    assert!(result["query_results"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |outcome| outcome["reason_code"] == "web.usage_contract_changed"
                && outcome["provider_reported_credits"] == 2
        ));
    Ok(())
}

#[tokio::test]
async fn changing_a_child_query_invalidates_the_original_approval() -> Result<()> {
    let fixture = RuntimeFixture::start(vec![]).await?;
    let waiting = fixture.search(r#"{"queries":["first","second"]}"#).await?;
    let approval_id = waiting.approval_request_id.unwrap();
    let request = zen_agent_domain::ScopedApprovalRequestId::parse(&approval_id)?;
    let mut binding = fixture
        .policy_authority
        .get_policy_tool_binding(&request)
        .await?
        .unwrap();
    binding.input_json = r#"{"queries":["first","changed"]}"#.into();
    fixture
        .policy_authority
        .overwrite_policy_tool_binding_for_test(&request, &serde_json::to_string(&binding)?)
        .await?;
    let failure = fixture
        .app
        .task()
        .respond_approval(approval_id, "approve".into(), "original batch".into())
        .await
        .expect_err("changed batch must fail");
    assert!(
        failure.to_string().contains("web.approval_changed"),
        "{failure:#}"
    );
    assert_eq!(fixture.http.request_count(), 0);
    Ok(())
}

#[tokio::test]
async fn over_budget_batch_never_dispatches_any_request() -> Result<()> {
    let mut config = web_fixture::http::config(2097152).profile().clone();
    config.session_credit_limit = 1;
    let fixture = RuntimeFixture::start_with_config(vec![], (&config).try_into()?).await?;
    let waiting = fixture.search(r#"{"queries":["one","two"]}"#).await?;
    let failure = fixture
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "bounded".into(),
        )
        .await
        .expect_err("budget must reject the complete batch");
    assert!(failure.to_string().contains("web.budget_exhausted"));
    assert_eq!(fixture.http.request_count(), 0);
    Ok(())
}

#[tokio::test]
async fn batch_timeout_keeps_two_dispatched_charges_and_releases_queued_children() -> Result<()> {
    let mut config = web_fixture::http::config(2097152).profile().clone();
    config.request_timeout_secs = 3;
    let responses = (0..5)
        .map(|_| {
            let mut response = search_response();
            response.delay_millis = 10_000;
            response
        })
        .collect();
    let fixture = RuntimeFixture::start_with_config(responses, (&config).try_into()?).await?;
    let waiting = fixture
        .search(r#"{"queries":["one","two","three","four","five"]}"#)
        .await?;
    let failure = fixture
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "bounded".into(),
        )
        .await
        .expect_err("the batch deadline expires");
    assert!(failure.to_string().contains("web.timeout"));
    let session = fixture
        .app
        .session()
        .get_session(fixture.session.clone())
        .await?
        .unwrap();
    let (usage, slots) = runtime_web_usage(&fixture.app, &session.workspace_id, &fixture.session);
    assert_eq!(fixture.http.request_count(), 2);
    assert_eq!(usage.session_used, 2);
    assert_eq!(slots, (8, 0));
    Ok(())
}

async fn wait_until(check: impl Fn() -> bool) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(Into::into)
}

fn held_search_responses(count: usize) -> Vec<FixtureResponse> {
    (0..count)
        .map(|_| {
            let mut response = search_response();
            response.delay_millis = 20_000;
            response
        })
        .collect()
}

#[tokio::test]
async fn cancel_after_two_dispatches_refunds_only_the_queued_queries() -> Result<()> {
    let fixture = RuntimeFixture::start(held_search_responses(2)).await?;
    let waiting = fixture
        .search(r#"{"queries":["one","two","three","four","five"]}"#)
        .await?;
    let session = fixture
        .app
        .session()
        .get_session(fixture.session.clone())
        .await?
        .unwrap();
    let approve = fixture.app.task();
    let session_api = fixture.app.session();
    let (outcome, cancellation) = tokio::join!(
        approve.respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "cancel during batch".into(),
        ),
        async {
            wait_until(|| fixture.http.request_count() == 2).await?;
            session_api
                .cancel_active_session_turn(
                    fixture.session.clone(),
                    "cancel search test".into(),
                    "cancel-running-search".into(),
                )
                .await
        },
    );
    assert!(cancellation?.is_some());
    assert!(outcome.is_err());
    let (usage, slots) = runtime_web_usage(&fixture.app, &session.workspace_id, &fixture.session);
    assert_eq!(fixture.http.request_count(), 2);
    assert_eq!(usage.session_used, 2);
    assert_eq!(slots, (8, 0));
    Ok(())
}

#[tokio::test]
async fn cancel_queued_batch_before_any_dispatch_while_global_slots_are_full() -> Result<()> {
    let fixture = RuntimeFixture::start(held_search_responses(8)).await?;
    let session_api = fixture.app.session();
    let task_api = fixture.app.task();
    let mut running = Vec::new();
    for _ in 0..4 {
        let session = session_api.start_session().await?.session_id;
        let awaiting = session_api
            .submit_prompt(
                session.clone(),
                r#"tool:native.web.search {"queries":["one","two"]}"#.into(),
            )
            .await?;
        running.push((session, awaiting.approval_request_id.unwrap()));
    }
    let queued = fixture
        .search(r#"{"queries":["three","four","five"]}"#)
        .await?
        .approval_request_id
        .unwrap();
    let workspace = session_api
        .get_session(fixture.session.clone())
        .await?
        .unwrap()
        .workspace_id;
    let (running_outcomes, queued_outcome) = tokio::join!(
        futures::future::join_all(running.iter().map(|(_, approval)| {
            task_api.respond_approval(approval.clone(), "approve".into(), "hold slots".into())
        })),
        async {
            wait_until(|| fixture.http.request_count() == 8).await?;
            let (result, canceled) = tokio::join!(
                task_api.respond_approval(queued, "approve".into(), "queued batch".into()),
                async {
                    wait_until(|| {
                        runtime_web_usage(&fixture.app, &workspace, &fixture.session)
                            .0
                            .session_used
                            == 3
                    })
                    .await?;
                    assert_eq!(fixture.http.request_count(), 8);
                    assert!(session_api
                        .cancel_active_session_turn(
                            fixture.session.clone(),
                            "cancel before dispatch".into(),
                            "cancel-queued-search".into(),
                        )
                        .await?
                        .is_some());
                    Ok::<_, anyhow::Error>(())
                },
            );
            canceled?;
            assert!(result.is_err());
            let (usage, slots) = runtime_web_usage(&fixture.app, &workspace, &fixture.session);
            assert_eq!(usage.session_used, 0);
            assert_eq!(usage.runtime_used, 8);
            assert_eq!(slots, (0, 4));
            for (session, _) in &running {
                assert!(session_api
                    .cancel_active_session_turn(
                        session.clone(),
                        "release fixture".into(),
                        format!("release-search-{session}"),
                    )
                    .await?
                    .is_some());
            }
            Ok::<_, anyhow::Error>(())
        },
    );
    queued_outcome?;
    assert!(running_outcomes.iter().all(Result::is_err));
    assert_eq!(fixture.http.request_count(), 8);
    assert_eq!(
        runtime_web_usage(&fixture.app, &workspace, &fixture.session).1,
        (8, 0)
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_batches_compete_for_the_same_runtime_budget() -> Result<()> {
    let mut config = web_fixture::http::config(2097152).profile().clone();
    config.runtime_credit_limit = 3;
    config.session_credit_limit = 3;
    let fixture = RuntimeFixture::start_with_config(
        vec![search_response(), search_response()],
        (&config).try_into()?,
    )
    .await?;
    let sessions = fixture.app.session();
    let left = fixture.search(r#"{"queries":["one","two"]}"#).await?;
    let right = sessions
        .submit_prompt(
            sessions.start_session().await?.session_id,
            r#"tool:native.web.search {"queries":["three","four"]}"#.into(),
        )
        .await?;
    let gate = tokio::sync::Barrier::new(2);
    let run = |approval| async {
        gate.wait().await;
        fixture
            .app
            .task()
            .respond_approval(approval, "approve".into(), "competing batch".into())
            .await
    };
    let (left, right) = tokio::join!(
        run(left.approval_request_id.unwrap()),
        run(right.approval_request_id.unwrap())
    );
    let failed = match (left, right) {
        (Ok(_), Err(error)) | (Err(error), Ok(_)) => error,
        outcomes => panic!("expected a single successful batch, got {outcomes:?}"),
    };
    assert!(failed.to_string().contains("web.budget_exhausted"));
    assert_eq!(fixture.http.request_count(), 2);
    Ok(())
}
