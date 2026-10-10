use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use time::{Duration, OffsetDateTime};
use tokio::sync::Barrier;
use tokio_util::sync::CancellationToken;
use zen_agent_app::retrieval_test_support::{WebConcurrency, WebCreditBudget};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn twenty_simultaneous_reservations_admit_only_ten() {
    let budget = WebCreditBudget::new(20, 200);
    let barrier = Arc::new(Barrier::new(21));
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let budget = budget.clone();
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            budget.try_reserve("workspace", "session", 2).map(|mut r| {
                r.mark_dispatched();
                r
            })
        }));
    }
    barrier.wait().await;
    let mut successes = 0;
    for task in tasks {
        if task.await.unwrap().is_ok() {
            successes += 1;
        }
    }
    assert_eq!(successes, 10);
    assert_eq!(budget.usage("workspace", "session").runtime_used, 20);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_sessions_share_runtime_limit() {
    let budget = WebCreditBudget::new(20, 30);
    let barrier = Arc::new(Barrier::new(21));
    let mut tasks = Vec::new();
    for i in 0..20 {
        let budget = budget.clone();
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            budget
                .try_reserve("workspace", if i % 2 == 0 { "a" } else { "b" }, 2)
                .map(|mut r| {
                    r.mark_dispatched();
                    r
                })
        }));
    }
    barrier.wait().await;
    let mut successes = 0;
    for task in tasks {
        if task.await.unwrap().is_ok() {
            successes += 1;
        }
    }
    assert_eq!(successes, 15);
    assert_eq!(budget.usage("workspace", "a").runtime_used, 30);
    assert!(budget.usage("workspace", "a").session_used <= 20);
    assert!(budget.usage("workspace", "b").session_used <= 20);
}
#[test]
fn undispatched_drop_refunds_and_dispatched_missing_or_zero_usage_does_not() {
    let budget = WebCreditBudget::new(20, 200);
    drop(budget.try_reserve("w", "s", 2).unwrap());
    assert_eq!(budget.usage("w", "s").runtime_used, 0);
    assert_eq!(budget.usage("w", "s").session_count, 0);
    for usage in [None, Some(0), Some(1), Some(2)] {
        let mut r = budget.try_reserve("w", "s", 2).unwrap();
        r.mark_dispatched();
        r.mark_dispatched();
        r.settle_reported(usage).unwrap();
        r.settle_reported(usage).unwrap();
        drop(r);
    }
    assert_eq!(budget.usage("w", "s").runtime_used, 8);
}
#[test]
fn excess_reported_usage_blocks_runtime_without_refunding() {
    let budget = WebCreditBudget::new(20, 200);
    let mut r = budget.try_reserve("w", "s", 2).unwrap();
    r.mark_dispatched();
    let err = r.settle_reported(Some(3)).unwrap_err();
    assert_eq!(err.reason_code(), "web.usage_contract_changed");
    assert_eq!(err.credit_evidence(), Some((2, 3)));
    assert!(err.dispatched());
    assert!(r.settle_reported(Some(3)).is_err());
    drop(r);
    assert!(budget.usage("w", "s").blocked);
    assert_eq!(budget.usage("w", "s").runtime_used, 2);
    assert_eq!(
        budget
            .try_reserve("w", "other", 1)
            .err()
            .unwrap()
            .reason_code(),
        "web.usage_contract_changed"
    );
}
#[test]
fn overflow_zero_and_invalid_limits_are_rejected_without_new_entries() {
    let budget = WebCreditBudget::new(20, 200);
    let mut r = budget.try_reserve("w", "s", 2).unwrap();
    r.mark_dispatched();
    drop(r);
    assert!(budget.try_reserve("w", "s", u32::MAX).is_err());
    assert!(budget.try_reserve("w", "new", 0).is_err());
    assert_eq!(budget.usage("w", "s").runtime_used, 2);
    assert_eq!(budget.usage("w", "s").session_count, 1);
    for limits in [(0, 200), (21, 200), (20, 0), (20, 201)] {
        assert!(WebCreditBudget::new(limits.0, limits.1)
            .try_reserve("w", "s", 1)
            .is_err());
    }
}
#[test]
fn exhausted_runtime_retains_history_and_cannot_grow_session_map() {
    let budget = WebCreditBudget::new(20, 200);
    for i in 0..200 {
        let mut r = budget.try_reserve("w", &format!("s{i}"), 1).unwrap();
        r.mark_dispatched();
    }
    for i in 200..400 {
        assert!(budget.try_reserve("w", &format!("s{i}"), 1).is_err());
    }
    let usage = budget.usage("w", "s0");
    assert_eq!((usage.runtime_used, usage.session_count), (200, 200));
    assert_eq!(
        WebCreditBudget::new(20, 200).usage("w", "s0").runtime_used,
        0
    );
}
#[test]
fn workspace_and_session_form_the_credit_identity() {
    let budget = WebCreditBudget::new(2, 200);
    let mut a = budget.try_reserve("a", "same", 2).unwrap();
    a.mark_dispatched();
    let mut b = budget.try_reserve("b", "same", 2).unwrap();
    b.mark_dispatched();
    assert!(budget.try_reserve("a", "same", 1).is_err());
    assert_eq!(budget.usage("b", "same").session_used, 2);
}
#[tokio::test]
async fn session_and_global_slots_obey_shared_deadline() {
    let slots = WebConcurrency::new();
    let cancel = CancellationToken::new();
    let deadline = OffsetDateTime::now_utc() + Duration::seconds(5);
    let a = slots.acquire("same", deadline, &cancel).await.unwrap();
    let b = slots.acquire("same", deadline, &cancel).await.unwrap();
    assert_eq!(
        slots
            .acquire(
                "same",
                OffsetDateTime::now_utc() + Duration::milliseconds(20),
                &cancel
            )
            .await
            .err()
            .unwrap()
            .reason_code(),
        "web.timeout"
    );
    drop(a);
    drop(b);
    assert_eq!(slots.available_slots(), (8, 0));
    let mut held = Vec::new();
    for i in 0..8 {
        held.push(
            slots
                .acquire(&format!("s{i}"), deadline, &cancel)
                .await
                .unwrap(),
        );
    }
    assert_eq!(
        slots
            .acquire(
                "ninth",
                OffsetDateTime::now_utc() + Duration::milliseconds(20),
                &cancel
            )
            .await
            .err()
            .unwrap()
            .reason_code(),
        "web.timeout"
    );
    assert_eq!(slots.available_slots(), (0, 8));
    drop(held);
    assert_eq!(slots.available_slots(), (8, 0));
}
#[tokio::test]
async fn cancelled_session_wait_releases_global_slot_and_registration() {
    let slots = WebConcurrency::new();
    let cancel = CancellationToken::new();
    let deadline = OffsetDateTime::now_utc() + Duration::seconds(5);
    let a = slots.acquire("s", deadline, &cancel).await.unwrap();
    let b = slots.acquire("s", deadline, &cancel).await.unwrap();
    let waiter_cancel = CancellationToken::new();
    let waiter_slots = slots.clone();
    let token = waiter_cancel.clone();
    let waiter = tokio::spawn(async move { waiter_slots.acquire("s", deadline, &token).await });
    tokio::task::yield_now().await;
    waiter_cancel.cancel();
    assert_eq!(
        waiter.await.unwrap().err().unwrap().reason_code(),
        "retrieval.cancelled"
    );
    assert_eq!(slots.available_slots(), (6, 1));
    drop(a);
    drop(b);
    assert_eq!(slots.available_slots(), (8, 0));
}
#[tokio::test]
async fn cancelled_global_wait_does_not_allocate_unbounded_sessions() {
    let slots = WebConcurrency::new();
    let cancel = CancellationToken::new();
    let deadline = OffsetDateTime::now_utc() + Duration::seconds(5);
    let mut held = Vec::new();
    for i in 0..8 {
        held.push(
            slots
                .acquire(&format!("s{i}"), deadline, &cancel)
                .await
                .unwrap(),
        );
    }
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    for i in 0..200 {
        assert_eq!(
            slots
                .acquire(&format!("new{i}"), deadline, &cancelled)
                .await
                .err()
                .unwrap()
                .reason_code(),
            "retrieval.cancelled"
        );
    }
    assert_eq!(slots.available_slots(), (0, 8));
    drop(held);
    assert_eq!(slots.available_slots(), (8, 0));
}
#[tokio::test]
async fn aborting_wait_and_dropping_undispatched_reservation_leave_no_resources() {
    let slots = WebConcurrency::new();
    let budget = WebCreditBudget::new(20, 200);
    let cancel = CancellationToken::new();
    let deadline = OffsetDateTime::now_utc() + Duration::seconds(5);
    let a = slots.acquire("s", deadline, &cancel).await.unwrap();
    let b = slots.acquire("s", deadline, &cancel).await.unwrap();
    let reservation = budget.try_reserve("w", "s", 2).unwrap();
    let pending_slots = slots.clone();
    let waiter = tokio::spawn(async move {
        let _reservation = reservation;
        pending_slots.acquire("s", deadline, &cancel).await
    });
    tokio::task::yield_now().await;
    waiter.abort();
    assert!(waiter.await.is_err_and(|err| err.is_cancelled()));
    assert_eq!(budget.usage("w", "s").runtime_used, 0);
    assert_eq!(slots.available_slots(), (6, 1));
    drop(a);
    drop(b);
    assert_eq!(slots.available_slots(), (8, 0));
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_slot_acquisitions_never_exceed_two_or_eight() {
    let slots = WebConcurrency::new();
    let barrier = Arc::new(Barrier::new(33));
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let sessions = Arc::new((0..4).map(|_| AtomicUsize::new(0)).collect::<Vec<_>>());
    let mut tasks = Vec::new();
    for i in 0..32 {
        let slots = slots.clone();
        let barrier = barrier.clone();
        let active = active.clone();
        let peak = peak.clone();
        let sessions = sessions.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            let cancel = CancellationToken::new();
            let id = i % 4;
            let _lease = slots
                .acquire(
                    &format!("s{id}"),
                    OffsetDateTime::now_utc() + Duration::seconds(5),
                    &cancel,
                )
                .await
                .unwrap();
            let total = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(total, Ordering::SeqCst);
            assert!(total <= 8);
            assert!(sessions[id].fetch_add(1, Ordering::SeqCst) < 2);
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            sessions[id].fetch_sub(1, Ordering::SeqCst);
            active.fetch_sub(1, Ordering::SeqCst);
        }));
    }
    barrier.wait().await;
    for task in tasks {
        task.await.unwrap();
    }
    assert!(peak.load(Ordering::SeqCst) > 1);
    assert_eq!(slots.available_slots(), (8, 0));
}
#[cfg(feature = "web-test-fixture")]
#[path = "../../zen-agent-adapters/tests/support/v0221_tavily.rs"]
mod tavily_support;

#[cfg(feature = "web-test-fixture")]
#[tokio::test]
async fn actual_http_usage_settlement_blocks_excess_before_second_provider_call() {
    use tavily_support::*;
    use zen_agent_ports::WebRetrievalPort;
    let fixture = TavilyFixture::start(vec![
        FixtureResponse::json(serde_json::json!({"results":[],"usage":{"credits":2}})),
        FixtureResponse::json(serde_json::json!({"results":[]})),
    ])
    .unwrap();
    let budget = WebCreditBudget::new(20, 200);
    let mut reservation = budget.try_reserve("w", "s", 1).unwrap();
    reservation.mark_dispatched();
    let err = reservation
        .settle_search_result(adapter(&fixture).search(request(input())).await)
        .err()
        .expect("excess usage became ready");
    let typed = err
        .downcast_ref::<zen_agent_domain::RetrievalError>()
        .unwrap();
    assert_eq!(typed.reason_code(), "web.usage_contract_changed");
    assert_eq!(typed.credit_evidence(), Some((1, 2)));
    assert!(typed.dispatched());
    drop(reservation);
    assert!(budget.usage("w", "s").blocked);
    assert_eq!(budget.usage("w", "s").runtime_used, 1);
    if let Ok(mut second) = budget.try_reserve("w", "other", 1) {
        second.mark_dispatched();
        let _ = adapter(&fixture).search(request(input())).await;
    }
    assert_eq!(fixture.request_count(), 1);
}
#[cfg(feature = "web-test-fixture")]
#[tokio::test]
async fn actual_http_missing_zero_usage_and_provider_failure_preserve_charge() {
    use tavily_support::*;
    use zen_agent_ports::WebRetrievalPort;
    let budget = WebCreditBudget::new(20, 200);
    for (body, expected) in [
        (serde_json::json!({"results":[]}), None),
        (
            serde_json::json!({"results":[],"usage":{"credits":0}}),
            Some(0),
        ),
        (
            serde_json::json!({"results":[],"usage":{"credits":2}}),
            Some(2),
        ),
    ] {
        let fixture = TavilyFixture::start(vec![FixtureResponse::json(body)]).unwrap();
        let mut reservation = budget.try_reserve("w", "s", 2).unwrap();
        reservation.mark_dispatched();
        let result = reservation
            .settle_search_result(adapter(&fixture).search(request(input())).await)
            .unwrap();
        assert_eq!(result.usage.provider_reported_credits, expected);
        drop(reservation);
    }
    let mut response = FixtureResponse::json(serde_json::json!({"detail":SECRET}));
    response.status = 401;
    let fixture = TavilyFixture::start(vec![response]).unwrap();
    let mut reservation = budget.try_reserve("w", "s", 2).unwrap();
    reservation.mark_dispatched();
    let err = reservation
        .settle_search_result(adapter(&fixture).search(request(input())).await)
        .unwrap_err();
    assert_eq!(code(&err), "web.credential_rejected");
    assert!(err
        .downcast_ref::<zen_agent_domain::RetrievalError>()
        .unwrap()
        .dispatched());
    drop(reservation);
    assert_eq!(budget.usage("w", "s").runtime_used, 8);
    assert!(!budget.usage("w", "s").blocked);
}
#[cfg(feature = "web-test-fixture")]
#[tokio::test]
async fn cancelled_and_aborted_real_http_release_slots_and_keep_dispatched_credits() {
    use tavily_support::*;
    use zen_agent_ports::WebRetrievalPort;
    for abort in [false, true] {
        let mut response = FixtureResponse::json(serde_json::json!({"results":[]}));
        response.delay_millis = 200;
        response.chunk_bytes = 1;
        let fixture = TavilyFixture::start(vec![
            response,
            FixtureResponse::json(serde_json::json!({"results":[]})),
        ])
        .unwrap();
        let active = fixture.active_counter();
        let client = adapter(&fixture);
        let budget = WebCreditBudget::new(20, 200);
        let reservation = budget.try_reserve("w", "s", 2).unwrap();
        let slots = WebConcurrency::new();
        let token = CancellationToken::new();
        let task_token = token.clone();
        let task_slots = slots.clone();
        let task = tokio::spawn(async move {
            let mut reservation = reservation;
            let _lease = task_slots
                .acquire("s", deadline(), &task_token)
                .await
                .unwrap();
            reservation.mark_dispatched();
            let result = tokio::select! { biased; _=task_token.cancelled()=>Err(zen_agent_domain::RetrievalError::new("retrieval.cancelled").with_dispatched(true).into()), result=client.search(request(input()))=>result };
            reservation.settle_search_result(result)
        });
        for _ in 0..500 {
            if fixture.request_count() == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        assert_eq!(fixture.request_count(), 1);
        if abort {
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
        } else {
            token.cancel();
            let err = task.await.unwrap().unwrap_err();
            assert_eq!(code(&err), "retrieval.cancelled");
        }
        assert_eq!(slots.available_slots(), (8, 0));
        assert_eq!(budget.usage("w", "s").runtime_used, 2);
        assert_eq!(fixture.request_count(), 1);
        drop(fixture);
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }
}
#[cfg(feature = "web-test-fixture")]
#[tokio::test]
async fn actual_http_timeout_and_secret_failure_are_charged_after_port_entry() {
    use tavily_support::*;
    use zen_agent_ports::WebRetrievalPort;
    for secret_failure in [false, true] {
        let mut response = FixtureResponse::json(serde_json::json!({"results":[]}));
        response.delay_millis = 200;
        let fixture = TavilyFixture::start(vec![
            response,
            FixtureResponse::json(serde_json::json!({"results":[]})),
        ])
        .unwrap();
        let pool = Arc::new(FixturePool {
            fail: secret_failure,
            delay_millis: 0,
            calls: AtomicUsize::new(0),
        });
        let client = zen_agent_adapters::TavilyWebRetrieval::new_for_fixture(
            config(2097152),
            pool,
            &fixture.endpoint(),
        )
        .unwrap();
        let budget = WebCreditBudget::new(20, 200);
        let mut reservation = budget.try_reserve("w", "s", 1).unwrap();
        let slots = WebConcurrency::new();
        let cancel = CancellationToken::new();
        let _lease = slots.acquire("s", deadline(), &cancel).await.unwrap();
        reservation.mark_dispatched();
        let mut request = request(input());
        request.deadline = time::OffsetDateTime::now_utc() + time::Duration::milliseconds(40);
        let err = reservation
            .settle_search_result(client.search(request).await)
            .unwrap_err();
        assert_eq!(
            code(&err),
            if secret_failure {
                "web.credential_rejected"
            } else {
                "web.timeout"
            }
        );
        assert!(err
            .downcast_ref::<zen_agent_domain::RetrievalError>()
            .unwrap()
            .dispatched());
        drop(reservation);
        drop(_lease);
        assert_eq!(slots.available_slots(), (8, 0));
        assert_eq!(budget.usage("w", "s").runtime_used, 1);
        assert_eq!(fixture.request_count(), usize::from(!secret_failure));
    }
}
