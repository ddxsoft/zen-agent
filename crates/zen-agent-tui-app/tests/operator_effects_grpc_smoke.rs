use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use zen_agent_tui_app::app::{
    OperatorMutation, PendingOperatorMutation, TaskMutationIntent, TaskOperatorReason,
};
use zen_agent_tui_app::effect::{
    Effect, EffectHandler, EffectId, EffectKind, EffectResult, EffectScope,
    TypedClientEffectHandler,
};

#[tokio::test]
async fn status_effects_use_real_typed_grpc_and_return_safe_blocks() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);

    let control = handler
        .run(
            Effect::new(
                EffectId(1),
                EffectScope::root(),
                EffectKind::FetchStatusSnapshot,
            ),
            service_tx.clone(),
            None,
        )
        .await
        .expect("bounded status completion");
    let catalog = handler
        .run(
            Effect::new(
                EffectId(2),
                EffectScope::root(),
                EffectKind::FetchStatusSkillCatalog,
            ),
            service_tx,
            None,
        )
        .await
        .expect("bounded catalog completion");

    match control.result {
        EffectResult::StatusSnapshotFetched(blocks) => {
            assert!(!blocks.is_empty());
            assert!(blocks.iter().all(|block| block.category == "status"));
        }
        other => panic!("unexpected control-plane result: {other:?}"),
    }
    match catalog.result {
        EffectResult::StatusSkillCatalogFetched(blocks) => {
            assert!(blocks
                .iter()
                .all(|block| matches!(block.category, "skill_catalog" | "skill_catalog_summary")));
            let rendered = format!("{blocks:?}");
            assert!(!rendered.contains("SKILL.md"));
            assert!(!rendered.contains("human_summary"));
        }
        other => panic!("unexpected skill-catalog result: {other:?}"),
    }

    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

async fn spawn_service() -> (
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
) {
    spawn_skill_service(false).await
}
async fn spawn_skill_service(
    daily: bool,
) -> (
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
) {
    spawn_skill_service_with_count(daily, 0).await
}
async fn spawn_skill_service_with_count(
    daily: bool,
    package_count: usize,
) -> (
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
) {
    let (endpoint, shutdown, server, _) =
        spawn_skill_service_with_root(daily, package_count, false).await;
    (endpoint, shutdown, server)
}

async fn spawn_skill_service_with_root(
    daily: bool,
    package_count: usize,
    unified_skills_only: bool,
) -> (
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
    PathBuf,
) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind test service");
    let endpoint = format!("http://{}", listener.local_addr().expect("local addr"));
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let mut workspace = std::env::temp_dir();
    workspace.push(format!(
        "zen-agent-m5-status-{}-{suffix}",
        std::process::id()
    ));
    let profile = workspace.join("profile");
    std::fs::create_dir_all(&profile).expect("create test profile");
    std::fs::write(
        profile.join("service.json"),
        r#"{"bind_address":"127.0.0.1:0","auth":{"mode":"local_dev_single_user"},"chat_model":{"provider":"stub"}}"#,
    )
    .expect("write loopback test service configuration");
    for index in 0..package_count {
        let package = workspace
            .join("profile/skills")
            .join(format!("page-{index:03}"));
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("SKILL.md"), format!("---\nname: skill.page-{index:03}\ndescription: pagination fixture\nversion: 1.0.0\ncategory: test\n---\nSafe instructions.\n")).unwrap();
    }
    let database_url = sqlite_url(workspace.join("status.sqlite3"));
    let mut config = zen_agent_service::config::resolve_service_config(
        Some(listener.local_addr().unwrap()),
        Some(database_url),
        Some(profile),
    )
    .expect("isolated config");
    config.workspace_root = workspace.clone();
    config.skill_daily_use_ui_enabled = daily;
    config.chat_model = zen_agent_service::config::ResolvedChatModelConfig::stub_default();
    let task = tokio::spawn(async move {
        let shutdown = async move {
            let _ = shutdown_rx.await;
        };
        if unified_skills_only {
            use zen_agent_proto::control::{
                health_control_server::HealthControlServer,
                session_control_server::SessionControlServer,
                skill_control_server::SkillControlServer,
            };
            let service = zen_agent_service::grpc::ControlPlaneGrpc::new(&config).await?;
            tonic::transport::Server::builder()
                .add_service(HealthControlServer::new(service.clone()))
                .add_service(SessionControlServer::new(service.clone()))
                .add_service(SkillControlServer::new(service))
                .serve_with_incoming_shutdown(
                    tokio_stream::wrappers::TcpListenerStream::new(listener),
                    shutdown,
                )
                .await?;
            Ok(())
        } else {
            zen_agent_service::run_with_listener_config_shutdown(listener, config, shutdown).await
        }
    });
    // Wait on a read-only RPC before exercising mutations; socket binding is not service readiness.
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if zen_agent_client::probe_service(&endpoint, std::time::Duration::from_millis(100))
                .await
                .is_ok()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("test service readiness");
    (endpoint, shutdown_tx, task, workspace)
}

fn sqlite_url(path: PathBuf) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn daily_skill_tui_stale_selection_can_remove_without_losing_reconfirmation() {
    use zen_agent_tui_app::app::*;
    for missing in [false, true] {
        let (endpoint, shutdown, server, root) =
            spawn_skill_service_with_root(true, 1, false).await;
        let session = zen_agent_client::start_session(endpoint.clone())
            .await
            .unwrap();
        let review = zen_agent_client::prepare_skill_use(
            endpoint.clone(),
            zen_agent_client::PrepareSkillUseRequest {
                session_id: session.session_id.clone(),
                skill_name: "skill.page-000".into(),
                operator_source: "operator_tui".into(),
            },
        )
        .await
        .unwrap();
        let attached = zen_agent_client::confirm_skill_use(
            endpoint.clone(),
            zen_agent_client::ConfirmSkillUseRequest {
                session_id: session.session_id.clone(),
                skill_name: review.skill_name,
                proposal_id: review.proposal_id.expect("review proposal"),
                expected_revision: review.expected_revision,
                operator_source: "operator_tui".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            attached.outcome,
            zen_agent_client::SkillUseOutcome::Attached
        );
        let manifest = root.join("profile/skills/page-000/SKILL.md");
        if missing {
            std::fs::remove_file(&manifest).unwrap();
        } else {
            let content = std::fs::read_to_string(&manifest).unwrap();
            std::fs::write(&manifest, format!("{content}New safe guidance.\n")).unwrap();
        }
        let handler = TypedClientEffectHandler::new(endpoint.clone());
        let (tx, _rx) = mpsc::channel(1);
        let mut state = AppState::default();
        state.session.selected_session_id = Some(session.session_id.clone());
        state.connection = ConnectionState::Connected;
        let fetch = reduce(
            &mut state,
            Action::Operator(OperatorAction::Open(WorkViewKind::Skills)),
        )
        .effects
        .remove(0);
        reduce(
            &mut state,
            Action::EffectCompleted(handler.run(fetch, tx.clone(), None).await.unwrap()),
        );
        let LoadState::Ready(data) = &state.skills_view.data else {
            panic!("skills");
        };
        let index = data
            .usage
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|item| item.skill_name == "skill.page-000")
            .unwrap();
        let row = &data.rows[index];
        assert!(row.intents.iter().any(|intent| matches!(&intent.intent, OperatorMutation::Skill(SkillMutationIntent::Detach { skill_name, .. }) if skill_name == "skill.page-000")), "a stale persistent selection must be removable");
        if !missing {
            assert!(row.intents.iter().any(|intent| matches!(
                &intent.intent,
                OperatorMutation::Skill(SkillMutationIntent::Attach { .. })
            )));
        }
        state.skills_view.selected = index;
        let remove = reduce(
            &mut state,
            Action::Composer(ComposerAction::InsertText("x".into())),
        )
        .effects
        .remove(0);
        assert!(
            matches!(&remove.kind, EffectKind::ExecuteOperatorMutation { pending } if matches!(&pending.intent, OperatorMutation::Skill(SkillMutationIntent::Detach { .. })))
        );
        assert!(state.skill_review.is_none());
        assert!(state.confirmation.is_none());
        assert!(
            reduce(
                &mut state,
                Action::Composer(ComposerAction::InsertText("x".into()))
            )
            .effects
            .is_empty(),
            "removal must not submit twice while in flight"
        );
        reduce(
            &mut state,
            Action::EffectCompleted(handler.run(remove, tx, None).await.unwrap()),
        );
        let actual = zen_agent_client::get_session_skill_state(endpoint, session.session_id)
            .await
            .unwrap();
        assert_eq!(actual.revision, 2);
        assert!(actual.active.is_empty());
        assert!(actual.pending.is_empty());
        let _ = shutdown.send(());
        server.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn tasks_fetch_and_cancel_effect_use_typed_task_id_and_fixed_note() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let session = zen_agent_client::session::start_session(endpoint.clone())
        .await
        .expect("start session");
    let submitted = zen_agent_client::session::submit_prompt(
        endpoint.clone(),
        session.session_id,
        "approval:deploy prod".to_owned(),
    )
    .await
    .expect("create cancellable task");
    assert!(!submitted.task_id.is_empty());

    let handler = TypedClientEffectHandler::new(endpoint.clone());
    let (service_tx, _service_rx) = mpsc::channel(1);
    let fetched = handler
        .run(
            Effect::new(EffectId(10), EffectScope::root(), EffectKind::FetchTasks),
            service_tx.clone(),
            None,
        )
        .await
        .expect("tasks completion");
    match fetched.result {
        EffectResult::TasksFetched(tasks) => {
            assert!(tasks.iter().any(|task| task.task_id == submitted.task_id));
        }
        other => panic!("unexpected tasks result: {other:?}"),
    }

    let intent = OperatorMutation::Task(TaskMutationIntent::Cancel {
        task_id: submitted.task_id.clone(),
        reason: TaskOperatorReason::Cancel,
    });
    let cancelled = handler
        .run(
            Effect::new(
                EffectId(11),
                EffectScope::root(),
                EffectKind::ExecuteOperatorMutation {
                    pending: PendingOperatorMutation {
                        intent: intent.clone(),
                        summary_code: "operator.task.cancel",
                    },
                },
            ),
            service_tx,
            None,
        )
        .await
        .expect("cancel completion");
    assert_eq!(
        cancelled.result,
        EffectResult::OperatorMutationApplied { intent }
    );
    assert_eq!(
        TaskOperatorReason::Cancel.as_service_note(),
        "canceled from tui dashboard"
    );
    let task = zen_agent_client::task::get_task(endpoint, submitted.task_id)
        .await
        .expect("fetch cancelled task")
        .expect("task exists");
    assert_eq!(task.lifecycle_state, "CANCELED");

    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn skills_effect_uses_real_typed_grpc_and_returns_safe_rows() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let session = zen_agent_client::session::start_session(endpoint.clone())
        .await
        .expect("start skills session");
    let before =
        zen_agent_client::get_session_skill_state(endpoint.clone(), session.session_id.clone())
            .await
            .unwrap();
    let handler = TypedClientEffectHandler::new(endpoint.clone());
    let (service_tx, _service_rx) = mpsc::channel(1);
    let completion = handler
        .run(
            Effect::new(
                EffectId(20),
                EffectScope {
                    generation: 0,
                    session_id: Some(session.session_id.clone()),
                },
                EffectKind::FetchSkills {
                    refresh_catalog: true,
                },
            ),
            service_tx,
            None,
        )
        .await
        .expect("bounded skills completion");
    match completion.result {
        EffectResult::SkillsFetched(data) => {
            assert!(!data.summary.is_empty());
            assert!(
                data.rows.iter().all(|row| row.intents.is_empty()),
                "compatibility catalogs must be read-only"
            );
            let rendered = format!("{data:?}");
            assert!(!rendered.contains("SKILL.md"));
            assert!(!rendered.contains("human_summary"));
            assert!(!rendered.contains("source_root_identity"));
        }
        other => panic!("unexpected skills result: {other:?}"),
    }
    let after =
        zen_agent_client::get_session_skill_state(endpoint.clone(), session.session_id.clone())
            .await
            .unwrap();
    // An unpersisted empty state is timestamped anew on each read.
    assert_eq!(before.session_id, after.session_id);
    assert_eq!(before.revision, after.revision);
    assert_eq!(before.active, after.active);
    assert_eq!(
        before.pending, after.pending,
        "opening the list created a proposal"
    );
    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn mcp_effect_uses_real_typed_grpc_and_safe_projection() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);
    let completion = handler
        .run(
            Effect::new(EffectId(30), EffectScope::root(), EffectKind::FetchMcp),
            service_tx,
            None,
        )
        .await
        .expect("mcp completion");
    match completion.result {
        EffectResult::McpFetched(data) => assert!(!format!("{data:?}").contains("credential_refs")),
        other => panic!("unexpected mcp result: {other:?}"),
    }
    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn channels_effect_uses_real_typed_grpc_and_returns_safe_rows() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);
    let completion = handler
        .run(
            Effect::new(
                EffectId(40),
                EffectScope::root(),
                EffectKind::FetchChannels {
                    filter: String::new(),
                },
            ),
            service_tx,
            None,
        )
        .await
        .expect("channels completion");
    match completion.result {
        EffectResult::ChannelsFetched(data) => {
            let rendered = format!("{data:?}");
            assert!(!rendered.contains("payload_hash"));
            assert!(!rendered.contains("cursor"));
            assert!(!rendered.contains("Bearer "));
            assert!(!rendered.chars().any(char::is_control));
        }
        other => panic!("unexpected channels result: {other:?}"),
    }
    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn diagnostics_effect_uses_real_typed_grpc_and_e1_safe_projection() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let session = zen_agent_client::session::start_session(endpoint.clone())
        .await
        .expect("start diagnostics session");
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);
    let completion = handler
        .run(
            Effect::new(
                EffectId(50),
                EffectScope::root(),
                EffectKind::FetchDiagnostics {
                    session_id: Some(session.session_id),
                    goal_id: None,
                    channel_adapter_id: None,
                    limit: 24,
                },
            ),
            service_tx,
            None,
        )
        .await
        .expect("diagnostics completion");
    match completion.result {
        EffectResult::DiagnosticsFetched(data) => {
            let rendered = format!("{data:?}");
            assert!(!data.blocks.is_empty());
            assert!(!rendered.contains("toolsets"));
            assert!(!rendered.contains("source_description"));
            assert!(!rendered.contains("Bearer "));
            assert!(!rendered.chars().any(char::is_control));
        }
        other => panic!("unexpected diagnostics result: {other:?}"),
    }
    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn daily_skill_tui_inline_review_confirms_once_and_cancel_is_local() {
    use zen_agent_tui_app::app::*;
    let (endpoint, shutdown, server, _) = spawn_skill_service_with_root(true, 0, true).await;
    let session = zen_agent_client::start_session(endpoint.clone())
        .await
        .unwrap();
    let skills = zen_agent_client::SkillClient::connect(&endpoint)
        .await
        .unwrap();
    let handler = TypedClientEffectHandler::new(endpoint.clone());
    let (tx, _rx) = mpsc::channel(1);
    let catalog = handler
        .run(
            Effect::new(
                EffectId(1),
                EffectScope::root(),
                EffectKind::FetchStatusSkillCatalog,
            ),
            tx.clone(),
            None,
        )
        .await
        .unwrap();
    assert!(
        matches!(catalog.result, EffectResult::StatusSkillCatalogFetched(ref blocks) if !blocks.is_empty()),
        "{:?}",
        catalog.result
    );
    let mut state = AppState::default();
    state.session.selected_session_id = Some(session.session_id.clone());
    state.connection = ConnectionState::Connected;
    let fetch = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Skills)),
    )
    .effects
    .remove(0);
    let completion = handler.run(fetch, tx.clone(), None).await.unwrap();
    reduce(&mut state, Action::EffectCompleted(completion));
    let initial = skills
        .get_session_skill_state(session.session_id.clone())
        .await
        .unwrap();
    assert!(initial.pending.is_empty());
    assert_eq!(initial.revision, 0);
    let LoadState::Ready(data) = &state.skills_view.data else {
        panic!("list");
    };
    state.skills_view.selected = data
        .rows
        .iter()
        .position(|row| row.block.summary.contains("skill.safe-execution"))
        .unwrap();
    let prepare = reduce(&mut state, Action::Navigation(NavigationAction::Activate))
        .effects
        .remove(0);
    assert!(state.confirmation.is_none());
    let completion = handler.run(prepare, tx.clone(), None).await.unwrap();
    reduce(&mut state, Action::EffectCompleted(completion));
    assert!(state
        .skill_review
        .as_ref()
        .unwrap()
        .snapshot
        .as_ref()
        .unwrap()
        .confirmation_available());
    let cancel = reduce(&mut state, Action::SkillReview(SkillReviewAction::Cancel));
    assert!(cancel.effects.is_empty());
    let cancelled = skills
        .get_session_skill_state(session.session_id.clone())
        .await
        .unwrap();
    assert_eq!(cancelled.revision, 0);
    assert_eq!(cancelled.pending.len(), 1);
    let prepare = reduce(
        &mut state,
        Action::SkillReview(SkillReviewAction::Prepare("skill.safe-execution".into())),
    )
    .effects
    .remove(0);
    let completion = handler.run(prepare, tx.clone(), None).await.unwrap();
    reduce(&mut state, Action::EffectCompleted(completion));
    let confirm = reduce(&mut state, Action::Navigation(NavigationAction::Activate));
    assert_eq!(confirm.effects.len(), 1);
    assert!(state.confirmation.is_none());
    assert!(matches!(
        confirm.effects[0].kind,
        EffectKind::ConfirmSkillUse { .. }
    ));
    assert!(
        reduce(&mut state, Action::SkillReview(SkillReviewAction::Confirm))
            .effects
            .is_empty()
    );
    let completion = handler
        .run(confirm.effects[0].clone(), tx.clone(), None)
        .await
        .unwrap();
    let refresh = reduce(&mut state, Action::EffectCompleted(completion));
    assert!(state.skill_review.is_none());
    let current = skills
        .get_session_skill_state(session.session_id.clone())
        .await
        .unwrap();
    assert_eq!(current.revision, 1);
    assert_eq!(current.active.len(), 1);
    assert!(current.pending.is_empty());
    let completion = handler
        .run(refresh.effects[0].clone(), tx, None)
        .await
        .unwrap();
    reduce(&mut state, Action::EffectCompleted(completion));
    let LoadState::Ready(data) = &state.skills_view.data else {
        panic!("refreshed page");
    };
    assert_eq!(
        data.usage
            .as_ref()
            .unwrap()
            .items
            .iter()
            .find(|i| i.skill_name == "skill.safe-execution")
            .unwrap()
            .selection,
        zen_agent_client::SkillUsageSelection::Current
    );
    state.skills_view.selected = data
        .rows
        .iter()
        .position(|row| row.block.summary.contains("skill.safe-execution"))
        .unwrap();
    let remove = reduce(&mut state, Action::Navigation(NavigationAction::Activate));
    assert_eq!(remove.effects.len(), 1);
    assert!(
        state.confirmation.is_none(),
        "removal does not introduce another confirmation"
    );
    let completion = handler
        .run(remove.effects[0].clone(), mpsc::channel(1).0, None)
        .await
        .unwrap();
    reduce(&mut state, Action::EffectCompleted(completion));
    let removed = skills
        .get_session_skill_state(session.session_id.clone())
        .await
        .unwrap();
    assert_eq!(removed.revision, 2);
    assert!(removed.active.is_empty());
    let _ = shutdown.send(());
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn daily_skill_tui_pages_and_details_do_not_create_proposals() {
    use zen_agent_tui_app::app::*;
    let (endpoint, shutdown, server) = spawn_skill_service_with_count(true, 105).await;
    let session = zen_agent_client::start_session(endpoint.clone())
        .await
        .unwrap();
    let handler = TypedClientEffectHandler::new(endpoint.clone());
    let (tx, _rx) = mpsc::channel(1);
    let mut state = AppState::default();
    state.session.selected_session_id = Some(session.session_id.clone());
    state.connection = ConnectionState::Connected;
    let fetch = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Skills)),
    )
    .effects
    .remove(0);
    reduce(
        &mut state,
        Action::EffectCompleted(handler.run(fetch, tx.clone(), None).await.unwrap()),
    );
    let LoadState::Ready(data) = &state.skills_view.data else {
        panic!("first page")
    };
    let first = data.usage.as_ref().unwrap();
    assert_eq!(first.items.len(), 100);
    assert!(first.next_page_token.is_some());
    let first_names = first
        .items
        .iter()
        .map(|item| item.skill_name.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("d".into()))
    )
    .effects
    .is_empty());
    let page = reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("p".into())),
    )
    .effects
    .remove(0);
    assert!(matches!(page.kind, EffectKind::FetchSkillUsagePage { .. }));
    assert!(reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("p".into()))
    )
    .effects
    .is_empty());
    reduce(
        &mut state,
        Action::EffectCompleted(handler.run(page, tx.clone(), None).await.unwrap()),
    );
    let LoadState::Ready(data) = &state.skills_view.data else {
        panic!("second page")
    };
    let second = data.usage.as_ref().unwrap();
    assert!(!second.items.is_empty());
    assert!(second.items.len() <= 100);
    assert!(second.next_page_token.is_none());
    assert!(second
        .items
        .iter()
        .all(|item| !first_names.contains(&item.skill_name)));
    assert_eq!(state.skills_view.selected, 0);
    assert!(!state.skills_view.detail_open);
    let actual = zen_agent_client::get_session_skill_state(endpoint.clone(), session.session_id)
        .await
        .unwrap();
    assert_eq!(actual.revision, 0);
    assert!(actual.pending.is_empty());
    assert!(actual.active.is_empty());
    let refresh = reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("r".into())),
    )
    .effects
    .remove(0);
    reduce(
        &mut state,
        Action::EffectCompleted(handler.run(refresh, tx, None).await.unwrap()),
    );
    let LoadState::Ready(data) = &state.skills_view.data else {
        panic!("refresh page")
    };
    assert_eq!(
        data.usage
            .as_ref()
            .unwrap()
            .items
            .iter()
            .map(|item| item.skill_name.clone())
            .collect::<std::collections::BTreeSet<_>>(),
        first_names
    );
    let _ = shutdown.send(());
    server.await.unwrap().unwrap();
}
