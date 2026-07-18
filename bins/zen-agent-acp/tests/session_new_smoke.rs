use std::{path::PathBuf, sync::Arc};

use tokio::sync::Barrier;
use zen_agent_acp::{
    error::BridgeErrorKind,
    session_runtime::{AcpSessionRegistry, AcpSessionState, ConnectionHealth, SessionHealth},
};

fn state(acp: &str, zen: &str) -> AcpSessionState {
    AcpSessionState {
        acp_session_id: acp.to_owned(),
        zen_session_id: zen.to_owned(),
        authorization_root: PathBuf::from("E:/workspace"),
        working_directory: PathBuf::from("E:/workspace/project"),
        cursor: 0,
        health: SessionHealth::Ready,
    }
}

#[tokio::test]
async fn registry_insert_publishes_both_indexes_atomically() {
    let registry = AcpSessionRegistry::new(2);
    assert!(registry.is_empty().await);

    registry
        .insert(state("acp-1", "zen-1"))
        .await
        .expect("insert session");

    assert_eq!(registry.len().await, 1);
    assert!(!registry.is_empty().await);
    assert_eq!(
        registry
            .get_by_acp("acp-1")
            .await
            .expect("ACP mapping")
            .zen_session_id,
        "zen-1"
    );
    assert_eq!(
        registry.get_acp_id_by_zen("zen-1").await.as_deref(),
        Some("acp-1")
    );
}

#[tokio::test]
async fn registry_conflict_does_not_replace_existing_mappings() {
    let registry = AcpSessionRegistry::new(3);
    registry
        .insert(state("acp-1", "zen-1"))
        .await
        .expect("first insert");

    let duplicate_acp = registry
        .insert(state("acp-1", "zen-2"))
        .await
        .expect_err("duplicate ACP id");
    let duplicate_zen = registry
        .insert(state("acp-2", "zen-1"))
        .await
        .expect_err("duplicate Zen id");

    assert_eq!(duplicate_acp.kind(), BridgeErrorKind::SessionConflict);
    assert_eq!(duplicate_zen.kind(), BridgeErrorKind::SessionConflict);
    assert_eq!(registry.len().await, 1);
    assert!(registry.get_by_acp("acp-2").await.is_none());
    assert!(registry.get_acp_id_by_zen("zen-2").await.is_none());
}

#[tokio::test]
async fn registry_capacity_leaves_both_indexes_unchanged() {
    let registry = AcpSessionRegistry::new(1);
    registry
        .insert(state("acp-1", "zen-1"))
        .await
        .expect("first insert");

    let error = registry
        .insert(state("acp-2", "zen-2"))
        .await
        .expect_err("bounded capacity");

    assert_eq!(error.kind(), BridgeErrorKind::SessionCapacity);
    assert_eq!(registry.len().await, 1);
    assert!(registry.get_by_acp("acp-2").await.is_none());
    assert!(registry.get_acp_id_by_zen("zen-2").await.is_none());
}

#[tokio::test]
async fn registry_concurrent_final_slot_has_exactly_one_winner() {
    let registry = AcpSessionRegistry::new(1);
    let barrier = Arc::new(Barrier::new(3));
    let mut handles = Vec::new();
    for index in 1..=2 {
        let registry = registry.clone();
        let barrier = barrier.clone();
        handles.push(tokio::spawn(async move {
            barrier.wait().await;
            registry
                .insert(state(&format!("acp-{index}"), &format!("zen-{index}")))
                .await
        }));
    }
    barrier.wait().await;

    let mut successes = 0;
    let mut capacity_errors = 0;
    for handle in handles {
        match handle.await.expect("join insert") {
            Ok(()) => successes += 1,
            Err(error) if error.kind() == BridgeErrorKind::SessionCapacity => {
                capacity_errors += 1;
            }
            Err(error) => panic!("unexpected registry error: {error}"),
        }
    }

    assert_eq!(successes, 1);
    assert_eq!(capacity_errors, 1);
    assert_eq!(registry.len().await, 1);
}

#[tokio::test]
async fn registry_orphan_quarantines_connection_and_blocks_admission() {
    let registry = AcpSessionRegistry::new(2);

    registry
        .record_orphan_and_quarantine("zen-orphan", "acp.session.map_failed")
        .await;

    assert_eq!(
        registry.connection_health().await,
        ConnectionHealth::Quarantined
    );
    let orphan = registry.orphan().await.expect("orphan diagnostic");
    assert_eq!(orphan.zen_session_id, "zen-orphan");
    assert_eq!(orphan.reason_code, "acp.session.map_failed");
    let error = registry
        .ensure_accepting()
        .await
        .expect_err("quarantine blocks new creates");
    assert_eq!(error.kind(), BridgeErrorKind::Quarantined);
}
