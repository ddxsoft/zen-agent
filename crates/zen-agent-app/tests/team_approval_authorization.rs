use anyhow::Result;
use std::{collections::BTreeSet, path::Path, sync::Arc};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    migrate_approval_authority_v0200, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
};
use zen_agent_app::{team_execution::TeamExecutionService, workspace::WorkspaceService};
use zen_agent_domain::*;
use zen_agent_ports::*;
#[tokio::test]
async fn team_execution_requires_current_owner_through_once_and_resume() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("authority.db");
    let migrated = migrate_approval_authority_v0200(&path).await?;
    let ttl = ApprovalTtlPolicy::new(600, 28800, 86400)?;
    let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&path, ttl.clone()).await?);
    let authority =
        Arc::new(SqliteApprovalAuthorityStore::connect_v0200_fenced(&path, ttl.clone()).await?);
    let mut actors = Vec::new();
    for (name, role) in [
        ("A", OrgRole::Member),
        ("B", OrgRole::Member),
        ("Admin", OrgRole::Admin),
    ] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        actors.push(ActorContext::from_verified(
            &user,
            ExecutionOrigin::RemoteHttp,
        ));
    }
    // Ordinary and authority-first in-memory connections install the same identity schema.
    let volatile = SqliteRuntimeStateStore::connect_in_memory_with_authority(ttl.clone()).await?;
    drop(volatile);
    let normal = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let normal_user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "normal".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    normal.create_user(&normal_user).await?;
    let normal_actor = ActorContext::from_verified(&normal_user, ExecutionOrigin::RemoteHttp);
    let normal_session = WorkspaceService::new(normal.clone(), temp.path().join("normal"))?
        .create_session(&normal_actor, None, None)
        .await?;
    TeamExecutionService::new(normal, authority.clone())
        .create_task(&normal_actor, &normal_session.session_id, "normal".into())
        .await?;
    let a = &actors[0];
    let b = &actors[1];
    let admin = &actors[2];
    let ws = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let session = ws.create_session(a, None, None).await?;
    let service = TeamExecutionService::new(store.clone(), authority.clone());
    let task = service
        .create_task(a, &session.session_id, "input".into())
        .await?;
    service.authorize_tool(a, &task).await?;
    assert!(service.authorize_tool(b, &task).await.is_err());
    assert!(service.authorize_tool(admin, &task).await.is_err());
    let mut forged = task.clone();
    forged.workspace_id = "foreign".into();
    assert!(service.authorize_tool(a, &forged).await.is_err());
    let now = OffsetDateTime::now_utc();
    let (mut request, mut binding) = policy_fixture(now, &session.authorization_root);
    request.task_id = task.task_id.clone();
    request.session_id = session.session_id.clone();
    request.turn_id = task.turn_id.clone();
    binding.workspace_id = session.workspace_id.clone();
    binding.working_directory = session.working_directory.clone();
    authority
        .create_policy_tool_request(request.clone(), binding)
        .await?;
    let command = DecideScopedApprovalCommand {
        trust_binding: None,
        trusted_actor: None,
        request_id: request.request_id.clone(),
        expected_updated_at: now,
        decision: ApprovalDecision::Approve,
        selected_scope: ApprovalScope::Once,
        actor: "forged-local".into(),
        note: "fixture".into(),
        ttl_policy: ttl.clone(),
        now: now + Duration::seconds(1),
    };
    assert!(authority
        .decide_scoped_request(command.clone())
        .await
        .is_err());
    assert!(service.decide(b, command.clone()).await.is_err());
    assert!(service.decide(admin, command.clone()).await.is_err());
    let decided = service.decide(a, command).await?;
    let DecideScopedApprovalOutcome::Resolved(approved) = decided else {
        panic!("not approved")
    };

    // The separate sandbox/process admission transaction needs the same actor.
    for actor in [None, Some(b.clone()), Some(admin.clone())] {
        assert!(authority
            .begin_execution_intent(BeginExecutionIntentCommand {
                trusted_actor: actor,
                authority: ExecutionAuthority::Once {
                    request_id: request.request_id.clone()
                },
                execution_id: request.requested_execution_id.clone(),
                effect_kind: ExecutionEffectKind::SandboxProcess,
                execution_plan_digest: request.execution_plan_digest.clone(),
                expected_grant_scope_digest: None,
                reusable_coverage: None,
                lease_nonce: LeaseNonce::parse("a".repeat(32))?,
                owner_token: LeaseOwnerToken::parse("b".repeat(32))?,
                expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
                ttl_policy: ttl.clone(),
                now: now + Duration::seconds(2)
            })
            .await
            .is_err());
    }
    let consume = ConsumePolicyToolCommand {
        trusted_actor: None,
        request_id: request.request_id.clone(),
        expected_updated_at: approved.updated_at,
        expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
        now: now + Duration::seconds(2),
    };
    assert!(service.consume(b, consume.clone()).await.is_err());
    assert!(service.consume(admin, consume.clone()).await.is_err());
    assert!(authority
        .consume_policy_tool_request(consume.clone())
        .await
        .is_err());
    assert!(matches!(
        service.consume(a, consume.clone()).await?,
        ConsumePolicyToolOutcome::Consumed(_)
    ));
    assert!(matches!(
        service.consume(a, consume).await?,
        ConsumePolicyToolOutcome::AlreadyConsumed
    ));
    assert_eq!(
        service.resume_actor(&task.task_id).await?.user_id(),
        a.user_id()
    );

    // A background claim carries a durable owner/project snapshot and rechecks the
    // target project's current membership at execution admission.
    let project = TeamProject {
        project_id: ProjectId(uuid::Uuid::new_v4()),
        name: "target".into(),
        enabled: true,
    };
    store.create_project(&project).await?;
    store
        .set_project_member(&project.project_id, &a.user_id(), ProjectRole::Developer)
        .await?;
    let workspace = Workspace {
        workspace_id: WorkspaceId(uuid::Uuid::new_v4().to_string()),
        owner_id: a.user_id(),
        project_id: Some(project.project_id),
        name: "target".into(),
        container_image: String::new(),
        is_default: false,
        archived: false,
    };
    store.create_workspace(&workspace).await?;
    let project_session = ws
        .create_session(a, Some(&workspace.workspace_id), None)
        .await?;
    let project_task = service
        .create_task(a, &project_session.session_id, "background".into())
        .await?;
    let job = BackgroundJobRecord {
        background_job_id: BackgroundJobId(uuid::Uuid::new_v4()),
        task_id: project_task.task_id.clone(),
        session_id: project_session.session_id.clone(),
        job_type: "echo".into(),
        payload_json: "{}".into(),
        due_at: now,
        lifecycle_state: BackgroundJobLifecycleState::Pending,
        output_json: None,
        last_error: None,
        created_at: now,
        updated_at: now,
        started_at: None,
        finished_at: None,
    };
    store.create_background_job(job.clone()).await?;
    let claim = store
        .claim_due_background_jobs(BackgroundJobClaimRequest {
            holder_id: "scheduler".into(),
            due_before: now,
            now,
            limit: 1,
            max_attempts: 3,
            lease_ttl: Duration::minutes(1),
            execution_timeout: Duration::minutes(5),
        })
        .await?
        .remove(0);
    store
        .remove_project_member(&project.project_id, &a.user_id())
        .await?;
    assert!(service.resume_actor(&project_task.task_id).await.is_err());
    assert!(service.authorize_tool(a, &project_task).await.is_err());
    assert_ne!(
        store
            .begin_background_job_execution(claim.claim.clone(), now)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    store
        .set_project_member(&project.project_id, &a.user_id(), ProjectRole::Developer)
        .await?;
    assert!(service.resume_actor(&project_task.task_id).await.is_err());
    assert_ne!(
        store
            .begin_background_job_execution(claim.claim, now)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    // Build old active authorizations before disabling A; startup must retire them
    // rather than filling their missing identity from the Task.
    let mut old_ids = Vec::new();
    for approved in [false, true] {
        let (mut old, mut binding) = policy_fixture(now, &session.authorization_root);
        old.task_id = task.task_id.clone();
        old.session_id = session.session_id.clone();
        old.turn_id = task.turn_id.clone();
        binding.workspace_id = session.workspace_id.clone();
        binding.working_directory = session.working_directory.clone();
        authority
            .create_policy_tool_request(old.clone(), binding)
            .await?;
        if approved {
            service
                .decide(
                    a,
                    DecideScopedApprovalCommand {
                        trust_binding: None,
                        trusted_actor: None,
                        request_id: old.request_id.clone(),
                        expected_updated_at: now,
                        decision: ApprovalDecision::Approve,
                        selected_scope: ApprovalScope::Once,
                        actor: "forged".into(),
                        note: "old".into(),
                        ttl_policy: ttl.clone(),
                        now: now + Duration::seconds(1),
                    },
                )
                .await?;
        }
        old_ids.push(old.request_id);
    }
    store.set_user_enabled(&a.user_id(), false).await?;
    assert!(service.resume_actor(&task.task_id).await.is_err());
    assert!(service.authorize_tool(a, &task).await.is_err());
    // Unowned pending/approved requests are invalidated; consumed audit history remains intact.
    let url = format!("sqlite://{}", migrated.database_path.display()).replace('\\', "/");
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE scoped_approval_requests_v1 SET owner_id=NULL WHERE request_id=?")
        .bind(request.request_id.to_string())
        .execute(&raw)
        .await?;

    for id in &old_ids {
        sqlx::query("UPDATE scoped_approval_requests_v1 SET owner_id=NULL WHERE request_id=?")
            .bind(id.to_string())
            .execute(&raw)
            .await?;
    }
    let snapshot: (String, String) =
        sqlx::query_as("SELECT owner_id,project_id FROM background_jobs WHERE background_job_id=?")
            .bind(job.background_job_id.0.to_string())
            .fetch_one(&raw)
            .await?;
    assert_eq!(
        snapshot,
        (a.user_id().0.to_string(), project.project_id.0.to_string())
    );
    drop(authority);
    drop(service);
    drop(store);
    let reopened = SqliteRuntimeStateStore::connect_v0200_fenced(&path, ttl.clone()).await?;
    let state: String = sqlx::query_scalar(
        "SELECT lifecycle_state FROM scoped_approval_requests_v1 WHERE request_id=?",
    )
    .bind(request.request_id.to_string())
    .fetch_one(&raw)
    .await?;
    assert_eq!(state, "CONSUMED");
    for id in old_ids {
        let state: (String, Option<String>) = sqlx::query_as(
            "SELECT lifecycle_state,owner_id FROM scoped_approval_requests_v1 WHERE request_id=?",
        )
        .bind(id.to_string())
        .fetch_one(&raw)
        .await?;
        assert_eq!(state, ("STALE".into(), None));
        let events:i64=sqlx::query_scalar("SELECT COUNT(*) FROM approval_audit_events_v1 WHERE request_id=? AND event_kind='STALE'").bind(id.to_string()).fetch_one(&raw).await?;
        assert_eq!(events, 1);
    }
    drop(reopened);
    Ok(())
}
fn security_digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn scoped_request_fixture(
    tool_name: &str,
    risk_classes: BTreeSet<RiskClass>,
    reason_codes: BTreeSet<String>,
    created_at: OffsetDateTime,
    expires_at: OffsetDateTime,
) -> ScopedApprovalRequestRecord {
    let call_identity = uuid::Uuid::new_v4();
    ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: ScopedApprovalRequestId::new(),
        requested_execution_id: ExecutionIdentity::new(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{call_identity}"),
        tool_call_id: uuid::Uuid::new_v4().to_string(),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: tool_name.to_owned(),
        tool_descriptor_digest: security_digest('a'),
        risk_classes,
        reason_codes,
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            tool_name,
            &security_digest('b'),
            None,
        )
        .unwrap(),
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest: security_digest('b'),
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: [ApprovalScope::Once].into_iter().collect(),
        effective_scope: None,
        policy_revision: "policy-v1".to_owned(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at,
        decision_actor: None,
        decision_note: None,
        created_at,
        updated_at: created_at,
    }
}

fn policy_fixture(
    now: OffsetDateTime,
    root: &Path,
) -> (ScopedApprovalRequestRecord, PolicyToolReplayInput) {
    let request = scoped_request_fixture(
        "native.fs.write",
        [RiskClass::WorkspaceWrite].into_iter().collect(),
        [POLICY_TOOL_ONCE_REASON_CODE.to_owned()]
            .into_iter()
            .collect(),
        now,
        now + Duration::minutes(10),
    );
    let binding = PolicyToolReplayInput {
        workspace_id: "workspace-1".to_owned(),
        authorization_root: root.to_path_buf(),
        working_directory: root.join("workspace"),
        sandbox_profile_name: "restricted".to_owned(),
        estimated_tool_units: 1,
        completion_mode: "tool_prompt".to_owned(),
        input_json: r#"{"content":"approved","path":"note.txt"}"#.to_owned(),
        provider_tool_call_id: Some(request.tool_call_id.clone()),
        web_binding_json: None,
        mcp_binding_json: None,
        policy_decision: None,
        mcp_approval_binding_digest: None,
        mcp_grant_binding_digest: None,
        mcp_mutation_scope: None,
        mcp_network_scope: None,
        mcp_risk_class: None,
        mcp_grant_expires_at: None,
        sealed_binding: None,
        continuation: None,
    };
    (request, binding)
}
