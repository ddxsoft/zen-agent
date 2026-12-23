//! Run explicitly on Linux with a pinned private Docker profile. T3/T6 extend this target.
#[cfg(target_os = "linux")]
#[path = "support/repository_live.rs"]
mod repository_live;
#[cfg(target_os = "linux")]
#[path = "support/repository_publish.rs"]
mod repository_publish;
#[cfg(target_os = "linux")]
#[path = "support/repository_publish_live.rs"]
mod repository_publish_live;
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

    pub(super) async fn tool(
        app: &zen_agent_app::ZenAgentApp,
        store: &SqliteRuntimeStateStore,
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
                    skill_names: Vec::new(),
                },
                zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                    "127.0.0.1:10001".parse()?,
                    Some("127.0.0.1:10002".parse()?),
                )?
                .with_actor(actor.clone())?,
            )
            .await?;
        let id = zen_agent_domain::TaskId(uuid::Uuid::parse_str(&reply.task_id)?);
        tokio::time::timeout(std::time::Duration::from_secs(90), async {
            loop {
                let task = store.get_task(&id).await?.context("task")?;
                if matches!(
                    task.lifecycle_state,
                    zen_agent_domain::TaskLifecycleState::Completed
                        | zen_agent_domain::TaskLifecycleState::Failed
                        | zen_agent_domain::TaskLifecycleState::Canceled
                        | zen_agent_domain::TaskLifecycleState::WaitingApproval
                ) {
                    return Ok(task);
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await?
    }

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

    async fn approved_tool(
        app: &zen_agent_app::ZenAgentApp,
        store: &SqliteRuntimeStateStore,
        authority: &zen_agent_adapters::SqliteApprovalAuthorityStore,
        actor: &ActorContext,
        session: &zen_agent_domain::SessionId,
        prompt: &str,
    ) -> Result<zen_agent_domain::TaskRecord> {
        use zen_agent_ports::{ApprovalAuthorityStorePort, TaskStorePort};
        let task = tool(app, store, actor, session, prompt).await?;
        ensure!(
            task.lifecycle_state == zen_agent_domain::TaskLifecycleState::WaitingApproval,
            "expected Once for {prompt}: {:?}",
            task.lifecycle_state
        );
        let request = authority
            .get_latest_scoped_request_for_task(&task.task_id)
            .await?
            .context("Once request")?;
        app.task()
            .respond_approval_from_ingress(
                request.request_id.to_string(),
                "approve".into(),
                "Session live fixture".into(),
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
        let task = store
            .get_task(&task.task_id)
            .await?
            .context("approved task")?;
        ensure!(
            task.lifecycle_state == zen_agent_domain::TaskLifecycleState::Completed,
            "approved {prompt}: {:?}: {}",
            task.lifecycle_state,
            output(store, &task).await?
        );
        Ok(task)
    }

    async fn output(
        store: &SqliteRuntimeStateStore,
        task: &zen_agent_domain::TaskRecord,
    ) -> Result<String> {
        use zen_agent_ports::ToolCallStorePort;
        Ok(store
            .list_task_tool_calls(&task.task_id)
            .await?
            .into_iter()
            .filter_map(|call| call.output_json)
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn source(raw: &str) -> Result<zen_agent_domain::LocalExecutableSourceSnapshot> {
        let manifest: zen_agent_domain::LocalExecutableToolManifestSnapshot =
            serde_json::from_str(raw)?;
        Ok(zen_agent_domain::LocalExecutableSourceSnapshot {
            source_kind: manifest.source_kind,
            source_id: manifest.source_id.clone(),
            source_version: manifest.source_version.clone(),
            display_name: manifest.display_name.clone(),
            enabled: true,
            state: manifest.state,
            reason_code: manifest.reason_code,
            trust_policy_ref: None,
            required_sandbox_capabilities: manifest.required_sandbox_capabilities.clone(),
            requires_approval_count: 1,
            tool_count: 1,
            tools: vec![manifest],
            next_action: None,
        })
    }

    fn mcp_config() -> zen_agent_app::McpOperatorConfigCatalogInput {
        use zen_agent_app::{McpOperatorConfigCatalogInput, McpOperatorConfigInput};
        McpOperatorConfigCatalogInput {
            configs: vec![McpOperatorConfigInput {
                server_id: "session".into(),
                display_name: "Session fixture".into(),
                enabled: true,
                transport: "stdio".into(),
                command: Some("server".into()),
                runtime_kind: None,
                script_entrypoint: None,
                runtime_resolution: None,
                endpoint_url: None,
                args: Vec::new(),
                working_dir: None,
                env_keys: Vec::new(),
                credential_ref: None,
                header_ref_names: Vec::new(),
                credential_env_keys: Vec::new(),
                timeout_secs: 30,
                connect_timeout_secs: 15,
                request_timeout_secs: 30,
                tool_execution_timeout_secs: 30,
                max_response_bytes: 65536,
                allow_localhost: false,
                startup_policy: "manual".into(),
                allowed_tool_name_prefixes: Vec::new(),
                allowed_tool_names: vec!["probe".into()],
                allowed_resource_uri_prefixes: Vec::new(),
                read_only: true,
                operator_attest_read_only: false,
                trust_state: Some("trusted".into()),
                oauth_registration: None,
                ..Default::default()
            }],
            errors: Vec::new(),
        }
    }

    fn document_input(
        profile: &zen_agent_core::DockerSandboxProfileConfig,
        profile_path: &std::path::Path,
    ) -> Result<Vec<u8>> {
        use zen_agent_domain::{document_delivery::*, mobile_access::OutputRecord};
        let output = OutputRecord::from_storage(serde_json::from_str(include_str!(
            "fixtures/document_delivery/ready-output.json"
        ))?)?;
        let projection = serde_json::from_value(
            output.document.as_ref().unwrap()["provenance"]["report_projection"].clone(),
        )?;
        let report = ValidatedReport::from_ready_output(&output, &projection)?;
        let worker = std::fs::read(
            profile_path
                .parent()
                .context("profile parent")?
                .join("image-context/zen-agent-document-worker"),
        )?;
        let engine = DocumentEngineIdentity {
            image_digest: profile.image_identity.config_digest.clone(),
            worker_sha256: format!("{:x}", Sha256::digest(worker)),
            template_sha256: format!(
                "{:x}",
                Sha256::digest(include_bytes!(
                    "../../../packaging/document/v0.22.2/report.typ"
                ))
            ),
            font_regular_sha256: "2c76254f6fc379fddfce0a7e84fb5385bb135d3e399294f6eeb6680d0365b74b"
                .into(),
            font_bold_sha256: "b5f0d1a190a7f9b43c310a8850630af12553df32c4c050543f9059732d9b4c0a"
                .into(),
            typst_version: "0.15.1".into(),
            poppler_version: "26.07.0".into(),
        };
        Ok(serde_json::to_vec(&DocumentEngineInput::new(
            uuid::Uuid::new_v4().to_string(),
            &report,
            output.frozen.sha256().into(),
            projection,
            engine,
            time::OffsetDateTime::now_utc(),
        )?)?)
    }

    #[tokio::test]
    #[ignore = "requires Linux Docker, fixed image and private ZEN_AGENT_SESSION_DOCKER_PROFILE"]
    async fn agent_tools_use_session_container() -> Result<()> {
        let scope = std::env::var("ZEN_AGENT_SESSION_LIVE_SCOPE").unwrap_or_else(|_| "all".into());
        ensure!(
            matches!(scope.as_str(), "all" | "stdio" | "delivery"),
            "invalid live scope"
        );
        eprintln!("M2_LIVE scope={scope}");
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
            SqliteRuntimeStateStore::connect_v0200_fenced(
                &temp.path().join("state.db"),
                zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
            )
            .await?,
        );
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Linux live".into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
        let files = WorkspaceService::new(store.clone(), temp.path().join("users"))?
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
            let report=files.upload_file(&actor,&workspace.workspace_id,"report.json",None,&document_input(&profile,&profile_path)?).await?;
            let report=SessionInput::WorkspaceFile{file_id:report.file_id,version:report.version,sha256:report.sha256,target_path:"report.json".into()};
            files.prepare_session(&actor,&session.session_id,&[input,report]).await?;
            use zen_agent_domain::{ExternalSourceTrustPolicy,ExternalSourceTrustPolicyId,ExternalSourceKind,ExternalSourceId,ToolPermissionLevel,SourceTransport,SecretInjectionMode,SourceDiagnosticsVisibility,TrustApprovalRequirement,ExternalSourceTrustReadinessState};
            use zen_agent_ports::ExternalSourceTrustPolicyStorePort;
            store.upsert_trust_policy(ExternalSourceTrustPolicy::new(ExternalSourceTrustPolicyId(uuid::Uuid::new_v4()),ExternalSourceKind::Mcp,ExternalSourceId::new("mcp.session")?,Vec::new(),vec![ToolPermissionLevel::Read],vec![SourceTransport::Stdio],false,true,SecretInjectionMode::None,SourceDiagnosticsVisibility::RedactedSummary,Some(TrustApprovalRequirement::NeverAutoApprove),None,ExternalSourceTrustReadinessState::Trusted)?).await?;
            let authority=zen_agent_adapters::SqliteApprovalAuthorityStore::connect_v0200_fenced(&temp.path().join("state.db"),zen_agent_domain::ApprovalTtlPolicy::new(600,28800,86400)?).await?;
            let catalog=zen_agent_adapters::StaticExtensionCatalog::for_p5_m1().with_local_executable_sources(vec![source(include_str!("fixtures/session_programs/plugin.session.probe/manifest.json"))?,source(include_str!("fixtures/session_programs/skill.session.probe/manifest.json"))?]);
            let app=zen_agent_app::RuntimeBuilder::sqlite_defaults().with_team_enforced(true)
                .with_team_risk_policy_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/policies/team-risk-policy.toml"))
                .with_database_url(format!("sqlite://{}",temp.path().join("state.db").display()))
                .with_sqlite_runtime_state_store((*store).clone()).with_workspace_root(temp.path().join("users"))
                .with_session_workspace(Arc::new(files.clone())).with_mcp_operator_config_catalog(mcp_config())
                .build_with_chat_model_and_extension_catalog(zen_agent_adapters::StubChatModel,catalog).await?;
            if scope=="all" {
            let read=tool(&app,&store,&actor,&session.session_id,"tool:native.fs.read {\"path\":\"files/input.txt\"}").await?;
            ensure!(read.lifecycle_state==zen_agent_domain::TaskLifecycleState::Completed,"native fs did not read Session /workspace: {:?}",read.lifecycle_state);
            eprintln!("M2_LIVE native_fs_read=passed");
            let git=tool(&app,&store,&actor,&session.session_id,"tool:native.git.status {}").await;
            let reason=match git {Ok(task)=>output(&store,&task).await?,Err(error)=>error.to_string()};
            ensure!(reason.contains("repository.not_bound") && !spec.workspace_path.join("repo/.git").exists(),"unbound Git did not fail closed: {reason}");
            approved_tool(&app,&store,&authority,&actor,&session.session_id,"tool:native.fs.write {\"path\":\"outputs/native.txt\",\"content\":\"native\"}").await?;
            let native=tool(&app,&store,&actor,&session.session_id,"tool:native.fs.read {\"path\":\"outputs/native.txt\"}").await?;
            ensure!(output(&store,&native).await?.contains("native"),"native write escaped Session");
            let shell=approved_tool(&app,&store,&authority,&actor,&session.session_id,"tool:native.shell.run {\"command\":\"id -u; pwd; printf shell > outputs/shell.txt\"}").await?;
            ensure!(output(&store,&shell).await?.contains("65532"),"shell did not run as Session user");
            eprintln!("M2_LIVE native_fs_write_shell=passed");
            for name in ["plugin.session.probe","skill.session.probe"] {
                let task=approved_tool(&app,&store,&authority,&actor,&session.session_id,&format!("tool:{name} {{\"input_json\":\"{{}}\"}}")).await?;
                let result=output(&store,&task).await?;
                ensure!(result.contains("local_executable_tool_output") && result.contains("65532") && result.contains("/workspace"),"local program identity: {result}");
                eprintln!("M2_LIVE {name}=passed");
            }
            approved_tool(&app,&store,&authority,&actor,&session.session_id,"tool:native.shell.run {\"command\":\"/opt/document/worker --session files/report.json outputs/report\"}").await?;
            let pdf=files.execute_session_command(&actor,&session.session_id,SessionCommand{argv:vec!["/usr/local/bin/python3".into(),"-I".into(),"-c".into(),"from pathlib import Path; assert Path('outputs/report/report.pdf').read_bytes().startswith(b'%PDF-')".into()],cwd:"/workspace".into(),stdin:Vec::new(),timeout_secs:15,max_output_bytes:1024},Default::default()).await?;
            ensure!(pdf.exit_code==0,"document worker did not render inside Session");
            eprintln!("M2_LIVE document_worker=passed");
            }
            if scope=="all" || scope=="delivery" {
                if scope=="delivery" {
                    approved_tool(&app,&store,&authority,&actor,&session.session_id,"tool:native.shell.run {\"command\":\"/opt/document/worker --session files/report.json outputs/report\"}").await?;
                }
                let delivered=tool(&app,&store,&actor,&session.session_id,"tool:workspace.deliver_artifact {\"path\":\"report/report.pdf\"}").await?;
                let raw=output(&store,&delivered).await?;
                ensure!(delivered.lifecycle_state==zen_agent_domain::TaskLifecycleState::Completed,"deliver failed: {raw}");
                let value:serde_json::Value=serde_json::from_str(&raw)?;
                let artifact=value["artifact"]["artifact_id"].as_str().context("delivered artifact ID")?;
                ensure!(value["download_url"].as_str().is_some_and(|s|s.starts_with("/api/v1/artifacts/")),"authenticated artifact URL missing");
                let pdf=files.read_artifact(&actor,artifact).await?;
                ensure!(pdf.starts_with(b"%PDF-"),"delivered document is not PDF");
                let run=|script:&str|SessionCommand{argv:vec!["/usr/local/bin/python3".into(),"-I".into(),"-c".into(),script.into()],cwd:"/workspace".into(),stdin:Vec::new(),timeout_secs:15,max_output_bytes:65536};
                let created=files.execute_session_command(&actor,&session.session_id,run(include_str!("fixtures/session_programs/export-check.py")),Default::default()).await?;
                ensure!(created.exit_code==0 && created.stdout==b"M2_EXPORT_GUARDS_PASS\n","export boundaries failed: {}",String::from_utf8_lossy(&created.stderr));
                ensure!(files.read_artifact(&actor,artifact).await?==pdf,"artifact changed with source");
                let saved_task=tool(&app,&store,&actor,&session.session_id,"tool:workspace.save_artifact {\"source_path\":\"/workspace/files/input.txt\",\"logical_path\":\"input.txt\"}").await?;
                ensure!(saved_task.lifecycle_state==zen_agent_domain::TaskLifecycleState::Completed,"R1 save did not complete directly");
                let saved=files.list_files(&actor,&workspace.workspace_id).await?.into_iter().find(|f|f.logical_path=="input.txt").context("saved file")?;
                ensure!(saved.version==2,"selected source version was not used for save");
                files.stop_session_container(&actor,&session.session_id).await?;
                let reopened=WorkspaceService::new(store.clone(),temp.path().join("users"))?.with_session_containers(containers.clone());
                reopened.recover_file_storage().await?;
                ensure!(reopened.read_artifact(&actor,artifact).await?==pdf,"restart lost artifact");
                let next=reopened.create_session(&actor,None,None).await?;
                let next_spec=reopened.authorized_container_spec(&actor,&next.session_id).await?;
                let next_name=name.replace(&session.session_id.0.simple().to_string(),&next.session_id.0.simple().to_string());
                let reused=async {
                    reopened.prepare_session(&actor,&next.session_id,&[SessionInput::WorkspaceFile {file_id:saved.file_id,version:saved.version,sha256:saved.sha256,target_path:"again.txt".into()},SessionInput::Artifact {artifact_id:artifact.into(),sha256:format!("{:x}",Sha256::digest(&pdf)),target_path:"report.pdf".into()}]).await?;
                    let checked=reopened.execute_session_command(&actor,&next.session_id,run("from pathlib import Path; assert Path('files/again.txt').read_bytes()==b'saved'; assert Path('files/report.pdf').read_bytes().startswith(b'%PDF-')"),Default::default()).await?;
                    ensure!(checked.exit_code==0,"new Session did not reuse saved fixed bytes");
                    Ok::<_,anyhow::Error>(())
                }.await;
                if containers.stop(&next_spec).await.is_ok() { let _=docker(&profile,&policy.root,&["rm",&next_name]).await; }
                reused?;
                eprintln!("M2_SESSION_DELIVERY_PASS pdf=true immutable=true links_hardlinks_fifo_oversize_replacement_rejected=true save_once=true restart_reuse=true git=false");
                if scope=="delivery" { return Ok(()); }
                files.prepare_session(&actor,&session.session_id,&[]).await?;
                let reset=files.execute_session_command(&actor,&session.session_id,run("from pathlib import Path; Path('files/input.txt').write_bytes(b'original')"),Default::default()).await?;
                ensure!(reset.exit_code==0,"reset lifecycle fixture input failed");
            }
            approved_tool(&app,&store,&authority,&actor,&session.session_id,"tool:mcp.session.__connect {}").await?;
            for count in [1,2] {
                let task=tool(&app,&store,&actor,&session.session_id,"tool:mcp.session.probe {}").await?;
                let result=output(&store,&task).await?;
                ensure!(task.lifecycle_state==zen_agent_domain::TaskLifecycleState::Completed && result.contains("65532") && result.contains(&format!("count\\\": {count}")),"stdio did not retain one Session process: {result}");
            }
            use zen_agent_ports::TaskStorePort;
            let cancel_check=async {
                tokio::time::timeout(std::time::Duration::from_secs(60),async {
                    while !spec.workspace_path.join("outputs/mcp-started").exists() {tokio::time::sleep(std::time::Duration::from_millis(50)).await;}
                }).await?;
                let task=store.get_latest_task_for_session(&session.session_id).await?.context("running stdio task")?;
                let result=app.session().cancel_turn(zen_agent_app::CancelTurnInput{session_id:session.session_id.0.to_string(),turn_id:task.turn_id,reason:"cancel Session stdio fixture".into(),request_id:uuid::Uuid::new_v4().to_string()}).await?;
                ensure!(result.outcome==zen_agent_app::CancelTurnOutcome::Accepted,"turn cancellation was not accepted");
                Ok::<_,anyhow::Error>(())
            };
            let (hung,canceled)=tokio::join!(tool(&app,&store,&actor,&session.session_id,"tool:mcp.session.probe {\"hang\":true}"),cancel_check);
            canceled?;
            ensure!(hung.is_err() || hung.as_ref().is_ok_and(|task|matches!(task.lifecycle_state,zen_agent_domain::TaskLifecycleState::Canceled|zen_agent_domain::TaskLifecycleState::Failed)),"stdio cancellation completed successfully");
            ensure!(store.get_latest_task_for_session(&session.session_id).await?.context("canceled task")?.lifecycle_state==zen_agent_domain::TaskLifecycleState::Canceled,"turn did not converge to Canceled");
            ensure!(containers.reconcile(&spec).await?==SessionContainerObservation::Stopped && !spec.workspace_path.join("outputs/mcp-late").exists(),"stdio cancellation left a process running");
            files.prepare_session(&actor,&session.session_id,&[]).await?;
            eprintln!("M2_SESSION_STDIO_PASS connect_once=true same_process=true canceled=true descendants_stopped=true");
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
            let broken=Arc::new(DockerSessionContainers::new(unavailable,policy.clone(),Arc::new(ProcessDockerCliTransport))?);
            ensure!(broken.ensure_running(&spec).await.is_err(),"unexpected host fallback");
            let broken_files=files.clone().with_session_containers(broken);
            let broken_app=zen_agent_app::RuntimeBuilder::sqlite_defaults().with_team_enforced(true)
                .with_team_risk_policy_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/policies/team-risk-policy.toml"))
                .with_database_url(format!("sqlite://{}",temp.path().join("state.db").display()))
                .with_sqlite_runtime_state_store((*store).clone()).with_workspace_root(temp.path().join("users"))
                .with_session_workspace(Arc::new(broken_files)).build().await?;
            let sentinel=temp.path().join("HOST_SENTINEL");
            let failed=tool(&broken_app,&store,&actor,&session.session_id,&format!("tool:native.fs.write {}",serde_json::json!({"path":sentinel,"content":"host fallback"}))).await;
            ensure!(failed.is_err() || failed.as_ref().is_ok_and(|task|task.lifecycle_state==zen_agent_domain::TaskLifecycleState::Failed),"Docker failure accepted tool");
            ensure!(!sentinel.exists(),"Docker failure created host sentinel");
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
