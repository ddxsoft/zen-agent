#[path = "support/v0221_retrieval.rs"]
mod support;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use support::*;
use zen_agent_app::retrieval_test_support::*;
use zen_agent_domain::*;

fn bytes(value: &Value) -> usize {
    serde_json::to_vec(value).unwrap().len()
}
fn collect(
    store: &WebSnapshotStore,
    s: &RetrievalScope,
    contents: &[String],
    budget: usize,
) -> Vec<String> {
    let mut r = result(contents);
    for (index, page) in r.pages.iter_mut().enumerate() {
        let url = format!("https://example.com/{}/{index}", "u".repeat(220));
        let hash = format!("{:x}", Sha256::digest(url.as_bytes()));
        page.url = url.clone();
        page.citation.title = KnowledgeTitle::new(&url).unwrap();
        page.citation.reference.uri = Some(KnowledgeUri::new(url).unwrap());
        page.citation.reference.source_id = KnowledgeSourceId::new(format!("web.{hash}")).unwrap();
        page.citation.reference.document_id =
            KnowledgeDocumentId::new(format!("url.{hash}")).unwrap();
    }
    let prepared = store.prepare(s, r, 1, now()).unwrap();
    let mut value = project_initial_web_fetch(store, s, &prepared, budget, now()).unwrap();
    let id = prepared.commit(now()).unwrap();
    let mut reconstructed = vec![String::new(); contents.len()];
    let mut calls = 0;
    loop {
        assert!(bytes(&value) <= budget);
        assert_eq!(value["snapshot_id"], id.as_str());
        for page in value["pages"].as_array().unwrap() {
            let index = page["url"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let content = page["content"].as_str().unwrap();
            assert!(!content.is_empty());
            assert_eq!(
                page["offset_bytes"].as_u64().unwrap() as usize,
                reconstructed[index].len()
            );
            assert_eq!(
                page["returned_bytes"].as_u64().unwrap() as usize,
                content.len()
            );
            reconstructed[index].push_str(content);
            assert_eq!(
                page["next_offset_bytes"].as_u64().unwrap() as usize,
                reconstructed[index].len()
            );
        }
        let Some(token) = value["next_cursor"].as_str() else {
            break;
        };
        calls += 1;
        assert!(calls < 512);
        value = project_web_fetch(store, s, token, budget, now()).unwrap();
        assert_eq!(value["usage"]["budget_charged_credits"], 0);
    }
    reconstructed
}
#[test]
fn utf8_and_json_escaping_reconstruct_exactly_at_both_output_limits() {
    let contents = vec![
        format!("{}中", "a".repeat(65535)),
        "中\"\\\u{0001}\n".repeat(4000),
    ];
    for budget in [4096, 65536] {
        assert_eq!(
            collect(&WebSnapshotStore::default(), &scope("a"), &contents, budget),
            contents
        );
    }
}
#[test]
fn five_pages_and_metadata_do_not_lose_or_repeat_text() {
    let contents: Vec<_> = (0..5)
        .map(|i| format!("页{i}\\\"中文").repeat(1800))
        .collect();
    for budget in [4096, 65536] {
        assert_eq!(
            collect(&WebSnapshotStore::default(), &scope("a"), &contents, budget),
            contents
        );
    }
}
#[test]
fn source_limit_remains_visible_at_eof_without_cursor() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let mut r = result(&["保留前缀".into()]);
    r.pages[0].source_truncated = true;
    let p = store.prepare(&s, r, 1, now()).unwrap();
    let v = project_initial_web_fetch(&store, &s, &p, 4096, now()).unwrap();
    assert!(v["next_cursor"].is_null());
    assert_eq!(v["partial_reason"], "source_limit");
    assert_eq!(v["truncated"], true);
    assert_eq!(v["pages"][0]["content_truncated"], true);
}
#[test]
fn failures_are_complete_on_first_projection_and_state_survives_continuation() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let mut r = result(&["x".repeat(12000)]);
    r.failures = vec![WebFailure {
        url: "https://example.com/fail".into(),
        reason_code: "web.extract_failed".into(),
        retryable: false,
    }];
    let p = store.prepare(&s, r, 1, now()).unwrap();
    let v = project_initial_web_fetch(&store, &s, &p, 4096, now()).unwrap();
    assert_eq!(v["state"], "partial");
    assert_eq!(v["failures"].as_array().unwrap().len(), 1);
    let token = v["next_cursor"].as_str().unwrap().to_owned();
    p.commit(now()).unwrap();
    let v = project_web_fetch(&store, &s, &token, 4096, now()).unwrap();
    assert_eq!(v["failure_count"], 1);
    assert_eq!(v["state"], "partial");
    assert_eq!(v["failures"], json!([]));
}
#[test]
fn all_failed_and_large_failure_identity_are_not_empty_success() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let failures: Vec<_> = (0..5)
        .map(|i| WebFailure {
            url: format!("https://example.com/{i}{}", "u".repeat(1100)),
            reason_code: "web.extract_failed".into(),
            retryable: false,
        })
        .collect();
    let p = store
        .prepare(
            &s,
            WebExtractResult {
                pages: vec![],
                failures: failures.clone(),
                usage: ProviderUsage::default(),
            },
            1,
            now(),
        )
        .unwrap();
    assert_eq!(
        reason(project_initial_web_fetch(&store, &s, &p, 4096, now())),
        "retrieval.output_budget_too_small"
    );
    let v = project_initial_web_fetch(&store, &s, &p, 65536, now()).unwrap();
    assert_eq!(v["state"], "failed");
    assert_eq!(v["failures"], json!(failures));
    assert_eq!(v["failure_count"], 5);
    assert!(v["next_cursor"].is_null());
}
#[test]
fn metadata_too_large_does_not_truncate_identity_or_publish_prepared() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let mut r = result(&["x".into()]);
    let url = format!("https://example.com/{}", "x".repeat(1950));
    r.pages[0].url = url.clone();
    r.pages[0].citation.reference.uri = Some(KnowledgeUri::new(&url).unwrap());
    let p = store.prepare(&s, r, 1, now()).unwrap();
    assert_eq!(
        reason(project_initial_web_fetch(&store, &s, &p, 4096, now())),
        "retrieval.output_budget_too_small"
    );
    assert_eq!(store.usage().cursors, 0);
    drop(p);
    assert_eq!(store.usage().snapshots, 0);
}
#[test]
fn cursor_replay_keeps_position_and_larger_budget_returns_more() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let p = store
        .prepare(&s, result(&["中\"".repeat(20000)]), 1, now())
        .unwrap();
    let first = project_initial_web_fetch(&store, &s, &p, 4096, now()).unwrap();
    let token = first["next_cursor"].as_str().unwrap().to_owned();
    p.commit(now()).unwrap();
    let a = project_web_fetch(&store, &s, &token, 4096, now()).unwrap();
    let b = project_web_fetch(&store, &s, &token, 4096, now()).unwrap();
    assert_eq!(a, b);
    let big = project_web_fetch(&store, &s, &token, 65536, now()).unwrap();
    assert_eq!(
        a["pages"][0]["offset_bytes"],
        big["pages"][0]["offset_bytes"]
    );
    assert!(big["pages"][0]["returned_bytes"].as_u64() > a["pages"][0]["returned_bytes"].as_u64());
}
#[test]
fn scoped_unknown_expired_and_uncommitted_projection_are_rejected() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let other = scope("b");
    let p = store
        .prepare(&s, result(&["x".repeat(10000)]), 1, now())
        .unwrap();
    assert_eq!(
        reason(project_initial_web_fetch(&store, &other, &p, 4096, now())),
        "web.cursor_expired"
    );
    let v = project_initial_web_fetch(&store, &s, &p, 4096, now()).unwrap();
    let token = v["next_cursor"].as_str().unwrap().to_owned();
    assert_eq!(
        reason(project_web_fetch(&store, &s, &token, 4096, now())),
        "web.cursor_expired"
    );
    p.commit(now()).unwrap();
    assert_eq!(
        reason(project_web_fetch(&store, &other, &token, 4096, now())),
        "web.cursor_expired"
    );
    assert_eq!(
        reason(project_web_fetch(&store, &s, "forged", 4096, now())),
        "web.cursor_expired"
    );
    assert_eq!(
        reason(project_web_fetch(
            &store,
            &s,
            &token,
            4096,
            now() + time::Duration::minutes(15)
        )),
        "web.cursor_expired"
    );
}
#[test]
fn cursor_limit_is_error_not_false_eof() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let p = store
        .prepare(&s, result(&["x".repeat(10000)]), 1, now())
        .unwrap();
    for offset in 0..512 {
        issue_snapshot_cursor(&store, &s, p.id(), 0, offset, now()).unwrap();
    }
    assert_eq!(
        reason(project_initial_web_fetch(&store, &s, &p, 4096, now())),
        "web.cursor_limit_exceeded"
    );
    drop(p);
    assert_eq!(store.usage().cursors, 0);
}
fn search_result(count: usize, len: usize) -> WebSearchResult {
    let pages = result(&vec!["x".repeat(len); count.min(5)]).pages;
    WebSearchResult {
        items: pages
            .into_iter()
            .enumerate()
            .map(|(i, p)| WebSearchItem {
                rank: i as u32 + 1,
                title: "title".into(),
                url: p.url,
                excerpt: p.content,
                published_at: None,
                citation: p.citation,
            })
            .collect(),
        filtered_count: 2,
        truncated: false,
        usage: ProviderUsage {
            provider_reported_credits: Some(0),
            provider_request_id: Some("search-id".into()),
        },
    }
}
#[test]
fn search_trims_whole_items_with_citation_and_preserves_usage() {
    let input: WebSearchInput =
        serde_json::from_value(json!({"query":"test","max_output_bytes":4096})).unwrap();
    let r = search_result(5, 700);
    let v = project_web_search(&input, &r, 1).unwrap();
    assert!(bytes(&v) <= 4096);
    let count = v["returned_count"].as_u64().unwrap() as usize;
    assert!(count > 0 && count < 5);
    assert_eq!(v["results"][0]["citation"], json!(r.items[0].citation));
    assert_eq!(v["usage"]["provider_reported_credits"], 0);
    assert_eq!(v["usage"]["budget_charged_credits"], 1);
    assert_eq!(v["usage"]["accounting"], "conservative");
    assert_eq!(v["truncated"], true);
    assert_eq!(
        reason(project_web_search(&input, &search_result(1, 8192), 1)),
        "retrieval.output_budget_too_small"
    );
    assert_eq!(
        project_web_search(&input, &search_result(0, 0), 1).unwrap()["state"],
        "zero_match"
    );
}
#[test]
fn all_projection_output_parameters_are_strict() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let p = store.prepare(&s, result(&["x".into()]), 1, now()).unwrap();
    for budget in [4095, 65537] {
        assert_eq!(
            reason(project_initial_web_fetch(&store, &s, &p, budget, now())),
            "retrieval.invalid_argument"
        );
    }
}
#[cfg(feature = "web-test-fixture")]
#[path = "../../zen-agent-adapters/tests/support/v0221_tavily.rs"]
mod tavily_support;
#[cfg(feature = "web-test-fixture")]
#[tokio::test]
async fn real_http_change_does_not_refresh_cursor_snapshot() {
    use tavily_support::{FixtureResponse, TavilyFixture};
    use zen_agent_ports::WebRetrievalPort;
    let old = "old中".repeat(6000);
    let f=TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[{"url":"https://example.com/0","raw_content":old}],"failed_results":[]})),FixtureResponse::json(json!({"results":[{"url":"https://example.com/0","raw_content":"new"}],"failed_results":[]}))]).unwrap();
    let adapter = tavily_support::adapter(&f);
    let request = || WebExtractRequest {
        input: serde_json::from_value(json!({"urls":["https://example.com/0"]})).unwrap(),
        deadline: tavily_support::deadline(),
    };
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let p = store
        .prepare(&s, adapter.extract(request()).await.unwrap(), 1, now())
        .unwrap();
    let mut v = project_initial_web_fetch(&store, &s, &p, 4096, now()).unwrap();
    let id = p.commit(now()).unwrap();
    let mut reconstructed = String::new();
    assert!(v["next_cursor"].is_string());
    loop {
        assert!(bytes(&v) <= 4096);
        reconstructed.push_str(v["pages"][0]["content"].as_str().unwrap());
        let Some(token) = v["next_cursor"].as_str() else {
            break;
        };
        v = project_web_fetch(&store, &s, token, 4096, now()).unwrap();
    }
    assert_eq!(reconstructed, old);
    assert_eq!(f.request_count(), 1);
    assert_eq!(
        adapter.extract(request()).await.unwrap().pages[0].content,
        "new"
    );
    assert_eq!(f.request_count(), 2);
    assert_eq!(
        store.lookup(&s, id.as_str(), now()).unwrap().result().pages[0].content,
        old
    );
}
