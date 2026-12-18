use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{
    migrate_approval_authority_v0200, LocalProgramOutputArtifactStore, NativeAndLegacyToolExecutor,
    NativeLocalOutputBroker, NativeLocalSandboxConfig, NativeLocalSandboxRuntime,
    SqliteApprovalAuthorityStore, SqliteRuntimeStateStore, StaticExtensionCatalog,
    StaticToolRegistry, StubChatModel,
};
use zen_agent_domain::{
    ApprovalTtlPolicy, BackendGeneration, ExecutionOrigin, PersonalBudgetLimit, SessionId,
    SessionLifecycleState, SessionRecord, UserId,
};
use zen_agent_ports::{
    ProgramOutputArtifactPort, SessionStorePort, TurnInteractionStorePort,
};

use crate::app::services::tool::ToolService;

struct ShellOutputReadFixture {
    _dir: tempfile::TempDir,
    store: SqliteRuntimeStateStore,
    session: SessionRecord,
    artifacts: Arc<LocalProgramOutputArtifactStore>,
}

async fn build_fixture(with_artifacts: bool) -> Result<(ToolService, ShellOutputReadFixture)> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile_dir)?;
    let artifacts = Arc::new(LocalProgramOutputArtifactStore::new(profile_dir)?);
    let db_path = dir.path().join("runtime.sqlite3");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let ttl = ApprovalTtlPolicy::new(600, 3600, 3600)?;
    let authority_db = dir.path().join("authority.sqlite3");
    let _ = migrate_approval_authority_v0200(&authority_db).await?;
    let authority = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_db, ttl.clone()).await?,
    );
    let authority_port: Arc<dyn zen_agent_ports::ApprovalAuthorityStorePort> = authority.clone();
    let native_runtime = Arc::new(NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig::for_current_host(),
        BackendGeneration::new(1)?,
    )?);
    let bridge = crate::app::sandbox_process_bootstrap::install_recovered_bridge(
        authority_port,
        native_runtime,
        Arc::new(NativeLocalOutputBroker),
    )
    .await?;
    let handoff = Arc::new(
        crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(authority.clone(), ttl),
    );
    let output_artifacts: Option<Arc<dyn ProgramOutputArtifactPort>> = with_artifacts
        .then(|| artifacts.clone() as Arc<dyn ProgramOutputArtifactPort>);
    let arch = crate::app::runtime_builder::build_sqlite_runtime_architecture_with_tooling(
        store.clone(),
        workspace.clone(),
        StaticToolRegistry::for_v0_17_m2_with_skill_discovery(true),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        StubChatModel::default(),
        StaticExtensionCatalog::for_p5_m1(),
        PersonalBudgetLimit::unlimited_session(),
        crate::app::composition::RuntimeOptions {
            sandbox_process_bridge: Some(bridge),
            scoped_approval_handoff: Some(handoff),
            program_output_artifacts: output_artifacts,
            ..crate::app::composition::RuntimeOptions::default()
        },
    )
    .await?;
    let service = arch.tool_service().clone();
    let now = OffsetDateTime::now_utc();
    let session = store
        .create_session(SessionRecord {
            owner_id: UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "ws-shell-output".to_owned(),
            authorization_root: workspace,
            working_directory: workspace_path(&dir),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    Ok((
        service,
        ShellOutputReadFixture {
            _dir: dir,
            store,
            session,
            artifacts,
        },
    ))
}

fn workspace_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("workspace")
}

async fn store_offloaded_stream(
    fixture: &ShellOutputReadFixture,
    execution_id: &str,
    stdout: &str,
) -> Result<serde_json::Value> {
    let raw = serde_json::json!({
        "exit_code": 0,
        "stdout": stdout,
        "stderr": "",
        "stdout_truncated": false,
        "stderr_truncated": false,
    })
    .to_string();
    let session_id = fixture.session.session_id.0.to_string();
    let artifacts: &dyn ProgramOutputArtifactPort = fixture.artifacts.as_ref();
    let rewritten = crate::app::shell_output_offload::offload_shell_result(
        &raw,
        crate::app::shell_output_offload::ShellOffloadContext {
            artifacts: Some(artifacts),
            workspace_id: &fixture.session.workspace_id,
            session_id: &session_id,
            execution_id,
        },
    )
    .await?;
    Ok(serde_json::from_str(&rewritten)?)
}

#[tokio::test]
async fn shell_output_read_pages_back_full_redacted_stream() -> Result<()> {
    let (service, fixture) = build_fixture(true).await?;
    let mut stdout = String::from(
        "needle-line https://b.oss-cn-beijing.aliyuncs.com/x.mp4?OSSAccessKeyId=AK&Signature=S&Expires=1 token sk-live-secret-value\n",
    );
    stdout.push_str(&"a".repeat(200 * 1024));
    let expected_stdout = zen_agent_domain::redact_credential_text(&stdout);
    let rewritten = store_offloaded_stream(&fixture, "exec-page", &stdout).await?;
    assert_eq!(
        rewritten["output_artifacts"]["artifact_id"],
        "shell_exec-page"
    );

    let mut offset = 0u64;
    let mut collected = String::new();
    loop {
        let input = serde_json::json!({
            "artifact_id": "shell_exec-page",
            "stream": "stdout",
            "offset_bytes": offset,
        });
        let result = service
            .execute_shell_output_read(&fixture.session, &input.to_string())
            .await?;
        let page: serde_json::Value = serde_json::from_str(&result.output_json)?;
        assert_eq!(page["contract_kind"], "program_output_slice/v1");
        assert_eq!(page["tool"], "native.shell.output_read");
        assert_eq!(page["content_trust"], "untrusted_external_tool_output");
        let content = page["content"].as_str().expect("content");
        assert!(!content.contains("sk-live-secret-value"));
        collected.push_str(content);
        let total = page["total_bytes"].as_u64().expect("total_bytes");
        let next = page["next_offset_bytes"].as_u64().expect("next_offset_bytes");
        if next >= total {
            break;
        }
        assert!(next > offset, "cursor must advance");
        offset = next;
    }
    assert_eq!(collected, expected_stdout);

    let grep_input = serde_json::json!({
        "artifact_id": "shell_exec-page",
        "stream": "stdout",
        "grep_pattern": "needle-line",
    });
    let grep = service
        .execute_shell_output_read(&fixture.session, &grep_input.to_string())
        .await?;
    let page: serde_json::Value = serde_json::from_str(&grep.output_json)?;
    assert!(page["content"]
        .as_str()
        .expect("grep content")
        .contains("needle-line"));
    assert_eq!(page["content_trust"], "untrusted_external_tool_output");
    Ok(())
}

#[tokio::test]
async fn shell_output_read_preserves_escaped_and_split_matching_lines() -> Result<()> {
    let (service, fixture) = build_fixture(true).await?;
    let first = format!("hit{}\n", "\u{1}".repeat(70_000));
    let last = format!("hit{}\n", "\"".repeat(40_000));
    let stdout = format!("😀skip\n{first}skip\n{last}");
    store_offloaded_stream(&fixture, "escaped", &stdout).await?;
    for pattern in [None, Some("hit")] {
        let mut collected = String::new();
        let mut offset = 0;
        loop {
            let input = serde_json::json!({
                "artifact_id": "shell_escaped", "stream": "stdout",
                "offset_bytes": offset, "grep_pattern": pattern,
                "limit_bytes": if offset == 0 { 1 } else { 32768 },
            });
            let result = service
                .execute_shell_output_read(&fixture.session, &input.to_string())
                .await?;
            assert!(result.output_json.len() <= 64 * 1024);
            let page: serde_json::Value = serde_json::from_str(&result.output_json)?;
            let next = page["next_offset_bytes"].as_u64().unwrap();
            assert!(next > offset);
            collected.push_str(page["content"].as_str().unwrap());
            let eof = next == stdout.len() as u64;
            assert_eq!(page["eof"], eof);
            assert_eq!(page["truncated"], !eof);
            if eof {
                break;
            }
            offset = next;
        }
        let expected = if pattern.is_some() {
            format!("{first}{last}")
        } else {
            stdout.clone()
        };
        assert_eq!(collected.len(), expected.len());
        assert!(collected == expected, "stream mismatch for {pattern:?}");
    }
    Ok(())
}

#[tokio::test]
async fn shell_output_read_is_session_scoped() -> Result<()> {
    let (service, fixture) = build_fixture(true).await?;
    let mut stdout = String::from("sk-live-secret-value\n");
    stdout.push_str(&"b".repeat(100 * 1024));
    store_offloaded_stream(&fixture, "exec-scope", &stdout).await?;
    let now = OffsetDateTime::now_utc();
    let other = fixture
        .store
        .create_session(SessionRecord {
            owner_id: UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: fixture.session.workspace_id.clone(),
            authorization_root: fixture.session.authorization_root.clone(),
            working_directory: fixture.session.working_directory.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let error = service
        .execute_shell_output_read(
            &other,
            r#"{"artifact_id":"shell_exec-scope","stream":"stdout"}"#,
        )
        .await
        .expect_err("another session must not read shell artifacts");
    assert!(
        error.to_string().contains("program.output_not_found"),
        "{error}"
    );

    for id in ["shell_exec-scope", "ShElL_exec-scope"] {
        let input = serde_json::json!({"run_id": id, "stream": "stdout"}).to_string();
        let error = service
            .execute_program_output_read(&fixture.session, &input)
            .await
            .expect_err("native.program.output_read must reject shell_* ids");
        assert!(
            error.to_string().contains("program.output_invalid_request"),
            "{error}"
        );
    }

    for bad in ["run_abc", "../x", "shell_", "shell_a.b", "shell_a/b"] {
        let input = serde_json::json!({"artifact_id": bad, "stream": "stdout"}).to_string();
        let error = service
            .execute_shell_output_read(&fixture.session, &input)
            .await
            .expect_err("invalid artifact ids must be rejected");
        assert!(
            error.to_string().contains("program.output_invalid_request"),
            "{bad}: {error}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn shell_output_read_visibility_follows_origin_team_artifacts_and_plan_mode() -> Result<()> {
    let (service, fixture) = build_fixture(true).await?;
    let normal = service
        .resolve_visible_tools_for_session(
            &fixture.session,
            crate::app::core_types::PromptExecutionMode::Normal,
            None,
            true,
            false,
        )
        .await?;
    assert!(
        normal
            .visible_tools
            .iter()
            .any(|tool| tool.name == "native.shell.output_read"),
        "local personal session must see native.shell.output_read"
    );

    fixture
        .store
        .set_plan_mode(&fixture.session.session_id, true)
        .await?;
    let plan = service
        .resolve_visible_tools_for_session(
            &fixture.session,
            crate::app::core_types::PromptExecutionMode::Normal,
            None,
            true,
            false,
        )
        .await?;
    assert!(
        plan.visible_tools
            .iter()
            .any(|tool| tool.name == "native.shell.output_read"),
        "Plan Mode must keep the read-only slice reader visible"
    );
    fixture
        .store
        .set_plan_mode(&fixture.session.session_id, false)
        .await?;

    let team_service = service.clone().with_team_enforced_for_test(true);
    let team_tools = team_service
        .registered_tools_for_session(&fixture.session, None)
        .await?;
    assert!(
        !team_tools
            .iter()
            .any(|tool| tool.name == "native.shell.output_read"),
        "team edition must hide native.shell.output_read"
    );

    fixture
        .store
        .restrict_session_ingress(&fixture.session.session_id, Some(ExecutionOrigin::Scheduler))
        .await?;
    let restricted_tools = service
        .registered_tools_for_session(&fixture.session, None)
        .await?;
    assert!(
        !restricted_tools
            .iter()
            .any(|tool| tool.name == "native.shell.output_read"),
        "non-local origin must hide native.shell.output_read"
    );

    let (no_artifacts_service, no_artifacts_fixture) = build_fixture(false).await?;
    let no_artifacts_tools = no_artifacts_service
        .registered_tools_for_session(&no_artifacts_fixture.session, None)
        .await?;
    assert!(
        !no_artifacts_tools
            .iter()
            .any(|tool| tool.name == "native.shell.output_read"),
        "missing artifact port must hide native.shell.output_read"
    );
    Ok(())
}
