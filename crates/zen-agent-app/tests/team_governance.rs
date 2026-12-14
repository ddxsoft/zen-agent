use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

use anyhow::{ensure, Result};
use async_trait::async_trait;
use tempfile::TempDir;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    workspace::WorkspaceService, RuntimeBuilder, TrustedIngressContext, ZenAgentApp,
};
use zen_agent_domain::{
    ActorContext, ApprovalRequestLifecycle, ApprovalScope, ExecutionOrigin, OrgRole, SessionId,
    TaskLifecycleState, TaskRecord, TeamUser, UserId,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, SessionCommand, SessionCommandOutput, SessionContainerObservation,
    SessionContainerPort, SessionContainerSpec, TaskStorePort, TeamIdentityStorePort,
    ToolExecutionRequest, ToolExecutionResult,
};

#[path = "support/session_workspace.rs"]
mod session_workspace;

#[derive(Default)]
struct ProgramContainer {
    executions: AtomicUsize,
    config: AtomicUsize,
    stop_failed: AtomicBool,
}

#[async_trait]
impl SessionContainerPort for ProgramContainer {
    async fn measure_workspace(&self, spec: &SessionContainerSpec) -> Result<u64> {
        session_workspace::fixture_storage_bytes(&spec.workspace_path)
    }
    fn execution_identity(&self) -> Option<String> {
        Some(format!(
            "fixed-test-image-policy-{}",
            self.config.load(Ordering::SeqCst)
        ))
    }
    async fn ensure_running(&self, _: &SessionContainerSpec) -> Result<()> {
        Ok(())
    }
    async fn reconcile(&self, _: &SessionContainerSpec) -> Result<SessionContainerObservation> {
        Ok(SessionContainerObservation::Stopped)
    }
    async fn stop(&self, _: &SessionContainerSpec) -> Result<()> {
        ensure!(!self.stop_failed.load(Ordering::SeqCst), "test.stop_unavailable");
        Ok(())
    }
    async fn exec(
        &self,
        _: &SessionContainerSpec,
        command: SessionCommand,
    ) -> Result<SessionCommandOutput> {
        ensure!(command.argv == ["/opt/zen-agent/session-worker"]);
        let request: ToolExecutionRequest = serde_json::from_slice(&command.stdin)?;
        ensure!(request.tool_name == "native.shell.run");
        self.executions.fetch_add(1, Ordering::SeqCst);
        Ok(SessionCommandOutput {
            exit_code: 0,
            stderr: vec![],
            stdout: serde_json::to_vec(&ToolExecutionResult::succeeded(
                r#"{"exit_code":0,"stdout":"ok","stderr":"","timed_out":false}"#,
            ))?,
        })
    }
}

fn ingress(actor: &ActorContext) -> Result<TrustedIngressContext> {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:10001".parse()?,
        Some("127.0.0.1:10002".parse()?),
    )?
    .with_actor(actor.clone())
}

async fn submit(
    app: &ZenAgentApp,
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    session: &SessionId,
    command: &str,
) -> Result<TaskRecord> {
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session.0.to_string(),
                turn_id: None,
                skill_names: vec![],
                prompt_text: format!(
                    "tool:native.shell.run {}",
                    serde_json::json!({"command":command})
                ),
            },
            ingress(actor)?,
        )
        .await?;
    wait_task(
        store,
        &zen_agent_domain::TaskId(uuid::Uuid::parse_str(&reply.task_id)?),
    )
    .await
}

async fn wait_task(
    store: &SqliteRuntimeStateStore,
    id: &zen_agent_domain::TaskId,
) -> Result<TaskRecord> {
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let task = store.get_task(id).await?.unwrap();
            if matches!(
                task.lifecycle_state,
                TaskLifecycleState::Completed
                    | TaskLifecycleState::Failed
                    | TaskLifecycleState::Canceled
                    | TaskLifecycleState::WaitingApproval
            ) {
                return Ok(task);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await?
}

async fn approve(
    app: &ZenAgentApp,
    actor: &ActorContext,
    request: &str,
    scope: ApprovalScope,
) -> Result<()> {
    app.task()
        .respond_approval_from_ingress(
            request.into(),
            "approve".into(),
            "M3 core fixture".into(),
            zen_agent_app::RespondApprovalOptions {
                requested_scope: Some(scope),
                ..Default::default()
            },
            ingress(actor)?,
        )
        .await?;
    Ok(())
}

async fn build_app(
    temp: &TempDir,
    store: &SqliteRuntimeStateStore,
    workspace: Arc<WorkspaceService>,
) -> Result<ZenAgentApp> {
    build_app_with_cards(temp, store, workspace, None).await
}

fn approval_feishu_profile() -> zen_agent_core::FeishuProfileConfig {
    let config = approval_feishu_config();
    zen_agent_core::FeishuProfileConfig {
        app_id: config.app_id.unwrap(),
        tenant_key: config.tenant_key.unwrap(),
        app_secret_ref: config.app_secret_ref,
        verification_token_ref: config.verification_token_ref,
        encrypt_key_ref: config.encrypt_key_ref,
        callback_public_url: "https://example.com/feishu/callback".into(),
        webhook_listen_addr: "127.0.0.1:8787".into(),
        login: None,
    }
}

async fn build_app_with_cards(
    temp: &TempDir,
    store: &SqliteRuntimeStateStore,
    workspace: Arc<WorkspaceService>,
    cards: Option<Arc<dyn zen_agent_ports::ImApprovalCardPort>>,
) -> Result<ZenAgentApp> {
    let mut builder = RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_risk_policy_path(temp.path().join("risk-policy.toml"))
        .with_database_url(format!(
            "sqlite://{}",
            temp.path().join("state.db").display()
        ))
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(temp.path().join("users"))
        .with_session_workspace(workspace);
    if let Some(cards) = cards {
        builder = builder
            .with_team_feishu(approval_feishu_profile())
            .with_im_approval_card_transport(cards);
    }
    builder.build().await
}

#[tokio::test]
async fn r2_session_grant_reuses_only_the_same_owner_session_and_configuration() -> Result<()> {
    let temp = TempDir::new()?;
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/policies/team-risk-policy.toml"),
        temp.path().join("risk-policy.toml"),
    )?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &temp.path().join("state.db"),
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "owner".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
    let containers = Arc::new(ProgramContainer::default());
    let workspace = Arc::new(
        WorkspaceService::new(store.clone(), temp.path().join("users"))?
            .with_session_containers(containers.clone()),
    );
    workspace.ensure_default(&actor).await?;
    let session = workspace.create_session(&actor, None, None).await?;
    let app = build_app(&temp, &store, workspace.clone()).await?;
    let authority = store
        .v0200_approval_authority_store(zen_agent_domain::ApprovalTtlPolicy::new(
            600, 28800, 86400,
        )?)
        .await?;
    let first = submit(&app, &store, &actor, &session.session_id, "echo first").await?;
    assert_eq!(first.lifecycle_state, TaskLifecycleState::WaitingApproval);
    let first_request = authority
        .get_latest_scoped_request_for_task(&first.task_id)
        .await?
        .unwrap();
    assert!(
        first_request.legal_scopes.contains(&ApprovalScope::Session),
        "R2 must offer Session scope"
    );
    assert_eq!(first_request.requested_scope, ApprovalScope::Session);
    approve(
        &app,
        &actor,
        &first_request.request_id.to_string(),
        ApprovalScope::Session,
    )
    .await?;
    assert_eq!(
        wait_task(&store, &first.task_id).await?.lifecycle_state,
        TaskLifecycleState::Completed
    );
    let second = submit(&app, &store, &actor, &session.session_id, "echo second").await?;
    assert_eq!(second.lifecycle_state, TaskLifecycleState::Completed);
    let second_request = authority
        .get_latest_scoped_request_for_task(&second.task_id)
        .await?
        .unwrap();
    assert_ne!(first_request.request_id, second_request.request_id);
    assert_eq!(second_request.state, ApprovalRequestLifecycle::Consumed);
    assert_eq!(second_request.effective_scope, Some(ApprovalScope::Session));
    assert_eq!(containers.executions.load(Ordering::SeqCst), 2);
    assert!(approve(
        &app,
        &actor,
        &first_request.request_id.to_string(),
        ApprovalScope::Session
    )
    .await
    .is_err());
    assert_eq!(containers.executions.load(Ordering::SeqCst), 2);

    drop(app);
    let app = build_app(&temp, &store, workspace.clone()).await?;
    assert_eq!(
        containers.executions.load(Ordering::SeqCst),
        2,
        "restart must not replay consumed calls"
    );
    assert_eq!(
        submit(
            &app,
            &store,
            &actor,
            &session.session_id,
            "echo after restart"
        )
        .await?
        .lifecycle_state,
        TaskLifecycleState::Completed
    );
    assert_eq!(containers.executions.load(Ordering::SeqCst), 3);

    let other_session = workspace.create_session(&actor, None, None).await?;
    let other_session_task = submit(
        &app,
        &store,
        &actor,
        &other_session.session_id,
        "echo other session",
    )
    .await?;
    assert_eq!(
        other_session_task.lifecycle_state,
        TaskLifecycleState::WaitingApproval
    );
    let other_user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "other".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&other_user).await?;
    let other = ActorContext::from_verified(&other_user, ExecutionOrigin::LocalInteractive);
    workspace.ensure_default(&other).await?;
    let other_session = workspace.create_session(&other, None, None).await?;
    assert_eq!(
        submit(
            &app,
            &store,
            &other,
            &other_session.session_id,
            "echo other owner"
        )
        .await?
        .lifecycle_state,
        TaskLifecycleState::WaitingApproval
    );

    containers.config.store(1, Ordering::SeqCst);
    let changed = submit(
        &app,
        &store,
        &actor,
        &session.session_id,
        "echo changed config",
    )
    .await?;
    assert_eq!(changed.lifecycle_state, TaskLifecycleState::WaitingApproval);
    assert_eq!(containers.executions.load(Ordering::SeqCst), 3);
    let changed_request = authority
        .get_latest_scoped_request_for_task(&changed.task_id)
        .await?
        .unwrap();
    approve(
        &app,
        &actor,
        &changed_request.request_id.to_string(),
        ApprovalScope::Once,
    )
    .await?;
    assert_eq!(
        wait_task(&store, &changed.task_id).await?.lifecycle_state,
        TaskLifecycleState::Completed
    );
    assert_eq!(
        submit(
            &app,
            &store,
            &actor,
            &session.session_id,
            "echo once is not session"
        )
        .await?
        .lifecycle_state,
        TaskLifecycleState::WaitingApproval
    );
    assert_eq!(containers.executions.load(Ordering::SeqCst), 4);

    // Two consumers racing the same manually approved request may return the
    // sealed input once. The store itself does not dispatch a container command.
    let pending = authority
        .get_latest_scoped_request_for_task(&other_session_task.task_id)
        .await?
        .unwrap();
    let now = time::OffsetDateTime::now_utc();
    let approved = match authority
        .decide_scoped_request(zen_agent_ports::DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: Some(actor.clone()),
            request_id: pending.request_id.clone(),
            expected_updated_at: pending.updated_at,
            decision: zen_agent_ports::ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Session,
            actor: "fixture".into(),
            note: "atomic consume".into(),
            ttl_policy: zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
            now,
        })
        .await?
    {
        zen_agent_ports::DecideScopedApprovalOutcome::Resolved(record) => record,
        _ => anyhow::bail!("request must be newly approved"),
    };
    let binding = authority
        .get_policy_tool_binding(&approved.request_id)
        .await?
        .unwrap();
    let coverage = zen_agent_domain::validate_session_program_request(
        &approved,
        &binding,
        &zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )?;
    let command = zen_agent_domain::ConsumePolicyToolCommand {
        trusted_actor: Some(actor.clone()),
        request_id: approved.request_id.clone(),
        expected_updated_at: approved.updated_at,
        expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
        now,
    };
    let mut other_family = coverage.clone();
    other_family.allowed_tool_family = "plugin.other_program".into();
    assert!(matches!(
        authority
            .consume_session_program_request(command.clone(), other_family)
            .await?,
        zen_agent_ports::ConsumePolicyToolOutcome::Rejected { .. }
    ));
    let (left, right) = tokio::join!(
        authority.consume_session_program_request(command.clone(), coverage.clone()),
        authority.consume_session_program_request(command, coverage),
    );
    let outcomes = [left?, right?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                zen_agent_ports::ConsumePolicyToolOutcome::Consumed(_)
            ))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                zen_agent_ports::ConsumePolicyToolOutcome::AlreadyConsumed
            ))
            .count(),
        1
    );
    assert_eq!(containers.executions.load(Ordering::SeqCst), 4);

    // A startup policy revision change invalidates the persisted R2 grant.
    let policy = temp.path().join("risk-policy.toml");
    std::fs::write(
        &policy,
        format!(
            "{}\n# new startup revision\n",
            std::fs::read_to_string(&policy)?
        ),
    )?;
    containers.config.store(0, Ordering::SeqCst);
    drop(app);
    let app = build_app(&temp, &store, workspace).await?;
    assert_eq!(
        submit(&app, &store, &actor, &session.session_id, "echo new policy")
            .await?
            .lifecycle_state,
        TaskLifecycleState::WaitingApproval
    );
    assert_eq!(containers.executions.load(Ordering::SeqCst), 4);
    Ok(())
}

#[tokio::test]
async fn r4_publication_requires_another_target_maintainer_and_executes_as_owner() -> Result<()> {
    use zen_agent_domain::{ProjectId, ProjectRole, TeamProject};

    let (temp, store, original, containers) = session_workspace::fixture().await?;
    let owner = ActorContext::from_verified(
        &store.get_user(&original.user_id()).await?.unwrap(),
        ExecutionOrigin::LocalInteractive,
    );
    let policy = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/policies/team-risk-policy.toml"),
    )?;
    std::fs::write(temp.path().join("risk-policy.toml"), format!(
        "{policy}\n[tools.\"workspace.publish_document\"]\nrisk_class = \"sensitive_shared\"\ndecision = \"approve_maintainer\"\n"
    ))?;
    let project = TeamProject {
        project_id: ProjectId(uuid::Uuid::new_v4()),
        name: "target documents".into(),
        enabled: true,
    };
    store.create_project(&project).await?;
    store
        .set_project_member(
            &project.project_id,
            &owner.user_id(),
            ProjectRole::Maintainer,
        )
        .await?;
    let reviewer = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "target maintainer".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&reviewer).await?;
    store
        .set_project_member(
            &project.project_id,
            &reviewer.user_id,
            ProjectRole::Maintainer,
        )
        .await?;
    let reviewer = ActorContext::from_verified(&reviewer, ExecutionOrigin::LocalInteractive);
    let workspace = Arc::new(
        WorkspaceService::new(store.clone(), temp.path().join("users"))?
            .with_session_containers(containers),
    );
    workspace.ensure_default(&owner).await?;
    let session = workspace.create_session(&owner, None, None).await?;
    workspace
        .prepare_session(&owner, &session.session_id, &[])
        .await?;
    std::fs::write(
        session
            .authorization_root
            .join("workspace/outputs/report.txt"),
        b"fixed owner bytes",
    )?;
    let artifact = workspace
        .deliver_artifact(&owner, &session.session_id, "report.txt")
        .await?;
    let reviewer_identity = zen_agent_domain::ExternalIdentity::feishu(
        "cli_governance",
        "tenant_governance",
        "ou_reviewer",
    )?;
    store
        .link_identity(
            &reviewer.user_id(),
            reviewer_identity.provider(),
            reviewer_identity.external_user_id(),
        )
        .await?;
    let cards = Arc::new(CardDeliveryFixture::default());
    let app = build_app_with_cards(&temp, &store, workspace.clone(), Some(cards.clone())).await?;
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session.session_id.0.to_string(),
                turn_id: None,
                skill_names: vec![],
                prompt_text: format!(
                    "tool:workspace.publish_document {}",
                    serde_json::json!({
                        "artifact_id": artifact.artifact_id, "project_id": project.project_id,
                        "document_path": "reviewed/report.txt"
                    })
                ),
            },
            ingress(&owner)?,
        )
        .await?;
    let task = wait_task(
        &store,
        &zen_agent_domain::TaskId(uuid::Uuid::parse_str(&reply.task_id)?),
    )
    .await?;
    assert_eq!(
        task.lifecycle_state,
        TaskLifecycleState::WaitingApproval,
        "a bound R4 target must wait for its maintainer instead of being denied"
    );
    let authority = store
        .v0200_approval_authority_store(zen_agent_domain::ApprovalTtlPolicy::new(
            600, 28800, 86400,
        )?)
        .await?;
    let request = authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .unwrap();
    assert!(
        session.project_id.is_none(),
        "the private Task is not the publication target"
    );
    assert_eq!(
        request.approver_route,
        zen_agent_domain::ApproverRoute::ProjectMaintainer
    );
    assert_eq!(request.target_project_id, Some(project.project_id));
    app.maintain_approval_cards(time::OffsetDateTime::now_utc())
        .await?;
    assert!(
        store
            .get_approval_card(&request.request_id, &owner.user_id())
            .await?
            .is_none(),
        "R4 is never sent to the owner"
    );
    let card = store
        .get_approval_card(&request.request_id, &reviewer.user_id())
        .await?
        .unwrap();
    assert_eq!(card.delivery_status, "SENT");
    assert_eq!(
        cards.sends.lock().unwrap()[0].recipient.open_id,
        "ou_reviewer"
    );
    // A newly eligible maintainer is considered without resending the first card.
    let second = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "second maintainer".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&second).await?;
    store
        .set_project_member(
            &project.project_id,
            &second.user_id,
            ProjectRole::Maintainer,
        )
        .await?;
    let identity = zen_agent_domain::ExternalIdentity::feishu(
        "cli_governance",
        "tenant_governance",
        "ou_second_reviewer",
    )?;
    store
        .link_identity(
            &second.user_id,
            identity.provider(),
            identity.external_user_id(),
        )
        .await?;
    app.maintain_approval_cards(time::OffsetDateTime::now_utc())
        .await?;
    assert_eq!(cards.sends.lock().unwrap().len(), 2);
    assert!(store
        .get_approval_card(&request.request_id, &second.user_id)
        .await?
        .unwrap()
        .provider_message_id
        .is_some());
    store
        .remove_project_member(&project.project_id, &second.user_id)
        .await?;
    assert!(
        !click_card(
            &app,
            card_payload(
                &store
                    .get_approval_card(&request.request_id, &second.user_id)
                    .await?
                    .unwrap(),
                "ou_second_reviewer"
            )?
        )
        .await?
        .accepted,
        "current maintainer membership is rechecked on click"
    );
    let summary = app
        .task()
        .get_approval_decision_summary(request.request_id.to_string(), reviewer.clone())
        .await?;
    assert_eq!(summary.target_project_id, project.project_id.0.to_string());
    let shape: serde_json::Value = serde_json::from_str(&summary.argument_shape_json)?;
    assert_eq!(shape["document_path"], "reviewed/report.txt");
    assert_eq!(shape["size"], 17);
    assert!(!summary.argument_shape_json.contains("fixed owner bytes"));
    assert!(app
        .task()
        .get_approval_decision_summary(request.request_id.to_string(), owner.clone(),)
        .await
        .is_err());

    // An organization admin maintaining a different project has no authority here.
    let outsider = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "other project admin".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&outsider).await?;
    let other = TeamProject {
        project_id: ProjectId(uuid::Uuid::new_v4()),
        name: "other".into(),
        enabled: true,
    };
    store.create_project(&other).await?;
    store
        .set_project_member(
            &other.project_id,
            &outsider.user_id,
            ProjectRole::Maintainer,
        )
        .await?;
    let outsider = ActorContext::from_verified(&outsider, ExecutionOrigin::LocalInteractive);
    assert!(approve(
        &app,
        &outsider,
        &request.request_id.to_string(),
        ApprovalScope::Once
    )
    .await
    .is_err());
    assert!(app
        .task()
        .get_approval_decision_summary(request.request_id.to_string(), outsider)
        .await
        .is_err());
    store.set_user_enabled(&reviewer.user_id(), false).await?;
    assert!(approve(
        &app,
        &reviewer,
        &request.request_id.to_string(),
        ApprovalScope::Once
    )
    .await
    .is_err());
    assert_eq!(
        store
            .list_enabled_project_maintainers(&project.project_id)
            .await?
            .len(),
        1
    );
    store.set_user_enabled(&reviewer.user_id(), true).await?;
    let identities = store.list_provider_identities(&reviewer.user_id()).await?;
    assert_eq!(identities.len(), 1);
    assert_eq!(identities[0].provider, "feishu");
    assert_eq!(
        identities[0].external_user_id,
        reviewer_identity.external_user_id()
    );
    store
        .remove_project_member(&project.project_id, &reviewer.user_id())
        .await?;
    assert!(approve(
        &app,
        &reviewer,
        &request.request_id.to_string(),
        ApprovalScope::Once
    )
    .await
    .is_err());
    assert!(approve(
        &app,
        &owner,
        &request.request_id.to_string(),
        ApprovalScope::Once
    )
    .await
    .is_err());
    store
        .set_project_member(
            &project.project_id,
            &reviewer.user_id(),
            ProjectRole::Maintainer,
        )
        .await?;
    assert!(approve(
        &app,
        &reviewer,
        &request.request_id.to_string(),
        ApprovalScope::Session
    )
    .await
    .is_err());
    assert!(approve(
        &app,
        &owner,
        &request.request_id.to_string(),
        ApprovalScope::Once
    )
    .await
    .is_err());
    assert!(workspace
        .read_artifact(&reviewer, &artifact.artifact_id)
        .await
        .is_err());
    let decided = click_card(&app, card_payload(&card, "ou_reviewer")?).await?;
    assert!(decided.accepted);
    assert!(
        !decided.response_json.contains(&task.task_id.0.to_string())
            && !decided
                .response_json
                .contains(&session.session_id.0.to_string()),
        "the approver receives a toast without owner task/session data"
    );
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let current = store.get_task(&task.task_id).await?.unwrap();
            if matches!(
                current.lifecycle_state,
                TaskLifecycleState::Completed | TaskLifecycleState::Failed
            ) {
                assert_eq!(current.lifecycle_state, TaskLifecycleState::Completed);
                break Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await??;
    app.maintain_approval_cards(time::OffsetDateTime::now_utc())
        .await?;
    assert_eq!(
        store
            .get_approval_card(&request.request_id, &reviewer.user_id())
            .await?
            .unwrap()
            .delivered_updated_at,
        Some(
            authority
                .get_scoped_request(&request.request_id)
                .await?
                .unwrap()
                .updated_at
        )
    );
    assert_eq!(
        workspace
            .read_artifact(&owner, &artifact.artifact_id)
            .await?,
        b"fixed owner bytes"
    );
    let calls = app
        .task()
        .list_task_tool_calls(task.task_id.0.to_string())
        .await?;
    let output: serde_json::Value = serde_json::from_str(
        calls
            .iter()
            .find(|call| call.tool_name == "workspace.publish_document")
            .and_then(|call| call.output_json.as_deref())
            .expect("owner publication result"),
    )?;
    let document_id = output["document"]["document_id"]
        .as_str()
        .expect("published document ID");
    let published = workspace
        .project_document_version(&owner, &project.project_id, document_id, 1)
        .await?;
    assert_eq!(published.sha256, artifact.sha256);
    assert_eq!(
        authority
            .get_scoped_request(&request.request_id)
            .await?
            .unwrap()
            .decision_actor,
        Some(reviewer.user_id().0.to_string())
    );
    assert_eq!(
        workspace
            .read_project_document(&reviewer, &project.project_id, document_id, 1)
            .await?,
        b"fixed owner bytes"
    );

    // Revoking the reviewer after the decision must block the owner-side consume.
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session.session_id.0.to_string(),
                turn_id: None,
                skill_names: vec![],
                prompt_text: format!(
                    "tool:workspace.publish_document {}",
                    serde_json::json!({
                        "artifact_id": artifact.artifact_id, "project_id": project.project_id,
                        "document_path": "reviewed/revoked.txt"
                    })
                ),
            },
            ingress(&owner)?,
        )
        .await?;
    let pending_task = wait_task(
        &store,
        &zen_agent_domain::TaskId(uuid::Uuid::parse_str(&reply.task_id)?),
    )
    .await?;
    assert_eq!(
        pending_task.lifecycle_state,
        TaskLifecycleState::WaitingApproval
    );
    let pending = authority
        .get_latest_scoped_request_for_task(&pending_task.task_id)
        .await?
        .unwrap();
    let approved = match authority
        .decide_scoped_request(zen_agent_ports::DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: Some(reviewer.clone()),
            request_id: pending.request_id.clone(),
            expected_updated_at: pending.updated_at,
            decision: zen_agent_ports::ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: "untrusted display actor".into(),
            note: "reviewed".into(),
            ttl_policy: zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
            now: time::OffsetDateTime::now_utc(),
        })
        .await?
    {
        zen_agent_ports::DecideScopedApprovalOutcome::Resolved(record) => record,
        _ => anyhow::bail!("request must be newly approved"),
    };
    store
        .remove_project_member(&project.project_id, &reviewer.user_id())
        .await?;
    assert!(authority
        .consume_policy_tool_request(zen_agent_domain::ConsumePolicyToolCommand {
            trusted_actor: Some(owner.clone()),
            request_id: approved.request_id.clone(),
            expected_updated_at: approved.updated_at,
            expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
            now: time::OffsetDateTime::now_utc(),
        })
        .await
        .is_err());
    assert_eq!(
        authority
            .get_scoped_request(&approved.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Stale,
        "reviewer removal invalidates the unconsumed decision in its transaction"
    );
    assert_eq!(workspace.reconcile_team_governance(&app).await?, 1);

    // The owner may deny their own pending R4 request even with no other maintainer.
    // The revoked request remains terminal; a fresh turn gets a fresh decision.
    let cancel_session = workspace.create_session(&owner, None, None).await?;
    workspace
        .prepare_session(&owner, &cancel_session.session_id, &[])
        .await?;
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: cancel_session.session_id.0.to_string(),
                turn_id: None,
                skill_names: vec![],
                prompt_text: format!(
                    "tool:workspace.publish_document {}",
                    serde_json::json!({
                        "artifact_id": artifact.artifact_id, "project_id": project.project_id,
                        "document_path": "reviewed/canceled.txt"
                    })
                ),
            },
            ingress(&owner)?,
        )
        .await?;
    let canceled = wait_task(
        &store,
        &zen_agent_domain::TaskId(uuid::Uuid::parse_str(&reply.task_id)?),
    )
    .await?;
    let pending = authority
        .get_latest_scoped_request_for_task(&canceled.task_id)
        .await?
        .unwrap();
    app.task()
        .respond_approval_from_ingress(
            pending.request_id.to_string(),
            "deny".into(),
            "cancel".into(),
            zen_agent_app::RespondApprovalOptions::default(),
            ingress(&owner)?,
        )
        .await?;
    assert_eq!(
        authority
            .get_scoped_request(&pending.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Denied
    );
    // T3.1: inspect the real R4 execution chain, not a synthetic audit row.
    use zen_agent_ports::TeamAuditPort;
    let events = store
        .query_events(
            &owner,
            &zen_agent_domain::TeamAuditQuery {
                limit: Some(500),
                ..Default::default()
            },
        )
        .await?
        .events;
    assert!(events
        .iter()
        .any(|e| e.reason_code.as_deref() == Some("document.published")
            && e.artifact_id.as_deref() == Some(artifact.artifact_id.as_str())));
    assert!(events
        .iter()
        .any(|e| e.reason_code.as_deref() == Some("approval.event")
            && e.approval_request_id.is_some()
            && e.approved_by_user_id.is_some()));
    assert!(events.iter().any(
        |e| e.reason_code.as_deref() == Some("tool.approved_execution")
            && e.approval_request_id.is_some()
            && e.execution_status.as_deref() == Some("returned")
    ));
    let reviewer_events = store
        .query_events(
            &reviewer,
            &zen_agent_domain::TeamAuditQuery {
                limit: Some(500),
                ..Default::default()
            },
        )
        .await?
        .events;
    assert!(reviewer_events
        .iter()
        .any(|e| e.reason_code.as_deref() == Some("approval.decision")));
    assert!(reviewer_events
        .iter()
        .filter(|e| e.reason_code.as_deref() == Some("approval.decision"))
        .all(|e| e.session_id.is_none() && e.task_id.is_none() && e.workspace_id.is_none()));
    let encoded = serde_json::to_string(&events)?;
    assert!(
        !encoded.contains("input_json")
            && !encoded.contains("Authorization")
            && !encoded.contains("secret_ref")
    );
    Ok(())
}

fn approval_feishu_config() -> zen_agent_domain::FeishuChannelConfig {
    use zen_agent_domain::*;
    let now = time::OffsetDateTime::now_utc();
    FeishuChannelConfig {
        app_id: Some("cli_governance".into()),
        tenant_key: Some("tenant_governance".into()),
        config_id: FeishuChannelConfigId(uuid::Uuid::new_v4()),
        adapter_id: "feishu.default".into(),
        tenant_key_summary: "tenant:***test".into(),
        app_id_summary: "app:***test".into(),
        app_secret_ref: "env:T22_APP_SECRET".into(),
        verification_token_ref: "env:T22_TOKEN".into(),
        encrypt_key_ref: Some("env:T22_ENCRYPT_KEY".into()),
        encrypted_callback_enabled: true,
        bot_user_id_summary: "bot:***test".into(),
        base_url_host_summary: "open.feishu.cn".into(),
        callback_public_url_summary: "https://example.com/feishu/callback".into(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".into(), "card.action.trigger".into()],
        allowed_chat_types: vec!["p2p".into()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("network:feishu".into()),
        trust_policy_ref: Some("trust:feishu".into()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

#[derive(Default)]
struct CardDeliveryFixture {
    sends: std::sync::Mutex<Vec<zen_agent_ports::ApprovalCardSend>>,
    updates: std::sync::Mutex<Vec<zen_agent_ports::ApprovalCardUpdate>>,
    fail_send: std::sync::atomic::AtomicBool,
    fail_update: std::sync::atomic::AtomicBool,
}
#[async_trait]
impl zen_agent_ports::ImApprovalCardPort for CardDeliveryFixture {
    async fn send_card(
        &self,
        send: zen_agent_ports::ApprovalCardSend,
    ) -> Result<zen_agent_ports::ApprovalCardDelivery> {
        self.sends.lock().unwrap().push(send.clone());
        ensure!(
            !self.fail_send.load(Ordering::SeqCst),
            "approval.card.send_uncertain"
        );
        Ok(zen_agent_ports::ApprovalCardDelivery {
            provider_message_id: format!("om_{}", send.card_nonce.replace('-', "")),
        })
    }
    async fn update_card(
        &self,
        update: zen_agent_ports::ApprovalCardUpdate,
    ) -> Result<zen_agent_ports::ApprovalCardDelivery> {
        let message = update.provider_message_id.clone();
        self.updates.lock().unwrap().push(update);
        ensure!(
            !self.fail_update.load(Ordering::SeqCst),
            "approval.card.update_failed"
        );
        Ok(zen_agent_ports::ApprovalCardDelivery {
            provider_message_id: message,
        })
    }
}

fn card_payload(
    card: &zen_agent_domain::ApprovalCardRecord,
    operator: &str,
) -> Result<serde_json::Value> {
    let now = time::OffsetDateTime::now_utc();
    Ok(serde_json::json!({"schema":"2.0", "header":{
        "event_id":format!("evt_{}",uuid::Uuid::new_v4()), "event_type":"card.action.trigger",
        "app_id":"cli_governance", "tenant_key":"tenant_governance", "token":"fixture-token",
        "create_time":(now.unix_timestamp_nanos()/1000).to_string()},
        "event":{"operator":{"open_id":operator,"tenant_key":"tenant_governance"},
            "action":{"tag":"button","value":{"zen":"approval_decision_v1", "request_id":card.request_id,
                "decision":"approve","scope":"once","expected_updated_at":card.request_updated_at.format(&time::format_description::well_known::Rfc3339)?, "card_nonce":card.card_nonce}}},
        "context":{"open_message_id":card.provider_message_id}}))
}

async fn click_card(
    app: &ZenAgentApp,
    payload: serde_json::Value,
) -> Result<zen_agent_app::FeishuCallbackIngressResult> {
    let request = signed_approval_callback(payload)?;
    app.channel()
        .submit_feishu_callback_ingress(
            zen_agent_app::FeishuCallbackIngressRequest {
                adapter_id: request.adapter_id,
                raw_body: request.raw_body,
                headers: request.headers,
                received_at: request.received_at,
            },
            &zen_agent_adapters::FeishuCallbackVerifier::new(
                zen_agent_adapters::StaticFeishuCallbackSecretResolver::new()
                    .with_secret("env:T22_TOKEN", "fixture-token")
                    .with_secret("env:T22_ENCRYPT_KEY", "fixture-encrypt-key"),
            ),
        )
        .await
}

#[tokio::test]
async fn feishu_cards_and_cli_share_one_execution_and_delivery_failures_preserve_authority(
) -> Result<()> {
    use zen_agent_ports::ChannelStorePort;
    let temp = TempDir::new()?;
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/policies/team-risk-policy.toml"),
        temp.path().join("risk-policy.toml"),
    )?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &temp.path().join("state.db"),
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "card owner".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    let other = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "forwarded recipient".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    for (user, open_id) in [(&user, "ou_owner"), (&other, "ou_other")] {
        store.create_user(user).await?;
        let identity = zen_agent_domain::ExternalIdentity::feishu(
            "cli_governance",
            "tenant_governance",
            open_id,
        )?;
        store
            .link_identity(
                &user.user_id,
                identity.provider(),
                identity.external_user_id(),
            )
            .await?;
    }
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
    let containers = Arc::new(ProgramContainer::default());
    let workspace = Arc::new(
        WorkspaceService::new(store.clone(), temp.path().join("users"))?
            .with_session_containers(containers.clone()),
    );
    workspace.ensure_default(&actor).await?;
    let cards = Arc::new(CardDeliveryFixture::default());
    let app = build_app_with_cards(&temp, &store, workspace.clone(), Some(cards.clone())).await?;
    let authority = store
        .v0200_approval_authority_store(zen_agent_domain::ApprovalTtlPolicy::new(
            600, 28800, 86400,
        )?)
        .await?;
    for iteration in 0..4 {
        let session = workspace.create_session(&actor, None, None).await?;
        let task = submit(&app, &store, &actor, &session.session_id, "echo card once").await?;
        assert_eq!(task.lifecycle_state, TaskLifecycleState::WaitingApproval);
        let request = authority
            .get_latest_scoped_request_for_task(&task.task_id)
            .await?
            .unwrap();
        cards.fail_send.store(iteration == 2, Ordering::SeqCst);
        app.maintain_approval_cards(time::OffsetDateTime::now_utc())
            .await?;
        let card = store
            .get_approval_card(&request.request_id, &user.user_id)
            .await?
            .unwrap();
        if iteration == 3 {
            let expired = authority
                .decide_scoped_request(zen_agent_ports::DecideScopedApprovalCommand {
                    trust_binding: None,
                    trusted_actor: Some(actor.clone()),
                    request_id: request.request_id.clone(),
                    expected_updated_at: request.updated_at,
                    decision: zen_agent_ports::ApprovalDecision::Approve,
                    selected_scope: ApprovalScope::Once,
                    actor: "fixture expiry".into(),
                    note: "past request TTL".into(),
                    ttl_policy: zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
                    now: request.expires_at + time::Duration::seconds(1),
                })
                .await?;
            assert!(matches!(
                expired,
                zen_agent_ports::DecideScopedApprovalOutcome::Expired(_)
            ));
            assert!(
                click_card(&app, card_payload(&card, "ou_owner")?)
                    .await?
                    .duplicate
            );
            assert_eq!(
                authority
                    .get_scoped_request(&request.request_id)
                    .await?
                    .unwrap()
                    .state,
                ApprovalRequestLifecycle::Expired
            );
            assert_eq!(
                containers.executions.load(Ordering::SeqCst),
                3,
                "expired cards cannot dispatch"
            );
            workspace
                .stop_session_container(&actor, &session.session_id)
                .await?;
            continue;
        }
        if iteration == 2 {
            assert_eq!(card.delivery_status, "NEEDS_REVIEW");
            let count = cards.sends.lock().unwrap().len();
            app.maintain_approval_cards(time::OffsetDateTime::now_utc())
                .await?;
            assert_eq!(
                cards.sends.lock().unwrap().len(),
                count,
                "uncertain sends must not be repeated"
            );
            approve(
                &app,
                &actor,
                &request.request_id.to_string(),
                ApprovalScope::Once,
            )
            .await?;
        } else {
            assert_eq!(card.delivery_status, "SENT");
            assert!(store
                .get_approval_card(&request.request_id, &other.user_id)
                .await?
                .is_none());
            assert!(
                !click_card(&app, card_payload(&card, "ou_other")?)
                    .await?
                    .accepted,
                "forwarding a card does not confer authority"
            );
            let mut wrong = card_payload(&card, "ou_owner")?;
            wrong["event"]["action"]["value"]["card_nonce"] =
                serde_json::json!(uuid::Uuid::new_v4().to_string());
            assert!(!click_card(&app, wrong).await?.accepted);
            assert_eq!(
                authority
                    .get_scoped_request(&request.request_id)
                    .await?
                    .unwrap()
                    .state,
                ApprovalRequestLifecycle::Pending
            );
            let mut payload = card_payload(&card, "ou_owner")?;
            if iteration == 1 {
                payload["event"]["action"]["value"]["scope"] = serde_json::json!("session");
            }
            let start = std::time::Instant::now();
            if iteration == 0 {
                let id = request.request_id.to_string();
                let (card_reply, _cli_reply) = tokio::join!(
                    click_card(&app, payload.clone()),
                    approve(&app, &actor, &id, ApprovalScope::Once)
                );
                assert_eq!(card_reply?.http_status_hint, 200);
            } else {
                assert!(click_card(&app, payload.clone()).await?.accepted);
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(3));
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    if store
                        .get_task(&task.task_id)
                        .await?
                        .unwrap()
                        .lifecycle_state
                        == TaskLifecycleState::Completed
                    {
                        break Ok::<_, anyhow::Error>(());
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await??;
            assert_eq!(
                authority
                    .get_scoped_request(&request.request_id)
                    .await?
                    .unwrap()
                    .effective_scope,
                Some(if iteration == 1 {
                    ApprovalScope::Session
                } else {
                    ApprovalScope::Once
                })
            );
            let duplicate = click_card(&app, payload.clone()).await?;
            assert!(duplicate.duplicate);
            assert!(duplicate.response_json.contains("已处理"));
            let verified = zen_agent_adapters::FeishuCallbackVerifier::new(
                zen_agent_adapters::StaticFeishuCallbackSecretResolver::new()
                    .with_secret("env:T22_TOKEN", "fixture-token")
                    .with_secret("env:T22_ENCRYPT_KEY", "fixture-encrypt-key"),
            );
            let receipt = zen_agent_ports::FeishuCallbackVerifierPort::verify_and_normalize(
                &verified,
                signed_approval_callback(payload)?,
            )
            .await?
            .receipt
            .unwrap();
            assert!(store
                .get_feishu_callback_receipt_by_event_dedupe_key(
                    "feishu.default",
                    &receipt.event_id_dedupe_key
                )
                .await?
                .is_some());
            cards.fail_update.store(true, Ordering::SeqCst);
            app.maintain_approval_cards(time::OffsetDateTime::now_utc())
                .await?;
            assert_eq!(
                store
                    .get_approval_card(&request.request_id, &user.user_id)
                    .await?
                    .unwrap()
                    .delivery_status,
                "FAILED"
            );
            assert_eq!(
                authority
                    .get_scoped_request(&request.request_id)
                    .await?
                    .unwrap()
                    .state,
                ApprovalRequestLifecycle::Consumed
            );
            cards.fail_update.store(false, Ordering::SeqCst);
            app.maintain_approval_cards(time::OffsetDateTime::now_utc())
                .await?;
            let updated = store
                .get_approval_card(&request.request_id, &user.user_id)
                .await?
                .unwrap();
            assert_eq!(updated.delivery_status, "SENT");
            assert_ne!(
                updated.delivered_updated_at,
                Some(updated.request_updated_at)
            );
        }
        assert_eq!(
            containers.executions.load(Ordering::SeqCst),
            iteration + 1,
            "card, duplicate and CLI must share the atomic consume"
        );
        workspace
            .stop_session_container(&actor, &session.session_id)
            .await?;
    }
    let unlinked = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "no current app identity".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&unlinked).await?;
    let wrong_app = zen_agent_domain::ExternalIdentity::feishu(
        "other-app",
        "tenant_governance",
        "ou_unlinked",
    )?;
    store
        .link_identity(
            &unlinked.user_id,
            wrong_app.provider(),
            wrong_app.external_user_id(),
        )
        .await?;
    let unlinked = ActorContext::from_verified(&unlinked, ExecutionOrigin::LocalInteractive);
    workspace.ensure_default(&unlinked).await?;
    let session = workspace.create_session(&unlinked, None, None).await?;
    let pending = submit(
        &app,
        &store,
        &unlinked,
        &session.session_id,
        "echo no identity",
    )
    .await?;
    let request = authority
        .get_latest_scoped_request_for_task(&pending.task_id)
        .await?
        .unwrap();
    let sends = cards.sends.lock().unwrap().len();
    app.maintain_approval_cards(time::OffsetDateTime::now_utc())
        .await?;
    let card = store
        .get_approval_card(&request.request_id, &unlinked.user_id())
        .await?
        .unwrap();
    assert_eq!(card.delivery_status, "FAILED");
    assert_eq!(
        card.last_error_code.as_deref(),
        Some("approval.card.identity_missing")
    );
    assert_eq!(
        cards.sends.lock().unwrap().len(),
        sends,
        "an identity for another app cannot receive this card"
    );
    assert_eq!(
        authority
            .get_scoped_request(&request.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Pending
    );
    app.task()
        .respond_approval_from_ingress(
            request.request_id.to_string(),
            "deny".into(),
            "CLI remains available".into(),
            Default::default(),
            ingress(&unlinked)?,
        )
        .await?;
    assert_eq!(
        authority
            .get_scoped_request(&request.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Denied
    );
    assert_eq!(containers.executions.load(Ordering::SeqCst), 3);
    Ok(())
}

fn signed_approval_callback(
    payload: serde_json::Value,
) -> Result<zen_agent_ports::FeishuCallbackVerificationRequest> {
    use zen_agent_adapters::{FeishuCallbackVerifier, StaticFeishuCallbackSecretResolver};
    let now = time::OffsetDateTime::now_utc();
    let encrypted =
        FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::encrypt_payload_for_test(
            "fixture-encrypt-key",
            &payload.to_string(),
        )?;
    let raw_body = serde_json::to_vec(&serde_json::json!({"encrypt": encrypted}))?;
    let timestamp = now.unix_timestamp().to_string();
    let signature =
        FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::signature_for_test(
            &timestamp,
            "fixture-nonce",
            "fixture-encrypt-key",
            &raw_body,
        );
    Ok(zen_agent_ports::FeishuCallbackVerificationRequest {
        adapter_id: "feishu.default".into(),
        config: approval_feishu_config(),
        raw_body,
        headers: zen_agent_ports::FeishuCallbackHeaders {
            timestamp: Some(timestamp),
            nonce: Some("fixture-nonce".into()),
            signature: Some(signature),
        },
        received_at: now,
    })
}

#[tokio::test]
async fn feishu_approval_action_is_verified_without_becoming_chat_ingress() -> Result<()> {
    use zen_agent_adapters::{FeishuCallbackVerifier, StaticFeishuCallbackSecretResolver};
    use zen_agent_ports::FeishuCallbackVerifierPort;
    let now = time::OffsetDateTime::now_utc();
    let payload = serde_json::json!({
        "schema":"2.0",
        "header":{"event_id":"evt_card_core", "event_type":"card.action.trigger", "app_id":"cli_governance",
            "tenant_key":"tenant_governance", "token":"fixture-token", "create_time":(now.unix_timestamp_nanos()/1000).to_string()},
        "event":{"operator":{"open_id":"ou_owner", "tenant_key":"tenant_governance"},
            "action":{"tag":"button", "value":{"zen":"approval_decision_v1", "request_id":uuid::Uuid::new_v4().to_string(),
                "decision":"approve", "scope":"once", "expected_updated_at":now.format(&time::format_description::well_known::Rfc3339)?,
                "card_nonce":uuid::Uuid::new_v4().to_string()}}, "context":{"open_message_id":"om_approval_core"}}
    });
    let verifier = FeishuCallbackVerifier::new(
        StaticFeishuCallbackSecretResolver::new()
            .with_secret("env:T22_TOKEN", "fixture-token")
            .with_secret("env:T22_ENCRYPT_KEY", "fixture-encrypt-key"),
    );
    let result = verifier
        .verify_and_normalize(signed_approval_callback(payload.clone())?)
        .await?;
    let disposition = serde_json::to_value(result.disposition)?;
    assert!(
        disposition.get("AcceptedApproval").is_some(),
        "a valid card action must enter the approval route, not the chat/skip route"
    );
    assert!(result.receipt.is_some());
    // Re-sign invalid protocol fields to distinguish semantic validation from signature rejection.
    for (pointer, value) in [
        ("/header/token", serde_json::json!("wrong-token")),
        ("/header/app_id", serde_json::json!("other-app")),
        ("/header/tenant_key", serde_json::json!("other-tenant")),
        (
            "/header/create_time",
            serde_json::json!((now.unix_timestamp_nanos() / 1_000_000).to_string()),
        ),
        (
            "/event/operator/tenant_key",
            serde_json::json!("other-tenant"),
        ),
        ("/event/action/value/scope", serde_json::json!("profile")),
    ] {
        let mut invalid = payload.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        let rejected = verifier
            .verify_and_normalize(signed_approval_callback(invalid)?)
            .await?;
        assert!(
            matches!(
                rejected.disposition,
                zen_agent_domain::FeishuCallbackHandlerDisposition::Rejected { .. }
            ),
            "{pointer}"
        );
        assert!(rejected.receipt.is_none());
    }
    for field in ["timestamp", "nonce", "signature"] {
        let mut missing = signed_approval_callback(payload.clone())?;
        match field {
            "timestamp" => missing.headers.timestamp = None,
            "nonce" => missing.headers.nonce = None,
            _ => missing.headers.signature = None,
        };
        assert!(matches!(
            verifier.verify_and_normalize(missing).await?.disposition,
            zen_agent_domain::FeishuCallbackHandlerDisposition::Rejected { .. }
        ));
    }
    let mut bad_signature = signed_approval_callback(payload.clone())?;
    bad_signature.headers.signature = Some("invalid".into());
    assert!(matches!(
        verifier
            .verify_and_normalize(bad_signature)
            .await?
            .disposition,
        zen_agent_domain::FeishuCallbackHandlerDisposition::Rejected { .. }
    ));
    let mut root_context = payload.clone();
    root_context["context"] = root_context["event"]
        .as_object_mut()
        .unwrap()
        .remove("context")
        .unwrap();
    assert!(matches!(
        verifier
            .verify_and_normalize(signed_approval_callback(root_context.clone())?)
            .await?
            .disposition,
        zen_agent_domain::FeishuCallbackHandlerDisposition::AcceptedApproval(_)
    ));
    root_context["event"]["context"] = serde_json::json!({"open_message_id":"om_conflict"});
    assert!(matches!(
        verifier
            .verify_and_normalize(signed_approval_callback(root_context)?)
            .await?
            .disposition,
        zen_agent_domain::FeishuCallbackHandlerDisposition::Rejected { .. }
    ));
    let challenge = verifier.verify_and_normalize(signed_approval_callback(serde_json::json!({"type":"url_verification", "token":"fixture-token", "challenge":"fixture-challenge"}))?).await?;
    assert!(matches!(
        challenge.disposition,
        zen_agent_domain::FeishuCallbackHandlerDisposition::Challenge { .. }
    ));
    assert!(challenge.receipt.is_none());
    Ok(())
}

#[tokio::test]
async fn revocation_invalidates_grants_and_stays_blocked_until_proven_stop() -> Result<()> {
    use zen_agent_ports::{TeamGovernanceChange, SessionWorkspaceStorePort};
    let temp = TempDir::new()?;
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/policies/team-risk-policy.toml"),
        temp.path().join("risk-policy.toml"),
    )?;
    let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(
        &temp.path().join("state.db"),
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    ).await?);
    let user = TeamUser { user_id: UserId(uuid::Uuid::new_v4()), display_name: "revoked".into(),
        org_role: OrgRole::Member, enabled: true };
    store.create_user(&user).await?;
    let admin_user = TeamUser { user_id: UserId(uuid::Uuid::new_v4()), display_name: "admin".into(),
        org_role: OrgRole::Admin, enabled: true };
    store.create_user(&admin_user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
    let admin = ActorContext::from_verified(&admin_user, ExecutionOrigin::LocalInteractive);
    let containers = Arc::new(ProgramContainer::default());
    let workspace = Arc::new(WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(containers.clone()));
    workspace.ensure_default(&actor).await?;
    let session = workspace.create_session(&actor, None, None).await?;
    let app = build_app(&temp, &store, workspace.clone()).await?;
    let authority = store.v0200_approval_authority_store(
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?).await?;
    let first = submit(&app, &store, &actor, &session.session_id, "echo before").await?;
    let request = authority.get_latest_scoped_request_for_task(&first.task_id).await?.unwrap();
    approve(&app, &actor, &request.request_id.to_string(), ApprovalScope::Session).await?;
    assert_eq!(wait_task(&store, &first.task_id).await?.lifecycle_state, TaskLifecycleState::Completed);
    containers.config.store(1, Ordering::SeqCst);
    let pending = submit(&app, &store, &actor, &session.session_id, "echo pending").await?;
    assert_eq!(pending.lifecycle_state, TaskLifecycleState::WaitingApproval);
    let pending_request = authority.get_latest_scoped_request_for_task(&pending.task_id).await?.unwrap();
    let disable = TeamGovernanceChange::UserEnabled { user_id: user.user_id, enabled: false };
    assert!(store.apply_team_governance(&actor, &disable).await.is_err());
    store.apply_team_governance(&admin, &disable).await?;
    assert_eq!(authority.get_scoped_request(&pending_request.request_id).await?.unwrap().state,
        ApprovalRequestLifecycle::Stale);
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
        .connect(&format!("sqlite://{}", temp.path().join("state.db/runtime-v0200.sqlite3").display())).await?;
    let grant: String = sqlx::query_scalar("SELECT grant_state FROM approval_grants_v1 WHERE source_request_id=?")
        .bind(request.request_id.to_string()).fetch_one(&pool).await?;
    assert_eq!(grant, "REVOKED");
    let stops = store.pending_team_stops(100).await?;
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].session_id, session.session_id);
    store.apply_team_governance(&admin, &TeamGovernanceChange::UserEnabled {
        user_id: user.user_id, enabled: true }).await?;
    store.finish_team_stop(&stops[0], false).await?;
    assert!(store.reserve_session_container(&user.user_id, &session.session_id).await.is_err());
    assert_eq!(containers.executions.load(Ordering::SeqCst), 1);
    containers.stop_failed.store(true, Ordering::SeqCst);
    assert_eq!(workspace.reconcile_team_governance(&app).await?, 0);
    assert_eq!(store.pending_team_stops(100).await?.len(), 1);
    assert!(store.session_workspace(&user.user_id, &session.session_id).await?.unwrap().slot_reserved);
    containers.stop_failed.store(false, Ordering::SeqCst);
    assert_eq!(workspace.reconcile_team_governance(&app).await?, 1);
    assert!(store.pending_team_stops(100).await?.is_empty());
    assert!(!store.session_workspace(&user.user_id, &session.session_id).await?.unwrap().slot_reserved);
    containers.config.store(0, Ordering::SeqCst);
    assert!(submit(&app, &store, &actor, &session.session_id, "echo protected old session").await.is_err(),
        "stop failure protection is not silently cleared");
    let fresh = workspace.create_session(&actor, None, None).await?;
    let renewed = submit(&app, &store, &actor, &fresh.session_id, "echo after reenable").await?;
    assert_eq!(renewed.lifecycle_state, TaskLifecycleState::WaitingApproval);
    assert_eq!(containers.executions.load(Ordering::SeqCst), 1, "revoked Session grant never revives");
    // Exercise the documented restore quarantine only against this throwaway
    // fenced database, with real reusable/pending authority and completed history.
    let fresh_request = authority.get_latest_scoped_request_for_task(&renewed.task_id).await?.unwrap();
    approve(&app,&actor,&fresh_request.request_id.to_string(),ApprovalScope::Session).await?;
    assert_eq!(wait_task(&store,&renewed.task_id).await?.lifecycle_state,TaskLifecycleState::Completed);
    workspace.stop_session_container(&actor,&fresh.session_id).await?;
    let waiting_session = workspace.create_session(&actor,None,None).await?;
    let waiting = submit(&app,&store,&actor,&waiting_session.session_id,"echo restored pending").await?;
    assert_eq!(waiting.lifecycle_state,TaskLifecycleState::WaitingApproval);
    let waiting_request = authority.get_latest_scoped_request_for_task(&waiting.task_id).await?.unwrap();
    sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'restore-fixture','cli',9999999999)")
        .bind("a".repeat(64)).bind(user.user_id.0.to_string()).execute(&pool).await?;
    drop(app);
    let runbook = include_str!("../../../docs/plans/v0.23.0/m3-governance-runbook.md").replace("\r\n","\n");
    let quarantine = runbook.rsplit_once("```sql\n").unwrap().1.split_once("\n```").unwrap().0;
    sqlx::raw_sql(quarantine).execute(&pool).await?;
    let active: i64 = sqlx::query_scalar("SELECT count(*) FROM approval_grants_v1 WHERE grant_state='ACTIVE'").fetch_one(&pool).await?;
    assert_eq!(active,0);
    assert_eq!(authority.get_scoped_request(&waiting_request.request_id).await?.unwrap().state,ApprovalRequestLifecycle::Stale);
    assert_eq!(store.get_task(&waiting.task_id).await?.unwrap().lifecycle_state,TaskLifecycleState::Canceled);
    assert_eq!(store.get_task(&first.task_id).await?.unwrap().lifecycle_state,TaskLifecycleState::Completed);
    let revoked: bool = sqlx::query_scalar("SELECT revoked_at IS NOT NULL FROM team_api_tokens WHERE token_hash=?")
        .bind("a".repeat(64)).fetch_one(&pool).await?;
    assert!(revoked);
    assert!(session.authorization_root.join("workspace").exists(),"quarantine preserves workspace contents");
    Ok(())
}
