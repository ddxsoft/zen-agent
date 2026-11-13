use anyhow::Result;
use zen_agent_app::workspace::WorkspaceService;
use zen_agent_domain::{
    ActorContext, ExecutionOrigin, OrgRole, ProjectId, ProjectRole, SessionInput, TeamProject,
    TeamUser, UserId, WorkspaceSaveInput,
};
use zen_agent_ports::TeamIdentityStorePort;

pub async fn deliver_save_and_publish_preserve_fixed_bytes() -> Result<()> {
    let (temp, store, actor, containers) = super::session_workspace::fixture().await?;
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(containers.clone());
    let workspace = service.ensure_default(&actor).await?;
    let first = service
        .upload_file(&actor, &workspace.workspace_id, "input.txt", None, b"first")
        .await?;
    let session = service.create_session(&actor, None, None).await?;
    service
        .prepare_session(
            &actor,
            &session.session_id,
            &[SessionInput::WorkspaceFile {
                file_id: first.file_id.clone(),
                version: 1,
                sha256: first.sha256.clone(),
                target_path: "input.txt".into(),
            }],
        )
        .await?;
    let output = session
        .authorization_root
        .join("workspace/outputs/report.txt");
    std::fs::write(&output, b"fixed")?;
    let artifact = service
        .deliver_artifact(&actor, &session.session_id, "report.txt")
        .await?;
    std::fs::write(&output, b"changed")?;
    assert_eq!(
        service.read_artifact(&actor, &artifact.artifact_id).await?,
        b"fixed"
    );
    let input = session.authorization_root.join("workspace/files/input.txt");
    std::fs::write(&input, b"edited")?;
    let saved = service
        .save_artifact(
            &actor,
            &session.session_id,
            WorkspaceSaveInput {
                artifact_id: None,
                source_path: Some("/workspace/files/input.txt".into()),
                logical_path: "input.txt".into(),
                expected_version: None,
            },
        )
        .await?;
    assert_eq!(saved.file.as_ref().unwrap().version, 2);
    std::fs::write(&input, b"conflict")?;
    let conflict = service
        .save_artifact(
            &actor,
            &session.session_id,
            WorkspaceSaveInput {
                artifact_id: None,
                source_path: Some("/workspace/files/input.txt".into()),
                logical_path: "input.txt".into(),
                expected_version: Some(1),
            },
        )
        .await?;
    assert_eq!(
        conflict.conflict.as_deref(),
        Some("workspace.version_conflict")
    );
    assert_eq!(
        service
            .read_artifact(&actor, &conflict.artifact.artifact_id)
            .await?,
        b"conflict"
    );
    assert_eq!(
        service
            .read_file_version(&actor, &workspace.workspace_id, &first.file_id, 2)
            .await?,
        b"edited"
    );
    let other = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "B".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&other).await?;
    let b = ActorContext::from_verified(&other, ExecutionOrigin::RemoteHttp);
    assert!(service
        .read_artifact(&b, &artifact.artifact_id)
        .await
        .is_err());
    let project = TeamProject {
        project_id: ProjectId(uuid::Uuid::new_v4()),
        name: "docs".into(),
        enabled: true,
    };
    store.create_project(&project).await?;
    store
        .set_project_member(
            &project.project_id,
            &actor.user_id(),
            ProjectRole::Developer,
        )
        .await?;
    let doc = service
        .publish_document(
            &actor,
            &session.session_id,
            &artifact.artifact_id,
            &project.project_id,
            "reports/report.txt",
            None,
        )
        .await?;
    assert!(service
        .read_project_document(&b, &project.project_id, &doc.document_id, 1)
        .await
        .is_err());
    store
        .set_project_member(&project.project_id, &b.user_id(), ProjectRole::Developer)
        .await?;
    assert_eq!(
        service
            .read_project_document(&b, &project.project_id, &doc.document_id, 1)
            .await?,
        b"fixed"
    );
    assert!(service
        .read_artifact(&b, &artifact.artifact_id)
        .await
        .is_err());
    assert!(service
        .publish_document(
            &actor,
            &session.session_id,
            &artifact.artifact_id,
            &project.project_id,
            "reports/report.txt",
            None
        )
        .await
        .is_err());
    store
        .remove_project_member(&project.project_id, &b.user_id())
        .await?;
    assert!(service
        .read_project_document(&b, &project.project_id, &doc.document_id, 1)
        .await
        .is_err());
    for path in ["../escape", "/absolute", "a//b", "a\\b"] {
        assert!(service
            .deliver_artifact(&actor, &session.session_id, path)
            .await
            .is_err());
    }
    service
        .stop_session_container(&actor, &session.session_id)
        .await?;
    drop(service);
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(containers);
    service.recover_file_storage().await?;
    assert_eq!(
        service.read_artifact(&actor, &artifact.artifact_id).await?,
        b"fixed"
    );
    let next = service.create_session(&actor, None, None).await?;
    let file = saved.file.unwrap();
    service
        .prepare_session(
            &actor,
            &next.session_id,
            &[SessionInput::WorkspaceFile {
                file_id: file.file_id,
                version: 2,
                sha256: file.sha256,
                target_path: "again.txt".into(),
            }],
        )
        .await?;
    assert_eq!(
        std::fs::read(next.authorization_root.join("workspace/files/again.txt"))?,
        b"edited"
    );
    service
        .stop_session_container(&actor, &next.session_id)
        .await?;
    let project_session = service.create_session(&actor, None, None).await?;
    service
        .prepare_session(
            &actor,
            &project_session.session_id,
            &[SessionInput::ProjectDocument {
                project_id: project.project_id,
                document_id: doc.document_id,
                version: 1,
                sha256: doc.sha256,
                target_path: "project.txt".into(),
            }],
        )
        .await?;
    assert_eq!(
        std::fs::read(
            project_session
                .authorization_root
                .join("workspace/files/project.txt")
        )?,
        b"fixed"
    );
    service
        .stop_session_container(&actor, &project_session.session_id)
        .await?;
    let interactive = ActorContext::from_verified(
        &store.get_user(&actor.user_id()).await?.unwrap(),
        ExecutionOrigin::LocalInteractive,
    );
    let once_session = service.create_session(&interactive, None, None).await?;
    service
        .prepare_session(&interactive, &once_session.session_id, &[])
        .await?;
    let once_path = once_session
        .authorization_root
        .join("workspace/outputs/once.txt");
    std::fs::write(&once_path, b"approved bytes")?;
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_database_url(
            format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(temp.path().join("users"))
        .with_session_workspace(std::sync::Arc::new(service.clone()))
        .build()
        .await?;
    let authority = store
        .v0200_approval_authority_store(zen_agent_domain::ApprovalTtlPolicy::new(
            600, 28800, 86400,
        )?)
        .await?;
    let task=submit(&app,&store,&interactive,&once_session.session_id,
        "tool:workspace.save_artifact {\"source_path\":\"/workspace/outputs/once.txt\",\"logical_path\":\"once.txt\"}").await?;
    assert_eq!(
        task.lifecycle_state,
        zen_agent_domain::TaskLifecycleState::WaitingApproval
    );
    use zen_agent_ports::{ApprovalAuthorityStorePort, TaskStorePort};
    let request = authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .unwrap();
    std::fs::write(&once_path, b"unapproved replacement")?;
    approve(&app, &interactive, &request.request_id.to_string()).await?;
    assert_eq!(
        store
            .get_task(&task.task_id)
            .await?
            .unwrap()
            .lifecycle_state,
        zen_agent_domain::TaskLifecycleState::Completed
    );
    assert!(approve(&app, &interactive, &request.request_id.to_string())
        .await
        .is_err());
    let once_file = service
        .list_files(&interactive, &workspace.workspace_id)
        .await?
        .into_iter()
        .find(|f| f.logical_path == "once.txt")
        .unwrap();
    assert_eq!(
        service
            .read_file_version(&interactive, &workspace.workspace_id, &once_file.file_id, 1)
            .await?,
        b"approved bytes"
    );
    let publish = format!(
        "tool:workspace.publish_document {}",
        serde_json::json!({"artifact_id":artifact.artifact_id,"project_id":project.project_id,"document_path":"once/report.txt"})
    );
    let task = submit(
        &app,
        &store,
        &interactive,
        &once_session.session_id,
        &publish,
    )
    .await?;
    assert_eq!(
        task.lifecycle_state,
        zen_agent_domain::TaskLifecycleState::WaitingApproval
    );
    let request = authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .unwrap();
    store
        .remove_project_member(&project.project_id, &actor.user_id())
        .await?;
    let _ = approve(&app, &interactive, &request.request_id.to_string()).await;
    assert_ne!(
        store
            .get_task(&task.task_id)
            .await?
            .unwrap()
            .lifecycle_state,
        zen_agent_domain::TaskLifecycleState::Completed
    );
    store
        .set_project_member(
            &project.project_id,
            &actor.user_id(),
            ProjectRole::Developer,
        )
        .await?;
    let task = submit(
        &app,
        &store,
        &interactive,
        &once_session.session_id,
        &publish,
    )
    .await?;
    assert_eq!(
        task.lifecycle_state,
        zen_agent_domain::TaskLifecycleState::WaitingApproval
    );
    let request = authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .unwrap();
    approve(&app, &interactive, &request.request_id.to_string()).await?;
    assert_eq!(
        store
            .get_task(&task.task_id)
            .await?
            .unwrap()
            .lifecycle_state,
        zen_agent_domain::TaskLifecycleState::Completed
    );
    assert!(approve(&app, &interactive, &request.request_id.to_string())
        .await
        .is_err());
    Ok(())
}

async fn approve(
    app: &zen_agent_app::ZenAgentApp,
    actor: &ActorContext,
    request: &str,
) -> Result<()> {
    app.task()
        .respond_approval_from_ingress(
            request.into(),
            "approve".into(),
            "T6 fixture".into(),
            zen_agent_app::RespondApprovalOptions {
                requested_scope: Some(zen_agent_domain::ApprovalScope::Once),
                ..Default::default()
            },
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:10001".parse()?,
                Some("127.0.0.1:10002".parse()?),
            )?
            .with_actor(actor.clone())?,
        )
        .await?;
    Ok(())
}
async fn submit(
    app: &zen_agent_app::ZenAgentApp,
    store: &zen_agent_adapters::SqliteRuntimeStateStore,
    actor: &ActorContext,
    session: &zen_agent_domain::SessionId,
    prompt: &str,
) -> Result<zen_agent_domain::TaskRecord> {
    use zen_agent_ports::TaskStorePort;
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session.0.to_string(),
                turn_id: None,
                prompt_text: prompt.into(),
                skill_names: vec![],
            },
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:10001".parse()?,
                Some("127.0.0.1:10002".parse()?),
            )?
            .with_actor(actor.clone())?,
        )
        .await?;
    let id = zen_agent_domain::TaskId(uuid::Uuid::parse_str(&reply.task_id)?);
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let task = store.get_task(&id).await?.unwrap();
            if matches!(
                task.lifecycle_state,
                zen_agent_domain::TaskLifecycleState::Completed
                    | zen_agent_domain::TaskLifecycleState::Failed
                    | zen_agent_domain::TaskLifecycleState::Canceled
                    | zen_agent_domain::TaskLifecycleState::WaitingApproval
            ) {
                return Ok(task);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await?
}
