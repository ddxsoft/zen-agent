use super::*;
use zen_agent_adapters::{SqliteApprovalAuthorityStore, SqliteRuntimeStateStore};
use zen_agent_domain::{
    ApprovalRequestLifecycle, ApprovalScope, ScopedApprovalRequestId, ToolCallId, ToolCallRecord,
};

#[derive(Default)]
pub(super) struct ApprovalBarrier {
    reached: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

impl ApprovalBarrier {
    pub(super) async fn pause(&self) {
        self.reached.notify_one();
        self.resume.notified().await;
    }
}

#[tokio::test]
async fn m0_review_distinct_model_calls_have_independent_requests() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("runtime.db").display());
    let app = crate::RuntimeBuilder::sqlite_defaults()
        .with_database_url(url.clone())
        .with_workspace_root(dir.path().join("workspace"))
        .build()
        .await?;
    let started = app.session().start_session().await?;
    let pending = app
        .session()
        .submit_prompt(started.session_id.clone(), "approval:test".into())
        .await?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &dir.path().join("runtime.db"),
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    let mut input = PolicyToolApprovalRequest {
        session: store
            .get_session(&zen_agent_domain::SessionId(Uuid::parse_str(
                &started.session_id,
            )?))
            .await?
            .unwrap(),
        task: store
            .get_task(&TaskId(Uuid::parse_str(&pending.task_id)?))
            .await?
            .unwrap(),
        ingress: crate::TrustedIngressContext::local_loopback_control_plane(
            "127.0.0.1:50051".parse()?,
            Some("127.0.0.1:50052".parse()?),
        )?,
        tool_name: "native.fs.write".into(),
        input_json: r#"{"path":"note.txt","content":"same"}"#.into(),
        provider_tool_call_id: Some("call-1".into()),
        policy_decision: zen_agent_domain::PolicyDecision {
            tool_name: "native.fs.write".into(),
            outcome: zen_agent_domain::PolicyDecisionOutcome::RequireApproval,
            reason: "review".into(),
            sandbox_profile_name: "WORKSPACE_WRITE".into(),
            estimated_tool_units: 1,
            risk_reason: None,
            approval_pattern_key: None,
            risk_class: None,
            approval_mode: None,
            policy_revision: None,
        },
        sequence_start: 1,
        completion_mode: "model_turn_loop".into(),
        approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
        web_approval_binding: None,
        mcp_approval_binding_digest: None,
        mcp_grant_binding_digest: None,
        mcp_mutation_scope: None,
        mcp_network_scope: None,
        mcp_risk_class: None,
        mcp_grant_expires_at: None,
        mcp_grant_allows_session: false,
        sealed_binding: None,
        mcp_preview_summary_json: None,
        mcp_input_digest: None,
        mcp_approval_expires_at: None,
    };
    let policy = app
        .architecture()
        .task_service()
        .deps
        .policy_tool_approvals
        .as_ref()
        .unwrap();
    let first = policy.admit(input.clone()).await?.record;
    assert!(first
        .reason_codes
        .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE));
    // Workspace grants use their own fixed policy revision. Exercise the
    // ordinary policy revision fence with an explicit Once-only request.
    let mut once_only = input.clone();
    once_only.ingress = once_only.ingress.with_local_workbench_provenance();
    once_only.provider_tool_call_id = Some("call-once".into());
    let once = policy.admit(once_only).await?.record;
    assert!(once
        .reason_codes
        .contains(zen_agent_domain::POLICY_TOOL_ONCE_REASON_CODE));
    let changed = policy
        .as_ref()
        .clone()
        .with_policy_revision(&format!("sha256:{}", "f".repeat(64)));
    let error = changed
        .decide_for_actor(
            None,
            &once,
            ApprovalDecision::Approve,
            zen_agent_domain::ApprovalScope::Once,
            "operator".into(),
            String::new(),
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("policy_changed"));
    let error = changed
        .consume(&once.request_id, once.updated_at, OffsetDateTime::now_utc())
        .await
        .err()
        .expect("old policy cannot consume");
    assert!(error.to_string().contains("policy_changed"));
    let retried = policy.admit(input.clone()).await?.record;
    assert_eq!(first.request_id, retried.request_id);
    input.provider_tool_call_id = Some("call-2".into());
    let second = policy.admit(input).await?.record;
    assert_ne!(first.tool_call_id, second.tool_call_id);
    assert_ne!(first.request_id, second.request_id);
    Ok(())
}

fn restart_builder(dir: &tempfile::TempDir) -> crate::RuntimeBuilder {
    crate::RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!(
            "sqlite://{}",
            dir.path().join("runtime.db").display()
        ))
        .with_workspace_root(dir.path().join("workspace"))
}

async fn pending_write(
    dir: &tempfile::TempDir,
) -> Result<(crate::ZenAgentApp, ScopedApprovalRequestRecord)> {
    let app = restart_builder(dir).build().await?;
    let session = app.session().start_session().await?;
    let pending = app
        .session()
        .submit_prompt(
            session.session_id,
            r#"tool:native.fs.write {"path":"note.txt","content":"approved"}"#.into(),
        )
        .await?;
    let id = ScopedApprovalRequestId::parse(&pending.approval_request_id.unwrap())?;
    let policy = app
        .architecture()
        .task_service()
        .deps
        .policy_tool_approvals
        .as_ref()
        .unwrap();
    let request = policy.get_request(&id).await?.unwrap();
    assert_eq!(request.turn_id, pending.turn_id);
    assert_eq!(request.task_id.0.to_string(), pending.task_id);
    Ok((app, request))
}

#[tokio::test]
async fn m0_review_pending_policy_can_resume_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let id = request.request_id.to_string();
    drop(app);
    let restarted = restart_builder(&dir).build().await?;
    let service = restarted.architecture().task_service();
    assert!(request
        .reason_codes
        .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE));
    let (_, _, recoverable) = service.approval_turn_binding(&id).await?;
    assert_eq!(recoverable.as_ref(), Some(&request.task_id));
    let result = restarted
        .task()
        .respond_approval(id.clone(), "approve".into(), "once".into())
        .await?;
    assert_eq!(result.task_lifecycle_state, "COMPLETED");
    assert_eq!(result.turn_id, request.turn_id);
    assert!(restarted
        .architecture()
        .turn_cancellations
        .context(&result.session_id, &result.turn_id)?
        .is_none());
    assert!(restarted
        .task()
        .respond_approval(id, "approve".into(), "retry".into())
        .await
        .is_err());
    assert_eq!(
        service
            .deps
            .tool_calls
            .list_task_tool_calls(&request.task_id)
            .await?
            .len(),
        1
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("workspace/note.txt"))?,
        "approved"
    );
    Ok(())
}

#[tokio::test]
async fn restart_policy_disconnect_after_decision_before_event_completes_without_retry(
) -> Result<()> {
    for (decision, expected, terminal) in [
        (
            "deny",
            ApprovalRequestLifecycle::Denied,
            TaskLifecycleState::Canceled,
        ),
        (
            "approve",
            ApprovalRequestLifecycle::Approved,
            TaskLifecycleState::Completed,
        ),
    ] {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        drop(app);
        let app = restart_builder(&dir).build().await?;
        let service = app.architecture().task_service();
        let gate = service.before_policy_event.get_or_init(Default::default);
        let task_api = app.task();
        let mut waiter = Box::pin(task_api.respond_approval(
            request.request_id.to_string(),
            decision.into(),
            "confirm".into(),
        ));
        tokio::select! {
            _ = gate.reached.notified() => (),
            _ = &mut waiter => bail!("response returned before decision was journaled"),
        }
        let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
        assert_eq!(
            policy
                .get_request(&request.request_id)
                .await?
                .unwrap()
                .state,
            expected
        );
        assert!(!service
            .deps
            .journal
            .list(&request.session_id)
            .await?
            .iter()
            .any(|event| event.event_kind == RuntimeEventKind::ApprovalResolved));
        let turns = &app.architecture().turn_cancellations;
        let context = turns
            .context(&request.session_id.0.to_string(), &request.turn_id)?
            .unwrap();
        drop(waiter);
        gate.resume.notify_one();
        tokio::time::timeout(std::time::Duration::from_secs(5), context.wait_terminal()).await?;
        assert!(turns.active_session_ids().is_empty());
        let task = service
            .deps
            .tasks
            .get_task(&request.task_id)
            .await?
            .unwrap();
        assert_eq!(task.lifecycle_state, terminal);
        let events = service.deps.journal.list(&request.session_id).await?;
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_kind == RuntimeEventKind::ApprovalResolved)
                .count(),
            1
        );
        assert_eq!(
            service
                .deps
                .tool_calls
                .list_task_tool_calls(&request.task_id)
                .await?
                .len(),
            usize::from(decision == "approve")
        );
        assert_eq!(
            dir.path().join("workspace/note.txt").exists(),
            decision == "approve"
        );
    }
    Ok(())
}

#[tokio::test]
async fn restart_policy_cancel_before_decision_creates_no_session_grant() -> Result<()> {
    cancel_before_policy_decision(false).await
}

#[tokio::test]
async fn restart_policy_turn_cancel_settles_after_caller_disconnects() -> Result<()> {
    cancel_before_policy_decision(true).await
}

async fn cancel_before_policy_decision(disconnect: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let service = app.architecture().task_service();
    let gate = service.before_policy_decision.get_or_init(Default::default);
    let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
    let task_api = app.task();
    let mut waiter = Box::pin(task_api.respond_approval_with_options(
        request.request_id.to_string(),
        "approve".into(),
        "confirm".into(),
        crate::RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Session),
            ..Default::default()
        },
    ));
    tokio::select! {
        _ = gate.reached.notified() => (),
        _ = &mut waiter => bail!("approval returned before decision"),
    }
    let session_id = request.session_id.0.to_string();
    let turns = &app.architecture().turn_cancellations;
    let context = turns.context(&session_id, &request.turn_id)?.unwrap();
    let session = app.session();
    let mut cancel = Box::pin(session.cancel_turn(crate::CancelTurnInput {
        session_id,
        turn_id: request.turn_id.clone(),
        reason: "cancel".into(),
        request_id: "cancel-before-decision".into(),
    }));
    tokio::select! {
        _ = context.cancelled() => (),
        _ = &mut cancel => bail!("cancellation skipped approval quiescence"),
    }
    if disconnect {
        drop(cancel);
        gate.resume.notify_one();
        assert!(waiter.await.is_err());
        tokio::time::timeout(std::time::Duration::from_secs(5), context.wait_terminal()).await?;
    } else {
        gate.resume.notify_one();
        let (answer, outcome) = tokio::join!(waiter, cancel);
        assert!(answer.is_err());
        assert_eq!(outcome?.outcome, crate::CancelTurnOutcome::Accepted);
    }
    let task = service
        .deps
        .tasks
        .get_task(&request.task_id)
        .await?
        .unwrap();
    assert_eq!(task.lifecycle_state, TaskLifecycleState::Canceled);
    let events = service.deps.journal.list(&request.session_id).await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == RuntimeEventKind::TurnCancelled)
            .count(),
        1
    );
    assert!(policy
        .authority()
        .list_active_grants(1, OffsetDateTime::now_utc())
        .await?
        .is_empty());
    assert_eq!(
        policy
            .get_request(&request.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Denied
    );
    assert!(turns.active_session_ids().is_empty());
    assert!(!dir.path().join("workspace/note.txt").exists());
    Ok(())
}

#[derive(Clone)]
struct DelayedApprovalRunner {
    runtime: crate::app::composition::RuntimeArchitecture,
    started: Arc<tokio::sync::Notify>,
    resume: Arc<tokio::sync::Notify>,
    finished: Arc<tokio::sync::Notify>,
}

#[tokio::test]
async fn restart_policy_task_cancellation_requires_the_active_team_owner() -> Result<()> {
    use zen_agent_domain::{
        ActorContext, ApprovalTtlPolicy, ExecutionOrigin, OrgRole, TeamUser, UserId,
    };
    use zen_agent_ports::TeamIdentityStorePort;

    let dir = tempfile::tempdir()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &dir.path().join("runtime.db"),
            ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?,
    );
    let owner = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "owner".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&owner).await?;
    let actor = ActorContext::from_verified(&owner, ExecutionOrigin::RemoteHttp);
    let workspace = Arc::new(crate::workspace::WorkspaceService::new(
        store.clone(),
        dir.path().join("workspace"),
    )?);
    let session = workspace.create_session(&actor, None, None).await?;
    let app = restart_builder(&dir)
        .with_team_enforced(true)
        .with_team_risk_policy_path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
        )
        .with_sqlite_runtime_state_store((*store).clone())
        .with_session_workspace(workspace)
        .build()
        .await?;
    let task = store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: session.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            workspace_id: session.workspace_id.clone(),
            input_text: "pending".into(),
            lifecycle_state: TaskLifecycleState::WaitingApproval,
            created_at: OffsetDateTime::now_utc(),
            updated_at: OffsetDateTime::now_utc(),
        })
        .await?;
    let id = task.task_id.0.to_string();
    let turns = &app.architecture().turn_cancellations;
    let context = turns.register(
        crate::session::cancellation::TurnKey {
            session_id: session.session_id.0.to_string(),
            turn_id: task.turn_id,
        },
        id.clone(),
    )?;
    assert!(app
        .task()
        .cancel_task_for_owner(UserId(Uuid::new_v4()), id.clone(), "reject".into())
        .await
        .is_err());
    assert!(!context.has_terminal_winner());
    let canceled = app
        .task()
        .cancel_task_for_owner(owner.user_id, id, "owner".into())
        .await?;
    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert!(context.confirmed_cancelled());
    assert!(turns.active_session_ids().is_empty());
    Ok(())
}

#[tokio::test]
async fn restart_policy_disconnect_after_task_cancel_wins_still_settles_the_turn() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let service = app.architecture().task_service();
    let gate = service.before_policy_decision.get_or_init(Default::default);
    let task_api = app.task();
    let mut answer = Box::pin(task_api.respond_approval(
        request.request_id.to_string(),
        "approve".into(),
        "confirm".into(),
    ));
    tokio::select! {
        _ = gate.reached.notified() => (),
        _ = &mut answer => bail!("approval returned before decision"),
    }
    let turns = &app.architecture().turn_cancellations;
    let context = turns
        .context(&request.session_id.0.to_string(), &request.turn_id)?
        .unwrap();
    let mut cancel = Box::pin(task_api.cancel_task(request.task_id.0.to_string(), "cancel".into()));
    tokio::select! {
        _ = context.cancelled() => (),
        _ = &mut cancel => bail!("cancellation skipped approval quiescence"),
    }
    drop(cancel);
    gate.resume.notify_one();
    assert!(answer.await.is_err());
    tokio::time::timeout(std::time::Duration::from_secs(5), context.wait_terminal()).await?;
    assert!(context.confirmed_cancelled());
    assert!(turns.active_session_ids().is_empty());
    let task = service
        .deps
        .tasks
        .get_task(&request.task_id)
        .await?
        .unwrap();
    assert_eq!(task.lifecycle_state, TaskLifecycleState::Canceled);
    assert!(!dir.path().join("workspace/note.txt").exists());
    Ok(())
}

#[async_trait::async_trait]
impl crate::task::service::ApprovedToolContinuationRunner for DelayedApprovalRunner {
    async fn continue_approved_tool_response(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<crate::ApprovalResponseResult> {
        self.started.notify_one();
        self.resume.notified().await;
        let session = resolution.task.session_id.0.to_string();
        assert_eq!(
            zen_agent_ports::current_model_route_scope()
                .unwrap()
                .session_id,
            Some(session.clone())
        );
        assert_eq!(
            zen_agent_ports::current_mcp_session_scope()
                .unwrap()
                .session_id,
            session
        );
        let result = self
            .runtime
            .continue_approved_tool_response(resolution)
            .await;
        self.finished.notify_one();
        result
    }
}

#[tokio::test]
async fn restart_policy_dropped_waiter_preserves_work_and_explicit_turn_cancel() -> Result<()> {
    for path in ["none", "turn", "task"] {
        let cancel = path != "none";
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        drop(app);
        let restarted = restart_builder(&dir).build().await?;
        let runtime = restarted.architecture();
        let runner = DelayedApprovalRunner {
            runtime: runtime.clone(),
            started: Arc::default(),
            resume: Arc::default(),
            finished: Arc::default(),
        };
        let service = crate::task::service::TaskAppService::new(
            runtime,
            runtime.task_service(),
            runtime.tool_service(),
            runtime.task_graph_store(),
            &runner,
            runtime,
        );
        let session_id = request.session_id.0.to_string();
        let id = request.request_id.to_string();
        let response = service.respond_approval(id.clone(), "approve".into(), "confirm".into());
        let mut waiter = Box::pin(zen_agent_ports::with_model_route_scope(
            zen_agent_ports::ModelRouteScope {
                session_id: Some(session_id.clone()),
                ..Default::default()
            },
            zen_agent_ports::with_mcp_session_scope(
                zen_agent_ports::McpSessionScope::new("local", session_id.clone()),
                response,
            ),
        ));
        tokio::select! {
            _ = runner.started.notified() => (),
            _ = &mut waiter => bail!("approval returned before entering continuation"),
        }
        drop(waiter);
        assert!(service
            .respond_approval(id, "approve".into(), "retry".into())
            .await
            .is_err());
        if path == "turn" {
            let outcome = restarted
                .session()
                .cancel_turn(crate::CancelTurnInput {
                    session_id,
                    turn_id: request.turn_id.clone(),
                    reason: "cancel".into(),
                    request_id: "cancel-after-disconnect".into(),
                })
                .await?;
            assert_eq!(outcome.outcome, crate::CancelTurnOutcome::Accepted);
        } else if path == "task" {
            assert!(service
                .cancel_task_for_owner(
                    zen_agent_domain::UserId(Uuid::new_v4()),
                    request.task_id.0.to_string(),
                    "unrelated".into(),
                )
                .await
                .is_err());
            service
                .cancel_task(request.task_id.0.to_string(), "operator".into())
                .await?;
        }
        runner.resume.notify_one();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            runner.finished.notified(),
        )
        .await?;
        assert!(runtime.turn_cancellations.active_session_ids().is_empty());
        let deps = &runtime.task_service().deps;
        let task = deps.tasks.get_task(&request.task_id).await?.unwrap();
        assert_eq!(
            task.lifecycle_state,
            if cancel {
                TaskLifecycleState::Canceled
            } else {
                TaskLifecycleState::Completed
            }
        );
        assert_eq!(
            deps.tool_calls
                .list_task_tool_calls(&request.task_id)
                .await?
                .len(),
            usize::from(!cancel)
        );
        assert_eq!(dir.path().join("workspace/note.txt").exists(), !cancel);
    }
    Ok(())
}

#[derive(Clone, Default)]
struct TwoApprovalModel(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl zen_agent_ports::ChatModelPort for TwoApprovalModel {
    fn model_label(&self) -> String {
        "two-approvals".into()
    }

    async fn complete(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> Result<zen_agent_domain::ChatCompletionResult> {
        let round = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if round >= 2 {
            return zen_agent_adapters::StubChatModel.complete(request).await;
        }
        Ok(zen_agent_domain::ChatCompletionResult {
            outcome: zen_agent_domain::ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![zen_agent_domain::ModelToolCall {
                    tool_call_id: format!("approval-round-{round}"),
                    tool_name: "legacy.echo".into(),
                    arguments_json: r#"{"text":"hello"}"#.into(),
                }],
            },
        })
    }
}

#[tokio::test]
async fn restart_policy_keeps_a_later_approval_only_after_previous_execution_settles() -> Result<()>
{
    for unfinished in [false, true] {
        let dir = tempfile::tempdir()?;
        let model = TwoApprovalModel::default();
        let build = || {
            restart_builder(&dir)
                .with_max_model_tool_turns(4)
                .build_with_chat_model(model.clone())
        };
        let app = build().await?;
        let session = app.session().start_session().await?;
        let pending = app
            .session()
            .submit_prompt(
                session.session_id.clone(),
                "please request approval to echo hello".into(),
            )
            .await?;
        let first = pending.approval_request_id.unwrap();
        let response = app
            .task()
            .respond_approval(first.clone(), "approve".into(), "first".into())
            .await?;
        assert_eq!(response.task_lifecycle_state, "WAITING_APPROVAL");
        let active = app
            .task()
            .list_session_approvals(session.session_id, true)
            .await?;
        assert_eq!(active.len(), 1);
        let second = active[0].approval_request_id.clone();
        assert_ne!(first, second);
        let task = TaskId(Uuid::parse_str(&pending.task_id)?);
        let calls = &app.architecture().task_service().deps.tool_calls;
        let mut executed = calls.list_task_tool_calls(&task).await?;
        assert_eq!(executed.len(), 1);
        let mut call = executed.pop().unwrap();
        assert_eq!(call.lifecycle_state, ToolCallLifecycleState::Succeeded);
        if unfinished {
            call.lifecycle_state = ToolCallLifecycleState::Running;
            call.output_json = None;
            calls.update_tool_call(call).await?;
        }
        drop(app);
        let restarted = build().await?;
        let deps = &restarted.architecture().task_service().deps;
        let state = deps.tasks.get_task(&task).await?.unwrap().lifecycle_state;
        if unfinished {
            assert_eq!(state, TaskLifecycleState::Failed);
            assert!(restarted
                .task()
                .respond_approval(second, "approve".into(), "second".into())
                .await
                .is_err());
            assert_eq!(deps.tool_calls.list_task_tool_calls(&task).await?.len(), 1);
        } else {
            assert_eq!(state, TaskLifecycleState::WaitingApproval);
            let completed = restarted
                .task()
                .respond_approval(second, "approve".into(), "second".into())
                .await?;
            assert_eq!(completed.task_lifecycle_state, "COMPLETED");
            assert_eq!(deps.tool_calls.list_task_tool_calls(&task).await?.len(), 2);
        }
    }
    Ok(())
}

#[tokio::test]
async fn restart_policy_denial_finishes_once_and_releases_turn() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    drop(app);
    let restarted = restart_builder(&dir).build().await?;
    let id = request.request_id.to_string();
    let denied = restarted
        .task()
        .respond_approval(id.clone(), "deny".into(), "decline".into())
        .await?;
    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert!(restarted
        .architecture()
        .turn_cancellations
        .active_session_ids()
        .is_empty());
    assert!(restarted
        .task()
        .respond_approval(id, "approve".into(), "retry".into())
        .await
        .is_err());
    assert!(!dir.path().join("workspace/note.txt").exists());
    Ok(())
}

async fn decide_once(service: &TaskService, request: &ScopedApprovalRequestRecord) -> Result<()> {
    let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
    let decision = policy
        .decide(
            request,
            ApprovalDecision::Approve,
            ApprovalScope::Once,
            "local".into(),
            "confirm".into(),
            OffsetDateTime::now_utc(),
        )
        .await?;
    assert!(matches!(decision, DecideScopedApprovalOutcome::Resolved(_)));
    Ok(())
}

async fn assert_restart_blocked(
    dir: &tempfile::TempDir,
    request: &ScopedApprovalRequestRecord,
    state: ApprovalRequestLifecycle,
) -> Result<()> {
    let app = restart_builder(dir).build().await?;
    let service = app.architecture().task_service();
    let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
    let id = request.request_id.to_string();
    let options = crate::RespondApprovalOptions {
        requested_scope: Some(ApprovalScope::Once),
        ..Default::default()
    };
    assert!(app
        .task()
        .respond_approval_with_options(id, "approve".into(), "confirm".into(), options)
        .await
        .is_err());
    let persisted = policy.get_request(&request.request_id).await?.unwrap();
    assert_eq!(persisted.state, state);
    assert!(app
        .architecture()
        .turn_cancellations
        .active_session_ids()
        .is_empty());
    assert!(!dir.path().join("workspace/note.txt").exists());
    Ok(())
}

#[tokio::test]
async fn restart_policy_preserves_already_approved_once_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    decide_once(app.architecture().task_service(), &request).await?;
    drop(app);
    let restarted = restart_builder(&dir).build().await?;
    let result = restarted
        .task()
        .respond_approval(
            request.request_id.to_string(),
            "approve".into(),
            "retry".into(),
        )
        .await?;
    assert_eq!(result.effective_scope, ApprovalScope::Once);
    assert_eq!(result.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        restarted
            .architecture()
            .task_service()
            .deps
            .journal
            .list(&request.session_id)
            .await?
            .iter()
            .filter(|event| event.event_kind == RuntimeEventKind::ApprovalResolved)
            .count(),
        1
    );
    Ok(())
}

async fn append_resolution(
    service: &TaskService,
    request: &ScopedApprovalRequestRecord,
) -> Result<()> {
    let task = service
        .deps
        .tasks
        .get_task(&request.task_id)
        .await?
        .unwrap();
    let mut sequence = service.deps.journal.list(&request.session_id).await?.len() as i64 + 1;
    service
        .append_scoped_approval_resolved_event(request, &task, &mut sequence, "recorded".into())
        .await
}

#[tokio::test]
async fn restart_policy_rejects_denied_journal_with_stale_pending_authority() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let mut denied = request.clone();
    denied.state = ApprovalRequestLifecycle::Denied;
    append_resolution(app.architecture().task_service(), &denied).await?;
    drop(app);
    assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Pending).await
}

#[tokio::test]
async fn restart_policy_requires_at_most_one_matching_approved_resolution() -> Result<()> {
    for count in [1, 2] {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let service = app.architecture().task_service();
        decide_once(service, &request).await?;
        let approved = service
            .deps
            .policy_tool_approvals
            .as_ref()
            .unwrap()
            .get_request(&request.request_id)
            .await?
            .unwrap();
        for _ in 0..count {
            append_resolution(service, &approved).await?;
        }
        drop(app);
        if count == 2 {
            assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Approved).await?;
            continue;
        }
        let restarted = restart_builder(&dir).build().await?;
        let result = restarted
            .task()
            .respond_approval(
                request.request_id.to_string(),
                "approve".into(),
                "retry".into(),
            )
            .await?;
        assert_eq!(result.task_lifecycle_state, "COMPLETED");
        let events = restarted
            .architecture()
            .task_service()
            .deps
            .journal
            .list(&request.session_id)
            .await?;
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_kind == RuntimeEventKind::ApprovalResolved)
                .count(),
            1
        );
    }
    Ok(())
}

#[tokio::test]
async fn restart_policy_rejects_approved_request_for_cancelled_task_before_consume() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let service = app.architecture().task_service();
    decide_once(service, &request).await?;
    // Model a crash after the terminal task write, before authority cleanup.
    let mut task = service
        .deps
        .tasks
        .get_task(&request.task_id)
        .await?
        .unwrap();
    task.lifecycle_state = TaskLifecycleState::Canceled;
    service.deps.tasks.update_task(task).await?;
    drop(app);

    assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Approved).await
}

#[tokio::test]
async fn restart_policy_rejects_rebound_continuation_owner() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let service = app.architecture().task_service();
    let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
    let mut binding = policy.get_binding(&request.request_id).await?.unwrap();
    binding.continuation.as_mut().unwrap().owner_id = zen_agent_domain::UserId(Uuid::new_v4());
    let authority = SqliteApprovalAuthorityStore::connect_v0200_fenced(
        &dir.path().join("runtime.db"),
        policy.ttl_policy().clone(),
    )
    .await?;
    authority
        .overwrite_policy_tool_binding_for_test(
            &request.request_id,
            &serde_json::to_string(&binding)?,
        )
        .await?;
    drop(authority);
    drop(app);
    assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Pending).await
}

#[tokio::test]
async fn restart_policy_rejects_existing_execution_before_decision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let service = app.architecture().task_service();
    let now = OffsetDateTime::now_utc();
    service
        .deps
        .tool_calls
        .create_tool_call(ToolCallRecord {
            tool_call_id: ToolCallId(Uuid::parse_str(&request.tool_call_id)?),
            task_id: request.task_id.clone(),
            session_id: request.session_id.clone(),
            tool_name: request.tool_name.clone(),
            input_json: "{}".into(),
            lifecycle_state: ToolCallLifecycleState::Succeeded,
            output_json: Some("{}".into()),
            created_at: now,
            updated_at: now,
        })
        .await?;
    drop(app);
    assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Pending).await
}

#[tokio::test]
async fn restart_policy_cannot_reopen_a_recent_terminal_turn() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let turns = &app.architecture().turn_cancellations;
    let turn = turns
        .context(&request.session_id.0.to_string(), &request.turn_id)?
        .unwrap();
    assert!(turn.try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Failed));
    turn.persist_terminal(9)?;
    assert!(app
        .task()
        .respond_approval(
            request.request_id.to_string(),
            "approve".into(),
            "confirm".into()
        )
        .await
        .is_err());
    assert!(turns.active_session_ids().is_empty());
    assert!(!dir.path().join("workspace/note.txt").exists());
    Ok(())
}

#[tokio::test]
async fn restart_policy_rejects_terminal_journal_even_if_task_still_waiting() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let journal = &app.architecture().task_service().deps.journal;
    let mut sequence = journal.list(&request.session_id).await?.len() as i64 + 1;
    journal
        .append(
            &request.session_id,
            &mut sequence,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: request.task_id.0.to_string(),
                turn_id: request.turn_id.clone(),
                assistant_text: "done".into(),
            })?,
        )
        .await?;
    drop(app);
    assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Pending).await
}

#[tokio::test]
async fn restart_policy_failed_response_does_not_strand_or_steal_a_turn() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, request) = pending_write(&dir).await?;
    let id = request.request_id.to_string();
    drop(app);
    let restarted = restart_builder(&dir).build().await?;
    let task = restarted.task();
    let turns = &restarted.architecture().turn_cancellations;
    assert!(task
        .respond_approval_with_options(
            id.clone(),
            "approve".into(),
            "confirm".into(),
            crate::RespondApprovalOptions {
                session_id: Some(Uuid::new_v4().to_string()),
                ..Default::default()
            },
        )
        .await
        .is_err());
    assert!(turns.active_session_ids().is_empty());
    let (first, second) = tokio::join!(
        task.respond_approval(id.clone(), "approve".into(), "confirm".into()),
        task.respond_approval(id, "approve".into(), "confirm".into()),
    );
    assert_ne!(
        first.is_ok(),
        second.is_ok(),
        "exactly one response must win"
    );
    assert_eq!(first.or(second)?.task_lifecycle_state, "COMPLETED");
    let service = restarted.architecture().task_service();
    assert_eq!(
        service
            .deps
            .tool_calls
            .list_task_tool_calls(&request.task_id)
            .await?
            .len(),
        1
    );
    assert!(turns.active_session_ids().is_empty());
    Ok(())
}

#[tokio::test]
async fn m0_review_recovery_drains_batches_and_finishes_interrupted_task() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("runtime.db").display());
    let app = crate::RuntimeBuilder::sqlite_defaults()
        .with_database_url(url.clone())
        .with_workspace_root(dir.path().join("workspace"))
        .build()
        .await?;
    let service = app.architecture().task_service();
    let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &dir.path().join("runtime.db"),
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    let mut tasks = Vec::new();
    for index in 0..3 {
        let session = app.session().start_session().await?;
        let pending = app
            .session()
            .submit_prompt(
                session.session_id,
                r#"tool:native.fs.write {"path":"note.txt","content":"blocked"}"#.into(),
            )
            .await?;
        let id = zen_agent_domain::ScopedApprovalRequestId::parse(
            &pending.approval_request_id.unwrap(),
        )?;
        let record = policy.get_request(&id).await?.unwrap();
        let now = OffsetDateTime::now_utc();
        let resolved = match policy
            .decide(
                &record,
                ApprovalDecision::Approve,
                zen_agent_domain::ApprovalScope::Once,
                "local".into(),
                "once".into(),
                now,
            )
            .await?
        {
            DecideScopedApprovalOutcome::Resolved(r) => r,
            _ => bail!("decision failed"),
        };
        policy.consume(&id, resolved.updated_at, now).await?;
        if index != 2 {
            store
                .create_tool_call(zen_agent_domain::ToolCallRecord {
                    tool_call_id: zen_agent_domain::ToolCallId(Uuid::parse_str(
                        &record.tool_call_id,
                    )?),
                    task_id: record.task_id.clone(),
                    session_id: record.session_id.clone(),
                    tool_name: record.tool_name,
                    input_json: "{}".into(),
                    lifecycle_state: if index == 0 {
                        ToolCallLifecycleState::Denied
                    } else {
                        ToolCallLifecycleState::Running
                    },
                    output_json: Some(
                        r#"{"reason_code":"policy_tool_execution_ambiguous"}"#.into(),
                    ),
                    created_at: now,
                    updated_at: now,
                })
                .await?;
        }
        tasks.push(record.task_id);
    }
    assert_eq!(service.reconcile_policy_tool_claims(1).await?, 3);
    for task in tasks {
        assert_eq!(
            store.get_task(&task).await?.unwrap().lifecycle_state,
            TaskLifecycleState::Failed
        );
    }
    assert_eq!(service.reconcile_policy_tool_claims(1).await?, 0);
    assert!(!dir.path().join("workspace/note.txt").exists());
    Ok(())
}
