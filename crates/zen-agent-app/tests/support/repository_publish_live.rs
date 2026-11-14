use anyhow::{ensure, Context, Result};
use std::{path::PathBuf, sync::Arc};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    DockerSessionContainers, InMemoryProtectedSecretBackend, ProcessDockerCliTransport,
    RepositoryRemotePolicy, RepositorySecrets, SqliteRuntimeStateStore,
};
use zen_agent_app::{repository::RepositoryService, workspace::WorkspaceService};
use zen_agent_domain::*;
use zen_agent_ports::*;

async fn consume(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    session: &SessionRecord,
    c: &RepositoryPublishCandidate,
) -> Result<()> {
    let ttl = ApprovalTtlPolicy::new(600, 28800, 86400)?;
    let authority = store.v0200_approval_authority_store(ttl).await?;
    let approved =
        super::repository_publish::approve_candidate(store, &authority, actor, session, c).await?;
    ensure!(
        matches!(
            authority
                .consume_policy_tool_request(ConsumePolicyToolCommand {
                    trusted_actor: Some(actor.clone()),
                    request_id: approved.request_id,
                    expected_updated_at: approved.updated_at,
                    expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
                    now: OffsetDateTime::now_utc() + Duration::seconds(1),
                })
                .await?,
            ConsumePolicyToolOutcome::Consumed(_)
        ),
        "Once was not consumed"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires the pinned Linux Docker image and isolated HTTPS Git fixture"]
async fn fixed_publish_conflict_and_reconcile() -> Result<()> {
    let profile_path = PathBuf::from(std::env::var("ZEN_AGENT_SESSION_LIVE_PROFILE")?);
    let profile: zen_agent_core::DockerSandboxProfileConfig =
        serde_json::from_slice(&std::fs::read(&profile_path)?)?;
    let root_policy = zen_agent_adapters::inspect_docker_service_root_policy(
        profile_path.parent().context("profile parent")?,
    )?;
    let resume = std::env::var_os("ZEN_AGENT_REPOSITORY_PUBLISH_RESUME").map(PathBuf::from);
    let root = match &resume {
        Some(path) => path.clone(),
        None => tempfile::tempdir()?.keep(),
    };
    eprintln!("M2_REPOSITORY_PUBLISH_ROOT={}", root.display());
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &root.join("state.db"),
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let origin = RepositoryOrigin {
        origin: "https://127.0.0.1:19443".into(),
        allow_private: true,
    };
    let transfer = Arc::new(
        zen_agent_adapters::repository_transfer::DockerRepositoryTransfers::new(
            profile.clone(),
            root_policy.clone(),
            Arc::new(ProcessDockerCliTransport),
            RepositoryRemotePolicy::new(vec![origin.clone()])?,
            Some(PathBuf::from(std::env::var(
                "ZEN_AGENT_REPOSITORY_LIVE_CA",
            )?)),
        )?,
    );
    let secrets = Arc::new(RepositorySecrets::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let repos = Arc::new(
        RepositoryService::new(store.clone(), secrets.clone(), vec![origin])?
            .with_transfer(transfer.clone()),
    );
    let containers = Arc::new(DockerSessionContainers::new(
        profile.clone(),
        root_policy,
        Arc::new(ProcessDockerCliTransport),
    )?);
    let files = WorkspaceService::new(store.clone(), root.join("users"))?
        .with_session_containers(containers.clone())
        .with_repositories(repos.clone());
    let resumed: Option<RepositoryPublishCandidate> = if resume.is_some() {
        let database = zen_agent_adapters::migrate_approval_authority_v0200(&root.join("state.db"))
            .await?
            .database_path;
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", database.display())).await?;
        let body:String=sqlx::query_scalar("SELECT body FROM repository_publish_candidates WHERE state='Ready' ORDER BY candidate_id LIMIT 1").fetch_one(&pool).await?;
        pool.close().await;
        Some(serde_json::from_str(&body)?)
    } else {
        None
    };
    let (user, session) = if let Some(c) = &resumed {
        let credential = store
            .repository_credential(&c.binding.credential_id)
            .await?
            .context("fixture credential")?;
        secrets
            .put(&credential.secret_ref, "m2-fixture-secret")
            .await?;
        (
            store
                .get_user(&c.owner_id)
                .await?
                .context("fixture owner")?,
            store
                .get_session(&c.session_id)
                .await?
                .context("fixture session")?,
        )
    } else {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "publish fixture".into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
        let workspace = files.ensure_default(&actor).await?;
        repos
            .put_credential(&user.user_id, None, "fixture", "m2-fixture-secret")
            .await?;
        repos
            .bind_repository(
                &actor,
                &workspace.workspace_id,
                &RepositoryBindingInput {
                    remote_url: "https://127.0.0.1:19443/repo.git".into(),
                    default_ref: "refs/heads/main".into(),
                    credential_id: "fixture".into(),
                    publish_enabled: true,
                    expected_version: None,
                },
            )
            .await?;
        let session = files
            .create_session(&actor, Some(&workspace.workspace_id), None)
            .await?;
        (user, session)
    };
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
    let result=async {
        let (c,sha,newer)=if let Some(c)=resumed {
            let output=files.execute_session_command(&actor,&session.session_id,SessionCommand {argv:vec!["/usr/bin/git".into(),"rev-parse".into(),"HEAD".into()],cwd:"/workspace/repo".into(),stdin:vec![],timeout_secs:20,max_output_bytes:4096},Default::default()).await?;
            ensure!(output.exit_code==0,"resumed HEAD unavailable");
            let newer=String::from_utf8(output.stdout)?.trim().to_owned();
            ensure!(valid_repository_sha(&newer) && newer!=c.head_sha,"resumed HEAD did not differ");
            eprintln!("M2_PUBLISH_RESUMED candidate={} prior_bundle_and_tamper_checks=true",c.candidate_id);
            let sha=c.head_sha.clone(); (c,sha,newer)
        } else {
        files.prepare_session(&actor,&session.session_id,&[]).await?;
        let commit=files.execute_session_command(&actor,&session.session_id,SessionCommand {
            argv:vec!["/bin/sh".into(),"-c".into(),"set -eu; printf 'approved\\n' > publish.txt; git add publish.txt; git -c user.name=fixture -c user.email=fixture@example.invalid commit -qm approved; git rev-parse HEAD".into()],cwd:"/workspace/repo".into(),stdin:vec![],timeout_secs:30,max_output_bytes:4096,
        },Default::default()).await?;
        ensure!(commit.exit_code==0,"fixture commit failed");
        let sha=String::from_utf8(commit.stdout)?.trim().to_owned();
        let c=files.prepare_repository_publish(&actor,&session.session_id,&sha).await?;
        eprintln!("M2_PUBLISH prepared=true candidate={}",c.candidate_id);
        // Corrupt platform bytes once: approval admission must reject the hash.
        let path=root.join("users/repository-candidates").join(&c.candidate_id);
        let original=std::fs::read(&path)?; let mut corrupt=original.clone(); corrupt[0]^=1; std::fs::write(&path,corrupt)?;
        ensure!(files.repository_candidate_for_approval(&actor,&session.session_id,&c.candidate_id).await.is_err(),"tampered bundle admitted");
        std::fs::write(&path,&original)?;
        let newer=files.execute_session_command(&actor,&session.session_id,SessionCommand {
            argv:vec!["/bin/sh".into(),"-c".into(),"set -eu; printf 'later\\n' >> publish.txt; git add publish.txt; git -c user.name=fixture -c user.email=fixture@example.invalid commit -qm later; git rev-parse HEAD".into()],cwd:"/workspace/repo".into(),stdin:vec![],timeout_secs:30,max_output_bytes:4096,
        },Default::default()).await?;
        ensure!(newer.exit_code==0,"later commit failed");
        let newer=String::from_utf8(newer.stdout)?.trim().to_owned(); ensure!(newer!=sha,"HEAD did not change");
        (c,sha,newer)
        };
        let app=zen_agent_app::RuntimeBuilder::sqlite_defaults().with_team_enforced(true)
            .with_team_risk_policy_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/policies/team-risk-policy.toml"))
            .with_database_url(format!("sqlite://{}",root.join("state.db").display()))
            .with_sqlite_runtime_state_store((*store).clone()).with_workspace_root(root.join("users"))
            .with_session_workspace(Arc::new(files.clone())).build().await?;
        let task=super::linux::tool(&app,&store,&actor,&session.session_id,&format!("tool:repository.publish_branch {}",serde_json::json!({"candidate_id":c.candidate_id}))).await?;
        ensure!(task.lifecycle_state==TaskLifecycleState::WaitingApproval,"publish tool bypassed Once: {:?}",task.lifecycle_state);
        let authority=store.v0200_approval_authority_store(ApprovalTtlPolicy::new(600,28800,86400)?).await?;
        let request=authority.get_latest_scoped_request_for_task(&task.task_id).await?.context("tool approval")?;
        let display:serde_json::Value=serde_json::from_str(&request.summary.execution_summary.argument_shape_json)?;
        ensure!(display["head_sha"]==sha && display["branch"]==c.branch && display["new_branch"]==true && display["remote_url"]==c.binding.remote_url,"approval lacks fixed target/content summary");
        app.task().respond_approval_from_ingress(request.request_id.to_string(),"approve".into(),"T5 fixed candidate fixture".into(),zen_agent_app::RespondApprovalOptions {requested_scope:Some(ApprovalScope::Once),..Default::default()},zen_agent_app::TrustedIngressContext::local_loopback_control_plane("127.0.0.1:10001".parse()?,Some("127.0.0.1:10002".parse()?))?.with_actor(actor.clone())?).await?;
        ensure!(store.get_task(&task.task_id).await?.context("published task")?.lifecycle_state==TaskLifecycleState::Completed,"publish tool failed");
        ensure!(store.repository_candidate(&user.user_id,&c.candidate_id).await?.context("published candidate")?.state=="Published","fixed SHA publish failed");
        eprintln!("M2_PUBLISH fixed_sha=true head_sha={sha}");
        let conflict=files.prepare_repository_publish(&actor,&session.session_id,&newer).await?;
        ensure!(conflict.expected_remote_sha.as_deref()==Some(sha.as_str()),"remote lease missing");
        // Test-only competing writer moves this exact random fixture ref.
        let output=tokio::process::Command::new("/usr/bin/docker").args(["exec","zen-agent-m2-repository-https-fixture","/usr/bin/git","--git-dir=/srv/repo.git","update-ref",&c.branch,&c.base_sha,&sha]).output().await?;
        ensure!(output.status.success(),"fixture competing update failed");
        consume(&store,&actor,&session,&conflict).await?;
        let error=files.publish_approved_repository(&actor,&session.session_id,&conflict).await.unwrap_err();
        ensure!(error.to_string().contains("repository.remote_conflict"),"remote lease conflict was not rejected");
        eprintln!("M2_PUBLISH remote_conflict=true");
        let interrupted=files.prepare_repository_publish(&actor,&session.session_id,&newer).await?;
        consume(&store,&actor,&session,&interrupted).await?;
        store.claim_repository_publish(&user.user_id,&interrupted.candidate_id,OffsetDateTime::now_utc().unix_timestamp()).await?;
        let staged=root.join("users/repository-jobs");
        let blob=std::fs::read(root.join("users/repository-candidates").join(&interrupted.candidate_id))?;
        let pushed=transfer.publish_candidate(&interrupted,"m2-fixture-secret",&blob,&staged).await?;
        ensure!(pushed.publish_status=="Published","interrupted fixture push failed");
        // Deliberately omit settlement, as if the control plane died after push.
        files.reconcile_session_containers().await?;
        let settled=store.repository_candidate(&user.user_id,&interrupted.candidate_id).await?.context("reconciled candidate")?;
        ensure!(settled.state=="Published","restart did not reconcile exact remote SHA");
        ensure!(store.claim_repository_publish(&user.user_id,&interrupted.candidate_id,OffsetDateTime::now_utc().unix_timestamp()).await.is_err(),"restart reopened write intent");
        eprintln!("M2_PUBLISH_PASS fixed_sha=true bundle_tamper_denied=true remote_conflict=true read_only_reconcile=true head_sha={newer}");
        Ok::<_,anyhow::Error>(())
    }.await;
    let spec = files
        .authorized_container_spec(&actor, &session.session_id)
        .await?;
    let cleanup = containers.stop(&spec).await;
    result?;
    cleanup?;
    Ok(())
}
