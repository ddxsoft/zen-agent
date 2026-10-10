#![cfg(feature = "web-test-fixture")]
#[path = "support/v0221_tavily.rs"]
mod support;
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use support::*;
use zen_agent_adapters::{web_test_support::TavilyTransportProbe, TavilyWebRetrieval};
use zen_agent_domain::RetrievalError;

fn probe(f: &TavilyFixture, cap: u64) -> TavilyTransportProbe {
    TavilyTransportProbe::new(config(cap), FixturePool::ready(), &f.endpoint()).unwrap()
}
#[tokio::test]
async fn real_post_uses_bearer_path_json_and_releases_connections() {
    let fixture =
        TavilyFixture::start(vec![FixtureResponse::json(json!({"中文":"quote\"\\"}))]).unwrap();
    let active = fixture.active_counter();
    let pool = FixturePool::ready();
    let transport =
        TavilyTransportProbe::new(config(2097152), pool.clone(), &fixture.endpoint()).unwrap();
    assert_eq!(
        transport
            .post("/search", json!({"query":"中文"}), deadline())
            .await
            .unwrap(),
        json!({"中文":"quote\"\\"})
    );
    let captured = fixture.requests();
    assert_eq!(captured[0].path, "/search");
    assert_eq!(captured[0].body, json!({"query":"中文"}));
    assert_eq!(
        captured[0].headers.get("authorization").map(String::as_str),
        Some("Bearer fixture-tavily-secret")
    );
    assert!(!captured[0].headers.contains_key("cookie"));
    assert_eq!(pool.calls.load(Ordering::SeqCst), 1);
    drop(transport);
    drop(fixture);
    assert_eq!(active.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn rejects_declared_oversize_before_reading_body() {
    let mut response = FixtureResponse::json(json!({}));
    response.declared_length = Some(2097153);
    response.delay_millis = 100;
    let fixture = TavilyFixture::start(vec![response]).unwrap();
    let transport = probe(&fixture, 2097152);
    assert_eq!(
        code(
            &transport
                .post("/search", json!({}), deadline())
                .await
                .unwrap_err()
        ),
        "web.response_limit_exceeded"
    );
    assert_eq!(transport.retained_response_bytes(), 0);
}
#[tokio::test]
async fn missing_length_and_chunked_oversize_retain_only_cap_plus_one() {
    for chunked in [false, true] {
        let mut response = FixtureResponse::json(json!({"large":"x".repeat(2097153)}));
        response.declared_length = None;
        response.chunked = chunked;
        let fixture = TavilyFixture::start(vec![response]).unwrap();
        let transport = probe(&fixture, 2097152);
        assert_eq!(
            code(
                &transport
                    .post("/search", json!({}), deadline())
                    .await
                    .err()
                    .expect("oversize accepted")
            ),
            "web.response_limit_exceeded"
        );
        assert_eq!(transport.retained_response_bytes(), 2097153);
    }
}
#[tokio::test]
async fn deceptive_length_and_invalid_json_are_sanitized() {
    let mut deceptive = FixtureResponse::bytes(b"{}".to_vec());
    deceptive.declared_length = Some(99);
    for response in [
        deceptive,
        FixtureResponse::bytes(format!("raw-body-error {SECRET}").into_bytes()),
    ] {
        let fixture = TavilyFixture::start(vec![response]).unwrap();
        let err = probe(&fixture, 2097152)
            .post("/search", json!({}), deadline())
            .await
            .unwrap_err();
        assert!(err.downcast_ref::<RetrievalError>().is_some());
        assert!(!format!("{err:?}").contains(SECRET));
    }
}
#[tokio::test]
async fn redirect_and_error_body_never_follow_or_echo_secret() {
    for status in [302, 401] {
        let mut response =
            FixtureResponse::bytes(format!("raw-body-error Authorization {SECRET}").into_bytes());
        response.status = status;
        response.location = Some("/search".into());
        let fixture =
            TavilyFixture::start(vec![response, FixtureResponse::json(json!({}))]).unwrap();
        let err = probe(&fixture, 2097152)
            .post("/search", json!({}), deadline())
            .await
            .unwrap_err();
        assert!(err.downcast_ref::<RetrievalError>().is_some());
        assert!(!format!("{err:?}").contains(SECRET));
        assert_eq!(fixture.request_count(), 1);
    }
}
#[tokio::test]
async fn deadline_includes_slow_body_and_secret_resolution() {
    let mut response = FixtureResponse::json(json!({"content":"中文".repeat(50)}));
    response.chunk_bytes = 2;
    response.delay_millis = 10;
    let fixture = TavilyFixture::start(vec![response]).unwrap();
    let transport = probe(&fixture, 2097152);
    let started = std::time::Instant::now();
    assert_eq!(
        code(
            &transport
                .post(
                    "/search",
                    json!({}),
                    time::OffsetDateTime::now_utc() + time::Duration::milliseconds(40)
                )
                .await
                .unwrap_err()
        ),
        "web.timeout"
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    let pool = Arc::new(FixturePool {
        fail: false,
        delay_millis: 200,
        calls: AtomicUsize::new(0),
    });
    let transport = TavilyTransportProbe::new(config(2097152), pool, &fixture.endpoint()).unwrap();
    let calls = fixture.request_count();
    assert_eq!(
        code(
            &transport
                .post(
                    "/extract",
                    json!({}),
                    time::OffsetDateTime::now_utc() + time::Duration::milliseconds(20)
                )
                .await
                .unwrap_err()
        ),
        "web.timeout"
    );
    assert_eq!(fixture.request_count(), calls);
}
#[tokio::test]
async fn secret_failure_and_expired_deadline_make_zero_http_calls() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({}))]).unwrap();
    let pool = Arc::new(FixturePool {
        fail: true,
        delay_millis: 0,
        calls: AtomicUsize::new(0),
    });
    let transport = TavilyTransportProbe::new(config(2097152), pool, &fixture.endpoint()).unwrap();
    let err = transport
        .post("/search", json!({}), deadline())
        .await
        .unwrap_err();
    assert_eq!(code(&err), "web.credential_rejected");
    assert!(!format!("{err:?}").contains(SECRET));
    let err = transport
        .post(
            "/search",
            json!({}),
            time::OffsetDateTime::now_utc() - time::Duration::seconds(1),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&err), "web.timeout");
    assert_eq!(fixture.request_count(), 0);
}
#[tokio::test]
async fn fixture_constructor_accepts_only_literal_loopback_and_fixed_paths() {
    for endpoint in [
        "https://api.tavily.com",
        "http://localhost:8080",
        "http://127.0.0.1:80/path",
        "http://user@127.0.0.1:80",
        "http://127.0.0.1:80?key=x",
        "http://127.0.0.1:80#x",
    ] {
        assert!(
            TavilyWebRetrieval::new_for_fixture(config(2097152), FixturePool::ready(), endpoint)
                .is_err(),
            "unsafe fixture endpoint accepted"
        );
    }
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({}))]).unwrap();
    assert!(probe(&fixture, 2097152)
        .post("/other", json!({}), deadline())
        .await
        .is_err());
    assert_eq!(fixture.request_count(), 0);
}
