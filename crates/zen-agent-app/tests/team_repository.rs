use anyhow::Result;
use std::sync::Arc;
use tempfile::TempDir;
use zen_agent_adapters::{
    InMemoryProtectedSecretBackend, ProtectedSecretBackend, RepositorySecrets,
    SqliteRuntimeStateStore,
};
use zen_agent_app::{repository::RepositoryService, workspace::WorkspaceService};
use zen_agent_domain::*;
use zen_agent_ports::{
    RepositoryStorePort, SessionStorePort, SessionWorkspaceStorePort, TeamIdentityStorePort,
    WorkspaceStorePort,
};

#[path = "support/repository_publish.rs"]
mod repository_publish;

#[tokio::test]
async fn publish_uses_approved_candidate_once() -> Result<()> {
    repository_publish::publish_uses_approved_candidate_once().await
}

#[tokio::test]
async fn repository_recovery_continues_after_one_audit_failure() -> Result<()> {
    use std::sync::Mutex;
    use zen_agent_ports::RepositoryTransferPort;
    #[derive(Default)]
    struct CleanupOnly(Mutex<Vec<String>>);
    #[async_trait::async_trait]
    impl RepositoryTransferPort for CleanupOnly {
        async fn clone_repository(
            &self,
            _: &RepositoryPreparation,
            _: &str,
            _: &std::path::Path,
        ) -> Result<RepositoryCloneOutput> {
            anyhow::bail!("recovery must not clone")
        }
        async fn cleanup_job(&self, id: &str, _: &std::path::Path) -> Result<()> {
            self.0.lock().unwrap().push(id.to_owned());
            Ok(())
        }
    }
    let temp = TempDir::new()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("recovery.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "recovery".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
    let workspace = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let ws = workspace.ensure_default(&actor).await?;
    let transfer = Arc::new(CleanupOnly::default());
    let repos = RepositoryService::new(
        store.clone(),
        Arc::new(RepositorySecrets::new(
            InMemoryProtectedSecretBackend::default(),
        )),
        vec![RepositoryOrigin {
            origin: "https://git.example.com".into(),
            allow_private: false,
        }],
    )?
    .with_transfer(transfer.clone());
    repos
        .put_credential(&user.user_id, None, "recovery-key", "protected")
        .await?;
    repos
        .bind_repository(
            &actor,
            &ws.workspace_id,
            &RepositoryBindingInput {
                remote_url: "https://git.example.com/org/repo.git".into(),
                default_ref: "refs/heads/main".into(),
                credential_id: "recovery-key".into(),
                publish_enabled: false,
                expected_version: None,
            },
        )
        .await?;
    let mut sessions = Vec::new();
    for _ in 0..2 {
        let s = workspace.create_session(&actor, None, None).await?;
        store
            .freeze_session_inputs(&user.user_id, &s.session_id, &[], 1024 * 1024)
            .await?;
        store
            .begin_repository_preparation(&user.user_id, &s.session_id, 1024, 1024 * 1024)
            .await?;
        sessions.push(s.session_id);
    }
    sessions.sort_by_key(|s| s.0.to_string());
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    // One poisoned outcome must retain that record, but cannot hide later jobs.
    sqlx::raw_sql(&format!("CREATE TRIGGER recovery_audit_failure BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='repository.preparation.update' AND NEW.session_id='{}' BEGIN SELECT RAISE(ABORT,'fixture.audit_failure'); END;", sessions[0].0)).execute(&pool).await?;
    assert!(repos
        .reconcile_preparations(&temp.path().join("jobs"))
        .await
        .is_err());
    assert_eq!(
        transfer.0.lock().unwrap().len(),
        2,
        "a failed record must not starve the next one"
    );
    let states: Vec<String> =
        sqlx::query_scalar("SELECT state FROM session_repository_preparations ORDER BY session_id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(states, vec!["Fetching", "Failed"]);
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn bindings_and_clones_are_scoped() -> Result<()> {
    let temp = TempDir::new()?;
    let url = format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/");
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let mut actors = Vec::new();
    for name in ["A", "B"] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        actors.push(ActorContext::from_verified(
            &user,
            ExecutionOrigin::RemoteHttp,
        ));
    }
    let workspace = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let a = &actors[0];
    let b = &actors[1];
    let w = workspace.ensure_default(a).await?;
    let backend = InMemoryProtectedSecretBackend::default();
    let secrets = Arc::new(RepositorySecrets::new(backend.clone()));
    let repositories = RepositoryService::new(
        store.clone(),
        secrets,
        vec![RepositoryOrigin {
            origin: "https://git.example.com".into(),
            allow_private: false,
        }],
    )?;
    let ca = repositories
        .put_credential(&a.user_id(), None, "a-token", "a-secret")
        .await?;
    repositories
        .put_credential(&b.user_id(), None, "b-token", "b-secret")
        .await?;
    assert!(repositories
        .put_credential(&UserId(uuid::Uuid::new_v4()), None, "unknown", "secret")
        .await
        .is_err());
    let input = RepositoryBindingInput {
        remote_url: "https://git.example.com/org/repo.git".into(),
        default_ref: "refs/heads/main".into(),
        credential_id: "a-token".into(),
        publish_enabled: true,
        expected_version: None,
    };
    let mut other = input.clone();
    other.credential_id = "b-token".into();
    assert!(repositories
        .bind_repository(a, &w.workspace_id, &other)
        .await
        .is_err());
    for remote in [
        "file:///tmp/repo",
        "ext::helper",
        "http://git.example.com/repo",
        "https://user:secret@git.example.com/repo",
        "https://@git.example.com/repo",
        "https://git.example.com:8443/repo",
        "https://other.example.com/repo",
        "https://git.example.com/repo?token=secret",
    ] {
        let mut bad = input.clone();
        bad.remote_url = remote.into();
        assert!(
            repositories
                .bind_repository(a, &w.workspace_id, &bad)
                .await
                .is_err(),
            "{remote}"
        );
    }
    let empty = workspace
        .create_session(a, Some(&w.workspace_id), None)
        .await?;
    assert!(repositories
        .repository_for_session(a, &empty.session_id)
        .await?
        .is_none());
    assert!(!empty.authorization_root.join("workspace/repo").exists());
    let binding = repositories
        .bind_repository(a, &w.workspace_id, &input)
        .await?;
    assert_eq!(binding.binding_version, 1);
    assert!(repositories
        .get_repository(b, &w.workspace_id)
        .await
        .is_err());
    repositories
        .validate_binding(a, &binding, ca.credential_version)
        .await?;
    let rotated = repositories
        .put_credential(&a.user_id(), None, "a-token", "new-secret")
        .await?;
    assert_eq!(rotated.credential_version, 2);
    assert_eq!(
        backend.get_secret(&ca.secret_ref).await?.as_deref(),
        Some("a-secret")
    );
    assert_ne!(ca.secret_ref, rotated.secret_ref);
    assert!(repositories.validate_binding(a, &binding, 1).await.is_err());
    repositories.validate_binding(a, &binding, 2).await?;
    store
        .freeze_session_inputs(
            &a.user_id(),
            &empty.session_id,
            &[],
            10 * 1024 * 1024 * 1024,
        )
        .await?;
    let snapshot = SessionRepositorySnapshot {
        binding_id: binding.binding_id,
        binding_version: binding.binding_version,
        credential_version: 2,
        base_sha: "a".repeat(40),
        head_branch: format!("zen/{}/{}", a.user_id().0, empty.session_id.0),
    };
    let owner = a.user_id();
    let (one, two) = tokio::join!(
        store.freeze_session_repository(&owner, &empty.session_id, &snapshot),
        store.freeze_session_repository(&owner, &empty.session_id, &snapshot)
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    let mut record = store.get_session(&empty.session_id).await?.unwrap();
    record.base_sha = Some("b".repeat(40));
    assert!(store.update_session(record).await.is_err());
    repositories.revoke_credential("a-token").await?;
    assert!(repositories.validate_binding(a, &binding, 2).await.is_err());
    assert!(repositories
        .bind_repository(a, &w.workspace_id, &input)
        .await
        .is_err());
    repositories
        .unbind_repository(a, &w.workspace_id, 1)
        .await?;
    assert!(repositories
        .get_repository(a, &w.workspace_id)
        .await?
        .is_none());
    repositories
        .put_credential(&a.user_id(), None, "a-token", "last-secret")
        .await?;
    let mut rebound = input;
    rebound.expected_version = Some(2);
    assert_eq!(
        repositories
            .bind_repository(a, &w.workspace_id, &rebound)
            .await?
            .binding_version,
        3
    );
    assert!(!std::fs::read(temp.path().join("state.db"))?
        .windows(8)
        .any(|s| s == b"a-secret"));
    assert_eq!(
        store
            .repository_credential("a-token")
            .await?
            .unwrap()
            .credential_version,
        4
    );
    let project = TeamProject {
        project_id: ProjectId(uuid::Uuid::new_v4()),
        name: "repo project".into(),
        enabled: true,
    };
    store.create_project(&project).await?;
    assert!(repositories
        .put_credential(
            &a.user_id(),
            Some(&project.project_id),
            "project-token",
            "secret"
        )
        .await
        .is_err());
    store
        .set_project_member(&project.project_id, &a.user_id(), ProjectRole::Developer)
        .await?;
    repositories
        .put_credential(
            &a.user_id(),
            Some(&project.project_id),
            "project-token",
            "secret",
        )
        .await?;
    let project_workspace = Workspace {
        workspace_id: WorkspaceId(uuid::Uuid::new_v4().to_string()),
        owner_id: a.user_id(),
        project_id: Some(project.project_id),
        name: "project".into(),
        container_image: String::new(),
        is_default: false,
        archived: false,
    };
    store.create_workspace(&project_workspace).await?;
    let scoped = RepositoryBindingInput {
        remote_url: "https://git.example.com/org/repo.git".into(),
        default_ref: "refs/heads/main".into(),
        credential_id: "project-token".into(),
        publish_enabled: false,
        expected_version: None,
    };
    assert!(repositories
        .bind_repository(a, &w.workspace_id, &scoped)
        .await
        .is_err());
    let binding = repositories
        .bind_repository(a, &project_workspace.workspace_id, &scoped)
        .await?;
    store
        .remove_project_member(&project.project_id, &a.user_id())
        .await?;
    assert!(repositories.validate_binding(a, &binding, 1).await.is_err());
    let mut pending = Vec::new();
    for _ in 0..3 {
        let session = workspace
            .create_session(a, Some(&w.workspace_id), None)
            .await?;
        store
            .freeze_session_inputs(
                &a.user_id(),
                &session.session_id,
                &[],
                10 * 1024 * 1024 * 1024,
            )
            .await?;
        pending.push(session.session_id);
    }
    for id in &pending[..2] {
        store
            .begin_repository_preparation(&a.user_id(), id, 1024, 2048)
            .await?;
    }
    assert!(store
        .begin_repository_preparation(&a.user_id(), &pending[2], 1024, 2048)
        .await
        .is_err());
    store
        .fail_repository_preparation(&a.user_id(), &pending[0], true, false)
        .await?;
    store
        .begin_repository_preparation(&a.user_id(), &pending[2], 1024, 2048)
        .await?;
    store
        .fail_repository_preparation(&a.user_id(), &pending[1], false, true)
        .await?;
    assert_eq!(store.pending_repository_preparations("").await?.len(), 2);
    store
        .fail_repository_preparation(&a.user_id(), &pending[1], true, true)
        .await?;
    assert_eq!(store.pending_repository_preparations("").await?.len(), 1);
    let extra = workspace
        .create_session(a, Some(&w.workspace_id), None)
        .await?;
    store
        .freeze_session_inputs(
            &a.user_id(),
            &extra.session_id,
            &[],
            10 * 1024 * 1024 * 1024,
        )
        .await?;
    // A stopped but retained clone releases concurrency, not its stored bytes.
    assert!(store
        .begin_repository_preparation(&a.user_id(), &extra.session_id, 1024, 2048)
        .await
        .is_err());
    Ok(())
}
