use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc};
use zen_agent_adapters::{
    DockerSessionContainers, InMemoryProtectedSecretBackend, ProcessDockerCliTransport,
    RepositoryRemotePolicy, RepositorySecrets, SqliteRuntimeStateStore,
};
use zen_agent_app::{repository::RepositoryService, workspace::WorkspaceService};
use zen_agent_domain::*;
use zen_agent_ports::{
    SessionCommand, SessionContainerPort, SessionStorePort, TeamIdentityStorePort,
};

async fn run(
    files: &WorkspaceService<SqliteRuntimeStateStore>,
    actor: &ActorContext,
    id: &SessionId,
    argv: Vec<String>,
    stdin: Vec<u8>,
) -> Result<zen_agent_ports::SessionCommandOutput> {
    files
        .execute_session_command(
            actor,
            id,
            SessionCommand {
                argv,
                cwd: "/workspace".into(),
                stdin,
                timeout_secs: 60,
                max_output_bytes: 65536,
            },
            Default::default(),
        )
        .await
}

#[tokio::test]
#[ignore = "requires pinned Linux Docker profile and the isolated HTTPS Git fixture"]
async fn https_clones_keep_private_commits_separate() -> Result<()> {
    let scope = std::env::var("ZEN_AGENT_REPOSITORY_LIVE_SCOPE").unwrap_or_else(|_| "all".into());
    ensure!(
        matches!(scope.as_str(), "all" | "failures"),
        "invalid repository live scope"
    );
    let failures_only = scope == "failures";
    let profile_path = PathBuf::from(std::env::var("ZEN_AGENT_SESSION_LIVE_PROFILE")?);
    let profile: zen_agent_core::DockerSandboxProfileConfig =
        serde_json::from_slice(&std::fs::read(&profile_path)?)?;
    let policy = zen_agent_adapters::inspect_docker_service_root_policy(
        profile_path.parent().context("profile parent")?,
    )?;
    let root = tempfile::tempdir()?.keep();
    eprintln!("M2_REPOSITORY_LIVE fixture_root={}", root.display());
    let store = Arc::new(
        SqliteRuntimeStateStore::connect(&format!("sqlite://{}", root.join("state.db").display()))
            .await?,
    );
    let origin = RepositoryOrigin {
        origin: "https://127.0.0.1:19443".into(),
        allow_private: true,
    };
    ensure!(
        RepositoryRemotePolicy::new(vec![RepositoryOrigin {
            allow_private: false,
            ..origin.clone()
        }])?
        .resolve("https://127.0.0.1:19443/repo.git")
        .await
        .is_err(),
        "private address accepted without explicit permission"
    );
    let transfer = Arc::new(
        zen_agent_adapters::repository_transfer::DockerRepositoryTransfers::new(
            profile.clone(),
            policy.clone(),
            Arc::new(ProcessDockerCliTransport),
            RepositoryRemotePolicy::new(vec![origin.clone()])?,
            Some(
                std::env::var_os("ZEN_AGENT_REPOSITORY_LIVE_CA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        PathBuf::from("/tmp/zen-agent-v023-m2-repository-remote/cert.pem")
                    }),
            ),
        )?,
    );
    let repositories = Arc::new(
        RepositoryService::new(
            store.clone(),
            Arc::new(RepositorySecrets::new(
                InMemoryProtectedSecretBackend::default(),
            )),
            vec![origin],
        )?
        .with_transfer(transfer),
    );
    let containers = Arc::new(DockerSessionContainers::new(
        profile.clone(),
        policy.clone(),
        Arc::new(ProcessDockerCliTransport),
    )?);
    let files = WorkspaceService::new(store.clone(), root.join("users"))?
        .with_session_containers(containers.clone())
        .with_repositories(repositories.clone());
    let mut sessions = Vec::new();
    let mut bindings = Vec::new();
    let mut actors = Vec::new();
    let result=async {
        for label in ["A","B"] {
            let user=TeamUser {user_id:UserId(uuid::Uuid::new_v4()),display_name:label.into(),org_role:OrgRole::Member,enabled:true};
            store.create_user(&user).await?;
            let actor=ActorContext::from_verified(&user,ExecutionOrigin::RemoteHttp);
            let workspace=files.ensure_default(&actor).await?;
            repositories.put_credential(&user.user_id,None,label,"m2-fixture-secret").await?;
            let input=RepositoryBindingInput {remote_url:"https://127.0.0.1:19443/repo.git".into(),default_ref:"refs/heads/main".into(),credential_id:label.into(),publish_enabled:true,expected_version:None};
            repositories.bind_repository(&actor,&workspace.workspace_id,&input).await?;
            bindings.push((workspace.workspace_id.clone(),input));
            actors.push(actor.clone());
            if failures_only { break; }
            let session=files.create_session(&actor,Some(&workspace.workspace_id),None).await?;
            sessions.push((actor.clone(),session.session_id.clone()));
            files.prepare_session(&actor,&session.session_id,&[]).await?;
            let prepared=store.get_session(&session.session_id).await?.context("prepared session")?;
            ensure!(prepared.base_sha.is_some() && prepared.head_branch==Some(format!("zen/{}/{}",user.user_id.0,session.session_id.0)),"snapshot missing");
            eprintln!("M2_REPOSITORY_LIVE cloned_{label}=true session_id={}",session.session_id.0);
        }
        if !failures_only {
        let (a,sa)=&sessions[0]; let (b,sb)=&sessions[1];
        let commit=run(&files,a,sa,vec!["/bin/sh".into(),"-c".into(),"set -eu; printf 'private A\\n' > repo/private-a.txt; git -C repo add private-a.txt; git -C repo -c user.name=A -c user.email=a@example.invalid commit -q -m private-A; git -C repo rev-parse HEAD".into()],vec![]).await?;
        ensure!(commit.exit_code==0,"private commit failed");
        let sha=String::from_utf8(commit.stdout)?.trim().to_owned();
        ensure!(valid_repository_sha(&sha),"private SHA invalid");
        let probe=r#"import json,pathlib,subprocess,sys
r=pathlib.Path('/workspace/repo')
sha=sys.argv[1]
assert not (r/'private-a.txt').exists()
assert not (r/'.git/objects/info/alternates').exists()
assert not (r/'.git/shallow').exists()
assert subprocess.run(['/usr/bin/git','-C',str(r),'cat-file','-e',sha+'^{commit}'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode != 0
assert sha not in subprocess.check_output(['/usr/bin/git','-C',str(r),'show-ref']).decode()
for p in r.rglob('*'):
    if p.is_file() and not p.is_symlink():
        assert b'm2-fixture-secret' not in p.read_bytes()
assert 'helper' not in (r/'.git/config').read_text()
(r/'untracked.txt').write_text('retain')
print(json.dumps({'private_object_absent':True,'private_ref_absent':True,'no_secret_or_helper':True}))"#;
        let probe=run(&files,b,sb,vec!["/usr/local/bin/python3".into(),"-I".into(),"-c".into(),probe.into(),sha.clone()],vec![]).await?;
        ensure!(probe.exit_code==0,"clone separation probe failed");
        let request=zen_agent_ports::ToolExecutionRequest {tool_name:"native.git.log".into(),input_json:"{\"max_count\":1}".into(),backend:Some(ToolBackend::NativeBuiltin),context:zen_agent_ports::ToolExecutionContext {workspace_id:bindings[0].0.0.clone(),session_id:sa.0.to_string(),task_id:uuid::Uuid::new_v4().to_string(),authorization_root:PathBuf::from("/workspace"),working_directory:PathBuf::from("/workspace/repo"),sandbox_profile:SandboxProfile::filesystem_read()}};
        let native=run(&files,a,sa,vec!["/opt/zen-agent/session-worker".into()],serde_json::to_vec(&request)?).await?;
        let native:zen_agent_ports::ToolExecutionResult=serde_json::from_slice(&native.stdout)?;
        ensure!(!native.is_failed() && native.output_json.contains(&sha),"local native Git did not query the bound clone");
        eprintln!("M2_REPOSITORY_LIVE private_object_absent=true private_ref_absent=true native_git=true head_sha={sha}");
        }

        // One additional failed fetch checks redirect rejection and input survival.
        let a=&actors[0];
        let mut redirect=bindings[0].1.clone(); redirect.remote_url="https://127.0.0.1:19443/redirect.git".into(); redirect.expected_version=Some(1);
        repositories.bind_repository(a,&bindings[0].0,&redirect).await?;
        let input=files.upload_file(a,&bindings[0].0,"keep.txt",None,b"keep on failure").await?;
        let failed=files.create_session(a,Some(&bindings[0].0),None).await?;
        let a=a.clone(); sessions.push((a.clone(),failed.session_id.clone()));
        ensure!(files.prepare_session(&a,&failed.session_id,&[SessionInput::WorkspaceFile {file_id:input.file_id,version:1,sha256:input.sha256,target_path:"keep.txt".into()}]).await.is_err(),"Git redirect was accepted");
        ensure!(std::fs::read(failed.authorization_root.join("workspace/files/keep.txt"))?==b"keep on failure","fetch failure removed input");
        repositories.unbind_repository(&a,&bindings[0].0,2).await?;
        let empty=files.create_session(&a,Some(&bindings[0].0),None).await?;
        sessions.push((a.clone(),empty.session_id.clone()));
        files.prepare_session(&a,&empty.session_id,&[]).await?;
        ensure!(!empty.authorization_root.join("workspace/repo").try_exists()?,"unbound session created a repository");
        eprintln!("M2_REPOSITORY_LIVE redirect_denied=true failed_fetch_kept_inputs=true unbound_session=true");
        Ok::<_,anyhow::Error>(())
    }.await;
    // Cleanup only exact fixture containers after verified stop, including failure paths.
    let mut cleanup = Ok(());
    for (actor, id) in &sessions {
        let spec = files.authorized_container_spec(actor, id).await?;
        if let Err(error) = containers.stop(&spec).await {
            cleanup = Err(error);
            continue;
        }
        let service = format!(
            "{:x}",
            Sha256::digest(policy.root.to_string_lossy().as_bytes())
        );
        let name = format!("zen-session-{}-{}", &service[..12], id.0.simple());
        if containers.reconcile(&spec).await?
            != zen_agent_ports::SessionContainerObservation::Absent
        {
            let output = tokio::process::Command::new(&profile.control.cli_path)
                .env_clear()
                .args([
                    "--host",
                    &profile.control.endpoint,
                    "--config",
                    &policy.root.join("docker-control-config").to_string_lossy(),
                    "container",
                    "rm",
                    &name,
                ])
                .output()
                .await?;
            ensure!(output.status.success(), "fixture cleanup failed");
        }
    }
    result?;
    cleanup?;
    if failures_only {
        eprintln!("M2_REPOSITORY_FAILURES_PASS redirect_denied=true failed_fetch_kept_inputs=true unbound_session=true");
    } else {
        eprintln!("M2_REPOSITORY_LIVE_PASS https=true independent_clones=true no_session_credentials=true redirect_denied=true git_host_execution=false");
    }
    Ok(())
}
