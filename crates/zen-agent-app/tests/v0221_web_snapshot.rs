#[path = "support/v0221_retrieval.rs"]
mod support;
use support::*;
use zen_agent_app::retrieval_test_support::*;
#[test]
fn scopes_isolate_same_url_and_cross_workspace_snapshot_and_cursor() {
    let store = WebSnapshotStore::default();
    let a = scope("a");
    let b = scope("b");
    let id = insert(&store, &a, "甲");
    let other = insert(&store, &b, "乙");
    assert_eq!(
        store.lookup(&a, id.as_str(), now()).unwrap().result().pages[0].content,
        "甲"
    );
    assert_eq!(
        store
            .lookup(&b, other.as_str(), now())
            .unwrap()
            .result()
            .pages[0]
            .content,
        "乙"
    );
    assert_eq!(
        reason(store.lookup(&b, id.as_str(), now())),
        "web.cursor_expired"
    );
    let token = issue_snapshot_cursor(&store, &a, id.as_str(), 0, 0, now()).unwrap();
    assert_eq!(
        reason(store.resolve_cursor(&b, &token, now())),
        "web.cursor_expired"
    );
    let context = zen_agent_ports::ToolExecutionContext {
        workspace_id: "other".into(),
        session_id: "a".into(),
        ..zen_agent_ports::ToolExecutionContext::test_default()
    };
    assert_eq!(
        reason(store.lookup(
            &RetrievalScope::from_context(&context).unwrap(),
            id.as_str(),
            now()
        )),
        "web.cursor_expired"
    );
}
#[test]
fn lookup_does_not_extend_insert_ttl_and_restart_loses_handles() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let id = insert(&store, &s, "body");
    let token = issue_snapshot_cursor(&store, &s, id.as_str(), 0, 0, now()).unwrap();
    assert!(store
        .lookup(&s, id.as_str(), now() + time::Duration::minutes(14))
        .is_ok());
    assert_eq!(
        reason(store.lookup(&s, id.as_str(), now() + time::Duration::minutes(15))),
        "web.cursor_expired"
    );
    assert_eq!(
        reason(store.resolve_cursor(&s, &token, now() + time::Duration::minutes(15))),
        "web.cursor_expired"
    );
    assert_eq!(store.usage().cursors, 0);
    assert_eq!(
        reason(WebSnapshotStore::default().resolve_cursor(&s, &token, now())),
        "web.cursor_expired"
    );
}
#[test]
fn session_lru_evicts_ninth_and_cleans_parent_cursor() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let ids: Vec<_> = (0..8).map(|_| insert(&store, &s, "content")).collect();
    let token = issue_snapshot_cursor(&store, &s, ids[1].as_str(), 0, 0, now()).unwrap();
    store.lookup(&s, ids[0].as_str(), now()).unwrap();
    insert(&store, &s, "ninth");
    assert_eq!(store.usage().snapshots, 8);
    assert_eq!(
        reason(store.resolve_cursor(&s, &token, now())),
        "web.cursor_expired"
    );
    assert!(store.lookup(&s, ids[0].as_str(), now()).is_ok());
}
#[test]
fn global_lru_evicts_129th_and_counts_metadata_memory() {
    let store = WebSnapshotStore::default();
    let first = insert(&store, &scope("s0"), "x");
    for i in 1..128 {
        insert(&store, &scope(&format!("s{i}")), "x");
    }
    insert(&store, &scope("s128"), "x");
    assert_eq!(store.usage().snapshots, 128);
    assert!(store.usage().bytes > 128 && store.usage().bytes <= 67108864);
    assert_eq!(
        reason(store.lookup(&scope("s0"), first.as_str(), now())),
        "web.cursor_expired"
    );
}
#[test]
fn rejects_oversized_bodies_before_admission_and_bounds_session_bytes() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    assert_eq!(
        reason(store.prepare(&s, result(&["x".repeat(262145)]), 1, now())),
        "web.snapshot_limit_exceeded"
    );
    assert_eq!(store.usage().snapshots, 0);
    let contents = vec!["x".repeat(262144); 4];
    for _ in 0..8 {
        store
            .prepare(&s, result(&contents), 1, now())
            .unwrap()
            .commit(now())
            .unwrap();
    }
    assert!(store.usage().bytes <= 8388608 && store.usage().snapshots < 8);
}
#[test]
fn reuses_cursor_positions_and_enforces_512_without_fake_eof() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let id = insert(&store, &s, &"x".repeat(1024));
    let first = issue_snapshot_cursor(&store, &s, id.as_str(), 0, 0, now()).unwrap();
    assert_eq!(
        issue_snapshot_cursor(&store, &s, id.as_str(), 0, 0, now()).unwrap(),
        first
    );
    for i in 1..512 {
        issue_snapshot_cursor(&store, &s, id.as_str(), 0, i, now()).unwrap();
    }
    assert_eq!(
        reason(issue_snapshot_cursor(
            &store,
            &s,
            id.as_str(),
            0,
            512,
            now()
        )),
        "web.cursor_limit_exceeded"
    );
    assert_eq!(store.usage().cursors, 512);
    assert_eq!(
        store
            .resolve_cursor(&s, &first, now())
            .unwrap()
            .1
            .offset_bytes(),
        0
    );
}
#[test]
fn prepared_is_private_and_drop_removes_data_and_cursors() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let prepared = store
        .prepare(&s, result(&["abc".into()]), 1, now())
        .unwrap();
    let id = prepared.id().to_owned();
    let token = issue_snapshot_cursor(&store, &s, &id, 0, 0, now()).unwrap();
    assert!(prepared.view(now()).is_ok());
    assert_eq!(reason(store.lookup(&s, &id, now())), "web.cursor_expired");
    assert_eq!(
        reason(store.resolve_cursor(&s, &token, now())),
        "web.cursor_expired"
    );
    drop(prepared);
    assert_eq!(store.usage().snapshots, 0);
    assert_eq!(store.usage().cursors, 0);
}
#[tokio::test]
async fn aborted_prepared_future_has_no_late_commit() {
    let store = WebSnapshotStore::default();
    let prepared = store
        .prepare(&scope("a"), result(&["x".into()]), 1, now())
        .unwrap();
    let task = tokio::spawn(async move {
        let _owned = prepared;
        std::future::pending::<()>().await;
    });
    tokio::task::yield_now().await;
    task.abort();
    let _ = task.await;
    assert_eq!(store.usage().snapshots, 0);
}
#[test]
fn rejects_non_character_positions_and_expired_prepared_commit() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let id = insert(&store, &s, "中文");
    assert_eq!(
        reason(issue_snapshot_cursor(&store, &s, id.as_str(), 0, 1, now())),
        "retrieval.invalid_argument"
    );
    assert_eq!(
        reason(issue_snapshot_cursor(&store, &s, id.as_str(), 9, 0, now())),
        "retrieval.invalid_argument"
    );
    let prepared = store.prepare(&s, result(&["x".into()]), 1, now()).unwrap();
    assert_eq!(
        reason(prepared.commit(now() + time::Duration::minutes(15))),
        "web.cursor_expired"
    );
}

#[test]
fn global_65536_cursor_indices_are_charged_and_parent_eviction_removes_them() {
    let store = WebSnapshotStore::default();
    let entries: Vec<_> = (0..128)
        .map(|i| {
            let s = scope(&format!("s{}", i / 8));
            let id = insert(&store, &s, &"x".repeat(1024));
            (s, id)
        })
        .collect();
    let mut first = String::new();
    for (s, id) in &entries {
        for offset in 0..512 {
            let token = issue_snapshot_cursor(&store, s, id.as_str(), 0, offset, now()).unwrap();
            if first.is_empty() {
                first = token;
            }
        }
    }
    assert_eq!(store.usage().cursors, 65536);
    assert!(store.usage().bytes <= 67108864);
    assert_eq!(
        reason(issue_snapshot_cursor(
            &store,
            &entries[127].0,
            entries[127].1.as_str(),
            0,
            512,
            now()
        )),
        "web.cursor_limit_exceeded"
    );
    insert(&store, &scope("new"), "new");
    assert_eq!(store.usage().cursors, 65024);
    assert_eq!(
        reason(store.resolve_cursor(&entries[0].0, &first, now())),
        "web.cursor_expired"
    );
}
#[test]
fn pinned_prepared_entries_fail_capacity_and_all_drop_cleanly() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    let prepared: Vec<_> = (0..8)
        .map(|_| {
            store
                .prepare(&s, result(&["body".into()]), 1, now())
                .unwrap()
        })
        .collect();
    assert_eq!(
        reason(store.prepare(&s, result(&["new".into()]), 1, now())),
        "web.snapshot_limit_exceeded"
    );
    assert_eq!(store.usage().snapshots, 8);
    drop(prepared);
    assert_eq!(store.usage().bytes, 0);
}
#[test]
fn concurrent_prepares_and_same_position_issuance_remain_bounded() {
    let store = WebSnapshotStore::default();
    let s = scope("a");
    std::thread::scope(|threads| {
        for _ in 0..24 {
            threads.spawn(|| {
                if let Ok(p) = store.prepare(&s, result(&["body".into()]), 1, now()) {
                    p.commit(now()).unwrap();
                }
            });
        }
    });
    assert!(store.usage().snapshots <= 8);
    let id = insert(&store, &s, "body");
    let tokens = std::thread::scope(|threads| {
        let joins: Vec<_> = (0..24)
            .map(|_| {
                threads
                    .spawn(|| issue_snapshot_cursor(&store, &s, id.as_str(), 0, 0, now()).unwrap())
            })
            .collect();
        joins
            .into_iter()
            .map(|j| j.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(tokens.iter().all(|t| t == &tokens[0]));
    assert_eq!(store.usage().cursors, 1);
}
#[test]
fn global_byte_lru_is_enforced_before_128_snapshot_count() {
    let store = WebSnapshotStore::default();
    let body = result(&vec!["x".repeat(262144); 4]);
    let first = store
        .prepare(&scope("first"), body.clone(), 1, now())
        .unwrap()
        .commit(now())
        .unwrap();
    for i in 0..70 {
        store
            .prepare(&scope(&format!("s{i}")), body.clone(), 1, now())
            .unwrap()
            .commit(now())
            .unwrap();
    }
    assert!(store.usage().bytes <= 67108864 && store.usage().snapshots < 71);
    assert_eq!(
        reason(store.lookup(&scope("first"), first.as_str(), now())),
        "web.cursor_expired"
    );
}
