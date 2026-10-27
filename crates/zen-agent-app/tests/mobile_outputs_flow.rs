#[path = "support/mobile_outputs.rs"]
mod support;
use std::{sync::atomic::Ordering, time::Duration};
use support::*;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::{mobile_access::AccessStorePort, mobile_outputs::OutputStorePort};
#[tokio::test]
async fn only_actual_admitted_validator_can_commit_ready_and_generation_has_no_tools() {
    let f = fixture("ok", false).await.unwrap();
    let accepted = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    let r = terminal(&f, &accepted.output_id).await;
    assert_eq!(r.phase, OutputPhase::Ready);
    assert!(r.document.is_some());
    assert_eq!(f.started.load(Ordering::SeqCst), 1);
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].tools.is_empty());
    let text = calls[0]
        .messages
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("owned fixed source"));
    assert_eq!(r.preset_id, "plain-output");
}
#[tokio::test]
async fn false_error_truncated_schema_and_digest_mismatch_never_ready() {
    for mode in [
        "false",
        "is_error",
        "truncated",
        "schema",
        "context_digest",
        "document_digest",
    ] {
        let f = fixture(mode, false).await.unwrap();
        let a = f
            .outputs
            .accept_output(&f.principal, &f.session_id, f.command.clone())
            .await
            .unwrap();
        let r = terminal(&f, &a.output_id).await;
        assert_eq!(r.phase, OutputPhase::Failed, "{mode}");
        assert!(r.generation_result.is_some());
        assert!(r.document.is_none());
        let a = f
            .store
            .get_admission(&f.principal.owner, &f.session_id, &r.turn_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            project_output(&r, &a).unwrap().validation_status,
            OutputStageStatus::Failed,
            "{mode}"
        );
    }
}
#[tokio::test]
async fn storage_failure_retains_generation_and_validation_facts() {
    let f = fixture("ok", false).await.unwrap();
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        f.contracts
            .directory
            .path()
            .join("access.sqlite3")
            .display()
    ))
    .await
    .unwrap();
    sqlx::query("CREATE TRIGGER fail_output_ready BEFORE UPDATE ON outputs WHEN NEW.phase='ready' BEGIN SELECT RAISE(ABORT,'disk full'); END").execute(&pool).await.unwrap();
    let a = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    let r = terminal(&f, &a.output_id).await;
    assert_eq!(r.failure_stage, Some(OutputStage::Storage));
    assert!(r.validation_result.unwrap().valid);
    assert!(r.document.is_none());
    pool.close().await;
}
#[tokio::test]
async fn cancellation_keeps_slot_until_actual_validator_stops() {
    let f = fixture("ok", true).await.unwrap();
    let a = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    started(&f).await;
    f.outputs
        .cancel_output(&f.principal, &a.output_id)
        .await
        .unwrap();
    let r = f
        .store
        .get_output(&f.principal.owner, &a.output_id)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(r.phase, OutputPhase::Ready);
    assert!(
        f.store
            .get_admission(&f.principal.owner, &f.session_id, &r.turn_id)
            .await
            .unwrap()
            .unwrap()
            .execution_blocked
    );
    f.release.store(true, Ordering::SeqCst);
    let r = terminal(&f, &a.output_id).await;
    assert_eq!(r.phase, OutputPhase::Cancelled);
    assert!(r.document.is_none());
}
#[tokio::test]
async fn disabling_member_prevents_late_validation_commit() {
    let f = fixture("ok", true).await.unwrap();
    let a = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    started(&f).await;
    f.enabled.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    f.release.store(true, Ordering::SeqCst);
    let r = terminal(&f, &a.output_id).await;
    assert_ne!(r.phase, OutputPhase::Ready);
    assert!(r.document.is_none());
}
#[tokio::test]
async fn timeout_does_not_release_unconfirmed_validator_work() {
    let f = fixture("ok", true).await.unwrap();
    let a = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    started(&f).await;
    tokio::time::sleep(Duration::from_secs(16)).await;
    let r = f
        .store
        .get_output(&f.principal.owner, &a.output_id)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(r.phase, OutputPhase::Ready);
    assert!(
        f.store
            .get_admission(&f.principal.owner, &f.session_id, &r.turn_id)
            .await
            .unwrap()
            .unwrap()
            .execution_blocked
    );
    f.release.store(true, Ordering::SeqCst);
    let r = terminal(&f, &a.output_id).await;
    assert_ne!(r.phase, OutputPhase::Ready);
}
#[tokio::test]
async fn replay_does_not_generate_again_and_chat_has_no_output_hook() {
    let f = fixture("ok", false).await.unwrap();
    let a = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    terminal(&f, &a.output_id).await;
    let replay = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    assert_eq!(a.output_id, replay.output_id);
    assert_eq!(f.calls.lock().unwrap().len(), 1);
    let other = f
        .access
        .remote_sessions()
        .create_session(&f.principal, &CreateSessionCommand { title: None })
        .await
        .unwrap();
    f.access
        .remote_sessions()
        .accept_message(
            &f.principal,
            &other.session_id,
            MessageCommand {
                client_message_id: uuid::Uuid::new_v4().to_string(),
                text: "ordinary chat".into(),
                context_refs: vec![],
            },
        )
        .await
        .unwrap();
    let end = tokio::time::Instant::now() + Duration::from_secs(10);
    while f.calls.lock().unwrap().len() < 2 {
        assert!(tokio::time::Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(f.started.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn ordinary_validator_artifact_cannot_become_report_evidence() {
    let f = fixture("ok", false).await.unwrap();
    let b = zen_agent_ports::mobile_access::BindingRegistryPort::get(
        f.contracts.bindings.as_ref(),
        "check",
    )
    .unwrap()
    .unwrap();
    let v = VerifiedToolResult {
        payload: serde_json::json!({"data":{"valid":true}}),
        schema_digest: b.output_schema.sha256.clone(),
        binding_revision: b.revision.clone(),
        mcp_bytes: 100,
        executor_bytes: 200,
    };
    let receipt = f
        .store
        .commit_receipt(
            &f.principal.owner,
            &b,
            "ordinary-validation-result",
            "ordinary",
            &v,
        )
        .await
        .unwrap();
    let artifact = f
        .store
        .save_artifact(
            &f.principal.owner,
            &receipt.id,
            None,
            time::OffsetDateTime::now_utc(),
        )
        .await
        .unwrap()
        .artifact;
    let mut command = f.command.clone();
    command.artifact_refs[1].artifact_id = artifact.id;
    assert!(f
        .outputs
        .accept_output(&f.principal, &f.session_id, command)
        .await
        .is_err());
    assert!(f.calls.lock().unwrap().is_empty());
}
#[tokio::test]
async fn report_generation_does_not_send_unselected_session_history() {
    let f = fixture("ok", false).await.unwrap();
    let a = f
        .access
        .remote_sessions()
        .accept_message(
            &f.principal,
            &f.session_id,
            MessageCommand {
                client_message_id: uuid::Uuid::new_v4().to_string(),
                text: "PRIVATE_OLD_CHAT_SENTINEL".into(),
                context_refs: vec![],
            },
        )
        .await
        .unwrap();
    let end = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let a = f
            .store
            .get_admission(&f.principal.owner, &f.session_id, &a.turn_id)
            .await
            .unwrap()
            .unwrap();
        if !a.execution_blocked {
            break;
        }
        assert!(tokio::time::Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let a = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    assert_eq!(terminal(&f, &a.output_id).await.phase, OutputPhase::Ready);
    let calls = f.calls.lock().unwrap();
    let last = calls.last().unwrap();
    assert!(!last
        .messages
        .iter()
        .any(|m| m.content.contains("PRIVATE_OLD_CHAT_SENTINEL")));
}

#[tokio::test]
async fn invalid_generation_model_failure_or_requested_tools_cannot_start_validator() {
    for mode in ["invalid_generation", "model_error", "model_tool"] {
        let f = fixture(mode, false).await.unwrap();
        let a = f
            .outputs
            .accept_output(&f.principal, &f.session_id, f.command.clone())
            .await
            .unwrap();
        let r = terminal(&f, &a.output_id).await;
        assert_ne!(r.phase, OutputPhase::Ready, "{mode}");
        assert!(r.generation_result.is_none());
        assert_eq!(f.started.load(Ordering::SeqCst), 0, "{mode}");
    }
}
