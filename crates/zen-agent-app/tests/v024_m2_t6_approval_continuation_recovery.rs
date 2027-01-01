use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::Result;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    migrate_approval_authority_v0200, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
};
use zen_agent_domain::{
    canonical_json_digest, ApprovalPresentationV1, ApprovalRequestLifecycle, ApprovalScope,
    ApprovalTtlPolicy, ApproverRoute, BackendKind, ConsumePolicyToolCommand,
    ContinuationFencingState, ExecutionIdentity, ExecutionOrigin, PolicyDecision,
    PolicyDecisionOutcome, PolicyToolReplayInput, ProjectId, ProjectRole, RiskClass,
    ScopedApprovalRequestId, ScopedApprovalRequestRecord, SealedToolBinding, SecurityDigest,
    SessionId, SessionLifecycleState, SessionRecord, StructuredApprovalContinuation, TaskId,
    TaskLifecycleState, TaskRecord, TeamProject, TeamUser, ToolApprovalMode, ToolCallId,
    ToolCallLifecycleState, ToolCallRecord, ToolRiskClass, UserId, Workspace, WorkspaceId,
    POLICY_TOOL_ONCE_REASON_CODE,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, ConsumePolicyToolOutcome,
    CreateScopedApprovalOutcome, DecideScopedApprovalCommand, DecideScopedApprovalOutcome,
    SessionStorePort, TaskStorePort, TeamIdentityStorePort, ToolCallStorePort, WorkspaceStorePort,
};

#[path = "support/approval_replay.rs"]
mod replay;

#[tokio::test]
async fn resume_keeps_policy_and_pairs() -> Result<()> {
    replay::exercise(replay::Resume::Ordinary).await
}

#[tokio::test]
async fn resume_rechecks_restricted_tool_results() -> Result<()> {
    replay::check_retrieved_access(replay::Resume::Ordinary).await
}

#[tokio::test]
async fn restart_rechecks_restricted_tool_results() -> Result<()> {
    replay::check_retrieved_access(replay::Resume::Restart).await
}

#[tokio::test]
async fn interaction_rechecks_restricted_tool_results() -> Result<()> {
    replay::check_retrieved_access(replay::Resume::Interaction).await
}

#[tokio::test]
async fn resume_rechecks_restricted_tool_history() -> Result<()> {
    replay::check_retrieved_access(replay::Resume::History).await
}

#[tokio::test]
async fn resume_rechecks_restricted_tool_history_in_projection() -> Result<()> {
    replay::check_retrieved_access(replay::Resume::CompressedHistory).await
}

#[tokio::test]
async fn interaction_resume_keeps_policy_and_pairs() -> Result<()> {
    replay::exercise(replay::Resume::Interaction).await
}

#[tokio::test]
async fn interaction_resume_requires_original_dispatch_binding() -> Result<()> {
    replay::exercise_changed(
        replay::Resume::Interaction,
        replay::Change::AnswerRouteChanged,
    )
    .await
}

#[tokio::test]
async fn restart_after_closed_interaction_rejects_incomplete_batch() -> Result<()> {
    replay::exercise_changed(
        replay::Resume::Interaction,
        replay::Change::RestartAfterAnswer,
    )
    .await
}

#[tokio::test]
async fn restart_resume_keeps_policy_and_pairs() -> Result<()> {
    replay::exercise(replay::Resume::Restart).await
}

#[tokio::test]
async fn resume_stops_when_explicit_skill_changes() -> Result<()> {
    replay::exercise_changed(replay::Resume::Ordinary, replay::Change::SkillReplaced).await
}

#[tokio::test]
async fn resume_scopes_skill_evidence_to_the_approved_turn() -> Result<()> {
    replay::exercise_changed(
        replay::Resume::Ordinary,
        replay::Change::EarlierSkillInvalid,
    )
    .await?;
    replay::exercise_changed(
        replay::Resume::Ordinary,
        replay::Change::CurrentSkillInvalid,
    )
    .await
}

#[tokio::test]
async fn interaction_resume_stops_when_required_backend_is_unavailable() -> Result<()> {
    replay::exercise_changed(
        replay::Resume::Interaction,
        replay::Change::BackendUnavailable,
    )
    .await
}

#[tokio::test]
async fn interaction_resume_uses_only_current_project_source() -> Result<()> {
    replay::exercise_changed(replay::Resume::Interaction, replay::Change::SourceRebound).await
}

#[tokio::test]
async fn resume_refuses_mismatched_provider_call_before_execution() -> Result<()> {
    replay::exercise_changed(replay::Resume::Ordinary, replay::Change::CallMismatch).await
}

fn ttl() -> ApprovalTtlPolicy {
    ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap()
}

fn digest(ch: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", ch.to_string().repeat(64))).unwrap()
}

#[test]
fn server_overwrites_untrusted_bindings_and_rejects_smuggled_magic_keys() -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let owner_id = UserId(uuid::Uuid::new_v4());
    let forged_owner = UserId(uuid::Uuid::new_v4());
    let project_id = ProjectId(uuid::Uuid::new_v4());
    let session_id = SessionId(uuid::Uuid::new_v4());
    let task_id = TaskId(uuid::Uuid::new_v4());
    let policy_rev = digest('a').as_str().to_owned();

    let abs_root = std::env::temp_dir().join("zen-t6-workspace");

    // 1. Magic keys smuggled in caller input_json are rejected fail-closed.
    for magic_key in [
        "__zen_session_binding",
        "__zen_workspace_binding",
        "__zen_repository_binding",
    ] {
        let mut smuggled = PolicyToolReplayInput {
            workspace_id: "ws-1".into(),
            authorization_root: abs_root.clone(),
            working_directory: abs_root.clone(),
            sandbox_profile_name: "WORKSPACE_WRITE".into(),
            estimated_tool_units: 1,
            completion_mode: "tool_prompt".into(),
            input_json: serde_json::json!({
                magic_key: "forged",
                "arguments": {"path": "a.txt"}
            })
            .to_string(),
            provider_tool_call_id: None,
            web_binding_json: None,
            mcp_binding_json: None,
            mcp_approval_binding_digest: None,
            mcp_grant_binding_digest: None,
            mcp_mutation_scope: None,
            mcp_network_scope: None,
            mcp_risk_class: None,
            mcp_grant_expires_at: None,
            policy_decision: None,
            sealed_binding: None,
            continuation: None,
        };
        assert!(
            smuggled
                .seal_server_continuation(
                    owner_id,
                    Some(project_id),
                    session_id.clone(),
                    task_id.clone(),
                    "turn-1",
                    "call-1",
                    ExecutionOrigin::RemoteHttp,
                    "workspace.publish_document",
                    digest('b'),
                    digest('c'),
                    BTreeSet::from([RiskClass::WorkspaceWrite]),
                    BackendKind::BrokeredInProcess,
                    ApprovalScope::Once,
                    BTreeSet::from([ApprovalScope::Once]),
                    ApproverRoute::ProjectMaintainer,
                    Some(project_id),
                    &policy_rev,
                    now + Duration::minutes(5),
                    0,
                    None,
                )
                .is_err(),
            "smuggled magic key {magic_key} must be rejected"
        );
    }

    // 2. Any pre-populated untrusted continuation is unconditionally overwritten by server facts.
    let raw_input = serde_json::json!({
        "artifact_id": "art-1",
        "project_id": project_id,
        "document_path": "docs/report.md",
    })
    .to_string();
    let expected_digest = canonical_json_digest(&raw_input)?;
    let mut binding = PolicyToolReplayInput {
        workspace_id: "ws-1".into(),
        authorization_root: abs_root.clone(),
        working_directory: abs_root.clone(),
        sandbox_profile_name: "WORKSPACE_WRITE".into(),
        estimated_tool_units: 1,
        completion_mode: "tool_prompt".into(),
        input_json: raw_input.clone(),
        provider_tool_call_id: None,
        web_binding_json: None,
        mcp_binding_json: None,
        mcp_approval_binding_digest: None,
        mcp_grant_binding_digest: None,
        mcp_mutation_scope: None,
        mcp_network_scope: None,
        mcp_risk_class: None,
        mcp_grant_expires_at: None,
        policy_decision: Some(PolicyDecision {
            tool_name: "workspace.publish_document".into(),
            outcome: PolicyDecisionOutcome::RequireApproval,
            reason: "maintainer review".into(),
            sandbox_profile_name: "WORKSPACE_WRITE".into(),
            estimated_tool_units: 1,
            risk_reason: None,
            approval_pattern_key: None,
            risk_class: Some(ToolRiskClass::SensitiveShared),
            approval_mode: Some(ToolApprovalMode::ApproveMaintainer),
            policy_revision: Some(policy_rev.clone()),
        }),
        sealed_binding: None,
        // Untrusted forged continuation supplied before sealing:
        continuation: Some(StructuredApprovalContinuation {
            schema_revision: 1,
            owner_id: forged_owner,
            tenant_project_id: None,
            workspace_id: "forged-ws".into(),
            session_id: SessionId(uuid::Uuid::new_v4()),
            task_id: TaskId(uuid::Uuid::new_v4()),
            turn_id: "forged-turn".into(),
            tool_call_id: "forged-call".into(),
            origin: ExecutionOrigin::LocalInteractive,
            tool_name: "native.echo".into(),
            canonical_input_digest: digest('f'),
            tool_descriptor_digest: digest('f'),
            execution_plan_digest: digest('f'),
            risk_classes: BTreeSet::from([RiskClass::Read]),
            sandbox_profile_name: "FORGED".into(),
            backend: BackendKind::BrokeredInProcess,
            requested_scope: ApprovalScope::Session,
            legal_scopes: BTreeSet::from([ApprovalScope::Session]),
            approver_route: ApproverRoute::SelfApproval,
            target_project_id: None,
            policy_revision: "forged-rev".into(),
            expires_at: now + Duration::hours(99),
            expected_breaker_epoch: 99,
            fencing_state: ContinuationFencingState::Approved,
        }),
    };
    let typed_seal = SealedToolBinding::WorkspaceArtifact {
        owner_id: owner_id.0.to_string(),
        session_id: session_id.0.to_string(),
        task_id: task_id.0.to_string(),
        tool: "workspace.publish_document".into(),
        artifact_id: "art-1".into(),
        sha256: "e".repeat(64),
        size: 42,
    };
    binding.seal_server_continuation(
        owner_id,
        Some(project_id),
        session_id.clone(),
        task_id.clone(),
        "turn-1",
        "call-1",
        ExecutionOrigin::RemoteHttp,
        "workspace.publish_document",
        digest('b'),
        digest('c'),
        BTreeSet::from([RiskClass::WorkspaceWrite]),
        BackendKind::BrokeredInProcess,
        ApprovalScope::Once,
        BTreeSet::from([ApprovalScope::Once]),
        ApproverRoute::ProjectMaintainer,
        Some(project_id),
        &policy_rev,
        now + Duration::minutes(5),
        0,
        Some(typed_seal.clone()),
    )?;

    let cont = binding.continuation.as_ref().expect("sealed continuation");
    assert_eq!(cont.owner_id, owner_id);
    assert_eq!(cont.tenant_project_id, Some(project_id));
    assert_eq!(cont.workspace_id, "ws-1");
    assert_eq!(cont.session_id, session_id);
    assert_eq!(cont.task_id, task_id);
    assert_eq!(cont.canonical_input_digest, expected_digest);
    assert_eq!(cont.approver_route, ApproverRoute::ProjectMaintainer);
    assert_eq!(cont.target_project_id, Some(project_id));
    assert_eq!(cont.fencing_state, ContinuationFencingState::Pending);
    assert_eq!(binding.sealed_binding, Some(typed_seal));
    assert_eq!(
        binding.approval_route("workspace.publish_document")?,
        (ApproverRoute::ProjectMaintainer, Some(project_id))
    );

    // 3. Input mutation after sealing is detected immediately.
    binding.input_json = serde_json::json!({
        "artifact_id": "art-1",
        "project_id": project_id,
        "document_path": "docs/MUTATED.md",
    })
    .to_string();
    assert!(
        binding.validate().is_err(),
        "input mutation must fail continuation digest validation"
    );
    Ok(())
}

#[tokio::test]
async fn policy_tool_revocation_rebinding_input_mutation_duplicate_and_ambiguous_crash_fail_closed(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let configured = dir.path().join("authority.db");
    migrate_approval_authority_v0200(&configured).await?;
    let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()).await?);
    let authority =
        Arc::new(SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl()).await?);

    let owner = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "owner".into(),
        org_role: zen_agent_domain::OrgRole::Member,
        enabled: true,
    };
    let maintainer = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "maintainer".into(),
        org_role: zen_agent_domain::OrgRole::Member,
        enabled: true,
    };
    store.create_user(&owner).await?;
    store.create_user(&maintainer).await?;
    let project = TeamProject {
        project_id: ProjectId(uuid::Uuid::new_v4()),
        name: "proj".into(),
        enabled: true,
    };
    store.create_project(&project).await?;
    store
        .set_project_member(&project.project_id, &owner.user_id, ProjectRole::Developer)
        .await?;
    store
        .set_project_member(
            &project.project_id,
            &maintainer.user_id,
            ProjectRole::Maintainer,
        )
        .await?;
    let workspace = Workspace {
        workspace_id: WorkspaceId(uuid::Uuid::new_v4().to_string()),
        owner_id: owner.user_id,
        project_id: Some(project.project_id),
        name: "ws".into(),
        container_image: String::new(),
        is_default: false,
        archived: false,
    };
    store.create_workspace(&workspace).await?;

    let owner_actor =
        zen_agent_domain::ActorContext::from_verified(&owner, ExecutionOrigin::RemoteHttp);
    let maint_actor =
        zen_agent_domain::ActorContext::from_verified(&maintainer, ExecutionOrigin::RemoteHttp);

    let now = OffsetDateTime::now_utc();
    let session_id = SessionId(uuid::Uuid::new_v4());
    let session = store
        .create_session(SessionRecord {
            owner_id: owner.user_id,
            project_id: Some(project.project_id),
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: workspace.workspace_id.0.clone(),
            authorization_root: dir.path().to_path_buf(),
            working_directory: dir.path().to_path_buf(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let make_req = |task: &TaskRecord,
                    input_json: &str,
                    rev: &str|
     -> Result<(ScopedApprovalRequestRecord, PolicyToolReplayInput)> {
        let plan_digest = digest('d');
        let desc_digest = digest('e');
        let request = ScopedApprovalRequestRecord {
            trust_binding: None,
            request_id: ScopedApprovalRequestId::new(),
            requested_execution_id: ExecutionIdentity::new(),
            task_id: task.task_id.clone(),
            session_id: session.session_id.clone(),
            turn_id: task.turn_id.clone(),
            tool_call_id: uuid::Uuid::new_v4().to_string(),
            origin: ExecutionOrigin::RemoteHttp,
            operator_routing_identity: owner.user_id.0.to_string(),
            approver_route: ApproverRoute::ProjectMaintainer,
            target_project_id: Some(project.project_id),
            tool_name: "workspace.publish_document".into(),
            tool_descriptor_digest: desc_digest.clone(),
            risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
            reason_codes: BTreeSet::from([POLICY_TOOL_ONCE_REASON_CODE.into()]),
            summary: ApprovalPresentationV1::from_exact_binding(
                "workspace.publish_document",
                &plan_digest,
                None,
            )?,
            backend: BackendKind::BrokeredInProcess,
            execution_plan_digest: plan_digest.clone(),
            candidate_grant_scope_digest: None,
            candidate_grant_scope_json: None,
            requested_scope: ApprovalScope::Once,
            legal_scopes: BTreeSet::from([ApprovalScope::Once]),
            effective_scope: None,
            policy_revision: rev.to_owned(),
            state: ApprovalRequestLifecycle::Pending,
            expires_at: now + Duration::minutes(10),
            decision_actor: None,
            decision_note: None,
            created_at: now,
            updated_at: now,
        };
        let mut binding = PolicyToolReplayInput {
            workspace_id: session.workspace_id.clone(),
            authorization_root: session.authorization_root.clone(),
            working_directory: session.working_directory.clone(),
            sandbox_profile_name: "WORKSPACE_WRITE".into(),
            estimated_tool_units: 1,
            completion_mode: "tool_prompt".into(),
            input_json: input_json.to_owned(),
            provider_tool_call_id: Some(request.tool_call_id.clone()),
            web_binding_json: None,
            mcp_binding_json: None,
            mcp_approval_binding_digest: None,
            mcp_grant_binding_digest: None,
            mcp_mutation_scope: None,
            mcp_network_scope: None,
            mcp_risk_class: None,
            mcp_grant_expires_at: None,
            policy_decision: Some(PolicyDecision {
                tool_name: "workspace.publish_document".into(),
                outcome: PolicyDecisionOutcome::RequireApproval,
                reason: "maintainer review".into(),
                sandbox_profile_name: "WORKSPACE_WRITE".into(),
                estimated_tool_units: 1,
                risk_reason: None,
                approval_pattern_key: None,
                risk_class: Some(ToolRiskClass::SensitiveShared),
                approval_mode: Some(ToolApprovalMode::ApproveMaintainer),
                policy_revision: Some(rev.to_owned()),
            }),
            sealed_binding: None,
            continuation: None,
        };
        binding.seal_server_continuation(
            owner.user_id,
            Some(project.project_id),
            session.session_id.clone(),
            task.task_id.clone(),
            &task.turn_id,
            &request.tool_call_id,
            ExecutionOrigin::RemoteHttp,
            "workspace.publish_document",
            desc_digest,
            plan_digest,
            BTreeSet::from([RiskClass::WorkspaceWrite]),
            BackendKind::BrokeredInProcess,
            ApprovalScope::Once,
            BTreeSet::from([ApprovalScope::Once]),
            ApproverRoute::ProjectMaintainer,
            Some(project.project_id),
            rev,
            request.expires_at,
            0,
            Some(SealedToolBinding::WorkspaceArtifact {
                owner_id: owner.user_id.0.to_string(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                tool: "workspace.publish_document".into(),
                artifact_id: "art-1".into(),
                sha256: "f".repeat(64),
                size: 16,
            }),
        )?;
        Ok((request, binding))
    };

    let policy_rev = digest('1').as_str().to_owned();
    let input_json = serde_json::json!({
        "artifact_id": "art-1",
        "project_id": project.project_id,
        "document_path": "docs/spec.md",
    })
    .to_string();

    // Case A: Revocation AFTER approval before consume (maintainer demoted/removed after approving)
    let task_a = store
        .create_task(TaskRecord {
            task_id: TaskId(uuid::Uuid::new_v4()),
            session_id: session.session_id.clone(),
            turn_id: "turn-a".into(),
            workspace_id: session.workspace_id.clone(),
            input_text: "publish a".into(),
            lifecycle_state: TaskLifecycleState::WaitingApproval,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let (req_a, bind_a) = make_req(&task_a, &input_json, &policy_rev)?;
    assert!(matches!(
        authority
            .create_policy_tool_request(req_a.clone(), bind_a)
            .await?,
        CreateScopedApprovalOutcome::Created(_)
    ));
    let DecideScopedApprovalOutcome::Resolved(approved_a) = authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: Some(maint_actor.clone()),
            request_id: req_a.request_id.clone(),
            expected_updated_at: req_a.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: maintainer.user_id.0.to_string(),
            note: "approved".into(),
            ttl_policy: ttl(),
            now: now + Duration::seconds(1),
        })
        .await?
    else {
        panic!("expected resolved approval");
    };
    // Duplicate approve attempt must NOT re-issue a fresh approval
    assert!(matches!(
        authority
            .decide_scoped_request(DecideScopedApprovalCommand {
                trust_binding: None,
                trusted_actor: Some(maint_actor.clone()),
                request_id: req_a.request_id.clone(),
                expected_updated_at: req_a.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope: ApprovalScope::Once,
                actor: maintainer.user_id.0.to_string(),
                note: "duplicate".into(),
                ttl_policy: ttl(),
                now: now + Duration::seconds(2),
            })
            .await?,
        DecideScopedApprovalOutcome::AlreadyResolved(_)
    ));
    // Revoke maintainer role AFTER approval, BEFORE execution consume
    store
        .remove_project_member(&project.project_id, &maintainer.user_id)
        .await?;
    assert!(
        authority
            .consume_policy_tool_request(ConsumePolicyToolCommand {
                trusted_actor: Some(owner_actor.clone()),
                request_id: req_a.request_id.clone(),
                expected_updated_at: approved_a.updated_at,
                expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
                now: now + Duration::seconds(3),
            })
            .await
            .is_err(),
        "post-approval maintainer revocation must block execution consume"
    );

    // Restore maintainer for Case B: input mutation detected at consume time.
    // Note: Case A's session is now quarantined (`governance_stop_required = 1`),
    // so creating a new task on Case A's session must fail closed, and Case B/C
    // use a fresh session under the restored maintainer.
    store
        .set_project_member(
            &project.project_id,
            &maintainer.user_id,
            ProjectRole::Maintainer,
        )
        .await?;
    assert!(
        store
            .create_task(TaskRecord {
                task_id: TaskId(uuid::Uuid::new_v4()),
                session_id: session.session_id.clone(),
                turn_id: "turn-quarantined".into(),
                workspace_id: session.workspace_id.clone(),
                input_text: "blocked on quarantined session".into(),
                lifecycle_state: TaskLifecycleState::WaitingApproval,
                created_at: now,
                updated_at: now,
            })
            .await
            .is_err(),
        "governance-quarantined session must reject new tasks"
    );
    let session_bc = store
        .create_session(SessionRecord {
            owner_id: owner.user_id,
            project_id: Some(project.project_id),
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(uuid::Uuid::new_v4()),
            workspace_id: workspace.workspace_id.0.clone(),
            authorization_root: dir.path().to_path_buf(),
            working_directory: dir.path().to_path_buf(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let task_b = store
        .create_task(TaskRecord {
            task_id: TaskId(uuid::Uuid::new_v4()),
            session_id: session_bc.session_id.clone(),
            turn_id: "turn-b".into(),
            workspace_id: session_bc.workspace_id.clone(),
            input_text: "publish b".into(),
            lifecycle_state: TaskLifecycleState::WaitingApproval,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let (mut req_b, mut bind_b) = make_req(&task_b, &input_json, &policy_rev)?;
    req_b.session_id = session_bc.session_id.clone();
    if let Some(cont) = bind_b.continuation.as_mut() {
        cont.session_id = session_bc.session_id.clone();
    }
    if let Some(SealedToolBinding::WorkspaceArtifact { session_id, .. }) =
        bind_b.sealed_binding.as_mut()
    {
        *session_id = session_bc.session_id.0.to_string();
    }
    authority
        .create_policy_tool_request(req_b.clone(), bind_b.clone())
        .await?;
    let DecideScopedApprovalOutcome::Resolved(approved_b) = authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: Some(maint_actor.clone()),
            request_id: req_b.request_id.clone(),
            expected_updated_at: req_b.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: maintainer.user_id.0.to_string(),
            note: "approved b".into(),
            ttl_policy: ttl(),
            now: now + Duration::seconds(1),
        })
        .await?
    else {
        panic!("expected resolved approval b");
    };
    // Mutate persisted input_json while keeping the sealed continuation digest intact
    bind_b.input_json = serde_json::json!({
        "artifact_id": "art-1",
        "project_id": project.project_id,
        "document_path": "docs/TAMPERED.md",
    })
    .to_string();
    authority
        .overwrite_policy_tool_binding_for_test(&req_b.request_id, &serde_json::to_string(&bind_b)?)
        .await?;
    assert!(
        authority
            .consume_policy_tool_request(ConsumePolicyToolCommand {
                trusted_actor: Some(owner_actor.clone()),
                request_id: req_b.request_id.clone(),
                expected_updated_at: approved_b.updated_at,
                expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
                now: now + Duration::seconds(2),
            })
            .await
            .is_err(),
        "mutated input_json must fail closed at consume time"
    );

    // Case C: Crash during execution (Consumed + ToolCall in Running) -> unknown effect reconciled to Failed/AMBIGUOUS, never replayed
    let task_c = store
        .create_task(TaskRecord {
            task_id: TaskId(uuid::Uuid::new_v4()),
            session_id: session_bc.session_id.clone(),
            turn_id: "turn-c".into(),
            workspace_id: session_bc.workspace_id.clone(),
            input_text: "publish c".into(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let (mut req_c, mut bind_c) = make_req(&task_c, &input_json, &policy_rev)?;
    req_c.session_id = session_bc.session_id.clone();
    if let Some(cont) = bind_c.continuation.as_mut() {
        cont.session_id = session_bc.session_id.clone();
    }
    if let Some(SealedToolBinding::WorkspaceArtifact { session_id, .. }) =
        bind_c.sealed_binding.as_mut()
    {
        *session_id = session_bc.session_id.0.to_string();
    }
    authority
        .create_policy_tool_request(req_c.clone(), bind_c)
        .await?;
    let DecideScopedApprovalOutcome::Resolved(approved_c) = authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: Some(maint_actor.clone()),
            request_id: req_c.request_id.clone(),
            expected_updated_at: req_c.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: maintainer.user_id.0.to_string(),
            note: "approved c".into(),
            ttl_policy: ttl(),
            now: now + Duration::seconds(1),
        })
        .await?
    else {
        panic!("expected resolved approval c");
    };
    let consumed_c = authority
        .consume_policy_tool_request(ConsumePolicyToolCommand {
            trusted_actor: Some(owner_actor.clone()),
            request_id: req_c.request_id.clone(),
            expected_updated_at: approved_c.updated_at,
            expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
            now: now + Duration::seconds(2),
        })
        .await?;
    assert!(matches!(consumed_c, ConsumePolicyToolOutcome::Consumed(_)));
    // Second consume MUST return AlreadyConsumed (never replays)
    assert!(matches!(
        authority
            .consume_policy_tool_request(ConsumePolicyToolCommand {
                trusted_actor: Some(owner_actor.clone()),
                request_id: req_c.request_id.clone(),
                expected_updated_at: approved_c.updated_at,
                expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
                now: now + Duration::seconds(3),
            })
            .await?,
        ConsumePolicyToolOutcome::AlreadyConsumed
    ));
    // Simulate crash during execution: ToolCall persisted as Running
    store
        .create_tool_call(ToolCallRecord {
            tool_call_id: ToolCallId(uuid::Uuid::parse_str(&req_c.tool_call_id)?),
            task_id: task_c.task_id.clone(),
            session_id: session_bc.session_id.clone(),
            tool_name: "workspace.publish_document".into(),
            input_json,
            lifecycle_state: ToolCallLifecycleState::Running,
            output_json: None,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let ambiguous = authority
        .list_consumed_policy_tool_requests_without_terminal_call(16)
        .await?;
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].request_id, req_c.request_id);

    Ok(())
}

#[test]
fn magic_fields_and_in_memory_continuation_are_retired_while_approval_migration_stays_active() {
    let domain_policy =
        include_str!("../../zen-agent-domain/src/policy_tool_approval.rs").replace("\r\n", "\n");
    let handoff = include_str!("../src/app/policy_tool_approval_handoff.rs").replace("\r\n", "\n");
    let session_tools =
        include_str!("../src/app/services/tool/container_dispatcher/session_tools.rs")
            .replace("\r\n", "\n");
    let workspace_tools =
        include_str!("../src/app/services/tool/container_dispatcher/workspace_tools.rs")
            .replace("\r\n", "\n");
    let repository_tools =
        include_str!("../src/app/services/tool/container_dispatcher/repository_tools.rs")
            .replace("\r\n", "\n");
    let repo_publish = include_str!("../../zen-agent-adapters/src/sqlite/repository_publish.rs")
        .replace("\r\n", "\n");
    let scoped = include_str!("../src/app/scoped_approval_handoff.rs").replace("\r\n", "\n");
    let migration = include_str!("../../zen-agent-adapters/src/sqlite/approval_migration.rs")
        .replace("\r\n", "\n");

    // 1. Magic JSON wrapper fields are eliminated from producers/consumers
    for (name, src) in [
        ("policy_tool_approval_handoff.rs", &handoff),
        ("session_tools.rs", &session_tools),
        ("workspace_tools.rs", &workspace_tools),
        ("repository_tools.rs", &repository_tools),
        ("repository_publish.rs", &repo_publish),
    ] {
        for magic in [
            "__zen_session_binding",
            "__zen_workspace_binding",
            "__zen_repository_binding",
        ] {
            assert!(
                !src.contains(magic),
                "{name} must not produce or consume magic field {magic}"
            );
        }
    }
    // Domain only lists them in the reserved-key rejection guard, never reads them as authority
    assert!(!domain_policy.contains("input.get(\"__zen_workspace_binding\")"));
    assert!(!domain_policy.contains("input.get(\"__zen_repository_binding\")"));
    assert!(!domain_policy.contains("input.get(\"__zen_session_binding\")"));

    // 2. ScopedApprovalHandoff no longer holds an in-memory pending BTreeMap continuation registry
    assert!(
        !scoped.contains("pending: Arc<Mutex<BTreeMap<String, ScopedApprovalHandoffInput>>>"),
        "ScopedApprovalHandoff must retire its in-memory pending continuation registry"
    );

    // 3. approval_migration retains its active startup migration & fencing duties
    assert!(migration.contains("pub async fn migrate_approval_authority_v0200"));
    assert!(migration.contains("connect_fenced_pool"));
}
