use anyhow::{bail, Result};
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use tempfile::TempDir;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::workspace::WorkspaceService;
use zen_agent_domain::{ActorContext, ExecutionOrigin, OrgRole, SessionInput, TeamUser, UserId};
use zen_agent_ports::{
    SessionCommand, SessionCommandOutput, SessionContainerObservation, SessionContainerPort,
    SessionContainerSpec, TeamIdentityStorePort,
};

#[derive(Default)]
pub struct FakeContainer {
    pub calls: AtomicUsize,
    pub unavailable: AtomicBool,
    pub unknown_identity: AtomicBool,
}
#[async_trait]
impl SessionContainerPort for FakeContainer {
    async fn measure_workspace(&self, spec: &SessionContainerSpec) -> Result<u64> {
        anyhow::ensure!(
            !self.unknown_identity.load(Ordering::SeqCst),
            "session.container_identity_unknown"
        );
        fixture_storage_bytes(&spec.workspace_path)
    }
    async fn ensure_running(&self, spec: &SessionContainerSpec) -> Result<()> {
        self.reconcile(spec).await?;
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.unavailable.load(Ordering::SeqCst) {
            bail!("session.container_unavailable");
        }
        Ok(())
    }
    async fn exec(
        &self,
        spec: &SessionContainerSpec,
        command: SessionCommand,
    ) -> Result<SessionCommandOutput> {
        if command
            .argv
            .get(1)
            .is_some_and(|s| s == "--export-info" || s == "--export")
        {
            use sha2::{Digest, Sha256};
            let path = &command.argv[2];
            zen_agent_adapters::workspace_export::validate_export_path(path)?;
            let bytes = std::fs::read(spec.workspace_path.join(path))?;
            let fingerprint = format!("{:x}", Sha256::digest(&bytes));
            let stdout = if command.argv[1] == "--export-info" {
                serde_json::to_vec(&zen_agent_adapters::workspace_export::WorkspaceExportInfo {
                    size: bytes.len() as u64,
                    fingerprint,
                })?
            } else {
                anyhow::ensure!(
                    command.argv[3] == fingerprint,
                    "workspace.export_source_changed"
                );
                bytes
            };
            return Ok(SessionCommandOutput {
                exit_code: 0,
                stdout,
                stderr: vec![],
            });
        }
        bail!("not used")
    }
    async fn stop(&self, _: &SessionContainerSpec) -> Result<()> {
        if self.unknown_identity.load(Ordering::SeqCst) {
            bail!("session.container_identity_unknown");
        }
        Ok(())
    }
    async fn reconcile(&self, _: &SessionContainerSpec) -> Result<SessionContainerObservation> {
        if self.unknown_identity.load(Ordering::SeqCst) {
            bail!("session.container_identity_unknown");
        }
        Ok(SessionContainerObservation::Stopped)
    }
}

// Static test fixtures only; production uses the Linux no-follow descriptor walker.
pub(super) fn fixture_storage_bytes(root: &std::path::Path) -> Result<u64> {
    let mut pending = vec![root.to_owned()];
    let mut bytes = 0_u64;
    let mut count = 0;
    while let Some(path) = pending.pop() {
        count += 1;
        anyhow::ensure!(count <= 10_000, "fixture.meter_limit");
        let metadata = std::fs::symlink_metadata(&path)?;
        anyhow::ensure!(!metadata.file_type().is_symlink(), "fixture.link_denied");
        if metadata.is_dir() {
            for entry in std::fs::read_dir(path)? {
                pending.push(entry?.path());
            }
        } else {
            bytes = bytes
                .checked_add(metadata.len())
                .ok_or_else(|| anyhow::anyhow!("fixture.meter_limit"))?;
        }
    }
    Ok(bytes)
}

pub(super) async fn fixture() -> Result<(
    TempDir,
    Arc<SqliteRuntimeStateStore>,
    ActorContext,
    Arc<FakeContainer>,
)> {
    let temp = TempDir::new()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &temp.path().join("state.db"),
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    Ok((
        temp,
        store,
        ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp),
        Arc::new(FakeContainer::default()),
    ))
}

pub async fn selected_inputs_are_copied_once() -> Result<()> {
    let (temp, store, actor, containers) = fixture().await?;
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(containers.clone());
    let workspace = service.ensure_default(&actor).await?;
    let first = service
        .upload_file(&actor, &workspace.workspace_id, "input.txt", None, b"first")
        .await?;
    service
        .upload_file(
            &actor,
            &workspace.workspace_id,
            "unselected.txt",
            None,
            b"secret",
        )
        .await?;
    let input = SessionInput::WorkspaceFile {
        file_id: first.file_id.clone(),
        version: 1,
        sha256: first.sha256.clone(),
        target_path: "input.txt".into(),
    };
    let a = service.create_session(&actor, None, None).await?;
    service
        .prepare_session(&actor, &a.session_id, &[input.clone()])
        .await?;
    let path = a.authorization_root.join("workspace/files/input.txt");
    assert_eq!(std::fs::read(&path)?, b"first");
    assert!(!a
        .authorization_root
        .join("workspace/files/unselected.txt")
        .exists());
    std::fs::write(&path, b"edited")?;
    service
        .upload_file(
            &actor,
            &workspace.workspace_id,
            "input.txt",
            Some(1),
            b"latest",
        )
        .await?;
    service.prepare_session(&actor, &a.session_id, &[]).await?;
    assert_eq!(std::fs::read(&path)?, b"edited");
    let b = service.create_session(&actor, None, None).await?;
    service
        .prepare_session(&actor, &b.session_id, &[input.clone()])
        .await?;
    assert_eq!(
        std::fs::read(b.authorization_root.join("workspace/files/input.txt"))?,
        b"first"
    );
    for target in ["../escape", "/absolute", "a/../escape", "a\\escape"] {
        let invalid = SessionInput::WorkspaceFile {
            file_id: first.file_id.clone(),
            version: 1,
            sha256: first.sha256.clone(),
            target_path: target.into(),
        };
        assert!(service
            .prepare_session(&actor, &b.session_id, &[invalid])
            .await
            .is_err());
    }
    // Reopening the service preserves the frozen inputs and modified copy.
    let reopened = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(containers);
    reopened.prepare_session(&actor, &a.session_id, &[]).await?;
    assert_eq!(std::fs::read(path)?, b"edited");
    use zen_agent_ports::SessionWorkspaceStorePort;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    store
        .touch_session_container(&actor.user_id(), &a.session_id, now - 8 * 86400)
        .await?;
    reopened.maintain_session_containers(now).await?;
    assert!(
        store
            .session_workspace(&actor.user_id(), &a.session_id)
            .await?
            .unwrap()
            .needs_attention
    );
    assert_eq!(
        std::fs::read(a.authorization_root.join("workspace/files/input.txt"))?,
        b"edited"
    );
    store
        .touch_session_container(&actor.user_id(), &b.session_id, now - 8 * 86400)
        .await?;
    reopened.maintain_session_containers(now).await?;
    assert_eq!(
        store
            .session_workspace(&actor.user_id(), &b.session_id)
            .await?
            .unwrap()
            .state,
        "Cleaned"
    );
    assert!(!b.authorization_root.join("workspace").exists());
    Ok(())
}

pub async fn container_slots_are_reserved_before_creation() -> Result<()> {
    let (temp, store, actor, containers) = fixture().await?;
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(containers.clone());
    let a = service.create_session(&actor, None, None).await?;
    let b = service.create_session(&actor, None, None).await?;
    let c = service.create_session(&actor, None, None).await?;
    let (ra, rb, rc) = tokio::join!(
        service.prepare_session(&actor, &a.session_id, &[]),
        service.prepare_session(&actor, &b.session_id, &[]),
        service.prepare_session(&actor, &c.session_id, &[])
    );
    assert_eq!(
        [ra.is_ok(), rb.is_ok(), rc.is_ok()]
            .into_iter()
            .filter(|v| *v)
            .count(),
        2
    );
    assert_eq!(containers.calls.load(Ordering::SeqCst), 2);
    let ready = if ra.is_ok() { &a } else { &b };
    service
        .stop_session_container(&actor, &ready.session_id)
        .await?;
    let pending = if ra.is_err() {
        &a
    } else if rb.is_err() {
        &b
    } else {
        &c
    };
    containers.unavailable.store(true, Ordering::SeqCst);
    assert!(service
        .prepare_session(&actor, &pending.session_id, &[])
        .await
        .is_err());
    containers.unavailable.store(false, Ordering::SeqCst);
    service
        .prepare_session(&actor, &pending.session_id, &[])
        .await?;
    use zen_agent_ports::SessionWorkspaceStorePort;
    containers.unknown_identity.store(true, Ordering::SeqCst);
    assert!(service
        .prepare_session(&actor, &pending.session_id, &[])
        .await
        .is_err());
    assert!(
        store
            .session_workspace(&actor.user_id(), &pending.session_id)
            .await?
            .unwrap()
            .slot_reserved
    );
    containers.unknown_identity.store(false, Ordering::SeqCst);
    service
        .prepare_session(&actor, &pending.session_id, &[])
        .await?;
    Ok(())
}

pub async fn unprepared_sessions_do_not_execute_tools() -> Result<()> {
    use zen_agent_app::{RuntimeBuilder, SubmitPromptInput, TrustedIngressContext};
    use zen_agent_ports::TaskStorePort;
    let (temp, store, actor, containers) = fixture().await?;
    let actor = ActorContext::from_verified(
        &store.get_user(&actor.user_id()).await?.unwrap(),
        ExecutionOrigin::LocalInteractive,
    );
    let root = temp.path().join("users");
    let workspace = WorkspaceService::new(store.clone(), root.clone())?
        .with_session_containers(containers.clone());
    let session = workspace.create_session(&actor, None, None).await?;
    std::fs::write(
        session.authorization_root.join("host-only.txt"),
        b"host sentinel",
    )?;
    containers.unavailable.store(true, Ordering::SeqCst);
    let app = RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_risk_policy_path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
        )
        .with_database_url(
            format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(root)
        .with_session_workspace(Arc::new(workspace))
        .build()
        .await?;
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id.0.to_string(),
                turn_id: None,
                prompt_text: "tool:native.fs.read {\"path\":\"host-only.txt\"}".into(),
                skill_names: Vec::new(),
            },
            TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:10001".parse()?,
                Some("127.0.0.1:10002".parse()?),
            )?
            .with_actor(actor.clone())?,
        )
        .await;
    let reply = match reply {
        Ok(reply) => reply,
        Err(error) => {
            assert!(
                error.to_string().contains("session.container_unavailable"),
                "{error:#}"
            );
            assert!(containers.calls.load(Ordering::SeqCst) > 0);
            use zen_agent_ports::SessionWorkspaceStorePort;
            assert_eq!(
                store
                    .session_workspace(&actor.user_id(), &session.session_id)
                    .await?
                    .unwrap()
                    .state,
                "Failed"
            );
            return Ok(());
        }
    };
    let task_id = zen_agent_domain::TaskId(uuid::Uuid::parse_str(&reply.task_id)?);
    let task = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let task = store.get_task(&task_id).await?.unwrap();
            if matches!(
                task.lifecycle_state,
                zen_agent_domain::TaskLifecycleState::Completed
                    | zen_agent_domain::TaskLifecycleState::Failed
                    | zen_agent_domain::TaskLifecycleState::Canceled
            ) {
                break Ok::<_, anyhow::Error>(task);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await??;
    assert_eq!(
        task.lifecycle_state,
        zen_agent_domain::TaskLifecycleState::Failed,
        "tool bypassed Session preparation"
    );
    assert!(
        containers.calls.load(Ordering::SeqCst) > 0,
        "container preparation was never called"
    );
    Ok(())
}
