use anyhow::Result;
use sqlx::{sqlite::SqlitePoolOptions, SqlitePool};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{
    RepositoryStorePort, SessionStorePort, SessionWorkspaceStorePort, TeamIdentityStorePort,
    WorkspaceFileStorePort, WorkspaceStorePort,
};

struct Fixture {
    temp: tempfile::TempDir,
    url: String,
    store: SqliteRuntimeStateStore,
    pool: SqlitePool,
    owner: UserId,
    workspace: WorkspaceId,
}

impl Fixture {
    async fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}?mode=rwc",
            temp.path().join("quota.db").display()
        );
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await?;
        let owner = UserId(Uuid::new_v4());
        store
            .create_user(&TeamUser {
                user_id: owner,
                display_name: "owner".into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
            .await?;
        let workspace = store.ensure_default_workspace(&owner).await?.workspace_id;
        Ok(Self {
            temp,
            url,
            store,
            pool,
            owner,
            workspace,
        })
    }

    async fn quota(&self, bytes: i64, sessions: i64) -> Result<()> {
        sqlx::query(
            "UPDATE team_users SET max_storage_bytes=?,max_concurrent_sessions=? WHERE user_id=?",
        )
        .bind(bytes)
        .bind(sessions)
        .bind(self.owner.0.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn session(&self) -> Result<SessionId> {
        let now = OffsetDateTime::now_utc();
        let session = SessionRecord {
            session_id: SessionId(Uuid::new_v4()),
            owner_id: self.owner,
            workspace_id: self.workspace.0.clone(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            authorization_root: self.temp.path().into(),
            working_directory: self.temp.path().into(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        };
        Ok(self.store.create_session(session).await?.session_id)
    }

    async fn artifact(&self, session: &SessionId, size: u64) -> Result<WorkspaceArtifact> {
        let reservation = self
            .store
            .reserve_file_bytes(
                &self.owner,
                &self.workspace,
                size,
                WorkspaceFileLimits::default(),
            )
            .await?;
        self.store
            .commit_workspace_artifact(
                &self.owner,
                &self.workspace,
                &reservation,
                &WorkspaceArtifact {
                    artifact_id: Uuid::new_v4().to_string(),
                    session_id: session.clone(),
                    sha256: "a".repeat(64),
                    size,
                    blob_id: Uuid::new_v4().to_string(),
                },
            )
            .await
    }
}

fn quota_error<T: std::fmt::Debug>(result: Result<T>) {
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("workspace.quota_exceeded"));
}

#[tokio::test]
async fn storage_shrink_and_session_bytes_metered() -> Result<()> {
    let f = Fixture::new().await?;
    let session = f.session().await?;
    let artifact = f.artifact(&session, 60).await?;
    let input = SessionInputSnapshot {
        input: SessionInput::Artifact {
            artifact_id: artifact.artifact_id.clone(),
            sha256: artifact.sha256,
            target_path: "input".into(),
        },
        size: 60,
        copied: false,
    };
    f.store
        .freeze_session_inputs(&f.owner, &session, &[input], u64::MAX)
        .await?;
    f.store
        .mark_session_input_copied(&f.owner, &session, 0)
        .await?;
    f.quota(160, 2).await?;
    assert!(
        f.store
            .record_session_storage(&f.owner, &session, Some(100), u64::MAX)
            .await?,
        "actual directory bytes must replace copied input bytes, not double count them"
    );
    quota_error(
        f.store
            .reserve_file_bytes(&f.owner, &f.workspace, 1, WorkspaceFileLimits::default())
            .await,
    );
    f.quota(159, 2).await?;
    assert!(
        !f.store
            .record_session_storage(&f.owner, &session, Some(100), u64::MAX)
            .await?
    );
    assert!(f
        .store
        .get_workspace_artifact(&f.owner, &artifact.artifact_id)
        .await?
        .is_some());
    assert!(
        !f.store
            .record_session_storage(&f.owner, &session, None, u64::MAX)
            .await?
    );
    f.quota(1000, 2).await?;
    assert!(
        f.store
            .reserve_file_bytes(&f.owner, &f.workspace, 1, WorkspaceFileLimits::default())
            .await
            .is_err(),
        "unknown directory usage must block new storage even after raising the limit"
    );
    let kept: i64 =
        sqlx::query_scalar("SELECT bytes FROM session_storage_measurements WHERE session_id=?")
            .bind(session.0.to_string())
            .fetch_one(&f.pool)
            .await?;
    assert_eq!(
        kept, 100,
        "unknown measurements must retain last known bytes"
    );
    assert!(
        f.store
            .record_session_storage(&f.owner, &session, Some(100), u64::MAX)
            .await?
    );
    f.store
        .set_session_container_state(&f.owner, &session, "Cleaned", true)
        .await?;
    f.quota(61, 2).await?;
    f.store
        .reserve_file_bytes(&f.owner, &f.workspace, 1, WorkspaceFileLimits::default())
        .await?;
    Ok(())
}

#[tokio::test]
async fn storage_reservations_share_current_quota_and_shrink_preserves_data() -> Result<()> {
    let f = Fixture::new().await?;
    let b = SqliteRuntimeStateStore::connect(&f.url).await?;
    f.quota(100, 2).await?;
    let limits = WorkspaceFileLimits::default();
    let (one, two) = tokio::join!(
        f.store
            .reserve_file_bytes(&f.owner, &f.workspace, 60, limits),
        b.reserve_file_bytes(&f.owner, &f.workspace, 60, limits),
    );
    assert_eq!(
        [one.is_ok(), two.is_ok()].iter().filter(|r| **r).count(),
        1,
        "independent SQLite connections must share the configured user quota"
    );
    let reservation = match (one, two) {
        (Ok(id), Err(e)) | (Err(e), Ok(id)) => {
            assert!(e.to_string().contains("workspace.quota_exceeded"));
            id
        }
        other => panic!("unexpected reservations: {other:?}"),
    };
    f.store
        .release_file_reservation(&f.owner, &reservation)
        .await?;
    let session = f.session().await?;
    let artifact = f.artifact(&session, 60).await?;
    f.quota(59, 2).await?;
    quota_error(
        f.store
            .reserve_file_bytes(&f.owner, &f.workspace, 1, limits)
            .await,
    );
    quota_error(
        f.store
            .freeze_session_inputs(&f.owner, &session, &[], limits.private_bytes)
            .await,
    );
    assert!(f
        .store
        .get_workspace_artifact(&f.owner, &artifact.artifact_id)
        .await?
        .is_some());
    assert!(
        f.store
            .session_workspace(&f.owner, &session)
            .await?
            .is_none(),
        "denied preparation must roll back"
    );
    f.quota(1000, 2).await?;
    quota_error(
        f.store
            .reserve_file_bytes(
                &f.owner,
                &f.workspace,
                1,
                WorkspaceFileLimits {
                    private_bytes: 60,
                    ..limits
                },
            )
            .await,
    );
    let snapshot = SessionInputSnapshot {
        input: SessionInput::Artifact {
            artifact_id: artifact.artifact_id.clone(),
            sha256: artifact.sha256.clone(),
            target_path: "input".into(),
        },
        size: 60,
        copied: false,
    };
    f.quota(119, 2).await?;
    quota_error(
        f.store
            .freeze_session_inputs(
                &f.owner,
                &session,
                &[snapshot.clone()],
                limits.private_bytes,
            )
            .await,
    );
    f.quota(120, 2).await?;
    f.store
        .freeze_session_inputs(&f.owner, &session, &[snapshot], limits.private_bytes)
        .await?;
    quota_error(
        f.store
            .reserve_file_bytes(&f.owner, &f.workspace, 1, limits)
            .await,
    );
    f.store
        .set_session_container_state(&f.owner, &session, "Cleaned", true)
        .await?;
    let id = f
        .store
        .reserve_file_bytes(&f.owner, &f.workspace, 1, limits)
        .await?;
    f.quota(0, 2).await?;
    f.store.release_file_reservation(&f.owner, &id).await?;
    assert!(f
        .store
        .get_workspace_artifact(&f.owner, &artifact.artifact_id)
        .await?
        .is_some());
    Ok(())
}

#[tokio::test]
async fn container_slots_use_current_quota_without_reclaiming_existing_slots() -> Result<()> {
    let f = Fixture::new().await?;
    let mut sessions = Vec::new();
    for _ in 0..3 {
        let id = f.session().await?;
        f.store
            .freeze_session_inputs(&f.owner, &id, &[], u64::MAX)
            .await?;
        sessions.push(id);
    }
    f.quota(100, 1).await?;
    f.store
        .reserve_session_container(&f.owner, &sessions[0])
        .await?;
    assert!(f
        .store
        .reserve_session_container(&f.owner, &sessions[1])
        .await
        .unwrap_err()
        .to_string()
        .contains("session.container_capacity"));
    f.quota(100, 0).await?;
    f.store
        .reserve_session_container(&f.owner, &sessions[0])
        .await?;
    assert!(
        f.store
            .session_workspace(&f.owner, &sessions[0])
            .await?
            .unwrap()
            .slot_reserved
    );
    assert!(f
        .store
        .reserve_session_container(&f.owner, &sessions[1])
        .await
        .is_err());
    f.quota(100, 3).await?;
    f.store
        .reserve_session_container(&f.owner, &sessions[1])
        .await?;
    f.store
        .reserve_session_container(&f.owner, &sessions[2])
        .await?;
    f.store.set_user_enabled(&f.owner, false).await?;
    assert!(f
        .store
        .reserve_session_container(&f.owner, &sessions[0])
        .await
        .is_err());
    f.store
        .set_session_container_state(&f.owner, &sessions[0], "Ready", true)
        .await?;
    assert!(
        !f.store
            .session_workspace(&f.owner, &sessions[0])
            .await?
            .unwrap()
            .slot_reserved
    );
    Ok(())
}

#[tokio::test]
async fn project_storage_quota_survives_upgrade_and_shrink() -> Result<()> {
    let f = Fixture::new().await?;
    let project = ProjectId(Uuid::new_v4());
    f.store
        .create_project(&TeamProject {
            project_id: project,
            name: "project".into(),
            enabled: true,
        })
        .await?;
    f.store
        .set_project_member(&project, &f.owner, ProjectRole::Developer)
        .await?;
    // Emulate a pre-M3 project table with retained rows, then reopen twice.
    sqlx::query("ALTER TABLE team_projects DROP COLUMN max_storage_bytes")
        .execute(&f.pool)
        .await?;
    let upgraded = SqliteRuntimeStateStore::connect(&f.url).await?;
    let _again = SqliteRuntimeStateStore::connect(&f.url).await?;
    let default: i64 =
        sqlx::query_scalar("SELECT max_storage_bytes FROM team_projects WHERE project_id=?")
            .bind(project.0.to_string())
            .fetch_one(&f.pool)
            .await?;
    assert_eq!(default, 20 * 1024 * 1024 * 1024);
    let session = f.session().await?;
    let artifact = f.artifact(&session, 60).await?;
    let limits = WorkspaceFileLimits::default();
    sqlx::query("UPDATE team_projects SET max_storage_bytes=59 WHERE project_id=?")
        .bind(project.0.to_string())
        .execute(&f.pool)
        .await?;
    quota_error(
        upgraded
            .publish_project_document(&f.owner, &session, &artifact, &project, "doc", None, limits)
            .await,
    );
    sqlx::query("UPDATE team_projects SET max_storage_bytes=120 WHERE project_id=?")
        .bind(project.0.to_string())
        .execute(&f.pool)
        .await?;
    quota_error(
        upgraded
            .publish_project_document(
                &f.owner,
                &session,
                &artifact,
                &project,
                "doc",
                None,
                WorkspaceFileLimits {
                    project_bytes: 59,
                    ..limits
                },
            )
            .await,
    );
    let doc = upgraded
        .publish_project_document(&f.owner, &session, &artifact, &project, "doc", None, limits)
        .await?;
    sqlx::query("UPDATE team_projects SET max_storage_bytes=0 WHERE project_id=?")
        .bind(project.0.to_string())
        .execute(&f.pool)
        .await?;
    quota_error(
        upgraded
            .publish_project_document(
                &f.owner,
                &session,
                &artifact,
                &project,
                "doc",
                Some(1),
                limits,
            )
            .await,
    );
    assert!(upgraded
        .get_project_document(&f.owner, &project, &doc.document_id, 1)
        .await?
        .is_some());
    Ok(())
}

#[tokio::test]
async fn clone_and_candidate_reservations_obey_current_user_storage_quota() -> Result<()> {
    let f = Fixture::new().await?;
    f.store
        .put_repository_credential(
            &f.owner,
            None,
            "credential",
            "fixture-secret-reference",
            None,
        )
        .await?;
    let binding = f
        .store
        .bind_repository(
            &f.owner,
            &f.workspace,
            &RepositoryBindingInput {
                remote_url: "https://git.example.com/repo.git".into(),
                default_ref: "refs/heads/main".into(),
                credential_id: "credential".into(),
                publish_enabled: true,
                expected_version: None,
            },
        )
        .await?;
    let session = f.session().await?;
    f.store
        .freeze_session_inputs(&f.owner, &session, &[], u64::MAX)
        .await?;
    f.quota(59, 2).await?;
    quota_error(
        f.store
            .begin_repository_preparation(&f.owner, &session, 60, u64::MAX)
            .await,
    );
    f.quota(100, 2).await?;
    quota_error(
        f.store
            .begin_repository_preparation(&f.owner, &session, 60, 59)
            .await,
    );
    let prep = f
        .store
        .begin_repository_preparation(&f.owner, &session, 60, u64::MAX)
        .await?;
    f.store
        .freeze_session_repository(
            &f.owner,
            &session,
            &SessionRepositorySnapshot {
                binding_id: binding.binding_id,
                binding_version: binding.binding_version,
                credential_version: prep.credential_version.unwrap(),
                base_sha: "a".repeat(40),
                head_branch: format!("zen/{}/{}", f.owner.0, session.0),
            },
        )
        .await?;
    f.store
        .finish_repository_preparation(&f.owner, &session, 60)
        .await?;
    f.store
        .set_session_container_state(&f.owner, &session, "Ready", false)
        .await?;
    f.quota(119, 2).await?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    quota_error(
        f.store
            .begin_repository_candidate(&f.owner, &session, &"b".repeat(40), 60, u64::MAX, now)
            .await,
    );
    f.quota(120, 2).await?;
    let candidate = f
        .store
        .begin_repository_candidate(&f.owner, &session, &"b".repeat(40), 60, u64::MAX, now)
        .await?;
    quota_error(
        f.store
            .reserve_file_bytes(&f.owner, &f.workspace, 1, WorkspaceFileLimits::default())
            .await,
    );
    f.quota(0, 2).await?;
    assert!(f
        .store
        .repository_candidate(&f.owner, &candidate.candidate.candidate_id)
        .await?
        .is_some());
    f.store
        .settle_repository_candidate(
            &f.owner,
            &candidate.candidate.candidate_id,
            "Failed",
            true,
            0,
        )
        .await?;
    Ok(())
}

#[tokio::test]
async fn startup_queues_legacy_revocation_before_container_recovery() -> Result<()> {
    let f = Fixture::new().await?;
    let session = f.session().await?;
    f.store.freeze_session_inputs(&f.owner,&session,&[],1000).await?;
    f.store.reserve_session_container(&f.owner,&session).await?;
    f.store.set_session_container_state(&f.owner,&session,"Ready",false).await?;
    // Simulate a database written before revocation markers were installed.
    sqlx::query("DROP TRIGGER governance_user_disabled").execute(&f.pool).await?;
    f.store.set_user_enabled(&f.owner,false).await?;
    assert!(f.store.pending_team_stops(100).await?.is_empty());
    let reopened = SqliteRuntimeStateStore::connect(&f.url).await?;
    let stops = reopened.pending_team_stops(100).await?;
    assert_eq!(stops.len(),1,"startup must queue the disabled owner's still-reserved container");
    assert_eq!(stops[0].session_id,session);
    assert!(reopened.reserve_session_container(&f.owner,&session).await.is_err());
    assert!(reopened.session_workspace(&f.owner,&session).await?.unwrap().slot_reserved,
        "startup never releases capacity before physical stop is proven");
    Ok(())
}

#[tokio::test]
async fn repository_revocation_queues_only_the_matching_preparation() -> Result<()> {
    for revoke_credential in [true, false] {
        let f = Fixture::new().await?;
        let unrelated = f.session().await?;
        f.store.freeze_session_inputs(&f.owner,&unrelated,&[],u64::MAX).await?;
        assert_eq!(f.store.begin_repository_preparation(&f.owner,&unrelated,1024,u64::MAX).await?.state,"Skipped");
        f.store.put_repository_credential(&f.owner,None,"credential","protected-reference",None).await?;
        let binding = f.store.bind_repository(&f.owner,&f.workspace,&RepositoryBindingInput {
            remote_url: "https://git.example.com/repo.git".into(), default_ref: "refs/heads/main".into(),
            credential_id: "credential".into(), publish_enabled: true, expected_version: None,
        }).await?;
        let fetching = f.session().await?;
        f.store.freeze_session_inputs(&f.owner,&fetching,&[],u64::MAX).await?;
        let preparation = f.store.begin_repository_preparation(&f.owner,&fetching,1024,u64::MAX).await?;
        assert_eq!(preparation.state,"Fetching");
        if revoke_credential {
            f.store.revoke_repository_credential("credential").await?;
        } else {
            f.store.unbind_repository(&f.owner,&f.workspace,binding.binding_version).await?;
        }
        let stops = f.store.pending_team_stops(100).await?;
        assert_eq!(stops.len(),1);
        assert_eq!(stops[0].session_id,fetching);
        assert!(f.store.get_session_for_owner(&f.owner,&unrelated).await?.is_some());
        assert!(f.store.get_session_for_owner(&f.owner,&fetching).await?.is_none());
        assert!(f.store.finish_repository_preparation(&f.owner,&fetching,0).await.is_err());
        let state: String = sqlx::query_scalar("SELECT state FROM session_repository_preparations WHERE session_id=?")
            .bind(fetching.0.to_string()).fetch_one(&f.pool).await?;
        assert_eq!(state,"Uncertain","unproven job bytes and transfer capacity must be retained");
    }
    Ok(())
}
