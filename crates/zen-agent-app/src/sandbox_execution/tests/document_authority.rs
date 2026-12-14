use super::{super::*, support::*};
use std::{collections::BTreeSet, sync::Arc};
use time::{Duration, OffsetDateTime};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::*;
use zen_agent_ports::*;

fn approved(request: &CoordinateExecutionRequest) -> ScopedApprovalRequestRecord {
    let plan = &request.plan;
    let ExecutionAuthority::Once { request_id } = &request.authority else {
        panic!("once")
    };
    let now = OffsetDateTime::now_utc() - Duration::seconds(2);
    ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: request_id.clone(),
        requested_execution_id: plan.execution_id().clone(),
        task_id: TaskId(uuid::Uuid::parse_str(plan.task_id()).unwrap()),
        session_id: SessionId(uuid::Uuid::parse_str(plan.session_id()).unwrap()),
        turn_id: uuid::Uuid::new_v4().to_string(),
        tool_call_id: uuid::Uuid::new_v4().to_string(),
        origin: ExecutionOrigin::RemoteHttp,
        operator_routing_identity: "local-operator".into(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: plan.tool_name().into(),
        tool_descriptor_digest: plan.tool_descriptor_digest().clone(),
        risk_classes: plan.risk().classes().clone(),
        reason_codes: BTreeSet::from(["approval.required".into()]),
        summary: ApprovalPresentationV1::from_exact_binding(
            plan.tool_name(),
            plan.execution_plan_digest(),
            None,
        )
        .unwrap(),
        backend: BackendKind::Docker,
        execution_plan_digest: plan.execution_plan_digest().clone(),
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: BTreeSet::from([ApprovalScope::Once]),
        effective_scope: Some(ApprovalScope::Once),
        policy_revision: plan.policy_revision().into(),
        state: ApprovalRequestLifecycle::Approved,
        expires_at: now + Duration::seconds(600),
        decision_actor: Some("operator".into()),
        decision_note: Some("once".into()),
        created_at: now,
        updated_at: now + Duration::seconds(1),
    }
}
#[tokio::test]
async fn missing_expired_unapproved_drifted_or_reusable_document_authority_never_dispatches() {
    for variant in 0..11 {
        let mut f = one_shot_fixture_for_operation(
            ProcessOperationKind::DocumentRender,
            CancellationToken::new(),
        );
        let mut record = approved(&f.request);
        match variant {
            1 => record.expires_at = OffsetDateTime::now_utc() - Duration::seconds(1),
            2 => {
                record.state = ApprovalRequestLifecycle::Pending;
                record.effective_scope = None;
                record.decision_actor = None;
                record.decision_note = None;
            }
            3 => {
                record.execution_plan_digest =
                    SecurityDigest::parse(format!("sha256:{}", "f".repeat(64))).unwrap()
            }
            4 => record.origin = ExecutionOrigin::LocalInteractive,
            5 => record.requested_execution_id = ExecutionIdentity::new(),
            6 => {
                record.tool_descriptor_digest =
                    SecurityDigest::parse(format!("sha256:{}", "e".repeat(64))).unwrap()
            }
            7 => record.effective_scope = Some(ApprovalScope::Session),
            8 => {
                if let ExecutionAuthority::Once { request_id } = &f.request.authority {
                    f.request.authority = ExecutionAuthority::Reusable {
                        request_id: request_id.clone(),
                        grant_id: ApprovalGrantId::new(),
                    };
                }
            }
            9 => record.session_id = SessionId(uuid::Uuid::new_v4()),
            10 => record.policy_revision = "drift".into(),
            _ => {}
        }
        let store = RecordingApprovalAuthorityStore::new(
            vec![Script::Value(admitted())],
            vec![],
            vec![],
            vec![],
        )
        .with_scoped_request((variant != 0).then_some(record));
        let runtime = ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![]);
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let c = CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate);
        let error = c.execute_one_shot(f.request).await.unwrap_err();
        assert_eq!(
            error.code(),
            CoordinatorErrorCode::AdmissionDenied,
            "variant {variant}"
        );
        assert!(runtime.calls().is_empty(), "variant {variant}");
        assert!(
            store.calls().is_empty(),
            "must reject before intent: {variant}"
        );
    }
}
#[tokio::test]
async fn exact_document_once_authority_runs_one_original_coordinator_execution() {
    let f = one_shot_fixture_for_operation(
        ProcessOperationKind::DocumentRender,
        CancellationToken::new(),
    );
    let record = approved(&f.request);
    record.validate(&f.request.ttl_policy).unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            f.intent,
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(f.prepared)),
            Script::Value(AdvanceExecutionOutcome::Advanced(f.starting)),
            Script::Value(AdvanceExecutionOutcome::Advanced(f.running)),
            Script::Value(AdvanceExecutionOutcome::Advanced(f.succeeded)),
        ],
        vec![],
    )
    .with_scoped_request(Some(record));
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(f.lease)],
        vec![Ok(
            SandboxExecResult::new(0, vec![], vec![], false, 65_536).unwrap()
        )],
        vec![Ok(SandboxTermination::Terminated)],
        vec![],
    );
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let c = CrashSafeExecutionCoordinator::new(store, runtime.clone(), gate);
    c.execute_one_shot(f.request).await.unwrap();
    assert_eq!(
        runtime
            .calls()
            .iter()
            .filter(|c| **c == RuntimeCall::Activate)
            .count(),
        1
    );
    assert_eq!(runtime.calls().last(), Some(&RuntimeCall::Terminate));
}
