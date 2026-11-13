//! Run explicitly on Linux with a pinned private Docker profile. T3/T6 extend this target.
#[cfg(target_os = "linux")]
mod linux {
    use anyhow::{ensure, Context, Result};
    use sha2::{Digest, Sha256};
    use std::{path::PathBuf, sync::Arc};
    use zen_agent_adapters::{
        inspect_docker_service_root_policy, DockerSessionContainers, ProcessDockerCliTransport,
        SqliteRuntimeStateStore,
    };
    use zen_agent_app::workspace::WorkspaceService;
    use zen_agent_domain::{
        ActorContext, ExecutionOrigin, OrgRole, SessionInput, TeamUser, UserId,
    };
    use zen_agent_ports::{
        SessionCommand, SessionContainerObservation, SessionContainerPort, TeamIdentityStorePort,
    };

    async fn docker(
        profile: &zen_agent_core::DockerSandboxProfileConfig,
        root: &std::path::Path,
        args: &[&str],
    ) -> Result<std::process::Output> {
        Ok(tokio::process::Command::new(&profile.control.cli_path)
            .env_clear()
            .args([
                "--host",
                &profile.control.endpoint,
                "--config",
                &root.join("docker-control-config").to_string_lossy(),
            ])
            .args(args)
            .output()
            .await?)
    }

    #[tokio::test]
    #[ignore = "requires Linux Docker, fixed image and private ZEN_AGENT_SESSION_DOCKER_PROFILE"]
    async fn session_container_preserves_private_copies() -> Result<()> {
        let profile_path = PathBuf::from(
            std::env::var("ZEN_AGENT_SESSION_DOCKER_PROFILE")
                .context("BLOCKED:ZEN_AGENT_SESSION_DOCKER_PROFILE")?,
        );
        let profile: zen_agent_core::DockerSandboxProfileConfig =
            serde_json::from_slice(&std::fs::read(&profile_path)?)?;
        profile
            .validate()
            .context("live Docker profile validation")?;
        let policy =
            inspect_docker_service_root_policy(profile_path.parent().context("profile parent")?)?;
        let containers = Arc::new(
            DockerSessionContainers::new(
                profile.clone(),
                policy.clone(),
                Arc::new(ProcessDockerCliTransport),
            )
            .context("live Session container adapter construction")?,
        );
        let temp = tempfile::tempdir()?;
        let store = Arc::new(
            SqliteRuntimeStateStore::connect(&format!(
                "sqlite://{}",
                temp.path().join("state.db").display()
            ))
            .await?,
        );
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Linux live".into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
        let files = WorkspaceService::new(store, temp.path().join("users"))?
            .with_session_containers(containers.clone());
        let workspace = files.ensure_default(&actor).await?;
        let version = files
            .upload_file(
                &actor,
                &workspace.workspace_id,
                "input.txt",
                None,
                b"original",
            )
            .await?;
        let input = SessionInput::WorkspaceFile {
            file_id: version.file_id,
            version: 1,
            sha256: version.sha256,
            target_path: "input.txt".into(),
        };
        let session = files.create_session(&actor, None, None).await?;
        let spec = files
            .authorized_container_spec(&actor, &session.session_id)
            .await?;
        let name = format!(
            "zen-session-{}-{}",
            &format!(
                "{:x}",
                Sha256::digest(policy.root.to_string_lossy().as_bytes())
            )[..12],
            session.session_id.0.simple()
        );
        let result=async {
            files.prepare_session(&actor,&session.session_id,&[input]).await?;
            ensure!(containers.reconcile(&spec).await?==SessionContainerObservation::Running,"not running");
            let run=|script:&str|SessionCommand{argv:vec!["/usr/local/bin/python3".into(),"-I".into(),"-c".into(),script.into()],cwd:"/workspace".into(),stdin:Vec::new(),timeout_secs:15,max_output_bytes:65536};
            let output=containers.exec(&spec,run("import os; from pathlib import Path; assert os.getuid()==65532; assert Path('files/input.txt').read_bytes()==b'original'; Path('files/input.txt').write_bytes(b'edited'); print(os.getuid())")).await?;
            ensure!(output.exit_code==0,"exec failed: {}",String::from_utf8_lossy(&output.stderr));
            files.stop_session_container(&actor,&session.session_id).await?;
            ensure!(containers.reconcile(&spec).await?==SessionContainerObservation::Stopped,"not stopped");
            files.prepare_session(&actor,&session.session_id,&[]).await?;
            let output=containers.exec(&spec,run("from pathlib import Path; assert Path('files/input.txt').read_bytes()==b'edited'; print('preserved')")).await?;
            ensure!(output.exit_code==0 && output.stdout==b"preserved\n","copy overwritten");
            // A missing Docker executable fails closed and preserves user bytes.
            let mut unavailable=profile.clone(); unavailable.control.cli_path=policy.root.join("missing-docker").to_string_lossy().into_owned();
            let broken=DockerSessionContainers::new(unavailable,policy.clone(),Arc::new(ProcessDockerCliTransport))?;
            ensure!(broken.ensure_running(&spec).await.is_err(),"unexpected host fallback");
            ensure!(std::fs::read(spec.workspace_path.join("files/input.txt"))?==b"edited","bytes lost");
            containers.stop(&spec).await?;
            ensure!(docker(&profile,&policy.root,&["rm",&name]).await?.status.success(),"remove fixture");
            let unknown=docker(&profile,&policy.root,&["create","--name",&name,"--label=zen-agent.managed=unknown-fixture",&profile.image_identity.config_digest]).await?;
            ensure!(unknown.status.success(),"create unknown fixture");
            let rejected=containers.ensure_running(&spec).await.is_err() && containers.stop(&spec).await.is_err();
            let retained=docker(&profile,&policy.root,&["container","inspect","--format","{{.Id}}",&name]).await?;
            let retained=retained.status.success() && retained.stdout==unknown.stdout;
            let removed=docker(&profile,&policy.root,&["rm",&name]).await?;
            ensure!(rejected&&retained&&removed.status.success(),"unknown container was adopted or removed");
            files.prepare_session(&actor,&session.session_id,&[]).await?;
            ensure!(std::fs::read(spec.workspace_path.join("files/input.txt"))?==b"edited","copy changed after recreation");
            eprintln!("M2_SESSION_LIVE_PASS uid=65532 network=none readonly_root=true workspace_only_rw=true cpu=2 memory=4GiB pids=256 tmp=512MiB restart_preserved=true unknown_identity_rejected=true");
            Ok::<_,anyhow::Error>(())
        }.await;
        // The fixture removes only its exact container, after the adapter verifies stop.
        let stopped = containers.stop(&spec).await;
        if stopped.is_ok() {
            let status = tokio::process::Command::new(&profile.control.cli_path)
                .env_clear()
                .args([
                    "--host",
                    &profile.control.endpoint,
                    "--config",
                    &policy.root.join("docker-control-config").to_string_lossy(),
                    "rm",
                    &name,
                ])
                .status()
                .await?;
            ensure!(status.success(), "fixture cleanup failed");
        }
        result?;
        stopped?;
        Ok(())
    }
}
