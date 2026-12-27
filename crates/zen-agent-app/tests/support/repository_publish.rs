use anyhow::{ensure, Result};
use std::{collections::BTreeSet, sync::Arc};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    InMemoryProtectedSecretBackend, RepositorySecrets, SqliteApprovalAuthorityStore,
    SqliteRuntimeStateStore,
};
use zen_agent_app::{repository::RepositoryService, workspace::WorkspaceService};
use zen_agent_domain::*;
use zen_agent_ports::*;

fn ttl() -> Result<ApprovalTtlPolicy> {
    ApprovalTtlPolicy::new(600, 28800, 86400)
}

pub(super) async fn approve_candidate(
    store: &SqliteRuntimeStateStore,
    authority: &SqliteApprovalAuthorityStore,
    actor: &ActorContext,
    session: &SessionRecord,
    candidate: &RepositoryPublishCandidate,
) -> Result<ScopedApprovalRequestRecord> {
    let now = OffsetDateTime::now_utc();
    let task = TaskRecord {
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: session.session_id.clone(),
        turn_id: uuid::Uuid::new_v4().to_string(),
        workspace_id: session.workspace_id.clone(),
        input_text: "publish fixed candidate".into(),
        lifecycle_state: TaskLifecycleState::WaitingApproval,
        created_at: now,
        updated_at: now,
    };
    store.create_task(task.clone()).await?;
    let digest = SecurityDigest::parse(format!("sha256:{}", "a".repeat(64)))?;
    let request = ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: ScopedApprovalRequestId::new(),
        requested_execution_id: ExecutionIdentity::new(),
        task_id: task.task_id,
        session_id: session.session_id.clone(),
        turn_id: task.turn_id,
        tool_call_id: uuid::Uuid::new_v4().to_string(),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "candidate-fixture".into(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: "repository.publish_branch".into(),
        tool_descriptor_digest: digest.clone(),
        risk_classes: BTreeSet::from([RiskClass::Network]),
        reason_codes: BTreeSet::from([POLICY_TOOL_ONCE_REASON_CODE.into()]),
        summary: ApprovalPresentationV1::from_exact_binding(
            "repository.publish_branch",
            &digest,
            None,
        )?,
        backend: BackendKind::RemoteEgress,
        execution_plan_digest: digest,
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: BTreeSet::from([ApprovalScope::Once]),
        effective_scope: None,
        policy_revision: "fixture".into(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at: now + Duration::minutes(10),
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    };
    let binding=PolicyToolReplayInput {workspace_id:session.workspace_id.clone(),authorization_root:session.authorization_root.clone(),working_directory:session.working_directory.clone(),sandbox_profile_name:"restricted".into(),estimated_tool_units:1,completion_mode:"tool_prompt".into(),input_json:serde_json::json!({"candidate_id":candidate.candidate_id}).to_string(),provider_tool_call_id:None,web_binding_json:None,mcp_binding_json:None,mcp_approval_binding_digest:None,mcp_grant_binding_digest:None,mcp_mutation_scope:None,mcp_network_scope:None,mcp_risk_class:None,mcp_grant_expires_at:None,policy_decision:None,sealed_binding:Some(SealedToolBinding::RepositoryPublish { candidate: Box::new(candidate.clone()) }),continuation:None};
    ensure!(
        matches!(
            authority
                .create_policy_tool_request(request.clone(), binding)
                .await?,
            CreateScopedApprovalOutcome::Created(_)
        ),
        "request not created"
    );
    match authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: Some(actor.clone()),
            request_id: request.request_id,
            expected_updated_at: now,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: actor.user_id().0.to_string(),
            note: "fixed candidate only".into(),
            ttl_policy: ttl()?,
            now: now + Duration::milliseconds(1),
        })
        .await?
    {
        DecideScopedApprovalOutcome::Resolved(record) => Ok(record),
        other => anyhow::bail!("decision failed: {other:?}"),
    }
}

pub async fn publish_uses_approved_candidate_once() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let configured = temp.path().join("state.db");
    let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?);
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "publisher".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
    let files = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let workspace = files.ensure_default(&actor).await?;
    let repositories = RepositoryService::new(
        store.clone(),
        Arc::new(RepositorySecrets::new(
            InMemoryProtectedSecretBackend::default(),
        )),
        vec![RepositoryOrigin {
            origin: "https://git.example.com".into(),
            allow_private: false,
        }],
    )?;
    repositories
        .put_credential(&user.user_id, None, "publish-token", "secret")
        .await?;
    let binding = repositories
        .bind_repository(
            &actor,
            &workspace.workspace_id,
            &RepositoryBindingInput {
                remote_url: "https://git.example.com/repo.git".into(),
                default_ref: "refs/heads/main".into(),
                credential_id: "publish-token".into(),
                publish_enabled: true,
                expected_version: None,
            },
        )
        .await?;
    let session = files
        .create_session(&actor, Some(&workspace.workspace_id), None)
        .await?;
    store
        .freeze_session_inputs(
            &user.user_id,
            &session.session_id,
            &[],
            10 * 1024 * 1024 * 1024,
        )
        .await?;
    store
        .begin_repository_preparation(
            &user.user_id,
            &session.session_id,
            1024,
            10 * 1024 * 1024 * 1024,
        )
        .await?;
    store
        .freeze_session_repository(
            &user.user_id,
            &session.session_id,
            &SessionRepositorySnapshot {
                binding_id: binding.binding_id,
                binding_version: 1,
                credential_version: 1,
                base_sha: "a".repeat(40),
                head_branch: format!("zen/{}/{}", user.user_id.0, session.session_id.0),
            },
        )
        .await?;
    store
        .finish_repository_preparation(&user.user_id, &session.session_id, 0)
        .await?;
    store
        .set_session_container_state(&user.user_id, &session.session_id, "Ready", true)
        .await?;
    let authority = store.v0200_approval_authority_store(ttl()?).await?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let mut candidate = store
        .begin_repository_candidate(
            &user.user_id,
            &session.session_id,
            &"b".repeat(40),
            1024,
            1024 * 1024,
            now,
        )
        .await?
        .candidate;
    candidate.bundle_hash = "e".repeat(64);
    candidate.size = 12;
    candidate.summary = "one commit; one file".into();
    store.finish_repository_candidate(&candidate).await?;
    assert!(store
        .repository_candidate(&UserId(uuid::Uuid::new_v4()), &candidate.candidate_id)
        .await?
        .is_none());
    assert!(
        store
            .claim_repository_publish(&user.user_id, &candidate.candidate_id, now)
            .await
            .is_err(),
        "publish intent requires consumed Once"
    );
    let approved = approve_candidate(&store, &authority, &actor, &session, &candidate).await?;
    // Changing the Session's live HEAD cannot change the sealed candidate body.
    let head = session.authorization_root.join("workspace/repo/HEAD");
    std::fs::create_dir_all(head.parent().unwrap())?;
    std::fs::write(&head, "c".repeat(40))?;
    let command = ConsumePolicyToolCommand {
        trusted_actor: Some(actor.clone()),
        request_id: approved.request_id.clone(),
        expected_updated_at: approved.updated_at,
        expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
        now: OffsetDateTime::now_utc() + Duration::seconds(1),
    };
    let (one, two) = tokio::join!(
        authority.consume_policy_tool_request(command.clone()),
        authority.consume_policy_tool_request(command)
    );
    let outcomes = [one?, two?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| matches!(o, ConsumePolicyToolOutcome::Consumed(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| matches!(o, ConsumePolicyToolOutcome::AlreadyConsumed))
            .count(),
        1
    );
    let intent = store
        .repository_candidate(&user.user_id, &candidate.candidate_id)
        .await?
        .unwrap();
    assert_eq!(intent.state, "Publishing");
    assert_eq!(intent.candidate, candidate);
    assert_eq!(
        intent.approval_request_id,
        Some(approved.request_id.to_string())
    );
    let (one, two) = tokio::join!(
        store.claim_repository_publish(&user.user_id, &candidate.candidate_id, now),
        store.claim_repository_publish(&user.user_id, &candidate.candidate_id, now)
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    store
        .settle_repository_candidate(
            &user.user_id,
            &candidate.candidate_id,
            "Published",
            true,
            candidate.size,
        )
        .await?;

    // Expiry and version changes are checked inside the same Once transaction.
    let mut expired = store
        .begin_repository_candidate(
            &user.user_id,
            &session.session_id,
            &"b".repeat(40),
            1024,
            1024 * 1024,
            now,
        )
        .await?
        .candidate;
    expired.bundle_hash = "e".repeat(64);
    expired.size = 12;
    expired.summary = "expired".into();
    store.finish_repository_candidate(&expired).await?;
    let approved_expired =
        approve_candidate(&store, &authority, &actor, &session, &expired).await?;
    let database = zen_agent_adapters::migrate_approval_authority_v0200(&configured)
        .await?
        .database_path;
    let pool =
        sqlx::SqlitePool::connect(&format!("sqlite://{}", database.display()).replace('\\', "/"))
            .await?;
    sqlx::query("UPDATE repository_publish_candidates SET expires_at=? WHERE candidate_id=?")
        .bind(now - 1)
        .bind(&expired.candidate_id)
        .execute(&pool)
        .await?;
    pool.close().await;
    let command = ConsumePolicyToolCommand {
        trusted_actor: Some(actor.clone()),
        request_id: approved_expired.request_id.clone(),
        expected_updated_at: approved_expired.updated_at,
        expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
        now: OffsetDateTime::now_utc() + Duration::seconds(1),
    };
    assert!(authority
        .consume_policy_tool_request(command)
        .await
        .is_err());
    assert_eq!(
        authority
            .get_scoped_request(&approved_expired.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Approved
    );
    let mut stale = store
        .begin_repository_candidate(
            &user.user_id,
            &session.session_id,
            &"b".repeat(40),
            1024,
            1024 * 1024,
            now,
        )
        .await?
        .candidate;
    stale.bundle_hash = "e".repeat(64);
    stale.size = 12;
    stale.summary = "stale credential".into();
    store.finish_repository_candidate(&stale).await?;
    let mut tampered = stale.clone();
    tampered.binding.remote_url = "https://git.example.com/other.git".into();
    let tampered_approval =
        approve_candidate(&store, &authority, &actor, &session, &tampered).await?;
    let command = ConsumePolicyToolCommand {
        trusted_actor: Some(actor.clone()),
        request_id: tampered_approval.request_id.clone(),
        expected_updated_at: tampered_approval.updated_at,
        expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
        now: OffsetDateTime::now_utc() + Duration::seconds(1),
    };
    assert!(
        authority
            .consume_policy_tool_request(command)
            .await
            .is_err(),
        "changed remote consumed approval"
    );
    assert_eq!(
        authority
            .get_scoped_request(&tampered_approval.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Approved
    );
    let approved_stale = approve_candidate(&store, &authority, &actor, &session, &stale).await?;
    repositories
        .put_credential(&user.user_id, None, "publish-token", "rotated")
        .await?;
    let command = ConsumePolicyToolCommand {
        trusted_actor: Some(actor.clone()),
        request_id: approved_stale.request_id.clone(),
        expected_updated_at: approved_stale.updated_at,
        expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
        now: OffsetDateTime::now_utc() + Duration::seconds(1),
    };
    assert!(authority
        .consume_policy_tool_request(command)
        .await
        .is_err());
    assert_eq!(
        authority
            .get_scoped_request(&approved_stale.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Stale
    );
    assert_eq!(
        store
            .repository_candidate(&user.user_id, &stale.candidate_id)
            .await?
            .unwrap()
            .state,
        "NeedsAttention"
    );

    let revoked_session = files
        .create_session(&actor, Some(&workspace.workspace_id), None)
        .await?;
    store
        .freeze_session_inputs(
            &user.user_id,
            &revoked_session.session_id,
            &[],
            10 * 1024 * 1024 * 1024,
        )
        .await?;
    store
        .begin_repository_preparation(
            &user.user_id,
            &revoked_session.session_id,
            1024,
            10 * 1024 * 1024 * 1024,
        )
        .await?;
    store
        .freeze_session_repository(
            &user.user_id,
            &revoked_session.session_id,
            &SessionRepositorySnapshot {
                binding_id: binding.binding_id,
                binding_version: 1,
                credential_version: 2,
                base_sha: "a".repeat(40),
                head_branch: format!("zen/{}/{}", user.user_id.0, revoked_session.session_id.0),
            },
        )
        .await?;
    store
        .finish_repository_preparation(&user.user_id, &revoked_session.session_id, 0)
        .await?;
    store
        .set_session_container_state(&user.user_id, &revoked_session.session_id, "Ready", true)
        .await?;
    let mut revoked_candidate = store
        .begin_repository_candidate(
            &user.user_id,
            &revoked_session.session_id,
            &"b".repeat(40),
            1024,
            1024 * 1024,
            now,
        )
        .await?
        .candidate;
    revoked_candidate.bundle_hash = "e".repeat(64);
    revoked_candidate.size = 12;
    revoked_candidate.summary = "revoked owner".into();
    store.finish_repository_candidate(&revoked_candidate).await?;
    let revoked =
        approve_candidate(&store, &authority, &actor, &revoked_session, &revoked_candidate).await?;
    store.set_user_enabled(&user.user_id, false).await?;
    let command = ConsumePolicyToolCommand {
        trusted_actor: Some(actor),
        request_id: revoked.request_id.clone(),
        expected_updated_at: revoked.updated_at,
        expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
        now: OffsetDateTime::now_utc() + Duration::seconds(1),
    };
    assert!(
        !matches!(
            authority.consume_policy_tool_request(command).await,
            Ok(ConsumePolicyToolOutcome::Consumed(_))
        ),
        "revoked owner consumed approval"
    );
    assert_eq!(
        authority
            .get_scoped_request(&revoked.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Stale
    );
    assert_eq!(
        store
            .repository_candidate(&user.user_id, &revoked_candidate.candidate_id)
            .await?
            .unwrap()
            .state,
        "NeedsAttention"
    );
    Ok(())
}
