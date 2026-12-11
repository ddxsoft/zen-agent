#![cfg(feature = "web-test-fixture")]

#[path = "support/v0221_runtime.rs"]
mod fixture;

use anyhow::Result;
use fixture::{http::FixtureResponse, search_response, RuntimeFixture};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{SqliteWebResultCache, WebCacheScope, WebCacheValue};
use zen_agent_domain::{UserId, WebPageSource, WorkspaceId};

fn scope(workspace: &str) -> WebCacheScope {
    WebCacheScope {
        workspace_id: WorkspaceId(workspace.into()),
        owner_id: UserId(uuid::Uuid::new_v4()),
    }
}

fn page(text: String, now: OffsetDateTime) -> Result<WebCacheValue> {
    let page = serde_json::from_value::<WebPageSource>(serde_json::json!({
        "url": "https://docs.rs/guide",
        "content": text,
        "format": "markdown",
        "source_truncated": false,
        "citation": {
            "reference": {
                "backend_id": "tavily", "source_id": "docs", "document_id": "guide", "uri": "https://docs.rs/guide",
            },
            "title": "Guide", "kind": "extracted_page", "fetched_at": now, "provider": "tavily",
        },
    }))?;
    Ok(WebCacheValue::Extract(page))
}

#[tokio::test]
async fn cache_persists_and_clearing_fences_writes_for_only_the_selected_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("results.sqlite3");
    let now = OffsetDateTime::UNIX_EPOCH + Duration::days(30);
    let owner = scope("shared");
    let member = scope("shared");
    let other_workspace = WebCacheScope {
        workspace_id: WorkspaceId("other".into()),
        ..owner.clone()
    };
    let key = ["page".to_owned()];
    let items = [(key[0].clone(), page("example".into(), now)?, 60)];

    let store = SqliteWebResultCache::open(&path, 1024 * 1024, now).await?;
    let (generation, hits) = store.lookup(&owner, &key, now).await?;
    assert!(hits[0].is_none());
    store.put(&owner, generation, &items, now).await?;
    assert!(store.lookup(&member, &key, now).await?.1[0].is_none());
    assert!(store.lookup(&other_workspace, &key, now).await?.1[0].is_none());
    store.put(&member, 0, &items, now).await?;
    drop(store);

    let later = now + Duration::seconds(1);
    let store = SqliteWebResultCache::open(&path, 1024 * 1024, later).await?;
    let (before_clear, hits) = store.lookup(&owner, &key, later).await?;
    assert!(
        matches!(&hits[0], Some((WebCacheValue::Extract(page), stored_at))
        if page.content == "example" && *stored_at == now.unix_timestamp())
    );
    assert_eq!(store.clear(&owner).await?, 1);
    store.put(&owner, before_clear, &items, later).await?;
    let (after_clear, hits) = store.lookup(&owner, &key, later).await?;
    assert_ne!(after_clear, before_clear);
    assert!(hits[0].is_none());
    assert_eq!(store.stats(&member, later).await?.entries, 1);
    store.put(&owner, after_clear, &items, later).await?;
    assert_eq!(store.stats(&owner, later).await?.entries, 1);
    drop(store);

    let expired = later + Duration::seconds(60);
    let store = SqliteWebResultCache::open(&path, 1024 * 1024, expired).await?;
    assert!(store.lookup(&owner, &key, expired).await?.1[0].is_none());
    assert_eq!(
        store.clear(&owner).await?,
        0,
        "startup physically removed the expired row"
    );
    Ok(())
}

#[tokio::test]
async fn capacity_evicts_least_recently_used_and_skips_oversize_entries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let now = OffsetDateTime::UNIX_EPOCH + Duration::days(30);
    let owner = scope("local");
    let store = SqliteWebResultCache::open(&dir.path().join("results.sqlite3"), 2500, now).await?;
    let keys = [
        String::from("a"),
        String::from("b"),
        String::from("c"),
        String::from("oversize"),
    ];
    let value = page("x".repeat(500), now)?;
    store
        .put(&owner, 0, &[(keys[0].clone(), value.clone(), 60)], now)
        .await?;
    store
        .put(
            &owner,
            0,
            &[(keys[1].clone(), value.clone(), 60)],
            now + Duration::seconds(1),
        )
        .await?;
    assert!(store
        .lookup(&owner, &keys[..1], now + Duration::seconds(2))
        .await?
        .1[0]
        .is_some());
    store
        .put(
            &owner,
            0,
            &[
                (keys[2].clone(), value, 60),
                (keys[3].clone(), page("x".repeat(1024 * 1024), now)?, 60),
            ],
            now + Duration::seconds(3),
        )
        .await?;
    let (_, hits) = store
        .lookup(&owner, &keys, now + Duration::seconds(4))
        .await?;
    assert!(hits[0].is_some() && hits[1].is_none() && hits[2].is_some() && hits[3].is_none());
    Ok(())
}

async fn approve(fixture: &RuntimeFixture, name: &str, input: Value) -> Result<Value> {
    let requests_before_approval = fixture.http.request_count();
    let waiting = fixture
        .app
        .session()
        .submit_prompt(fixture.session.clone(), format!("tool:{name} {input}"))
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(fixture.http.request_count(), requests_before_approval);
    let result = fixture
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "cache test".into(),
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
async fn approval_still_required_for_full_and_partial_hits() -> Result<()> {
    use zen_agent_domain::{
        PromptGuardReasonCode, PromptGuardSourceKind, PromptGuardVerdict, PromptGuardVerdictOutcome,
    };
    use zen_agent_ports::{PromptGuardPort, PromptGuardRequest};

    #[derive(Default)]
    struct UpdatedWebGuard(AtomicBool);

    #[async_trait::async_trait]
    impl PromptGuardPort for UpdatedWebGuard {
        async fn evaluate_prompt(&self, request: PromptGuardRequest) -> Result<PromptGuardVerdict> {
            if self.0.load(Ordering::SeqCst)
                && request.source_kind == PromptGuardSourceKind::ToolResultReentry
                && request.source_text.contains("真实来源的中文内容")
            {
                return PromptGuardVerdict::new(
                    PromptGuardVerdictOutcome::Review,
                    PromptGuardReasonCode::PossiblePromptInjection,
                    request.source_kind,
                    72,
                    "updated fixture guard",
                );
            }
            PromptGuardVerdict::allow(request.source_kind, "fixture allow")
        }
    }

    let dir = tempfile::tempdir()?;
    let cache_path = dir.path().join("results.sqlite3");
    let extract_response = |url: &str| {
        FixtureResponse::json(json!({
            "results":[{"url":url,"title":"Guide","raw_content":"A guide to the requested topic."}],
            "failed_results":[], "usage":{"credits":1},
        }))
    };
    let first = "https://docs.rs/guide";
    let second = "https://docs.rs/more";
    let guard = Arc::new(UpdatedWebGuard::default());
    let fixture = RuntimeFixture::build(
        vec![
            search_response(),
            search_response(),
            extract_response(first),
            extract_response(second),
        ],
        fixture::http::config(2097152),
        Some(guard.clone()),
        |deps| async move { deps.with_web_result_cache_database(&cache_path).await },
    )
    .await?;

    let cold = approve(&fixture, "native.web.search", json!({"query":"guide"})).await?;
    assert_eq!(cold["usage"]["budget_charged_credits"], 1);
    let hit = approve(
        &fixture,
        "native.web.search",
        json!({"query":"guide", "max_output_bytes":4096}),
    )
    .await?;
    assert_eq!(fixture.http.request_count(), 1);
    assert_eq!(hit["usage"]["cache"]["hit"], true);
    assert_eq!(hit["usage"]["budget_charged_credits"], 0);
    assert_eq!(hit["dispatched"], false);
    assert!(
        hit["provider_request_id"].is_null() && hit["usage"]["provider_reported_credits"].is_null()
    );
    guard.0.store(true, Ordering::SeqCst);
    let blocked = fixture.search(r#"{"query":"guide"}"#).await?;
    assert_eq!(blocked.task_lifecycle_state, "WAITING_APPROVAL");
    fixture
        .app
        .task()
        .respond_approval(
            blocked.approval_request_id.unwrap(),
            "approve".into(),
            "updated guard".into(),
        )
        .await
        .expect_err("the updated guard rejects the cached source");
    let calls = fixture
        .app
        .task()
        .list_task_tool_calls(blocked.task_id)
        .await?;
    let evidence = calls[0]
        .output_json
        .as_ref()
        .expect("failed retrieval evidence");
    assert!(evidence.contains("retrieval.content_blocked"), "{evidence}");
    assert!(!evidence.contains("真实来源的中文内容"));
    assert_eq!(
        fixture.http.request_count(),
        1,
        "a rejected hit is not a paid miss"
    );
    guard.0.store(false, Ordering::SeqCst);
    let mixed = approve(
        &fixture,
        "native.web.search",
        json!({"queries":["guide", "more"]}),
    )
    .await?;
    assert_eq!(fixture.http.requests()[1].body["query"], "more");
    assert_eq!(mixed["query_results"][0]["budget_charged_credits"], 0);
    assert_eq!(mixed["query_results"][1]["budget_charged_credits"], 1);

    approve(&fixture, "native.web.fetch", json!({"urls":[first]})).await?;
    let mixed = approve(
        &fixture,
        "native.web.fetch",
        json!({"urls":[first, second]}),
    )
    .await?;
    assert_eq!(fixture.http.requests()[3].body["urls"], json!([second]));
    assert_eq!(mixed["pages"][0]["url"], first);
    assert_eq!(mixed["usage"]["budget_charged_credits"], 1);
    let hit = approve(
        &fixture,
        "native.web.fetch",
        json!({"urls":[first, second]}),
    )
    .await?;
    assert_eq!(fixture.http.request_count(), 4);
    assert_eq!(hit["usage"]["cache"]["hit_count"], 2);
    assert_eq!(hit["usage"]["budget_charged_credits"], 0);
    assert_eq!(hit["dispatched"], false);
    Ok(())
}

#[tokio::test]
async fn startup_failure_degrades_to_approved_dispatch_and_disabled_cache_is_skipped() -> Result<()>
{
    let directory = tempfile::tempdir()?;
    for enabled in [true, false] {
        let mut profile = fixture::http::config(2097152).profile().clone();
        profile.cache.enabled = enabled;
        let path = directory.path().join(if enabled {
            "missing/results.sqlite3"
        } else {
            "disabled.sqlite3"
        });
        let cache_path = path.clone();
        let fixture = RuntimeFixture::build(
            vec![search_response()],
            (&profile).try_into()?,
            None,
            |deps| async move { deps.with_web_result_cache_database(&cache_path).await },
        )
        .await?;
        let output = approve(&fixture, "native.web.search", json!({"query":"guide"})).await?;
        assert!(!path.exists());
        assert_eq!(output["usage"]["budget_charged_credits"], 1);
        assert_eq!(fixture.http.request_count(), 1);
        if enabled {
            assert_eq!(output["usage"]["cache"]["unavailable"], true);
            assert_eq!(
                output["usage"]["cache"]["reason_code"],
                "web.cache_unavailable"
            );
        } else {
            assert!(output["usage"].get("cache").is_none());
        }
    }
    Ok(())
}
