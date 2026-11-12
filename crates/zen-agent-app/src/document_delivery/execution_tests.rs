use super::*;
#[allow(dead_code)]
#[path = "../../../zen-agent-adapters/tests/support/document_bundle.rs"]
mod content;
#[path = "../../tests/support/document_registration.rs"]
mod registration;
use crate::{
    app::scoped_approval_handoff::ScopedApprovalHandoff,
    sandbox_execution::{
        tests::support::{RuntimeCall, ScriptedSandboxRuntime},
        EffectAdmissionGate,
    },
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{
    migrate_approval_authority_v0200, mobile_access::sqlite::SqliteAccessStore,
    SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
};
use zen_agent_ports::{
    mobile_access::AccessStorePort, mobile_outputs::OutputStorePort, ApprovalAuthorityStorePort,
    SessionStorePort,
};
async fn setup() -> (
    tempfile::TempDir,
    DocumentExecutionRuntime,
    Arc<ScriptedSandboxRuntime>,
    DocumentEngineInput,
    Arc<SqliteApprovalAuthorityStore>,
) {
    let (d, r, a, _) = registration::fixture();
    let source = content::original();
    let store = Arc::new(
        SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
            .await
            .unwrap(),
    );
    store
        .bind_session(&source.owner, &source.session_id, None)
        .await
        .unwrap();
    let OutputClaim::Created(o) = store
        .claim_output(
            &source.owner,
            &source.session_id,
            &source.command,
            &source.frozen,
            &source.preset_digest,
            &source.turn_id,
        )
        .await
        .unwrap()
    else {
        panic!()
    };
    let o = store
        .cas_output(
            &o.owner,
            &o.output_id,
            o.record_revision,
            &OutputUpdate::phase(OutputPhase::Generating),
        )
        .await
        .unwrap();
    let mut u = OutputUpdate::phase(OutputPhase::Validating);
    u.generation_result = source.generation_result.clone();
    let o = store
        .cas_output(&o.owner, &o.output_id, o.record_revision, &u)
        .await
        .unwrap();
    let validated = ValidatedOutput::new(
        &source.frozen,
        source.generation_result.unwrap(),
        source.validation_result.unwrap(),
        source.document.unwrap(),
    )
    .unwrap();
    let output = OutputStorePort::commit_ready(
        store.as_ref(),
        &o.owner,
        &o.output_id,
        o.record_revision,
        &validated,
    )
    .await
    .unwrap();
    let report = crate::document_delivery::projection::project_report(&output).unwrap();
    let input = DocumentEngineInput::new(
        uuid::Uuid::new_v4().to_string(),
        &report,
        output.frozen.sha256().into(),
        crate::document_delivery::projection::report_projection_identity(),
        r.engine.clone(),
        time::OffsetDateTime::now_utc(),
    )
    .unwrap();
    store
        .claim(
            &output.owner,
            &output,
            &DocumentExportCommand {
                client_export_id: uuid::Uuid::new_v4().to_string(),
                format: "pdf".into(),
                layout_id: "report-a4-v1".into(),
            },
            &input,
        )
        .await
        .unwrap();
    let url = format!(
        "sqlite://{}",
        d.path()
            .join("state.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let state = Arc::new(SqliteRuntimeStateStore::connect(&url).await.unwrap());
    let now = time::OffsetDateTime::now_utc();
    let session_id = SessionId(uuid::Uuid::parse_str(&output.session_id).unwrap());
    state
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: "fixture".into(),
            authorization_root: "/fixture".into(),
            working_directory: "/fixture".into(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await
        .unwrap();
    state
        .create_task(TaskRecord {
            task_id: TaskId(uuid::Uuid::new_v4()),
            session_id,
            turn_id: output.turn_id,
            workspace_id: "fixture".into(),
            input_text: "original report".into(),
            lifecycle_state: TaskLifecycleState::Completed,
            created_at: now,
            updated_at: now,
        })
        .await
        .unwrap();
    let ttl = ApprovalTtlPolicy::new(600, 28800, 86400).unwrap();
    let path = d.path().join("authority.sqlite3");
    migrate_approval_authority_v0200(&path).await.unwrap();
    let authority = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&path, ttl.clone())
            .await
            .unwrap(),
    );
    let handoff = Arc::new(ScopedApprovalHandoff::new(authority.clone(), ttl));
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let sandbox = ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![])
        .with_health(BackendHealth::Ready(a.clone()));
    let bridge = Arc::new(SandboxProcessBridge::new(
        authority.clone(),
        sandbox.clone(),
        gate,
    ));
    let runtime = DocumentExecutionRuntime::new(
        output.owner,
        store.clone(),
        store,
        state,
        handoff,
        bridge,
        r,
        a,
    );
    (d, runtime, sandbox, input, authority)
}
#[tokio::test]
async fn document_runtime_reuses_the_original_pending_request_and_cancellation_orphans_it() {
    let (_d, runtime, sandbox, input, authority) = setup().await;
    let policy =
        zen_agent_adapters::inspect_docker_service_root_policy(&runtime.registration.staging_root)
            .unwrap();
    let broker = Arc::new(
        zen_agent_adapters::FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
            policy,
            BackendGeneration::new(1).unwrap(),
        )
        .unwrap(),
    );
    let engine = zen_agent_adapters::document_delivery::engine::DocumentEngineAdapter::new(
        Arc::new(runtime),
        broker,
    );
    let DocumentEngineOutcome::AwaitingApproval(a) = engine
        .execute(input.clone(), CancellationToken::new())
        .await
        .unwrap()
    else {
        panic!()
    };
    let DocumentEngineOutcome::AwaitingApproval(b) = engine
        .execute(input.clone(), CancellationToken::new())
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(a, b);
    assert!(sandbox
        .calls()
        .iter()
        .all(|call| !matches!(call, RuntimeCall::Prepare | RuntimeCall::Activate)));
    engine.cancel_pending(&input).await.unwrap();
    assert_eq!(
        authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&a.request_id).unwrap())
            .await
            .unwrap()
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Orphaned
    );
}
#[tokio::test]
async fn workload_changes_while_waiting_never_dispatch_or_silently_request_new_approval() {
    let (_d, runtime, sandbox, input, authority) = setup().await;
    let DocumentExecutionOutcome::AwaitingApproval(a) = runtime
        .execute(input.clone(), CancellationToken::new())
        .await
        .unwrap()
    else {
        panic!()
    };
    let pending = authority
        .get_scoped_request(&ScopedApprovalRequestId::parse(&a.request_id).unwrap())
        .await
        .unwrap()
        .unwrap();
    runtime
        .handoff
        .decide_with_scope(
            &pending,
            zen_agent_ports::ApprovalDecision::Approve,
            ApprovalScope::Once,
            crate::TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:50051".parse().unwrap(),
                Some("127.0.0.1:50052".parse().unwrap()),
            )
            .unwrap(),
            SessionAuthorityRestriction::Restricted(ExecutionOrigin::RemoteHttp),
            "local once".into(),
            time::OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    std::fs::write(
        runtime
            .registration
            .bundle_root
            .join("zen-agent-document-worker"),
        b"replaced",
    )
    .unwrap();
    assert!(runtime
        .execute(input.clone(), CancellationToken::new())
        .await
        .is_err());
    assert!(sandbox.calls().is_empty());
    let stored = runtime
        .store
        .get(&runtime.owner, &input.export_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.approval.unwrap().request_id, a.request_id);
    assert_eq!(
        authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&a.request_id).unwrap())
            .await
            .unwrap()
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Orphaned
    );
}

#[tokio::test]
async fn expired_original_approval_and_lost_preparation_never_dispatch() {
    for expired in [false, true] {
        let (_d, mut runtime, sandbox, input, authority) = setup().await;
        if expired {
            runtime.handoff = Arc::new(ScopedApprovalHandoff::new(
                authority.clone(),
                ApprovalTtlPolicy::new(1, 28800, 86400).unwrap(),
            ));
        }
        let DocumentExecutionOutcome::AwaitingApproval(a) = runtime
            .execute(input.clone(), CancellationToken::new())
            .await
            .unwrap()
        else {
            panic!()
        };
        if expired {
            tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        } else {
            runtime.attempts.lock().await.clear();
        }
        let result = runtime
            .execute(input, CancellationToken::new())
            .await
            .unwrap();
        assert!(matches!(result, DocumentExecutionOutcome::Stopped { .. }));
        assert!(sandbox.calls().is_empty());
        let request = authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&a.request_id).unwrap())
            .await
            .unwrap()
            .unwrap();
        if expired {
            assert_eq!(request.state, ApprovalRequestLifecycle::Expired);
        }
    }
}
