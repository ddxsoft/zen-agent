use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use agent_client_protocol::schema::v1::{McpServer, McpServerStdio, NewSessionRequest};
use async_trait::async_trait;
use tokio::sync::Barrier;
use uuid::{Uuid, Version};
use zen_agent_acp::{
    error::{BridgeError, BridgeErrorKind},
    methods::session_new::handle_session_new,
    session_runtime::{AcpSessionRegistry, AcpSessionState, ConnectionHealth, SessionHealth},
    zen_client::{ValidatedResourcePath, ZenSessionPort},
};
use zen_agent_client::SessionSnapshot;

fn state(acp: &str, zen: &str) -> AcpSessionState {
    AcpSessionState {
        acp_session_id: acp.to_owned(),
        zen_session_id: zen.to_owned(),
        authorization_root: PathBuf::from("E:/workspace"),
        working_directory: PathBuf::from("E:/workspace/project"),
        cursor: 0,
        health: SessionHealth::Ready,
        in_flight: None,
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

#[derive(Clone)]
struct FakeZenSessionPort {
    calls: Arc<AtomicUsize>,
    result: Result<SessionSnapshot, BridgeError>,
}

impl FakeZenSessionPort {
    fn success(snapshot: SessionSnapshot) -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            result: Ok(snapshot),
        }
    }

    fn failure(error: BridgeError) -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            result: Err(error),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ZenSessionPort for FakeZenSessionPort {
    async fn start_session(
        &self,
        _working_directory: PathBuf,
    ) -> Result<SessionSnapshot, BridgeError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.result.clone()
    }

    async fn validate_session_resource_path(
        &self,
        _zen_session_id: &str,
        _candidate: PathBuf,
    ) -> Result<ValidatedResourcePath, BridgeError> {
        Err(BridgeError::new(
            BridgeErrorKind::UnsupportedContent,
            "acp.content.resource.unsupported",
        ))
    }
}

fn zen_snapshot(zen_session_id: &str, cwd: PathBuf) -> SessionSnapshot {
    let authorization_root = cwd.parent().unwrap_or(&cwd).to_path_buf();
    SessionSnapshot {
        session_id: zen_session_id.to_owned(),
        lifecycle_state: "IDLE".to_owned(),
        workspace_id: "default".to_owned(),
        runtime_event_count: 1,
        last_event_type: "SessionStarted".to_owned(),
        authorization_root,
        working_directory: cwd,
    }
}

#[tokio::test]
async fn session_new_creates_zen_then_publishes_a_uuid_v4_mapping() {
    let cwd = std::env::temp_dir().join("zen-agent-acp-session-new");
    let port = FakeZenSessionPort::success(zen_snapshot("zen-1", cwd.clone()));
    let registry = AcpSessionRegistry::new(2);

    let response = handle_session_new(NewSessionRequest::new(cwd.clone()), &port, &registry)
        .await
        .expect("new session");

    let acp_id = response.session_id.0.to_string();
    assert_eq!(
        Uuid::parse_str(&acp_id).expect("UUID").get_version(),
        Some(Version::Random)
    );
    let mapped = registry.get_by_acp(&acp_id).await.expect("published map");
    assert_eq!(mapped.zen_session_id, "zen-1");
    assert_eq!(mapped.working_directory, cwd);
    assert_eq!(mapped.cursor, 0);
    assert_eq!(mapped.health, SessionHealth::Ready);
    assert_eq!(port.calls(), 1);
}

#[tokio::test]
async fn session_new_rejects_relative_cwd_without_calling_zen() {
    let port = FakeZenSessionPort::success(zen_snapshot(
        "zen-unused",
        std::env::temp_dir().join("unused"),
    ));
    let registry = AcpSessionRegistry::new(2);

    let error = handle_session_new(NewSessionRequest::new("relative/project"), &port, &registry)
        .await
        .expect_err("relative cwd");

    assert_eq!(error.kind(), BridgeErrorKind::InvalidParams);
    assert_eq!(port.calls(), 0);
    assert!(registry.is_empty().await);
}

#[tokio::test]
async fn session_new_rejects_mcp_and_additional_directories_without_zen_calls() {
    let cwd = std::env::temp_dir().join("zen-agent-acp-session-new");
    let port = FakeZenSessionPort::success(zen_snapshot("zen-unused", cwd.clone()));
    let registry = AcpSessionRegistry::new(2);
    let with_mcp = NewSessionRequest::new(cwd.clone()).mcp_servers(vec![McpServer::Stdio(
        McpServerStdio::new("server", cwd.join("mcp.exe")),
    )]);
    let with_additional =
        NewSessionRequest::new(cwd.clone()).additional_directories(vec![cwd.join("other")]);

    let mcp_error = handle_session_new(with_mcp, &port, &registry)
        .await
        .expect_err("MCP unsupported");
    let additional_error = handle_session_new(with_additional, &port, &registry)
        .await
        .expect_err("additional directories unsupported");

    assert_eq!(mcp_error.kind(), BridgeErrorKind::Unsupported);
    assert_eq!(additional_error.kind(), BridgeErrorKind::Unsupported);
    assert_eq!(port.calls(), 0);
    assert!(registry.is_empty().await);
}

#[tokio::test]
async fn session_new_service_failure_creates_no_acp_mapping() {
    let port = FakeZenSessionPort::failure(BridgeError::new(
        BridgeErrorKind::ServiceUnavailable,
        "zen.service.unavailable",
    ));
    let registry = AcpSessionRegistry::new(2);

    let error = handle_session_new(
        NewSessionRequest::new(std::env::temp_dir().join("project")),
        &port,
        &registry,
    )
    .await
    .expect_err("service unavailable");

    assert_eq!(error.kind(), BridgeErrorKind::ServiceUnavailable);
    assert_eq!(port.calls(), 1);
    assert!(registry.is_empty().await);
}

#[tokio::test]
async fn session_new_post_zen_map_failure_records_orphan_and_quarantines() {
    let cwd = std::env::temp_dir().join("zen-agent-acp-session-new");
    let registry = AcpSessionRegistry::new(2);
    registry
        .insert(state("existing-acp", "zen-conflict"))
        .await
        .expect("seed mapping");
    let port = FakeZenSessionPort::success(zen_snapshot("zen-conflict", cwd.clone()));

    let error = handle_session_new(NewSessionRequest::new(cwd), &port, &registry)
        .await
        .expect_err("map conflict after Zen creation");

    assert_eq!(error.kind(), BridgeErrorKind::SessionConflict);
    assert_eq!(
        registry.connection_health().await,
        ConnectionHealth::Quarantined
    );
    assert_eq!(
        registry.orphan().await.expect("orphan").zen_session_id,
        "zen-conflict"
    );
}
