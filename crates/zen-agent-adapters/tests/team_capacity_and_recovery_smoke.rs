use anyhow::Result;
use std::collections::BTreeSet;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{session_container_resource_args, SqliteRuntimeStateStore};
use zen_agent_core::{
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPullPolicyProfile,
    DockerSandboxProfileConfig, NetworkProfile, WorkspaceMountProfile,
};
use zen_agent_domain::{
    ActorContext, ExecutionOrigin, OrgRole, SessionId, SessionLifecycleState, SessionRecord,
    TaskId, TaskLifecycleState, TaskRecord, TeamUser, UserId,
};
use zen_agent_ports::{
    SessionStorePort, SessionWorkspaceStorePort, TaskStorePort, TeamIdentityStorePort,
    WorkspaceStorePort,
};

fn make_session(
    session_id: SessionId,
    workspace_id: String,
    owner_id: UserId,
    now: OffsetDateTime,
) -> SessionRecord {
    SessionRecord {
        owner_id,
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id,
        workspace_id,
        authorization_root: PathBuf::from("/workspace"),
        working_directory: PathBuf::from("/workspace"),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

#[test]
fn session_container_resource_args_reflect_configured_limits_and_safe_defaults() {
    let mut config = DockerSandboxProfileConfig {
        enabled: true,
        image: format!("agentos/runner@sha256:{}", "a".repeat(64)),
        pull_policy: DockerPullPolicyProfile::Never,
        daemon: DockerDaemonProfile::LocalOnly,
        workspace_mount: WorkspaceMountProfile::Policy,
        read_only_rootfs: true,
        network: NetworkProfile::None,
        memory_mb: 2048,
        cpu_millis: 1500,
        pids_limit: 128,
        tmpfs_mb: 256,
        writable_layer_mb: 64,
        scratch_mb: 64,
        output_mb: 64,
        timeout_seconds: 60,
        max_input_bytes: 65536,
        max_output_bytes: 65536,
        cap_drop_all: true,
        no_new_privileges: true,
        run_as_non_root: true,
        control: DockerControlProfileConfig {
            cli_path: "/usr/bin/docker".to_owned(),
            cli_trust_root: "/usr/bin".to_owned(),
            allowed_cli_owners: BTreeSet::from(["0:0".to_owned()]),
            allowed_cli_write_principals: BTreeSet::from(["0:0".to_owned()]),
            allowed_cli_versions: BTreeSet::from(["27.3.1".to_owned()]),
            cli_sha256: None,
            endpoint: "unix:///run/docker.sock".to_owned(),
            allowed_endpoint_owners: BTreeSet::from(["0:0:0660".to_owned()]),
            windows_pipe_servers: Vec::new(),
            control_timeout_seconds: 15,
        },
        image_identity: DockerImageIdentityProfileConfig {
            platform: "linux/amd64".to_owned(),
            index_digest: None,
            manifest_digest: format!("sha256:{}", "a".repeat(64)),
            config_digest: format!("sha256:{}", "c".repeat(64)),
            metadata_path: "/var/lib/zen-agent/team/sandbox-runtime/session-image.json".to_owned(),
            metadata_sha256: "d".repeat(64),
        },
        container_identity: DockerContainerIdentityProfileConfig {
            uid: 65532,
            gid: 65532,
        },
        inode_limits: DockerInodeLimitProfileConfig {
            tmpfs: 4096,
            scratch: 4096,
            output: 1024,
        },
        snapshot_max_entries: 1000,
    };

    let args = session_container_resource_args(&config);
    assert_eq!(
        args,
        vec![
            "--cpus=1.5",
            "--memory=2048m",
            "--memory-swap=2048m",
            "--pids-limit=128",
            "--user=65532:65532",
            "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=256m",
        ]
    );
    let custom_host = serde_json::json!({
        "PidsLimit": 128,
        "Memory": 2048_i64 * 1024 * 1024,
        "MemorySwap": 2048_i64 * 1024 * 1024,
        "NanoCpus": 1_500_000_000_i64,
        "Tmpfs": { "/tmp": "rw,noexec,nosuid,nodev,size=256m" }
    });
    assert!(
        zen_agent_adapters::verify_session_container_inspect_limits(&config, &custom_host),
        "verify_inspect must accept configured custom container limits"
    );
    let mismatched_default_host = serde_json::json!({
        "PidsLimit": 256,
        "Memory": 4096_i64 * 1024 * 1024,
        "MemorySwap": 4096_i64 * 1024 * 1024,
        "NanoCpus": 2_000_000_000_i64,
        "Tmpfs": { "/tmp": "rw,noexec,nosuid,nodev,size=512m" }
    });
    assert!(
        !zen_agent_adapters::verify_session_container_inspect_limits(
            &config,
            &mismatched_default_host
        ),
        "verify_inspect must reject limits that drift from configured values"
    );

    config.cpu_millis = 0;
    config.memory_mb = 0;
    config.pids_limit = 0;
    config.tmpfs_mb = 0;
    let defaults = session_container_resource_args(&config);
    assert_eq!(
        defaults,
        vec![
            "--cpus=2",
            "--memory=4096m",
            "--memory-swap=4096m",
            "--pids-limit=256",
            "--user=65532:65532",
            "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=512m",
        ]
    );
    assert!(zen_agent_adapters::verify_session_container_inspect_limits(
        &config,
        &mismatched_default_host
    ));
}

#[tokio::test]
async fn atomic_capacity_precheck_leaves_zero_orphan_records_and_allows_retry_after_release(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("capacity.sqlite3").display()
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    // Configure global limit to 2 (proving hardcoded 10 is gone).
    store.set_max_global_sessions(2);
    assert_eq!(store.max_global_sessions(), 2);

    let user = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "cap-user".to_owned(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
    let ws = store
        .owned_workspace_page(&actor, None, 20)
        .await?
        .default_workspace_id;

    let now = OffsetDateTime::now_utc();
    let s1 = SessionId(Uuid::new_v4());
    let s2 = SessionId(Uuid::new_v4());
    let s3 = SessionId(Uuid::new_v4());
    for sid in [&s1, &s2, &s3] {
        store
            .create_session(make_session(sid.clone(), ws.0.clone(), user.user_id, now))
            .await?;
    }

    // Reserve slots 1 and 2 atomically inside freeze_session_inputs.
    store
        .freeze_session_inputs(&user.user_id, &s1, &[], 10 * 1024 * 1024)
        .await?;
    store
        .freeze_session_inputs(&user.user_id, &s2, &[], 10 * 1024 * 1024)
        .await?;

    // Slot 3 exceeds global limit 2: must fail closed with session.container_capacity
    // and leave ZERO orphan session_containers preparation row.
    let err = store
        .freeze_session_inputs(&user.user_id, &s3, &[], 10 * 1024 * 1024)
        .await
        .expect_err("3rd session must fail when global limit is 2");
    assert_eq!(err.to_string(), "session.container_capacity");
    assert!(
        store.session_workspace(&user.user_id, &s3).await?.is_none(),
        "capacity rejection must leave zero orphan preparation record"
    );

    // Release slot 1 and retry slot 3 idempotently.
    store
        .set_session_container_state(&user.user_id, &s1, "Cleaned", true)
        .await?;
    store
        .freeze_session_inputs(&user.user_id, &s3, &[], 10 * 1024 * 1024)
        .await?;
    assert!(store.session_workspace(&user.user_id, &s3).await?.is_some());
    Ok(())
}

#[tokio::test]
async fn startup_reconciliation_converges_residual_team_executing_tasks_without_touching_personal(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("recovery.sqlite3").display()
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::now_utc();

    let team_user = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "team-dev".to_owned(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&team_user).await?;
    let actor = ActorContext::from_verified(&team_user, ExecutionOrigin::RemoteHttp);
    let ws = store
        .owned_workspace_page(&actor, None, 20)
        .await?
        .default_workspace_id;

    let team_sid = SessionId(Uuid::new_v4());
    store
        .create_session(make_session(
            team_sid.clone(),
            ws.0.clone(),
            team_user.user_id,
            now,
        ))
        .await?;
    let personal_sid = SessionId(Uuid::new_v4());
    store
        .create_session(make_session(
            personal_sid.clone(),
            "default".to_owned(),
            UserId::local_single_user(),
            now,
        ))
        .await?;

    let t_exec = TaskId(Uuid::new_v4());
    let t_wait = TaskId(Uuid::new_v4());
    let t_done = TaskId(Uuid::new_v4());
    let t_personal = TaskId(Uuid::new_v4());

    for (tid, sid, wsid, state) in [
        (&t_exec, &team_sid, &ws.0, TaskLifecycleState::Executing),
        (&t_wait, &team_sid, &ws.0, TaskLifecycleState::WaitingTool),
        (&t_done, &team_sid, &ws.0, TaskLifecycleState::Completed),
        (
            &t_personal,
            &personal_sid,
            &"default".to_owned(),
            TaskLifecycleState::Executing,
        ),
    ] {
        store
            .create_task(TaskRecord {
                task_id: tid.clone(),
                session_id: sid.clone(),
                turn_id: format!("turn-{}", tid.0),
                workspace_id: wsid.clone(),
                input_text: "test".to_owned(),
                lifecycle_state: state,
                created_at: now,
                updated_at: now,
            })
            .await?;
    }

    let reconciled = store.reconcile_interrupted_team_tasks().await?;
    assert_eq!(reconciled, 2);

    assert_eq!(
        store.get_task(&t_exec).await?.unwrap().lifecycle_state,
        TaskLifecycleState::Failed
    );
    assert_eq!(
        store.get_task(&t_wait).await?.unwrap().lifecycle_state,
        TaskLifecycleState::Failed
    );
    assert_eq!(
        store.get_task(&t_done).await?.unwrap().lifecycle_state,
        TaskLifecycleState::Completed
    );
    assert_eq!(
        store.get_task(&t_personal).await?.unwrap().lifecycle_state,
        TaskLifecycleState::Executing
    );

    // rollback_unprepared_session removes an unprepared session cleanly so 429 paths leave zero orphans.
    let orphan_sid = SessionId(Uuid::new_v4());
    store
        .create_session(make_session(
            orphan_sid.clone(),
            ws.0.clone(),
            team_user.user_id,
            now,
        ))
        .await?;
    assert!(store
        .get_session_for_owner(&team_user.user_id, &orphan_sid)
        .await?
        .is_some());
    store
        .rollback_unprepared_session(&team_user.user_id, &orphan_sid)
        .await?;
    assert!(
        store
            .get_session_for_owner(&team_user.user_id, &orphan_sid)
            .await?
            .is_none(),
        "rollback_unprepared_session must remove the unprepared session row"
    );
    Ok(())
}
